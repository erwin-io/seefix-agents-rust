use crate::http::{database_error, missing_record, path_id, timestamp, App, EndpointError};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use chrono::{SecondsFormat, TimeDelta, Utc};
use serde_json::{json, Value};
use sqlx::{PgPool, Row};

#[derive(Clone)]
pub struct ProcurementSettings {
    pub expected_days: i32,
    pub followup_hours: i32,
}

impl Default for ProcurementSettings {
    fn default() -> Self {
        Self {
            expected_days: 3,
            followup_hours: 24,
        }
    }
}

async fn setting(pool: &PgPool, key: &str, fallback: i32) -> i32 {
    sqlx::query_scalar::<_, Option<i32>>(
        r#"SELECT ("Value" #>> '{}')::INTEGER FROM "dbo"."SystemSettings" WHERE "Key"=$1"#,
    )
    .bind(key)
    .fetch_optional(pool)
    .await
    .ok()
    .flatten()
    .flatten()
    .unwrap_or(fallback)
    .max(1)
}

pub(crate) fn conflict(message: &'static str) -> EndpointError {
    (StatusCode::CONFLICT, Json(json!({"detail": message})))
}

pub async fn preview(
    State(state): State<App>,
    Path(value): Path<String>,
) -> Result<Json<Value>, EndpointError> {
    let id = path_id("maintenance_request_id", &value)?;
    let row = sqlx::query(
        r#"SELECT rv."Id" AS "ReviewId", rv."Status"::text AS "ReviewStatus",
                  rv."Decision"::text AS "ReviewDecision", rv."ReviewedAt",
                  mr."AuthorizedBy" IS NOT NULL AND mr."AuthorizedAt" IS NOT NULL AS "Authorized",
                  mr."Status"::text AS "RequestStatus",
                  jsonb_build_object(
                    'maintenanceReviewId', rv."Id", 'maintenanceReviewDecision', rv."Decision",
                    'maintenanceReviewedBy', rv."ReviewedBy", 'maintenanceDecisionReason', rv."DecisionReason",
                    'maintenanceRequestId', mr."Id", 'requestNo', mr."RequestNo",
                    'reportId', mr."ReportId", 'reportNo', r."ReportNo",
                    'effectiveCategory', mr."EffectiveCategory", 'effectiveUrgency', mr."EffectiveUrgency",
                    'requiredService', mr."RequiredService", 'requiredCapability', mr."RequiredCapability",
                    'scopeOfWork', mr."ScopeOfWork", 'safetyRequirements', mr."SafetyRequirements",
                    'preliminaryMaterialsNotes', mr."PreliminaryMaterialsNotes",
                    'estimatedLaborHoursMin', mr."EstimatedLaborHoursMin"::text, 'estimatedLaborHoursMax', mr."EstimatedLaborHoursMax"::text,
                    'estimatedManpowerMin', mr."EstimatedManpowerMin", 'estimatedManpowerMax', mr."EstimatedManpowerMax",
                    'estimatedDurationDaysMin', mr."EstimatedDurationDaysMin"::text, 'estimatedDurationDaysMax', mr."EstimatedDurationDaysMax"::text,
                    'location', jsonb_build_object('building', r."Building", 'floor', r."Floor", 'roomOrArea', r."RoomOrArea"),
                    'skills', COALESCE((
                        SELECT jsonb_agg(to_jsonb(s) ORDER BY s."IsLeadSkill" DESC, s."IsRequired" DESC, s."SkillName")
                        FROM (
                          SELECT "SkillName","MinimumProficiencyLevel","IsRequired","IsLeadSkill","Source","Notes"
                          FROM "dbo"."MaintenanceRequestSkills" WHERE "MaintenanceRequestId" = mr."Id"
                        ) AS s
                    ), '[]'::jsonb),
                    'materials', COALESCE((
                        SELECT jsonb_agg(to_jsonb(m) ORDER BY m."MaterialName")
                        FROM (
                          SELECT "MaterialName","Unit","QuantityMin"::text,"QuantityMax"::text,"IsPreliminary","Source","Notes"
                          FROM "dbo"."MaintenanceRequestMaterials" WHERE "MaintenanceRequestId" = mr."Id"
                        ) AS m
                    ), '[]'::jsonb),
                    'revisionNo', mr."CurrentRevisionNo"
                  ) AS "Snapshot"
           FROM "dbo"."MaintenanceRequests" mr
           JOIN "dbo"."Reports" r ON r."Id" = mr."ReportId"
           LEFT JOIN "dbo"."MaintenanceReviews" rv ON rv."MaintenanceRequestId" = mr."Id"
           WHERE mr."Id" = $1"#,
    ).bind(id).fetch_optional(&state.db).await.map_err(database_error)?
        .ok_or_else(|| missing_record("Maintenance Request was not found."))?;

    let review_id: Option<uuid::Uuid> = row.try_get("ReviewId").map_err(database_error)?;
    let review_status: Option<String> = row.try_get("ReviewStatus").map_err(database_error)?;
    let decision: Option<String> = row.try_get("ReviewDecision").map_err(database_error)?;
    if review_id.is_none()
        || review_status.as_deref() != Some("COMPLETED")
        || decision.as_deref() != Some("PROCUREMENT")
    {
        return Err(conflict("Procurement package preparation requires a completed Maintenance Review with decision PROCUREMENT."));
    }
    if !row
        .try_get::<bool, _>("Authorized")
        .map_err(database_error)?
    {
        return Err(conflict("Procurement package preparation requires the human-reviewed Maintenance Request authorization snapshot."));
    }
    let status: String = row.try_get("RequestStatus").map_err(database_error)?;
    if !matches!(
        status.as_str(),
        "REVIEWED" | "SUBMITTED_TO_PROCUREMENT" | "PROCUREMENT_COMPLETED" | "WORK_ORDER_CREATED"
    ) {
        return Err(conflict(
            "Maintenance Request is not in a Procurement-route state.",
        ));
    }

    let mut snapshot: Value = row.try_get("Snapshot").map_err(database_error)?;
    snapshot["maintenanceReviewedAt"] =
        json!(timestamp(&row, "ReviewedAt").map_err(database_error)?);
    let python_text = |key: &str| snapshot[key].as_str().unwrap_or("None");
    let request_no = python_text("requestNo");
    let category = python_text("effectiveCategory");
    let urgency = python_text("effectiveUrgency");
    let service = python_text("requiredService");
    let scope = python_text("scopeOfWork");
    let now = Utc::now();
    let (days, hours) = tokio::join!(
        setting(
            &state.db,
            "ProcurementExpectedDays",
            state.procurement.expected_days
        ),
        setting(
            &state.db,
            "ProcurementFollowupHours",
            state.procurement.followup_hours
        )
    );
    let expected = now + TimeDelta::days(i64::from(days));
    let followup = now + TimeDelta::hours(i64::from(hours));
    Ok(Json(json!({
        "maintenanceReviewId": review_id.map(|review| review.to_string()),
        "maintenanceRequestId": id.to_string(),
        "requestNo": request_no,
        "requestSnapshot": snapshot,
        "emailSubject": format!("SEEFIX Maintenance Request {request_no} - {category}"),
        "emailMessage": format!("Maintenance Request {request_no} was reviewed by the Maintenance Department and routed to the University's existing Procurement process.\n\nCategory: {category}\nUrgency: {urgency}\nRequired service: {service}\nScope: {scope}\n\nSEEFIX does not perform bidding, quotation comparison, provider ranking, or award decisions. Continue those activities in the existing Procurement process and return only the final execution outcome to SEEFIX."),
        "expectedResponseAt": expected.to_rfc3339_opts(SecondsFormat::Micros, false),
        "nextFollowUpAt": followup.to_rfc3339_opts(SecondsFormat::Micros, false),
        "operationalExpectedDays": days,
        "operationalFollowUpHours": hours,
    })))
}
