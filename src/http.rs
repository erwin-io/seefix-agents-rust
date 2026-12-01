use crate::ollama::Ollama;
use axum::{
    extract::{Path, Request, State},
    http::StatusCode,
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{json, Value};
use sqlx::{postgres::PgRow, PgPool, Row};
use std::{sync::Arc, time::Duration};
use subtle::ConstantTimeEq;
use uuid::Uuid;

#[derive(Clone)]
pub struct App {
    pub db: PgPool,
    pub ollama: Arc<Ollama>,
    pub api_key: Option<String>,
    pub monitor_enabled: bool,
    pub allow_workflow_writes: bool,
    pub monitor_task: Option<tokio::task::AbortHandle>,
    pub completion_worker: Option<(tokio::task::AbortHandle, Arc<tokio::sync::Notify>)>,
    pub report_workers: Option<crate::report_workers::Workers>,
    pub assistant: crate::assistant::AssistantSettings,
    pub model_output_tokens: u32,
    pub procurement: crate::procurement::ProcurementSettings,
}

pub fn router(state: App) -> Router {
    let protected = Router::new()
        .route(
            "/api/reports/{report_id}/process",
            post(crate::report_workers::process),
        )
        .route(
            "/api/reports/{report_id}/maintenance-request/generate",
            post(crate::report_workers::generate),
        )
        .route(
            "/api/work-orders/{work_order_id}/completion/process",
            post(crate::completion::request),
        )
        .route(
            "/api/procurement/{handoff_id}/clarifications/{clarification_id}/draft",
            post(crate::clarification::draft),
        )
        .route(
            "/api/maintenance-reviews/{maintenance_review_id}/work-order/preview",
            post(crate::work_orders::preview_internal),
        )
        .route(
            "/api/procurement-outcomes/{procurement_outcome_id}/work-order/preview",
            post(crate::work_orders::preview_procurement),
        )
        .route(
            "/api/work-orders/{work_order_id}/review",
            post(crate::work_orders::review),
        )
        .route("/api/monitor/run", post(crate::monitor::run_now))
        .route(
            "/api/maintenance-requests/{maintenance_request_id}/procurement-package/preview",
            post(crate::procurement::preview),
        )
        .route("/api/assistant/respond", post(crate::assistant::respond))
        .route("/api/reports/{report_id}/status", get(report_status))
        .route(
            "/api/work-orders/{work_order_id}/completion/status",
            get(completion_status),
        )
        .route_layer(middleware::from_fn_with_state(state.clone(), authorize));

    Router::new()
        .route("/", get(index))
        .route("/health", get(health))
        .route(
            "/openapi.json",
            get(|| async {
                (
                    [("content-type", "application/json")],
                    include_str!("../assets/openapi/openapi.json"),
                )
            }),
        )
        .route(
            "/docs",
            get(|| async { Html(include_str!("../assets/openapi/swagger.html")) }),
        )
        .route(
            "/redoc",
            get(|| async { Html(include_str!("../assets/openapi/redoc.html")) }),
        )
        .route(
            "/docs/oauth2-redirect",
            get(|| async { Html(include_str!("../assets/openapi/oauth2-redirect.html")) }),
        )
        .merge(protected)
        .with_state(state)
}

async fn authorize(State(state): State<App>, request: Request, next: Next) -> Response {
    if let Some(expected) = &state.api_key {
        let supplied = request
            .headers()
            .get("x-seefix-agent-key")
            .map_or(&[][..], |value| value.as_bytes());
        if !bool::from(supplied.ct_eq(expected.as_bytes())) {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({"detail": "Unauthorized agent request."})),
            )
                .into_response();
        }
    }
    next.run(request).await
}

async fn index() -> Json<Value> {
    Json(json!({
        "service": "seefix-agents",
        "architecture": "one-agent-service-multiple-specialized-workflows",
        "status": "ok"
    }))
}

async fn health(State(state): State<App>) -> Json<Value> {
    let (database, (reachable, available)) = tokio::join!(
        tokio::time::timeout(
            Duration::from_secs(5),
            sqlx::query("SELECT 1").execute(&state.db)
        ),
        state.ollama.ping()
    );
    let running = |index| {
        state
            .report_workers
            .as_ref()
            .is_some_and(|w| w.running(index))
    };
    let monitor = state
        .monitor_task
        .as_ref()
        .is_some_and(|task| !task.is_finished());
    let completion = state
        .completion_worker
        .as_ref()
        .is_some_and(|(task, _)| !task.is_finished());
    let db = matches!(database, Ok(Ok(_)));
    let healthy = db
        && reachable
        && available
        && (0..3).all(running)
        && completion
        && (!state.monitor_enabled || monitor);
    Json(json!({
        "status": if healthy {"ok"} else {"degraded"},
        "components": {
            "database": {"reachable": matches!(database, Ok(Ok(_)))},
            "ollama": {"reachable": reachable, "modelAvailable": available, "model": state.ollama.model},
            "reportWorker": {"running": running(0)},
            "draftWorker": {"running": running(1)},
            "reassessmentWorker": {"running": running(2)},
            "completionWorker": {"running": state.completion_worker.as_ref().is_some_and(|(task, _)| !task.is_finished())},
            "workflowMonitor": {"enabled": state.monitor_enabled, "running": state.monitor_task.as_ref().is_some_and(|task| !task.is_finished())}
        }
    }))
}

