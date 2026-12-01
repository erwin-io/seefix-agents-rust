use crate::{
    http::{database_error, missing_record, path_id, App, EndpointError},
    procurement::conflict,
};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use chrono::{DateTime, SecondsFormat};
use serde_json::{json, Value};

const INTERNAL: &str = include_str!("../sql/work_order_internal.sql");
const PROCUREMENT: &str = include_str!("../sql/work_order_procurement.sql");
const REVIEW: &str = include_str!("../sql/work_order_review.sql");

pub async fn preview_internal(
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<Json<Value>, EndpointError> {
    preview(app, id, false).await
}

pub async fn preview_procurement(
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<Json<Value>, EndpointError> {
    preview(app, id, true).await
}

async fn preview(app: App, id: String, procurement: bool) -> Result<Json<Value>, EndpointError> {
    let (sql, field, not_found, route, review_required, decision_required) = if procurement {
        (
            PROCUREMENT,
            "procurement_outcome_id",
            "Procurement Outcome was not found.",
            "PROCUREMENT",
            "Procurement Work Order requires a completed Maintenance Review.",
            "Procurement Work Order requires Maintenance Review decision PROCUREMENT.",
        )
    } else {
        (
            INTERNAL,
            "maintenance_review_id",
            "Maintenance Review was not found.",
            "INTERNAL",
            "Internal Work Order preview requires a completed Maintenance Review.",
            "Internal Work Order preview requires Maintenance Review decision INTERNAL.",
        )
    };
    let id = path_id(field, &id)?;
    let row: Value = sqlx::query_scalar(sql)
        .bind(id)
        .fetch_optional(&app.db)
        .await
        .map_err(database_error)?
        .ok_or_else(|| missing_record(not_found))?;
    if row["MaintenanceReviewStatus"] != "COMPLETED" {
        return Err(conflict(review_required));
    }
    if row["MaintenanceReviewDecision"] != route {
        return Err(conflict(decision_required));
    }

    let mut plan = context(&row);
    plan["routeType"] = json!(route);
    plan["workOrderStatus"] = json!("PENDING_ASSIGNMENT");
    plan["workOrderSafetyRequirements"] = row["SafetyRequirements"].clone();
    if procurement {
        plan["procurementHandoffStatus"] = row["HandoffStatus"].clone();
        plan["procurementOutcomeExists"] = json!(true);
        plan["plannedDurationDays"] = row["AgreedDurationDays"].clone();
        plan["deadline"] = row["PlannedDeadlineAt"].clone();
    } else {
        plan["executionType"] = json!("INTERNAL");
        plan["plannedStartAt"] = row["TargetStartAt"].clone();
        plan["deadline"] = row["DesiredCompletionAt"].clone();
    }

    Ok(Json(json!({
        "reportId": row["ReportId"], "maintenanceRequestId": row["MaintenanceRequestId"],
        "maintenanceReviewId": row["MaintenanceReviewId"], "routeType": route,
        "procurementOutcomeId": row["Id"], "status": "PENDING_ASSIGNMENT",
        "executionType": plan["executionType"], "assignedPartyName": plan["assignedPartyName"],
        "responsibleLeadUserId": plan["responsibleLeadUserId"], "responsibleLeadName": plan["responsibleLeadName"],
        "responsibleLeadContact": plan["responsibleLeadContact"], "responsibleLeadEmail": plan["responsibleLeadEmail"],
        "assignedBy": null, "assignedAt": null,
        "plannedStartAt": datetime(&plan["plannedStartAt"]), "deadline": datetime(&plan["deadline"]),
        "plannedDurationDays": plan["plannedDurationDays"], "plannedCrewSize": plan["plannedCrewSize"],
        "plannedLaborHours": null, "instructions": row["ScopeOfWork"], "safetyRequirements": row["SafetyRequirements"],
        "procurementReferenceNo": plan["procurementReferenceNo"],
        "readiness": readiness(&plan), "variance": variance(&plan),
    })))
}

fn datetime(value: &Value) -> Option<String> {
    let date = DateTime::parse_from_rfc3339(value.as_str()?).ok()?;
    let precision = if date.timestamp_subsec_micros() == 0 {
        SecondsFormat::Secs
    } else {
        SecondsFormat::Micros
    };
    Some(date.to_rfc3339_opts(precision, false))
}

pub async fn review(
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<Json<Value>, EndpointError> {
    let id = path_id("work_order_id", &id)?;
    if !app.allow_workflow_writes {
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"detail":
                "Work Order review writes require explicit opt-in in development mode."
            })),
        ));
    }
    let mut tx = app.db.begin().await.map_err(database_error)?;
    let row: Value = sqlx::query_scalar(REVIEW)
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(database_error)?
        .ok_or_else(|| missing_record("Work Order was not found."))?;
    let plan = context(&row);
    let readiness = readiness(&plan);
    let variance = variance(&plan);
    sqlx::query(r#"UPDATE "dbo"."WorkOrders" SET "PlanningVarianceJson"=$1 WHERE "Id"=$2"#)
        .bind(&variance)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
    sqlx::query(
        r#"INSERT INTO "dbo"."OutboxEvents"
           ("AggregateType","AggregateId","Transport","EventName","Payload","DeduplicationKey")
           VALUES ('WORK_ORDER',$1,'PUSHER','work_order.review_ready',$2,$3)
           ON CONFLICT ("DeduplicationKey") WHERE "DeduplicationKey" IS NOT NULL DO NOTHING"#,
    ).bind(id).bind(json!({"workOrderId": id.to_string(), "ready": readiness["ready"], "routeType": plan["routeType"]}))
        .bind(format!("work_order:{id}:review_ready"))
        .execute(&mut *tx).await.map_err(database_error)?;
    tx.commit().await.map_err(database_error)?;
    Ok(Json(json!({"readiness": readiness, "variance": variance})))
}

