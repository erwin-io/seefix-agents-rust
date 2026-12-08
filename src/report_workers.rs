use crate::{
    draft,
    http::{database_error, missing_record, path_id, App, EndpointError},
    procurement::conflict,
    report_engine::{EngineState, Result},
};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use serde_json::{json, Value};
use sqlx::Row;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{sync::mpsc, task::AbortHandle};
use uuid::Uuid;

#[derive(Clone)]
pub struct Workers {
    pub engine: Arc<EngineState>,
    name: String,
    expedited: mpsc::Sender<Job>,
    tasks: [AbortHandle; 3],
}

#[derive(Clone, Copy)]
struct Job {
    id: Uuid,
    report: Uuid,
    attempt: i32,
}

#[derive(Clone, Copy)]
enum Queue {
    Report,
    Draft,
    Reassessment,
}

impl Workers {
    pub fn spawn(engine: Arc<EngineState>, name: String, poll: Duration, stale: i32) -> Self {
        let (expedited, rx) = mpsc::channel(16);
        let mut receiver = Some(rx);
        let tasks = [Queue::Report, Queue::Draft, Queue::Reassessment].map(|queue| {
            let engine = engine.clone();
            let name = name.clone();
            let rx = if matches!(queue, Queue::Report) {
                receiver.take()
            } else {
                None
            };
            tokio::spawn(async move { queue.run(engine, name, poll, stale, rx).await })
                .abort_handle()
        });
        Self {
            engine,
            name,
            expedited,
            tasks,
        }
    }

    pub fn running(&self, index: usize) -> bool {
        !self.tasks[index].is_finished()
    }
}

pub async fn process(
    State(app): State<App>,
    Path(value): Path<String>,
) -> std::result::Result<(StatusCode, Json<Value>), EndpointError> {
    let id = path_id("report_id", &value)?;
    let workers = app
        .report_workers
        .as_ref()
        .filter(|worker| worker.running(0))
        .ok_or_else(unavailable)?;
    let state = state_for(&app.db, id)
        .await
        .map_err(database_error)?
        .ok_or_else(|| missing_record("Report was not found."))?;
    let status = state["AgentStatus"].as_str().unwrap_or_default();
    let mut payload = json!({"accepted":false,"reportId":id.to_string(),"reportNo":state["ReportNo"],"agentStatus":status});
    let message = match (state["Status"].as_str(), status) {
        (Some("SUBMITTED"), "COMPLETED") => "Report assessment is already completed.",
        (Some("SUBMITTED"), "PROCESSING") => "Report assessment is already processing.",
        (Some("SUBMITTED"), _) => "",
        _ => {
            payload["businessStatus"] = state["Status"].clone();
            "Report is no longer eligible for initial Agent processing."
        }
    };
    if !message.is_empty() {
        payload["message"] = json!(message);
        return Ok((StatusCode::ACCEPTED, Json(payload)));
    }
    // Reserve before a durable claim so a full or closed in-memory queue does not strand it.
    let permit = workers.expedited.try_reserve().map_err(|_| unavailable())?;
    let attempt: Option<i32> =
        sqlx::query_scalar(r#"SELECT "AgentAttemptCount" FROM "dbo"."ClaimReportForAgent"($1,$2)"#)
            .bind(id)
            .bind(&workers.name)
            .fetch_optional(&app.db)
            .await
            .map_err(database_error)?;
    let updated = state_for(&app.db, id).await;
    if let Some(attempt) = attempt {
        permit.send(Job {
            id,
            report: id,
            attempt,
        });
    }
    let updated = updated.map_err(database_error)?.unwrap_or(state);
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({
            "accepted":attempt.is_some(),"reportId":id.to_string(),"reportNo":updated["ReportNo"],
            "agentStatus":updated["AgentStatus"],"attemptCount":updated["AgentAttemptCount"],
            "message":if attempt.is_some() {"Report claimed and queued for local Agent processing."}
                else if updated["AgentStatus"] == "PROCESSING" {"Report assessment is processing."}
                else {"Report was not claimed because it is no longer eligible or another worker owns it."}
        })),
    ))
}

