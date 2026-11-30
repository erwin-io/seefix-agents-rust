use reqwest::Client;
use serde_json::{json, Value};
use std::time::Duration;
use tokio::sync::Semaphore;

pub struct Ollama {
    client: Client,
    base: String,
    pub model: String,
    gate: Semaphore,
    timeout: Duration,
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
            gate: Semaphore::new(slots.max(1)),
            timeout,
        })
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
    // Transport only. Callers must validate typed output and apply policy before persistence.
    pub async fn chat(
        &self,
        messages: Value,
        schema: Value,
        context: u32,
        tokens: u32,
        keep_alive: &str,
    ) -> Result<Value, Box<dyn std::error::Error + Send + Sync>> {
        let _permit = self.gate.acquire().await?;
        let body = json!({"model":self.model,"messages":messages,"format":schema,"stream":false,"think":false,"keep_alive":keep_alive,"options":{"temperature":0,"num_ctx":context.max(4096),"num_predict":tokens}});
        Ok(self
            .client
            .post(format!("{}/api/chat", self.base))
            .json(&body)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?)
    }
}