fn context(row: &Value) -> Value {
    let mut plan = json!({
        "reportAssessmentExists": row["ReportAgentStatus"] == "COMPLETED" && row["ScopeDecision"] == "Facility Issue",
        "maintenanceReviewCompleted": row["MaintenanceReviewStatus"] == "COMPLETED",
        "maintenanceRequestReady": !row["AuthorizedBy"].is_null() && !row["AuthorizedAt"].is_null()
            && matches!(row["MaintenanceRequestStatus"].as_str(), Some("REVIEWED" | "ROUTED_INTERNAL" | "SUBMITTED_TO_PROCUREMENT" | "PROCUREMENT_COMPLETED" | "WORK_ORDER_CREATED")),
        "procurementOutcomeExists": !row["OutcomeId"].is_null(),
        "requestSafetyRequirements": row.get("RequestSafetyRequirements").unwrap_or(&row["SafetyRequirements"]),
    });
    for (field, column) in [
        ("maintenanceReviewDecision", "MaintenanceReviewDecision"),
        ("routeType", "RouteType"),
        ("workOrderStatus", "WorkOrderStatus"),
        ("procurementHandoffStatus", "ProcurementHandoffStatus"),
        ("executionType", "ExecutionType"),
        ("assignedPartyName", "AssignedPartyName"),
        ("responsibleLeadUserId", "ResponsibleLeadUserId"),
        ("responsibleLeadName", "ResponsibleLeadName"),
        ("responsibleLeadContact", "ResponsibleLeadContact"),
        ("responsibleLeadEmail", "ResponsibleLeadEmail"),
        ("assignedAt", "AssignedAt"),
        ("requiredService", "RequiredService"),
        ("plannedStartAt", "PlannedStartAt"),
        ("deadline", "Deadline"),
        ("procurementReferenceNo", "ProcurementReferenceNo"),
        ("workOrderSafetyRequirements", "WorkOrderSafetyRequirements"),
        ("estimatedLaborHoursMin", "EstimatedLaborHoursMin"),
        ("estimatedLaborHoursMax", "EstimatedLaborHoursMax"),
        ("estimatedManpowerMin", "EstimatedManpowerMin"),
        ("estimatedManpowerMax", "EstimatedManpowerMax"),
        ("estimatedDurationDaysMin", "EstimatedDurationDaysMin"),
        ("estimatedDurationDaysMax", "EstimatedDurationDaysMax"),
        ("plannedLaborHours", "PlannedLaborHours"),
        ("plannedCrewSize", "PlannedCrewSize"),
        ("plannedDurationDays", "PlannedDurationDays"),
    ] {
        plan[field] = row[column].clone();
    }
    plan
}