async fn state_for(db: &sqlx::PgPool, id: Uuid) -> std::result::Result<Option<Value>, sqlx::Error> {
    sqlx::query_scalar(
        r#"SELECT to_jsonb(s) FROM (SELECT "ReportNo","Status","AgentStatus","AgentAttemptCount"
                        FROM "dbo"."Reports" WHERE "Id"=$1) s"#,
    )
    .bind(id)
    .fetch_optional(db)
    .await
}

pub async fn generate(
    State(app): State<App>,
    Path(value): Path<String>,
) -> std::result::Result<Json<Value>, EndpointError> {
    let id = path_id("report_id", &value)?;
    let engine = &app.report_workers.as_ref().ok_or_else(unavailable)?.engine;
    let bundle = engine
        .bundle(id)
        .await
        .map_err(|error| operation_error(&*error))?;
    let result = &bundle["AssessmentJson"];
    if bundle["AgentStatus"] != "COMPLETED" || result["assessment"].is_null() {
        return Err(conflict(
            "A completed Facility Issue assessment is required.",
        ));
    }
    let category = result["assessment"]["category"]
        .as_str()
        .ok_or_else(unavailable)?;
    let knowledge = engine
        .knowledge_for_assessment(id, &bundle, category, result)
        .await
        .map_err(|error| operation_error(&*error))?;
    draft::generate(engine, id, result, &knowledge, None)
        .await
        .map(Json)
        .map_err(|error| operation_error(&*error))
}

fn operation_error(error: &(dyn std::error::Error + Send + Sync)) -> EndpointError {
    match error.to_string().as_str() {
        "Report was not found." => missing_record("Report was not found."),
        "Maintenance Request DRAFT is not allowed for this report state." => {
            conflict("Maintenance Request DRAFT is not allowed for this report state.")
        }
        _ => unavailable(),
    }
}

fn unavailable() -> EndpointError {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(
            json!({"detail":"SEEFIX Agent operation failed. Check service logs for the bounded diagnostic."}),
        ),
    )
}

impl Queue {
    async fn run(
        self,
        engine: Arc<EngineState>,
        name: String,
        poll: Duration,
        stale: i32,
        mut expedited: Option<mpsc::Receiver<Job>>,
    ) {
        let mut last_recovery: Option<Instant> = None;
        let mut failures = 0u32;
        loop {
            let tick = async {
                if last_recovery.is_none_or(|last| last.elapsed() >= Duration::from_secs(60)) {
                    self.recover(&engine, stale).await?;
                    last_recovery = Some(Instant::now());
                }
                if let Some(job) = expedited.as_mut().and_then(|rx| rx.try_recv().ok()) {
                    return Ok(Some(job));
                }
                self.claim(&engine, &name).await
            }
            .await;
            match tick {
                Ok(Some(job)) => {
                    failures = 0;
                    self.process(&engine, job).await;
                }
                Ok(None) => {
                    failures = 0;
                    if let Some(rx) = expedited.as_mut() {
                        tokio::select! {
                            _ = tokio::time::sleep(poll) => {},
                            job = rx.recv() => {
                                if let Some(job) = job { self.process(&engine,job).await; }
                                else { break; }
                            },
                        }
                    } else {
                        tokio::time::sleep(poll).await;
                    }
                }
                Err(error) => {
                    failures = failures.saturating_add(1);
                    if failures.is_power_of_two() {
                        eprintln!("SEEFIX report queue unavailable (failure {failures}): {error}");
                    }
                    tokio::time::sleep(
                        poll.saturating_mul(2u32.pow((failures - 1).min(12)))
                            .min(poll.max(Duration::from_secs(60))),
                    )
                    .await;
                }
            }
        }
    }

    async fn recover(self, engine: &EngineState, stale: i32) -> Result<()> {
        let sql = match self {
            Queue::Report => r#"SELECT "dbo"."RequeueStaleAgentReports"($1)"#,
            Queue::Reassessment => r#"SELECT "dbo"."RequeueStaleAssessmentRegenerations"($1)"#,
            Queue::Draft => {
                r#"UPDATE "dbo"."MaintenanceRequestDraftJobs"
                SET "Status"=CASE WHEN "AttemptCount">=3 THEN 'FAILED' ELSE 'PENDING' END,
                    "FinishedAt"=CASE WHEN "AttemptCount">=3 THEN now() ELSE NULL END,
                    "ClaimedAt"=NULL,"ClaimedBy"=NULL,"LastError"='STALE_CLAIM'
                WHERE "Status"='PROCESSING' AND "ClaimedAt"<now()-make_interval(mins=>$1)"#
            }
        };
        sqlx::query(sql).bind(stale).execute(&engine.db).await?;
        Ok(())
    }

