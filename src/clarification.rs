use crate::{
    http::{database_error, missing_record, path_id, App, EndpointError},
    ollama::ChatRequest,
    procurement::conflict,
};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use regex::Regex;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::LazyLock;

const CONTEXT: &str = include_str!("../sql/clarification_context.sql");
const PROMPT_VERSION: &str = "procurement-clarification-v3-maintenance-supervisor";
const SYSTEM: &str = "You draft a Maintenance-Supervisor-reviewable response to a Procurement clarification using only recorded SEEFIX facts.\n\
Do not invent field observations, silently change scope, approve Procurement, select providers, or make authoritative engineering certifications.\n\
Identify uncertainty and set the structured field field_inspection_required=true when recorded facts cannot answer safely.\n\
Do not write field_inspection_required=true/false or any other schema field assignment inside response_draft.\n\
If the prose says a field inspection is required, the structured field must also be true. If the prose explicitly says no field inspection is required, the structured field must be false.\n\
The response is a draft only; the Maintenance Supervisor reviews and sends the final response.\n\
Return JSON only matching the supplied schema.";

static INLINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|\s)[\[(]?field_inspection_required\s*=\s*(true|false)[\])]?\s*[.,;:]?")
        .unwrap()
});
static POSITIVE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)\b(?:field inspection is required|requires? (?:a )?field inspection|must be (?:verified|confirmed|checked|inspected) (?:in|on) the field|field verification is required)\b"
).unwrap()
});
static NEGATIVE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)\b(?:field inspection is not required|no field inspection is required|does not require (?:a )?field inspection)\b"
).unwrap()
});

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DraftModel {
    response_draft: String,
    #[serde(default)]
    uncertainties: Vec<String>,
    #[serde(default)]
    field_inspection_required: bool,
}

pub async fn draft(
    State(state): State<App>,
    Path((handoff, clarification)): Path<(String, String)>,
) -> Result<Json<Value>, EndpointError> {
    let handoff = path_id("handoff_id", &handoff)?;
    let clarification = path_id("clarification_id", &clarification)?;
    if !state.allow_workflow_writes {
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"detail":
                "Clarification writes require explicit opt-in in development mode."
            })),
        ));
    }
    let row: Value = sqlx::query_scalar(CONTEXT)
        .bind(clarification)
        .bind(handoff)
        .fetch_optional(&state.db)
        .await
        .map_err(database_error)?
        .ok_or_else(|| {
            missing_record("Procurement clarification was not found for this handoff.")
        })?;
    if row["ClarificationStatus"] != "OPEN" {
        return Err(conflict(
            "Only OPEN Procurement clarifications can receive an AI draft.",
        ));
    }
    if row["MaintenanceReviewStatus"] != "COMPLETED"
        || row["MaintenanceReviewDecision"] != "PROCUREMENT"
    {
        return Err(conflict(
            "Procurement clarification requires a completed PROCUREMENT Maintenance Review.",
        ));
    }

    let evidence = |field: &str| {
        row["AssessmentJson"]["assessment"][field]
            .as_array()
            .map(|values| values.iter().take(8).cloned().collect::<Vec<_>>())
            .unwrap_or_default()
    };
    let context = json!({
        "clarificationId": row["ClarificationId"], "handoffId": row["HandoffId"],
        "maintenanceReviewId": row["MaintenanceReviewId"], "question": row["Question"],
        "report": {
            "id": row["ReportId"], "reportNo": row["ReportNo"], "summary": row["AiSummary"],
            "finalCategory": row["FinalCategory"], "finalUrgency": row["FinalUrgency"],
            "recordedVisibleEvidence": evidence("observed_evidence"), "limitations": evidence("limitations"),
        },
        "maintenanceRequest": {
            "id": row["MaintenanceRequestId"], "requestNo": row["RequestNo"],
            "effectiveCategory": row["EffectiveCategory"], "effectiveUrgency": row["EffectiveUrgency"],
            "requiredService": row["RequiredService"], "requiredCapability": row["RequiredCapability"],
            "scopeOfWork": row["ScopeOfWork"], "safetyRequirements": row["SafetyRequirements"],
        },
    });
    let (mode, model_id, response, uncertainties, field_required) = if let Some(model) =
        generate(&state, context).await
    {
        let (response, required) =
            reconcile(&model.response_draft, model.field_inspection_required);
        (
            "qwen",
            Some(state.ollama.model.as_str()),
            response,
            model.uncertainties,
            required,
        )
    } else {
        let scope = row["ScopeOfWork"].as_str().unwrap_or("None");
        let service = row["RequiredService"].as_str().unwrap_or("None");
        let response = format!(
                "Recorded SEEFIX scope: {scope} Required service: {service} The available record does not establish facts beyond the submitted image assessment and approved request. The Maintenance Supervisor should confirm any scope detail that requires field inspection before sending a final response."
            );
        eprintln!("SEEFIX procurement clarification used deterministic fallback");
        (
            "deterministic_fallback",
            None,
            response,
            vec![
                "The clarification could not be fully answered from recorded SEEFIX facts alone."
                    .to_owned(),
            ],
            true,
        )
    };
    let (response, required) = reconcile(&response, field_required);
    let id = clarification.to_string();
    let result = json!({
        "clarification_id": id, "response_draft": response, "uncertainties": uncertainties,
        "field_inspection_required": required, "generation_mode": mode,
        "model_id": model_id, "prompt_version": PROMPT_VERSION,
    });

    let mut tx = state.db.begin().await.map_err(database_error)?;
    // Recheck the OPEN state and route at persistence time, after inference.
    let update = sqlx::query(
        r#"UPDATE "dbo"."ProcurementClarifications" pc
           SET "AiResponseDraft"=$1,"AiDraftJson"=$2
           FROM "dbo"."ProcurementHandoffs" ph JOIN "dbo"."MaintenanceReviews" rv
                ON rv."Id"=ph."MaintenanceReviewId"
           WHERE pc."Id"=$3 AND pc."Status"='OPEN' AND pc."ProcurementHandoffId"=ph."Id"
             AND ph."Id"=$4 AND rv."Id"::text=$5 AND rv."Status"='COMPLETED' AND rv."Decision"='PROCUREMENT'"#,
    ).bind(response).bind(&result).bind(clarification).bind(handoff)
        .bind(row["MaintenanceReviewId"].as_str()).execute(&mut *tx).await.map_err(database_error)?;
    if update.rows_affected() != 1 {
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"detail":
                "SEEFIX Agent operation failed. Check service logs for the bounded diagnostic."
            })),
        ));
    }

    sqlx::query(
        r#"INSERT INTO "dbo"."OutboxEvents"
           ("AggregateType","AggregateId","Transport","EventName","Payload","DeduplicationKey")
           VALUES ('PROCUREMENT_CLARIFICATION',$1,'PUSHER','procurement.clarification.draft_ready',$2,$3)
           ON CONFLICT ("DeduplicationKey") WHERE "DeduplicationKey" IS NOT NULL DO NOTHING"#,
    ).bind(clarification).bind(json!({"clarificationId": id}))
        .bind(format!("procurement_clarification:{id}:draft_ready"))
        .execute(&mut *tx).await.map_err(database_error)?;
    tx.commit().await.map_err(database_error)?;
    Ok(Json(result))
}

