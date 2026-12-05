use reqwest::Client;
use serde_json::{json, Value};
use std::{
    error::Error,
    sync::LazyLock,
    time::{Duration, Instant},
};
use tokio::sync::{Notify, Semaphore, SemaphorePermit};

type TransportResult<T> = Result<T, Box<dyn Error + Send + Sync>>;

static PROMPT_TOKENS: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r#""?n_prompt_tokens"?\s*:\s*(\d+)"#).unwrap());

pub struct Ollama {
    client: Client,
    base: String,
    pub model: String,
    slots: Semaphore,
    interactive_waiters: Semaphore,
    slot_released: Notify,
    timeout: Duration,
}

pub struct ChatRequest<'a> {
    pub messages: Value,
    pub schema: Value,
    pub context: u32,
    pub tokens: u32,
    pub keep_alive: &'a str,
}

#[derive(Debug)]
pub enum InteractiveError {
    Busy,
    Transport,
}

struct Slot<'a> {
    permit: Option<SemaphorePermit<'a>>,
    released: &'a Notify,
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        drop(self.permit.take());
        self.released.notify_waiters();
    }
}

impl Ollama {
    pub fn new(
        base: String,
        model: String,
        slots: usize,
        timeout: Duration,
    ) -> Result<Self, reqwest::Error> {
        Ok(Self {
            client: Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(timeout)
                .build()?,
            base: base.trim_end_matches('/').to_owned(),
            model,
            slots: Semaphore::new(slots.clamp(1, Semaphore::MAX_PERMITS)),
            interactive_waiters: Semaphore::new(4),
            slot_released: Notify::new(),
            timeout,
        })
    }

    pub fn with_max_interactive_waiters(mut self, waiters: usize) -> Self {
        self.interactive_waiters = Semaphore::new(waiters.clamp(1, Semaphore::MAX_PERMITS));
        self
    }

    pub async fn ping(&self) -> (bool, bool) {
        let result = async {
            self.client
                .get(format!("{}/api/tags", self.base))
                .timeout(self.timeout.min(Duration::from_secs(5)))
                .send()
                .await?
                .error_for_status()?
                .json::<Value>()
                .await
        }
        .await;
        match result {
            Ok(v) => (
                true,
                v["models"].as_array().is_some_and(|models| {
                    models
                        .iter()
                        .any(|m| m["name"].as_str() == Some(self.model.as_str()))
                }),
            ),
            Err(_) => (false, false),
        }
    }

    pub async fn chat(
        &self,
        messages: Value,
        schema: Value,
        context: u32,
        tokens: u32,
        keep_alive: &str,
    ) -> Result<Value, Box<dyn std::error::Error + Send + Sync>> {
        self.queued_chat(
            ChatRequest {
                messages,
                schema,
                context,
                tokens,
                keep_alive,
            },
            self.timeout,
        )
        .await
    }

    /// The fast report path is one visual request, including on context overflow.
    /// Legacy/completion/chat methods retain their existing context retry policy.
    pub async fn chat_single_request(
        &self,
        messages: Value,
        schema: Value,
        context: u32,
        tokens: u32,
        keep_alive: &str,
    ) -> TransportResult<Value> {
        let queued_at = Instant::now();
        let _slot = Slot {
            permit: Some(self.slots.acquire().await?),
            released: &self.slot_released,
        };
        eprintln!(
            "SEEFIX Ollama slot acquired queue_wait_ms={} output_tokens={} single_request=true",
            queued_at.elapsed().as_millis(),
            tokens
        );
        self.send_with_retry_policy(
            ChatRequest {
                messages,
                schema,
                context,
                tokens,
                keep_alive,
            },
            self.timeout,
            false,
        )
        .await
    }

    async fn queued_chat(
        &self,
        request: ChatRequest<'_>,
        timeout: Duration,
    ) -> TransportResult<Value> {
        let queued_at = Instant::now();
        let _slot = Slot {
            permit: Some(self.slots.acquire().await?),
            released: &self.slot_released,
        };
        eprintln!(
            "SEEFIX Ollama slot acquired queue_wait_ms={} output_tokens={}",
            queued_at.elapsed().as_millis(),
            request.tokens
        );
        self.send(request, timeout).await
    }