    async fn claim(self, engine: &EngineState, name: &str) -> Result<Option<Job>> {
        let row: Option<(Uuid,Uuid,i32)> = match self {
            Queue::Report => claim_prioritized_report(&engine.db,name).await?,
            Queue::Reassessment => sqlx::query_as(r#"SELECT "JobId","ReportId","Attempt" FROM "dbo"."ClaimNextAssessmentRegeneration"($1)"#)
                .bind(format!("{name}-reassessment")).fetch_optional(&engine.db).await?,
            Queue::Draft => return claim_draft(engine,name).await,
        };
        Ok(row.map(|(id, report, attempt)| Job {
            id,
            report,
            attempt,
        }))
    }

    async fn process(self, engine: &EngineState, job: Job) {
        let outcome: Result<()> = async {
            match self {
                Queue::Draft => {
                    let bundle = engine.bundle(job.report).await?;
                    let result = &bundle["AssessmentJson"];
                    let category = result["assessment"]["category"].as_str().filter(|_| bundle["AgentStatus"] == "COMPLETED")
                        .ok_or("Completed Facility Issue assessment is unavailable.")?;
                    let knowledge = engine.knowledge_for_assessment(job.report,&bundle,category,result).await?;
                    draft::generate(engine,job.report,result,&knowledge,Some((job.id,job.attempt))).await?;
                    finish_draft(engine,job,None).await?;
                }
                Queue::Report => {
                    let eligible: bool = sqlx::query_scalar(r#"SELECT EXISTS(SELECT 1 FROM "dbo"."Reports"
                       WHERE "Id"=$1 AND "AgentAttemptCount"=$2 AND "AgentStatus"='PROCESSING' AND "Status"='SUBMITTED')"#)
                        .bind(job.report).bind(job.attempt).fetch_one(&engine.db).await?;
                    if !eligible { return Ok(()); }
                    let (result,knowledge) = engine.assess(job.report).await?;
                    if engine.store(job.report,job.attempt,&result,&knowledge,None).await? && !result["assessment"].is_null() {
                        if let Err(error) = draft::generate(engine,job.report,&result,&knowledge,None).await {
                            eprintln!("SEEFIX report {} was assessed but draft generation failed: {error}",job.report);
                        }
                    }
                }
                Queue::Reassessment => {
                    let (result,knowledge) = engine.assess(job.report).await?;
                    if result["assessment"].is_null() {
                        return Err("New AI analysis produced no facility assessment; the previous assessment was kept.".into());
                    }
                    engine.store(job.report,job.attempt,&result,&knowledge,Some(job.id)).await?;
                }
            }
            Ok(())
        }.await;
        if let Err(error) = outcome {
            let message: String = error.to_string().chars().take(2000).collect();
            eprintln!(
                "SEEFIX report job {} attempt {} failed",
                job.id, job.attempt
            );
            let saved = match self {
                Queue::Report => engine.fail(job.report, job.attempt, &message).await,
                Queue::Draft => finish_draft(engine, job, Some(&message)).await,
                Queue::Reassessment => {
                    sqlx::query(r#"SELECT "dbo"."FinishAssessmentRegeneration"($1,$2,false,$3)"#)
                        .bind(job.id)
                        .bind(job.attempt)
                        .bind(message)
                        .execute(&engine.db)
                        .await
                        .map(|_| ())
                        .map_err(Into::into)
                }
            };
            if let Err(error) = saved {
                eprintln!(
                    "SEEFIX report job {} could not save failure: {error}",
                    job.id
                );
            }
        }
    }
}

async fn claim_draft(engine: &EngineState, name: &str) -> Result<Option<Job>> {
    for _ in 0..5 {
        let mut tx = engine.db.begin().await?;
        let candidate: Option<(Uuid, Uuid)> = sqlx::query_as(
            r#"SELECT "Id","ReportId" FROM "dbo"."MaintenanceRequestDraftJobs"
            WHERE "Status"='PENDING' ORDER BY "CreatedAt","Id" LIMIT 1"#,
        )
        .fetch_optional(&mut *tx)
        .await?;
        let Some((id, report)) = candidate else {
            return Ok(None);
        };
        let state = sqlx::query(r#"SELECT "Status","AgentStatus","ScopeDecision" FROM "dbo"."Reports" WHERE "Id"=$1 FOR UPDATE"#)
            .bind(report).fetch_optional(&mut *tx).await?;
        let pending: Option<i32> = sqlx::query_scalar(
            r#"SELECT "AttemptCount" FROM "dbo"."MaintenanceRequestDraftJobs"
            WHERE "Id"=$1 AND "Status"='PENDING' FOR UPDATE SKIP LOCKED"#,
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
        if pending.is_none() {
            continue;
        }
        let mut eligible = false;
        if let Some(state) = state {
            eligible = state.try_get::<String, _>("Status")? == "PENDING_REVIEW"
                && state.try_get::<String, _>("AgentStatus")? == "COMPLETED"
                && state
                    .try_get::<Option<String>, _>("ScopeDecision")?
                    .as_deref()
                    == Some("Facility Issue");
        }
        if eligible {
            eligible = sqlx::query_scalar(r#"SELECT NOT EXISTS(SELECT 1 FROM "dbo"."MaintenanceReviews" WHERE "ReportId"=$1 AND "Status"<>'CANCELLED')
                AND NOT EXISTS(SELECT 1 FROM "dbo"."MaintenanceRequests" WHERE "ReportId"=$1 AND "Status"<>'DRAFT')"#)
                .bind(report).fetch_one(&mut *tx).await?;
        }
        if !eligible {
            sqlx::query(r#"UPDATE "dbo"."MaintenanceRequestDraftJobs" SET "Status"='SUPERSEDED',"FinishedAt"=now(),
                "LastError"='REPORT_NOT_REVIEWABLE' WHERE "Id"=$1"#).bind(id).execute(&mut *tx).await?;
            tx.commit().await?;
            continue;
        }
        let worker: String = format!("{name}-draft").chars().take(150).collect();
        let attempt = sqlx::query_scalar(
            r#"UPDATE "dbo"."MaintenanceRequestDraftJobs" SET "Status"='PROCESSING',
            "AttemptCount"="AttemptCount"+1,"ClaimedAt"=now(),"ClaimedBy"=$2,"LastError"=NULL
            WHERE "Id"=$1 RETURNING "AttemptCount""#,
        )
        .bind(id)
        .bind(worker)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        return Ok(Some(Job {
            id,
            report,
            attempt,
        }));
    }
    Ok(None)
}

async fn finish_draft(engine: &EngineState, job: Job, error: Option<&str>) -> Result<()> {
    let mut tx = engine.db.begin().await?;
    let status: Option<String> =
        sqlx::query_scalar(r#"SELECT "Status" FROM "dbo"."Reports" WHERE "Id"=$1 FOR UPDATE"#)
            .bind(job.report)
            .fetch_optional(&mut *tx)
            .await?;
    let (state, error) = if status.as_deref() != Some("PENDING_REVIEW") {
        ("SUPERSEDED", error.or(Some("REPORT_NOT_REVIEWABLE")))
    } else if error.is_some() {
        ("FAILED", error)
    } else {
        ("COMPLETED", None)
    };
    sqlx::query(r#"UPDATE "dbo"."MaintenanceRequestDraftJobs" SET "Status"=$3,"FinishedAt"=now(),"LastError"=$4
        WHERE "Id"=$1 AND "AttemptCount"=$2 AND "Status"='PROCESSING'"#).bind(job.id).bind(job.attempt)
        .bind(state).bind(error).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

// Preserve the existing atomic claim routine and attempt fencing. Lock an eligible
// candidate in the same transaction, prioritizing only unverified safety text.
// Once a report has waited 5 minutes, oldest-first overrides hint priority.
async fn claim_prioritized_report(db: &sqlx::PgPool, name: &str) -> Result<Option<(Uuid,Uuid,i32)>> {
    let mut tx=db.begin().await?;
    let id: Option<Uuid>=sqlx::query_scalar(r#"
        SELECT r."Id" FROM dbo."Reports" r
        WHERE r."Status"='SUBMITTED' AND r."AgentStatus"='PENDING'
          AND (r."AgentNextRetryAt" IS NULL OR r."AgentNextRetryAt"<=now())
        ORDER BY CASE WHEN r."CreatedAt"<=now()-interval '5 minutes' THEN 0
          WHEN split_part(COALESCE(r."Description",''),'Supplemental AI image descriptions (DeepAI; unverified, not reporter statements):',1) ~* $1 THEN 1
          ELSE 2 END, r."CreatedAt", r."Id"
        LIMIT 1 FOR UPDATE SKIP LOCKED"#)
        .bind(crate::safety_hint::SQL_PATTERN).fetch_optional(&mut *tx).await?;
    let row=if let Some(id)=id {
        sqlx::query_as(r#"SELECT "Id","Id","AgentAttemptCount" FROM dbo."ClaimReportForAgent"($1,$2)"#)
            .bind(id).bind(name).fetch_optional(&mut *tx).await?
    } else { None };
    tx.commit().await?;
    Ok(row)
}

#[cfg(test)]
mod priority_claim_tests {
    use super::*;
    #[tokio::test]
    #[ignore = "requires a dedicated disposable PostgreSQL database"]
    async fn prioritized_claim_is_fenced_aged_and_retry_eligible() {
        let raw=std::env::var("SEEFIX_REPORT_QUEUE_TEST_DATABASE_URL").unwrap();
        let url=url::Url::parse(&raw).unwrap();
        assert!(matches!(url.host_str(),Some("127.0.0.1"|"localhost")));
        assert_eq!(url.path(),"/seefix_report_queue_test");
        let pool=sqlx::postgres::PgPoolOptions::new().max_connections(4).connect(&raw).await.unwrap();
        sqlx::raw_sql(r#"
            CREATE SCHEMA dbo;
            CREATE TABLE dbo."Reports" ("Id" uuid PRIMARY KEY,"Status" text,"AgentStatus" text,"Description" text,"CreatedAt" timestamptz,"AgentNextRetryAt" timestamptz,"AgentAttemptCount" integer DEFAULT 0);
            CREATE FUNCTION dbo."ClaimReportForAgent"(p_id uuid,p_name text) RETURNS TABLE("Id" uuid,"ReportNo" text,"AgentAttemptCount" integer) LANGUAGE sql AS $$
                UPDATE dbo."Reports" r SET "AgentStatus"='PROCESSING',"AgentAttemptCount"=r."AgentAttemptCount"+1
                WHERE r."Id"=p_id AND r."AgentStatus" IN ('PENDING','FAILED') RETURNING r."Id",'fixture'::text,r."AgentAttemptCount"
            $$;
            INSERT INTO dbo."Reports"("Id","Status","AgentStatus","Description","CreatedAt","AgentNextRetryAt") VALUES
            ('00000000-0000-4000-8000-000000000001','SUBMITTED','PENDING','ordinary aged',now()-interval '6 minutes',NULL),
            ('00000000-0000-4000-8000-000000000002','SUBMITTED','PENDING','ordinary',now()-interval '1 minute',NULL),
            ('00000000-0000-4000-8000-000000000003','SUBMITTED','PENDING','sparking wire',now(),NULL),
            ('00000000-0000-4000-8000-000000000004','SUBMITTED','PENDING','blocked exit',now()-interval '10 minutes',now()+interval '1 hour'),
            ('00000000-0000-4000-8000-000000000005','SUBMITTED','PENDING','Paint chip. Supplemental AI image descriptions (DeepAI; unverified, not reporter statements): smoke',now(),NULL),
            ('00000000-0000-4000-8000-000000000006','CANCELLED','PENDING','fire alarm',now()-interval '10 minutes',NULL);
        "#).execute(&pool).await.unwrap();
        let id=|n:u128| Uuid::from_u128(0x00000000000040008000000000000000+n);
        let first=claim_prioritized_report(&pool,"a").await.unwrap().unwrap();
        assert_eq!(first,(id(1),id(1),1));
        let second=claim_prioritized_report(&pool,"b").await.unwrap().unwrap();
        assert_eq!(second,(id(3),id(3),1));
        let (a,b)=tokio::join!(claim_prioritized_report(&pool,"c"),claim_prioritized_report(&pool,"d"));
        let mut claimed=vec![a.unwrap().unwrap().0,b.unwrap().unwrap().0];
        claimed.sort();
        assert_eq!(claimed,vec![id(2),id(5)]);
        assert!(claim_prioritized_report(&pool,"e").await.unwrap().is_none());
        pool.close().await;
    }
}