fn readiness(plan: &Value) -> Value {
    let present = |field: &str| match &plan[field] {
        Value::Null => false,
        Value::String(text) => !text.trim().is_empty(),
        _ => true,
    };
    let flag = |field: &str| plan[field].as_bool().unwrap_or(false);
    let normalized = |field: &str, default: &str| {
        plan[field]
            .as_str()
            .filter(|text| !text.is_empty())
            .unwrap_or(default)
            .trim()
            .to_ascii_uppercase()
    };
    let route = normalized("routeType", "");
    let decision = normalized("maintenanceReviewDecision", "");
    let status = normalized("workOrderStatus", "PENDING_ASSIGNMENT");
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    let mut info = Vec::new();
    if !flag("reportAssessmentExists") {
        errors.push("Completed Facility Issue assessment is missing.");
    }
    if !flag("maintenanceReviewCompleted") {
        errors.push("Completed Maintenance Review is missing.");
    }
    if !matches!(route.as_str(), "INTERNAL" | "PROCUREMENT") {
        errors.push("Work Order route type must be INTERNAL or PROCUREMENT.");
    } else if !decision.is_empty() && decision != route {
        errors.push(
            "Work Order route type does not match the completed Maintenance Review decision.",
        );
    }
    if !flag("maintenanceRequestReady") {
        errors.push(
            "Maintenance Request is not in a reviewed/routed state that can support a Work Order.",
        );
    }
    if route == "INTERNAL" {
        if flag("procurementOutcomeExists") {
            errors.push("INTERNAL Work Order must not reference a Procurement Outcome.");
        }
        if present("executionType")
            && !plan["executionType"]
                .as_str()
                .unwrap_or("")
                .eq_ignore_ascii_case("INTERNAL")
        {
            errors.push("INTERNAL Work Order must use execution type INTERNAL.");
        }
    }
    if route == "PROCUREMENT" {
        if plan["procurementHandoffStatus"] != "COMPLETED" {
            errors.push("Procurement handoff is not completed.");
        }
        if !flag("procurementOutcomeExists") {
            errors.push("Procurement Outcome is missing.");
        }
        if !present("procurementReferenceNo") {
            warnings.push("Procurement reference number is not recorded. The database allows it to be empty, but the Maintenance Office should confirm whether the current Procurement process requires one.");
        }
    }
    if !present("executionType") {
        errors.push("Execution type is missing.");
    }
    if !present("requiredService") {
        errors.push("Required service is missing.");
    }
    if present("requestSafetyRequirements") && !present("workOrderSafetyRequirements") {
        errors
            .push("Maintenance Request safety requirements were not preserved in the Work Order.");
    }

    let assigned = present("assignedPartyName")
        && (present("responsibleLeadUserId") || present("responsibleLeadName"));
    match (status.as_str(), assigned) {
        ("PENDING_ASSIGNMENT", false) => info.push("Work Order is valid for PENDING_ASSIGNMENT; assignment is the next Maintenance Office action."),
        ("PENDING_ASSIGNMENT", true) => info.push("Assignment details are prefilled, but the Work Order remains PENDING_ASSIGNMENT until Maintenance staff formally dispatch it."),
        (_, false) => errors.push("Assigned execution party and responsible lead are required after PENDING_ASSIGNMENT."),
        (_, true) if !present("assignedAt") => errors.push("AssignedAt is required after the Work Order leaves PENDING_ASSIGNMENT."),
        _ => {}
    }
    if assigned && !present("responsibleLeadContact") && !present("responsibleLeadEmail") {
        warnings.push("Responsible lead contact/email is not recorded. This is allowed by the schema but may reduce dispatch communication quality.");
    }
    if !present("plannedStartAt") {
        warnings.push("Planned start is not recorded yet.");
    }
    if !present("deadline") {
        warnings.push("Work Order deadline is not recorded yet.");
    }
    if errors.is_empty() {
        info.push(
            "Work Order source, Maintenance Review, and route-specific metadata are consistent.",
        );
    }
    info.push("Readiness is deterministic assistance only; the Agent does not choose the human routing decision, assign workers, or close the Work Order.");
    json!({"ready": errors.is_empty(), "blocking_errors":errors, "warnings":warnings, "information":info})
}

fn variance(plan: &Value) -> Value {
    let mut items = Vec::new();
    let mut warnings = false;
    for (field, min, max, planned, label) in [
        (
            "durationDays",
            "estimatedDurationDaysMin",
            "estimatedDurationDaysMax",
            "plannedDurationDays",
            "Planned duration (days)",
        ),
        (
            "crewSize",
            "estimatedManpowerMin",
            "estimatedManpowerMax",
            "plannedCrewSize",
            "Planned crew size",
        ),
        (
            "laborHours",
            "estimatedLaborHoursMin",
            "estimatedLaborHoursMax",
            "plannedLaborHours",
            "Planned labor hours",
        ),
    ] {
        let (Some(min), Some(max), Some(planned)) = (
            plan[min].as_f64(),
            plan[max].as_f64(),
            plan[planned].as_f64(),
        ) else {
            continue;
        };
        let (severity, message) = if planned < min || planned > max {
            warnings = true;
            ("WARNING", format!("{label} ({planned}) is outside the preliminary Maintenance Request estimate ({min}-{max}). Field, assignment, or Procurement information may be more complete; review rather than auto-reject."))
        } else {
            (
                "INFO",
                format!("{label} is within the preliminary estimated range."),
            )
        };
        items.push(json!({"field":field, "severity":severity, "message":message, "estimated_min":min, "estimated_max":max, "planned_value":planned}));
    }
    json!({"items":items, "has_warnings":warnings})
}
