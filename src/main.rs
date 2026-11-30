use axum::{extract::State, routing::get, Json, Router};
use seefix_agents_rust::ollama::Ollama;
use serde_json::{json, Value};
use sqlx::postgres::PgPoolOptions;
use std::{sync::Arc, time::Duration};
struct App { db: sqlx::PgPool, ollama: Ollama }
async fn health(State(s): State<Arc<App>>) -> Json<Value> {
    let (db, (reachable, available)) = tokio::join!(
        tokio::time::timeout(Duration::from_secs(5), sqlx::query("SELECT 1").execute(&s.db)), s.ollama.ping());
    Json(json!({"status":"degraded","components":{
        "database":{"reachable":matches!(db,Ok(Ok(_)))},
        "ollama":{"reachable":reachable,"modelAvailable":available,"model":s.ollama.model},
        "reportWorker":{"running":false},"draftWorker":{"running":false},
        "reassessmentWorker":{"running":false},"completionWorker":{"running":false},
        "workflowMonitor":{"enabled":true,"running":false}
    }}))
}
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    dotenvy::dotenv().ok();
    if std::env::var("SEEFIX_RUST_DEVELOPMENT_ONLY").as_deref()!=Ok("1") {
        return Err("Incomplete migration: set SEEFIX_RUST_DEVELOPMENT_ONLY=1 for diagnostic mode only".into());
    }
    let db = PgPoolOptions::new().max_connections(4).acquire_timeout(Duration::from_secs(5)).connect_lazy(&std::env::var("DATABASE_URL")?)?;
    let ollama = Ollama::new(std::env::var("SEEFIX_OLLAMA_BASE_URL").unwrap_or_else(|_|"http://127.0.0.1:11434".into()),std::env::var("SEEFIX_OLLAMA_MODEL").unwrap_or_else(|_|"qwen3-vl:2b-instruct-q4_K_M".into()),1,Duration::from_secs(180))?;
    let app = Router::new().route("/",get(||async{Json(json!({"service":"seefix-agents-rust","status":"development-only"}))})).route("/health",get(health)).with_state(Arc::new(App{db,ollama}));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:8001").await?;
    axum::serve(listener,app).with_graceful_shutdown(async { let _=tokio::signal::ctrl_c().await; }).await?;
    Ok(())
}
