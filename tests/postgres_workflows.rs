use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Router,
};
use seefix_agents_rust::{
    http::{router, App},
    ollama::Ollama,
};
use serde_json::{json, Value};
use sqlx::postgres::PgPoolOptions;
use std::{sync::Arc, time::Duration};
use tower::ServiceExt;

async fn post(app: Router, uri: &str) -> (StatusCode, Value) {
    let response = app
        .oneshot(
            Request::post(uri)
                .header("x-seefix-agent-key", "fixture-test-key")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let data = to_bytes(response.into_body(), 32_768).await.unwrap();
    (status, serde_json::from_slice(&data).unwrap())
}

#[tokio::test]
#[ignore = "requires a newly created disposable PostgreSQL database"]
async fn procurement_preview_and_monitor_transactions() {
    let raw_url = std::env::var("SEEFIX_WORKFLOW_TEST_DATABASE_URL")
        .expect("set SEEFIX_WORKFLOW_TEST_DATABASE_URL to the disposable test database");
    let url = url::Url::parse(&raw_url).unwrap();
    assert!(matches!(url.host_str(), Some("127.0.0.1" | "localhost")));
    assert_eq!(url.path(), "/seefix_workflow_test");
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(&raw_url)
        .await
        .unwrap();
    sqlx::raw_sql(include_str!("fixtures/workflows.sql"))
        .execute(&pool)
        .await
        .unwrap();
    let app = router(App {
        db: pool.clone(),
        ollama: Arc::new(
            Ollama::new(
                "http://127.0.0.1:1".to_owned(),
                "fixture-model".to_owned(),
                1,
                Duration::from_secs(1),
            )
            .unwrap(),
        ),
        api_key: Some("fixture-test-key".to_owned()),
        monitor_enabled: false,
        allow_workflow_writes: true,
        monitor_task: None,
        completion_worker: None,
        report_workers: None,
        assistant: Default::default(),
        model_output_tokens: 768,
        procurement: Default::default(),
    });

    let preview = "/api/maintenance-requests/00000000-0000-4000-8000-000000000002/procurement-package/preview";
    let (status, body) = post(app.clone(), preview).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["maintenanceReviewId"],
        "00000000-0000-4000-8000-000000000003"
    );
    assert_eq!(body["requestSnapshot"]["estimatedLaborHoursMin"], "1.50");
    assert_eq!(
        body["requestSnapshot"]["skills"][0]["SkillName"],
        "Electrician"
    );
    assert_eq!(
        body["requestSnapshot"]["materials"][0]["QuantityMin"],
        "1.5"
    );
    assert_eq!(
        body["requestSnapshot"]["maintenanceReviewedAt"],
        "2026-11-30T00:00:00+00:00"
    );
    assert_eq!(body["operationalExpectedDays"], 5);
    assert_eq!(body["operationalFollowUpHours"], 24);

    let procurement_work_order =
        "/api/procurement-outcomes/00000000-0000-4000-8000-000000000007/work-order/preview";
    let (status, draft) = post(app.clone(), procurement_work_order).await;
    assert_eq!(status, StatusCode::OK, "{draft}");
    assert_eq!(draft["plannedStartAt"], "2026-11-30T00:00:00.123000+00:00");
    assert_eq!(draft["readiness"]["ready"], true);
    assert_eq!(draft["variance"]["has_warnings"], true);

    let clarification = "/api/procurement/00000000-0000-4000-8000-000000000006/clarifications/00000000-0000-4000-8000-000000000009/draft";
    let (status, draft) = post(app.clone(), clarification).await;
    assert_eq!(status, StatusCode::OK, "{draft}");
    assert_eq!(draft["generation_mode"], "deterministic_fallback");
    assert_eq!(draft["field_inspection_required"], true);
    let persisted: Value =
        sqlx::query_scalar(r#"SELECT "AiDraftJson" FROM dbo."ProcurementClarifications""#)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(persisted, draft);

    let work_order_review = "/api/work-orders/00000000-0000-4000-8000-000000000008/review";
    let (first_review, second_review) = tokio::join!(
        post(app.clone(), work_order_review),
        post(app.clone(), work_order_review),
    );
    assert_eq!(first_review.0, StatusCode::OK, "{}", first_review.1);
    assert_eq!(first_review, second_review);
    let event_count: i64 = sqlx::query_scalar(
        r#"SELECT count(*) FROM dbo."OutboxEvents" WHERE "AggregateType"='WORK_ORDER'"#,
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        event_count, 1,
        "review retries must reuse the deduplicated outbox event"
    );

    sqlx::query(r#"UPDATE dbo."MaintenanceReviews" SET "Decision"='INTERNAL'"#)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(post(app.clone(), preview).await.0, StatusCode::CONFLICT);

    let internal =
        "/api/maintenance-reviews/00000000-0000-4000-8000-000000000003/work-order/preview";
    let (status, draft) = post(app.clone(), internal).await;
    assert_eq!(status, StatusCode::OK, "{draft}");
    assert_eq!(draft["routeType"], "INTERNAL");
    assert_eq!(draft["procurementOutcomeId"], Value::Null);
    assert_eq!(draft["readiness"]["ready"], true);

    // Force a late statement to fail after the overdue action was inserted.
    sqlx::query(r#"ALTER TABLE dbo."WorkOrders" RENAME TO "UnavailableWorkOrders""#)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        post(app.clone(), "/api/monitor/run").await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    let rows: i64 = sqlx::query_scalar(r#"SELECT count(*) FROM dbo."WorkflowActionItems""#)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        rows, 0,
        "failed monitor pass must roll back earlier inserts"
    );
    sqlx::query(r#"ALTER TABLE dbo."UnavailableWorkOrders" RENAME TO "WorkOrders""#)
        .execute(&pool)
        .await
        .unwrap();

    let (first, second) = tokio::join!(
        post(app.clone(), "/api/monitor/run"),
        post(app.clone(), "/api/monitor/run"),
    );
    assert_eq!(first.0, StatusCode::OK, "{}", first.1);
    assert_eq!(second.0, StatusCode::OK, "{}", second.1);
    let total = first.1["createdActionItems"]["procurementOverdue"]
        .as_i64()
        .unwrap()
        + second.1["createdActionItems"]["procurementOverdue"]
            .as_i64()
            .unwrap();
    assert_eq!(total, 1);

    let completion_id = uuid::Uuid::parse_str("00000000-0000-4000-8000-000000000008").unwrap();
    sqlx::query(
        r#"UPDATE dbo."WorkOrders" SET "Status"='COMPLETION_SUBMITTED',
                 "CompletionAgentStatus"='PENDING', "RepairNotes"='Fixed wiring' WHERE "Id"=$1"#,
    )
    .bind(completion_id)
    .execute(&pool)
    .await
    .unwrap();
    let claim = |worker: &str| {
        let worker = worker.to_owned();
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, i32>(
                r#"SELECT "CompletionAgentAttemptCount"
                FROM dbo."ClaimNextPendingCompletionWorkOrder"($1)"#,
            )
            .bind(worker)
            .fetch_optional(&pool)
            .await
            .unwrap()
        }
    };
    let (first, second) = tokio::join!(claim("fixture-1"), claim("fixture-2"));
    assert_eq!(
        [first, second].into_iter().flatten().collect::<Vec<_>>(),
        vec![1]
    );
    sqlx::query(
        r#"UPDATE dbo."WorkOrders" SET "CompletionAgentStartedAt"=now()-interval '10 minutes'
                   WHERE "Id"=$1"#,
    )
    .bind(completion_id)
    .execute(&pool)
    .await
    .unwrap();
    let recovered: i32 =
        sqlx::query_scalar(r#"SELECT dbo."RequeueStaleCompletionAgentWorkOrders"(1)"#)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(recovered, 1);
    assert_eq!(claim("fixture-reclaimed").await, Some(2));
    assert!(
        !seefix_agents_rust::completion::store(&pool, completion_id, 1, Err("stale result"))
            .await
            .unwrap()
    );
    let result = json!({"visual_result":"VISIBLE_IMPROVEMENT","provider":"ollama",
        "model_id":"fixture-model","prompt_version":"fixture","processing_time_ms":5});
    assert!(
        seefix_agents_rust::completion::store(&pool, completion_id, 2, Ok(&result))
            .await
            .unwrap()
    );
    assert!(
        !seefix_agents_rust::completion::store(&pool, completion_id, 2, Ok(&result))
            .await
            .unwrap()
    );
    let persisted: Value = sqlx::query_scalar(
        r#"SELECT "CompletionAssessmentJson" FROM dbo."WorkOrders" WHERE "Id"=$1"#,
    )
    .bind(completion_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(persisted, result);
    let events: i64 = sqlx::query_scalar(
        r#"SELECT count(*) FROM dbo."OutboxEvents"
        WHERE "EventName" IN ('work_order.completion.assessed','work_order.completion.failed')"#,
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(events, 1);
    let notifications: i64 = sqlx::query_scalar(r#"SELECT count(*) FROM dbo."Notifications""#)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(notifications, 1);
}

#[tokio::test]
#[ignore = "requires the disposable local PostgreSQL test database"]
async fn recurrence_counts_only_resolved_prior_incidents_not_active_duplicates() {
    let raw_url = std::env::var("SEEFIX_WORKFLOW_TEST_DATABASE_URL")
        .expect("set SEEFIX_WORKFLOW_TEST_DATABASE_URL to the disposable test database");
    let url = url::Url::parse(&raw_url).unwrap();
    assert!(matches!(url.host_str(), Some("127.0.0.1" | "localhost")));
    assert_eq!(url.path(), "/seefix_workflow_test");
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect(&raw_url)
        .await
        .unwrap();
    let mut tx = pool.begin().await.unwrap();
    sqlx::raw_sql(r#"
        CREATE TEMP TABLE "Reports" (
            "Id" uuid PRIMARY KEY, "AgentStatus" text, "ScopeDecision" text,
            "FinalCategory" text, "AiCategory" text, "CreatedAt" timestamptz,
            "ResolvedAt" timestamptz, "Status" text, "Building" text,
            "RoomOrArea" text, "Floor" text
        ) ON COMMIT DROP;
        INSERT INTO "Reports" VALUES
        ('00000000-0000-0000-0000-000000000001','COMPLETED','Facility Issue',NULL,'Structural and Surface Damage','2026-01-01','2026-01-02','RESOLVED','Campus','Stairs','1'),
        ('00000000-0000-0000-0000-000000000002','COMPLETED','Facility Issue',NULL,'Structural and Surface Damage','2026-01-03',NULL,'PENDING_REVIEW','Campus','Stairs','1'),
        ('00000000-0000-0000-0000-000000000003','COMPLETED','Facility Issue',NULL,'Structural and Surface Damage','2026-01-04',NULL,'DUPLICATE','Campus','Stairs','1'),
        ('00000000-0000-0000-0000-000000000004','COMPLETED','Facility Issue',NULL,'Structural and Surface Damage','2026-01-05','2026-01-20','RESOLVED','Campus','Stairs','1'),
        ('00000000-0000-0000-0000-000000000005','COMPLETED','Facility Issue',NULL,'Structural and Surface Damage','2026-01-01','2026-01-02','RESOLVED','Campus','Other Room','1'),
        ('00000000-0000-0000-0000-000000000006','COMPLETED','Facility Issue','Plumbing and Water Damage','Structural and Surface Damage','2026-01-01','2026-01-02','RESOLVED','Campus','Stairs','1'),
        ('00000000-0000-0000-0000-000000000007','COMPLETED','Facility Issue',NULL,'Structural and Surface Damage','2026-01-01',NULL,'CANCELLED','Campus','Stairs','1');
    "#).execute(&mut *tx).await.unwrap();
    let query = include_str!("../sql/report_recurrence.sql")
        .replace("\"dbo\".\"Reports\"", "pg_temp.\"Reports\"");
    let created = chrono::DateTime::parse_from_rfc3339("2026-01-10T00:00:00Z")
        .unwrap()
        .with_timezone(&chrono::Utc);
    let count: i32 = sqlx::query_scalar(&query)
        .bind(uuid::Uuid::nil())
        .bind("Structural and Surface Damage")
        .bind(created)
        .bind(365_i32)
        .bind("Campus")
        .bind("Stairs")
        .bind("1")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(count, 1);
    let building_only: i32 = sqlx::query_scalar(&query)
        .bind(uuid::Uuid::nil())
        .bind("Structural and Surface Damage")
        .bind(created)
        .bind(365_i32)
        .bind("Campus")
        .bind(None::<String>)
        .bind(None::<String>)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(building_only, 0);
    tx.rollback().await.unwrap();
}
