use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
};
use seefix_agents_rust::{
    http::{router, App},
    ollama::Ollama,
};
use serde_json::{json, Value};
use sqlx::postgres::PgPoolOptions;
use std::{sync::Arc, time::Duration};
use tower::ServiceExt;

fn app(url: &str, key: Option<&str>) -> axum::Router {
    router(App {
        db: PgPoolOptions::new()
            .acquire_timeout(Duration::from_millis(100))
            .connect_lazy("postgresql://localhost:1/seefix_test?sslmode=disable")
            .unwrap(),
        ollama: Arc::new(
            Ollama::new(
                url.to_owned(),
                "qwen3-vl:2b-instruct-q4_K_M".to_owned(),
                1,
                Duration::from_secs(2),
            )
            .unwrap(),
        ),
        api_key: key.map(str::to_owned),
        monitor_enabled: false,
    })
}

async fn get(app: axum::Router, path: &str, key: Option<&str>) -> (StatusCode, Value) {
    let mut request = Request::builder().uri(path);
    if let Some(key) = key {
        request = request.header("X-SEEFIX-AGENT-KEY", key);
    }
    let response = app
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 16_384).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

#[tokio::test]
async fn auth_precedes_path_validation() {
    let app = app("http://localhost:1", Some("example-test-key"));
    for (path, field) in [
        ("/api/reports/invalid/status", "report_id"),
        (
            "/api/work-orders/invalid/completion/status",
            "work_order_id",
        ),
    ] {
        for key in [None, Some("wrong")] {
            assert_eq!(
                get(app.clone(), path, key).await,
                (
                    StatusCode::UNAUTHORIZED,
                    json!({"detail": "Unauthorized agent request."}),
                )
            );
        }
        let (status, body) = get(app.clone(), path, Some("example-test-key")).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(body["detail"][0]["loc"], json!(["path", field]));
    }
}

#[tokio::test]
async fn database_failure_has_bounded_detail() {
    let path = "/api/reports/00000000-0000-4000-8000-000000000000/status";
    let (status, body) = get(app("http://localhost:1", None), path, None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        body,
        json!({
            "detail": "SEEFIX Agent operation failed. Check service logs for the bounded diagnostic."
        })
    );
}

#[tokio::test]
async fn health_reports_mock_ollama_model_and_inactive_workers() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ollama_url = format!("http://{}", listener.local_addr().unwrap());
    let mock = axum::Router::new().route(
        "/api/tags",
        axum::routing::get(|| async {
            axum::Json(json!({"models": [{"name": "qwen3-vl:2b-instruct-q4_K_M"}]}))
        }),
    );
    let server = tokio::spawn(async { axum::serve(listener, mock).await.unwrap() });
    let (status, body) = get(app(&ollama_url, Some("example-test-key")), "/health", None).await;
    server.abort();
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "degraded");
    assert_eq!(body["components"]["database"]["reachable"], false);
    assert_eq!(body["components"]["ollama"]["reachable"], true);
    assert_eq!(body["components"]["ollama"]["modelAvailable"], true);
    assert_eq!(body["components"]["reportWorker"]["running"], false);
    assert_eq!(body["components"]["workflowMonitor"]["enabled"], false);
}

#[tokio::test]
async fn ollama_chat_sends_schema_and_residency_options() {
    use axum::{routing::post, Json, Router};

    let schema = json!({"type":"object","properties":{"summary":{"type":"string"}}});
    let expected_schema = schema.clone();
    let mock = Router::new().route(
        "/api/chat",
        post(move |Json(body): Json<Value>| async move {
            assert_eq!(body["model"], "test-qwen");
            assert_eq!(body["format"], expected_schema);
            assert_eq!(body["keep_alive"], "15m");
            assert_eq!(body["stream"], false);
            assert_eq!(body["think"], false);
            assert_eq!(body["options"]["num_predict"], 384);
            Json(json!({"message":{"content":"{\"summary\":\"fixture\"}"}}))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async { axum::serve(listener, mock).await.unwrap() });
    let ollama = Ollama::new(url, "test-qwen".to_owned(), 1, Duration::from_secs(2)).unwrap();
    let reply = ollama
        .chat(
            json!([{"role":"user","content":"test"}]),
            schema,
            2048,
            384,
            "15m",
        )
        .await
        .unwrap();
    server.abort();
    assert_eq!(reply["message"]["content"], "{\"summary\":\"fixture\"}");
}