    pub async fn corrective_chat<T>(
        &self,
        request: ChatRequest<'_>,
        validate: impl Fn(&str) -> Option<T>,
    ) -> TransportResult<T> {
        self.structured_chat(request, validate, |_| None).await
    }

    pub async fn corrective_chat_with_timeout<T>(
        &self,
        request: ChatRequest<'_>,
        timeout: Duration,
        validate: impl Fn(&str) -> Option<T>,
    ) -> TransportResult<T> {
        self.structured_chat_with_timeout(request, validate, |_| None, timeout)
            .await
    }

    pub async fn structured_chat<T>(
        &self,
        request: ChatRequest<'_>,
        validate: impl Fn(&str) -> Option<T>,
        semantic_recheck: impl Fn(&str) -> Option<Value>,
    ) -> TransportResult<T> {
        self.structured_chat_with_timeout(request, validate, semantic_recheck, self.timeout)
            .await
    }

    async fn structured_chat_with_timeout<T>(
        &self,
        request: ChatRequest<'_>,
        validate: impl Fn(&str) -> Option<T>,
        semantic_recheck: impl Fn(&str) -> Option<Value>,
        timeout: Duration,
    ) -> TransportResult<T> {
        const REPAIR: &str = "You repair one SEEFIX JSON response.\nPreserve the meaning of the previous response and do not invent new facts.\nReturn exactly one complete JSON object matching the supplied schema.\nJSON only; no Markdown or commentary.";
        let ChatRequest {
            messages,
            schema,
            context,
            tokens,
            keep_alive,
        } = request;
        let first = self
            .queued_chat(
                ChatRequest {
                    messages,
                    schema: schema.clone(),
                    context,
                    tokens,
                    keep_alive,
                },
                timeout,
            )
            .await?;
        let raw = model_content(&first)?;
        if let Some(typed) = validate(raw) {
            return Ok(typed);
        }
        let previous: String = raw.chars().take(4000).collect();
        let repair = json!([
            {"role": "system", "content": REPAIR},
            {"role": "user", "content": format!("The following response did not match the schema. Repair its JSON shape without adding facts.\n{}", json!(previous))}
        ]);
        let recheck = semantic_recheck(raw);
        eprintln!(
            "SEEFIX Ollama corrective retry visual_recheck={}",
            recheck.is_some()
        );
        let second = self
            .queued_chat(
                ChatRequest {
                    messages: recheck.unwrap_or(repair),
                    schema,
                    context,
                    tokens,
                    keep_alive,
                },
                timeout,
            )
            .await?;
        validate(model_content(&second)?)
            .ok_or_else(|| "Ollama output failed one corrective attempt".into())
    }

    pub async fn interactive_chat(
        &self,
        request: ChatRequest<'_>,
        wait: Duration,
        timeout: Duration,
    ) -> Result<Value, InteractiveError> {
        let _waiting = self
            .interactive_waiters
            .try_acquire()
            .map_err(|_| InteractiveError::Busy)?;
        // Jobs register with the fair semaphore. Interactive calls can only take
        // an available permit and never reserve a permit ahead of waiting jobs.
        let permit = tokio::time::timeout(wait, async {
            loop {
                let released = self.slot_released.notified();
                if let Ok(permit) = self.slots.try_acquire() {
                    break permit;
                }
                released.await;
            }
        })
        .await
        .map_err(|_| InteractiveError::Busy)?;
        let _slot = Slot {
            permit: Some(permit),
            released: &self.slot_released,
        };
        drop(_waiting);
        self.send(request, timeout)
            .await
            .map_err(|_| InteractiveError::Transport)
    }

    async fn send(&self, request: ChatRequest<'_>, timeout: Duration) -> TransportResult<Value> {
        self.send_with_retry_policy(request, timeout, true).await
    }