async fn generate(state: &App, context: Value) -> Option<DraftModel> {
    let schema = json!({
        "type": "object", "additionalProperties": false,
        "properties": {
            "response_draft": {"type": "string", "minLength": 5, "maxLength": 1800},
            "uncertainties": {"type": "array", "items": {"type": "string"}, "maxItems": 6},
            "field_inspection_required": {"type": "boolean"}
        },
        "required": ["response_draft"]
    });
    state
        .ollama
        .corrective_chat(
            ChatRequest {
                messages: json!([
                    {"role": "system", "content": SYSTEM},
                    {"role": "user", "content": serde_json::to_string_pretty(&context).ok()?}
                ]),
                schema,
                context: state.assistant.model_context,
                tokens: state.model_output_tokens,
                keep_alive: &state.assistant.keep_alive,
            },
            |raw| {
                crate::model_json::parse::<DraftModel>(raw).filter(|draft| {
                    (5..=1800).contains(&draft.response_draft.chars().count())
                        && draft.uncertainties.len() <= 6
                })
            },
        )
        .await
        .ok()
}

fn reconcile(response: &str, model_flag: bool) -> (String, bool) {
    let normalized = response.split_whitespace().collect::<Vec<_>>().join(" ");
    let inline_true = INLINE
        .captures_iter(&normalized)
        .any(|capture| capture[1].eq_ignore_ascii_case("true"));
    let without_inline = INLINE.replace_all(&normalized, " ");
    let clean = |text: &str| {
        text.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .trim_matches([' ', ',', '.', ';'])
            .to_owned()
    };
    let mut text = clean(&without_inline);
    let positive = POSITIVE.is_match(&NEGATIVE.replace_all(&text, " "));
    let required = model_flag || inline_true || positive;
    if required {
        text = clean(&NEGATIVE.replace_all(&text, ""));
        if !positive {
            if !text.is_empty() {
                text.push_str(". ");
            }
            text.push_str("A field inspection is required before the Maintenance Supervisor finalizes any fact not established in the recorded SEEFIX evidence.");
        }
    }
    (text.chars().take(1800).collect(), required)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_inspection_requirement_is_sticky() {
        let (draft, required) = reconcile(
            "Field inspection is not required. [field_inspection_required=true]",
            false,
        );
        assert!(required);
        assert!(!draft.contains("not required"));
        assert!(draft.contains("A field inspection is required"));
        assert_eq!(
            reconcile("No field inspection is required.", false),
            ("No field inspection is required".to_owned(), false)
        );
    }
}
