use seefix_agents_rust::{
    assistant::AssistantSettings,
    completion::Worker,
    http::{router, App},
    ollama::Ollama,
    remote_image::ImageDownloader,
};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use std::{env, sync::Arc, time::Duration};

fn setting(name: &str, default: &str) -> String {
    env::var(name)
        .unwrap_or_else(|_| default.to_owned())
        .trim()
        .to_owned()
}

fn enabled(name: &str) -> bool {
    matches!(
        setting(name, "true").to_ascii_lowercase().as_str(),
        "true" | "1" | "yes" | "y" | "on"
    )
}

fn image_downloader() -> Result<ImageDownloader, Box<dyn std::error::Error>> {
    ImageDownloader::new(
        &setting("SEEFIX_ALLOWED_IMAGE_HOSTS", "res.cloudinary.com"),
        setting("SEEFIX_IMAGE_MAX_REDIRECTS", "3").parse()?,
        setting("SEEFIX_MAX_UPLOAD_MB", "10")
            .parse::<usize>()?
            .max(1)
            .saturating_mul(1024 * 1024),
        setting("SEEFIX_MAX_IMAGE_DIMENSION", "512")
            .parse::<u32>()?
            .max(1),
        Duration::from_secs(
            setting("SEEFIX_IMAGE_DOWNLOAD_TIMEOUT_SECONDS", "30")
                .parse::<u64>()?
                .max(1),
        ),
    )
    .map_err(Into::into)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    dotenvy::dotenv().ok();
    if env::var("SEEFIX_RUST_DEVELOPMENT_ONLY").as_deref() != Ok("1") {
        return Err(
            "Incomplete migration: set SEEFIX_RUST_DEVELOPMENT_ONLY=1 for diagnostic mode only"
                .into(),
        );
    }

    let api_key = setting("SEEFIX_AGENT_API_KEY", "");
    let require_api_key = enabled("SEEFIX_REQUIRE_API_KEY");
    if require_api_key && api_key.is_empty() {
        return Err("SEEFIX_AGENT_API_KEY is required when authentication is enabled".into());
    }

    let database_url = setting("DATABASE_URL", "");
    let parsed_url = url::Url::parse(&database_url).map_err(|_| "Invalid DATABASE_URL")?;
    let dsn_option = |name: &str| {
        parsed_url
            .query_pairs()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
    };
    let mut db_options: PgConnectOptions =
        database_url.parse().map_err(|_| "Invalid DATABASE_URL")?;
    if dsn_option("sslmode").is_none() {
        db_options = db_options.ssl_mode(
            setting("SEEFIX_DATABASE_SSLMODE", "prefer")
                .to_ascii_lowercase()
                .parse()
                .map_err(|_| "Invalid SEEFIX_DATABASE_SSLMODE")?,
        );
    }
    let root_certificate = setting("SEEFIX_DATABASE_SSLROOTCERT", "");
    if dsn_option("sslrootcert").is_none() && !root_certificate.is_empty() {
        db_options = db_options.ssl_root_cert(root_certificate);
    }
    if dsn_option("application_name").is_none() {
        db_options = db_options.application_name(&setting(
            "SEEFIX_DATABASE_APPLICATION_NAME",
            "seefix-agents",
        ));
    }
    let connection_timeout = dsn_option("connect_timeout")
        .unwrap_or_else(|| setting("SEEFIX_DATABASE_CONNECT_TIMEOUT_SECONDS", "10"))
        .parse::<u64>()?;
    let db = PgPoolOptions::new()
        .max_connections(4)
        .acquire_timeout(Duration::from_secs(connection_timeout.max(1)))
        .connect_lazy_with(db_options);

    let request_timeout: u64 = setting("SEEFIX_REQUEST_TIMEOUT_SECONDS", "180").parse()?;
    let ollama = Ollama::new(
        setting("SEEFIX_OLLAMA_BASE_URL", "http://127.0.0.1:11434"),
        setting("SEEFIX_OLLAMA_MODEL", "qwen3-vl:2b-instruct-q4_K_M"),
        setting("SEEFIX_INFERENCE_SLOTS", "1").parse()?,
        Duration::from_secs(request_timeout),
    )?
    .with_max_interactive_waiters(setting("SEEFIX_ASSISTANT_MAX_WAITING", "4").parse()?);
    let assistant = AssistantSettings {
        timeout: Duration::from_secs(
            setting("SEEFIX_ASSISTANT_TIMEOUT_SECONDS", "30")
                .parse::<u64>()?
                .max(1),
        ),
        queue_wait: Duration::from_secs(
            setting("SEEFIX_ASSISTANT_QUEUE_WAIT_SECONDS", "10").parse::<u64>()?,
        ),
        max_output_tokens: setting("SEEFIX_ASSISTANT_MAX_OUTPUT_TOKENS", "384")
            .parse::<u32>()?
            .max(64),
        model_context: setting("SEEFIX_MODEL_CONTEXT", "2048").parse::<u32>()?,
        keep_alive: setting("SEEFIX_MODEL_KEEP_ALIVE", "15m"),
    };
    let listener = tokio::net::TcpListener::bind((
        "127.0.0.1",
        setting("SEEFIX_RUST_PORT", "8000").parse::<u16>()?,
    ))
    .await?;
    let monitor_enabled = enabled("SEEFIX_WORKFLOW_MONITOR_ENABLED");
    let allow_workflow_writes = env::var("SEEFIX_RUST_ALLOW_WORKFLOW_WRITES").as_deref() == Ok("1");
    let monitor_interval = Duration::from_secs(
        setting("SEEFIX_WORKFLOW_MONITOR_SECONDS", "60")
            .parse::<u64>()?
            .max(1),
    );
    let monitor = (monitor_enabled && allow_workflow_writes)
        .then(|| seefix_agents_rust::monitor::spawn(db.clone(), monitor_interval));
    let ollama = Arc::new(ollama);
    let model_output_tokens = setting("SEEFIX_MODEL_MAX_OUTPUT_TOKENS", "768")
        .parse::<u32>()?
        .max(256);
    let completion_worker = if allow_workflow_writes
        && env::var("SEEFIX_RUST_ENABLE_COMPLETION_WORKER").as_deref() == Ok("1")
    {
        let wake = Arc::new(tokio::sync::Notify::new());
        let downloader = image_downloader()?;
        let worker = Worker {
            pool: db.clone(),
            ollama: ollama.clone(),
            downloader,
            name: setting(
                "SEEFIX_COMPLETION_WORKER_NAME",
                "seefix-completion-agent-01",
            ),
            poll: Duration::from_secs(
                setting("SEEFIX_COMPLETION_POLL_SECONDS", "3")
                    .parse::<u64>()?
                    .max(1),
            ),
            stale_minutes: setting("SEEFIX_COMPLETION_STALE_MINUTES", "30")
                .parse::<i32>()?
                .max(1),
            context: assistant.model_context,
            output_tokens: setting(
                "SEEFIX_COMPLETION_MAX_OUTPUT_TOKENS",
                &model_output_tokens.min(384).to_string(),
            )
            .parse::<u32>()?
            .max(256),
            multi_photo_max_dimension: setting("SEEFIX_COMPLETION_MAX_IMAGE_DIMENSION", "384")
                .parse::<u32>()?
                .max(1),
            request_timeout: Duration::from_secs(
                setting(
                    "SEEFIX_COMPLETION_REQUEST_TIMEOUT_SECONDS",
                    &request_timeout.max(360).to_string(),
                )
                .parse::<u64>()?
                .max(1),
            ),
            keep_alive: assistant.keep_alive.clone(),
            wake: wake.clone(),
        };
        Some((tokio::spawn(worker.run()).abort_handle(), wake))
    } else {
        None
    };
    let report_workers = if allow_workflow_writes
        && env::var("SEEFIX_RUST_ENABLE_REPORT_WORKERS").as_deref() == Ok("1")
    {
        let downloader = image_downloader()?;
        let engine = seefix_agents_rust::report_engine::EngineState {
            db: db.clone(),
            ollama: ollama.clone(),
            downloader,
            context: assistant.model_context,
            tokens: model_output_tokens,
            single_pass_enabled: setting("SEEFIX_REPORT_SINGLE_PASS_ENABLED", "0") == "1",
            multi_photo_max_dimension: setting("SEEFIX_REPORT_MULTI_PHOTO_MAX_DIMENSION", "384")
                .parse::<u32>()?
                .max(1),
            multi_photo_contact_sheet_enabled: setting("SEEFIX_REPORT_CONTACT_SHEET_ENABLED", "1")
                == "1",
            contact_sheet_tile_dimension: setting(
                "SEEFIX_REPORT_CONTACT_SHEET_TILE_DIMENSION",
                "256",
            )
            .parse::<u32>()?
            .clamp(192, 384),
            multi_photo_deadline: Duration::from_secs(
                setting("SEEFIX_REPORT_MULTI_PHOTO_DEADLINE_SECONDS", "150")
                    .parse::<u64>()?
                    .clamp(30, 600),
            ),
            keep_alive: assistant.keep_alive.clone(),
            thresholds: [
                setting("SEEFIX_RECURRENCE_THRESHOLD", "2")
                    .parse::<i32>()?
                    .max(1),
                setting("SEEFIX_VERIFICATION_THRESHOLD", "2")
                    .parse::<i32>()?
                    .max(1),
                setting("SEEFIX_RECURRENCE_LOOKBACK_DAYS", "365")
                    .parse::<i32>()?
                    .max(1),
                setting("SEEFIX_DUPLICATE_LOOKBACK_DAYS", "30")
                    .parse::<i32>()?
                    .max(1),
            ],
        };
        Some(seefix_agents_rust::report_workers::Workers::spawn(
            Arc::new(engine),
            setting("SEEFIX_AGENT_WORKER_NAME", "seefix-agent-01"),
            Duration::from_secs(
                setting("SEEFIX_AGENT_POLL_SECONDS", "3")
                    .parse::<u64>()?
                    .max(1),
            ),
            setting("SEEFIX_AGENT_STALE_MINUTES", "30")
                .parse::<i32>()?
                .max(1),
        ))
    } else {
        None
    };
    let app = router(App {
        db,
        assistant,
        model_output_tokens,
        procurement: seefix_agents_rust::procurement::ProcurementSettings {
            expected_days: setting("SEEFIX_PROCUREMENT_EXPECTED_DAYS", "3")
                .parse::<i32>()?
                .max(1),
            followup_hours: setting("SEEFIX_PROCUREMENT_FOLLOWUP_HOURS", "24")
                .parse::<i32>()?
                .max(1),
        },
        ollama,
        completion_worker,
        report_workers,
        api_key: require_api_key.then_some(api_key),
        monitor_enabled,
        allow_workflow_writes,
        monitor_task: monitor.as_ref().map(tokio::task::JoinHandle::abort_handle),
    });

    eprintln!(
        "SEEFIX Rust diagnostics listening on {}",
        listener.local_addr()?
    );
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