    async fn send_with_retry_policy(
        &self,
        request: ChatRequest<'_>,
        timeout: Duration,
        retry_context: bool,
    ) -> TransportResult<Value> {
        let started = Instant::now();
        let mut context = u64::from(request.context.max(4096));
        for attempt in 0..3 {
            let body = json!({
                "model": self.model, "messages": request.messages, "format": request.schema,
                "stream": false, "think": false, "keep_alive": request.keep_alive,
                "options": {"temperature": 0, "num_ctx": context, "num_predict": request.tokens}
            });
            let reply = self
                .client
                .post(format!("{}/api/chat", self.base))
                .timeout(timeout)
                .json(&body)
                .send()
                .await
                .map_err(|error| transport_error(error, timeout))?;
            let status = reply.status();
            if !status.is_success() {
                let mut reply = reply;
                let snippet = reply
                    .chunk()
                    .await
                    .map_err(|error| transport_error(error, timeout))?
                    .unwrap_or_default();
                let detail = String::from_utf8_lossy(&snippet[..snippet.len().min(4000)]);
                let overflow = detail.contains("exceed_context_size_error")
                    || detail.contains("exceeds the available context size");
                if overflow && retry_context && attempt < 2 {
                    let unescaped = detail.replace(r#"\""#, r#"""#);
                    let prompt_tokens = PROMPT_TOKENS
                        .captures(&unescaped)
                        .and_then(|capture| capture[1].parse().ok())
                        .unwrap_or(0);
                    if let Some(next) = expanded_context(context, prompt_tokens, request.tokens) {
                        context = next;
                        continue;
                    }
                }
                return Err(format!("Ollama returned HTTP {status}").into());
            }
            let response: Value = reply
                .json()
                .await
                .map_err(|error| transport_error(error, timeout))?;
            if !response.is_object() {
                return Err("Ollama returned a non-object API response".into());
            }
            let prompt_tokens = response["prompt_eval_count"].as_u64().unwrap_or(0);
            let generated = response["eval_count"].as_u64().unwrap_or(0);
            eprintln!(
                "SEEFIX Ollama attempt={} context={} wall_ms={} load_ns={:?} prompt_eval_ns={:?} eval_ns={:?} generated_tokens={generated}",
                attempt + 1, context, started.elapsed().as_millis(),
                response["load_duration"].as_u64(), response["prompt_eval_duration"].as_u64(),
                response["eval_duration"].as_u64(),
            );
            if retry_context
                && response["done_reason"]
                    .as_str()
                    .is_some_and(|reason| reason.eq_ignore_ascii_case("length"))
                && prompt_tokens.saturating_add(generated) >= context - 64
            {
                if let Some(next) = expanded_context(context, prompt_tokens, request.tokens) {
                    if attempt == 2 {
                        return Err("Ollama exceeded the bounded context retry policy".into());
                    }
                    context = next;
                    continue;
                }
            }
            return Ok(response);
        }
        Err("Ollama exceeded the bounded context retry policy".into())
    }
}

fn transport_error(error: reqwest::Error, timeout: Duration) -> Box<dyn Error + Send + Sync> {
    if error.is_timeout() {
        format!(
            "Ollama request timed out after {} seconds.",
            timeout.as_secs_f64()
        )
        .into()
    } else if error.is_connect() {
        "Unable to connect to Ollama.".into()
    } else {
        error.without_url().into()
    }
}

fn expanded_context(current: u64, prompt_tokens: u64, output_tokens: u32) -> Option<u64> {
    let required = (current * 2).max(prompt_tokens.saturating_add(u64::from(output_tokens) + 256));
    let next = required.min(16384).div_ceil(1024) * 1024;
    (next > current).then_some(next)
}

fn model_content(response: &Value) -> TransportResult<&str> {
    response["message"]["content"]
        .as_str()
        .filter(|text| !text.trim().is_empty())
        .ok_or_else(|| "Ollama returned missing or empty model content".into())
}