pub(crate) type EndpointError = (StatusCode, Json<Value>);

pub(crate) fn database_error(error: sqlx::Error) -> EndpointError {
    eprintln!(
        "SEEFIX database operation failed (database code {:?})",
        error.as_database_error().and_then(|err| err.code())
    );
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(
            json!({"detail": "SEEFIX Agent operation failed. Check service logs for the bounded diagnostic."}),
        ),
    )
}

pub(crate) fn missing_record(detail: &'static str) -> EndpointError {
    (StatusCode::NOT_FOUND, Json(json!({"detail": detail})))
}

pub(crate) fn path_id(field: &'static str, value: &str) -> Result<Uuid, EndpointError> {
    Uuid::parse_str(value).map_err(|_| {
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({"detail": [{
                "type": "uuid_parsing",
                "loc": ["path", field],
                "msg": "Input should be a valid UUID",
                "input": value
            }]})),
        )
    })
}

pub(crate) fn timestamp(row: &PgRow, column: &str) -> Result<Option<String>, sqlx::Error> {
    let time: Option<DateTime<Utc>> = row.try_get(column)?;
    Ok(time.map(|time| {
        let precision = if time.timestamp_subsec_micros() == 0 {
            SecondsFormat::Secs
        } else {
            SecondsFormat::Micros
        };
        time.to_rfc3339_opts(precision, false)
    }))
}

async fn report_status(
    State(state): State<App>,
    Path(value): Path<String>,
) -> Result<Json<Value>, EndpointError> {
    let id = path_id("report_id", &value)?;
    let row = sqlx::query(
        r#"SELECT "ReportNo", "Status"::text, "AgentStatus"::text, "AgentAttemptCount",
                  "AgentStartedAt", "AgentCompletedAt", "AgentLastError"
           FROM "dbo"."Reports" WHERE "Id" = $1"#,
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await
    .map_err(database_error)?
    .ok_or_else(|| missing_record("Report was not found."))?;

    let payload = || -> Result<Value, sqlx::Error> {
        Ok(json!({
            "reportId": id.to_string(),
            "reportNo": row.try_get::<String, _>("ReportNo")?,
            "businessStatus": row.try_get::<String, _>("Status")?,
            "agentStatus": row.try_get::<String, _>("AgentStatus")?,
            "attemptCount": row.try_get::<i32, _>("AgentAttemptCount")?,
            "agentStartedAt": timestamp(&row, "AgentStartedAt")?,
            "agentCompletedAt": timestamp(&row, "AgentCompletedAt")?,
            "lastError": row.try_get::<Option<String>, _>("AgentLastError")?,
        }))
    };
    payload().map(Json).map_err(database_error)
}

async fn completion_status(
    State(state): State<App>,
    Path(value): Path<String>,
) -> Result<Json<Value>, EndpointError> {
    let id = path_id("work_order_id", &value)?;
    let row = sqlx::query(
        r#"SELECT "WorkOrderNo", "Status"::text, "CompletionAgentStatus"::text,
                  "CompletionAgentAttemptCount", "CompletionAgentStartedAt", "CompletionAgentCompletedAt",
                  "CompletionVisualResult"::text, "CompletionAgentLastError"
           FROM "dbo"."WorkOrders" WHERE "Id" = $1"#,
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await
    .map_err(database_error)?
    .ok_or_else(|| missing_record("Work Order was not found."))?;

    let payload = || -> Result<Value, sqlx::Error> {
        Ok(json!({
            "workOrderId": id.to_string(),
            "workOrderNo": row.try_get::<String, _>("WorkOrderNo")?,
            "workOrderStatus": row.try_get::<String, _>("Status")?,
            "completionAgentStatus": row.try_get::<String, _>("CompletionAgentStatus")?,
            "attemptCount": row.try_get::<i32, _>("CompletionAgentAttemptCount")?,
            "startedAt": timestamp(&row, "CompletionAgentStartedAt")?,
            "completedAt": timestamp(&row, "CompletionAgentCompletedAt")?,
            "visualResult": row.try_get::<Option<String>, _>("CompletionVisualResult")?,
            "lastError": row.try_get::<Option<String>, _>("CompletionAgentLastError")?,
        }))
    };
    payload().map(Json).map_err(database_error)
}
