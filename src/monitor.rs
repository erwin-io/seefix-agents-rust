use crate::http::{database_error, App, EndpointError};
use axum::{extract::State, http::StatusCode, Json};
use serde_json::{json, Map, Value};
use sqlx::PgPool;

const OPERATIONS: &[(&str, &str)] = &[
    (
        "procurementOverdue",
        include_str!("../sql/monitor_procurementOverdue.sql"),
    ),
    (
        "clarifications",
        include_str!("../sql/monitor_clarifications.sql"),
    ),
    (
        "internalWorkOrderMissing",
        include_str!("../sql/monitor_internalWorkOrderMissing.sql"),
    ),
    (
        "procurementWorkOrderMissing",
        include_str!("../sql/monitor_procurementWorkOrderMissing.sql"),
    ),
    (
        "delayedStart",
        include_str!("../sql/monitor_delayedStart.sql"),
    ),
    ("deadline", include_str!("../sql/monitor_deadline.sql")),
    (
        "completionReview",
        include_str!("../sql/monitor_completionReview.sql"),
    ),
];

pub async fn run(pool: &PgPool) -> Result<Value, sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
        .execute(&mut *tx)
        .await?;
    // Serialize native monitor passes so an HTTP trigger and a poll cannot both
    // insert an action item after observing the same missing open record.
    sqlx::query("SELECT pg_advisory_xact_lock(1936024947, 1)")
        .execute(&mut *tx)
        .await?;
    let mut counts = Map::new();
    for (name, statement) in OPERATIONS {
        let result = sqlx::query(statement).execute(&mut *tx).await?;
        counts.insert((*name).to_owned(), json!(result.rows_affected()));
    }
    tx.commit().await?;
    Ok(json!({"createdActionItems": counts}))
}

pub async fn run_now(State(state): State<App>) -> Result<Json<Value>, EndpointError> {
    if !state.allow_workflow_writes {
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"detail": "Monitor writes require explicit opt-in in development mode."})),
        ));
    }
    run(&state.db).await.map(Json).map_err(database_error)
}

pub fn spawn(pool: PgPool, interval: std::time::Duration) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            match run(&pool).await {
                Ok(result) => {
                    if result["createdActionItems"]
                        .as_object()
                        .is_some_and(|counts| {
                            counts.values().any(|count| count.as_u64().unwrap_or(0) > 0)
                        })
                    {
                        eprintln!(
                            "SEEFIX workflow monitor created action items: {}",
                            result["createdActionItems"]
                        );
                    }
                }
                Err(error) => {
                    let _ = database_error(error);
                }
            }
            tokio::time::sleep(interval).await;
        }
    })
}
