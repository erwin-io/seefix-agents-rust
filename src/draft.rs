use crate::{
    model_json,
    ollama::ChatRequest,
    report_engine::{EngineState, Result},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::Row;
use std::collections::HashSet;
use uuid::Uuid;

const VERSION: &str = "maintenance-request-v2-maintenance-office";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Draft {
    required_service: String,
    required_capability: String,
    scope_of_work: String,
    safety_requirements: Option<String>,
    estimated_manpower_min: i32,
    estimated_manpower_max: i32,
    estimated_duration_days_min: f64,
    estimated_duration_days_max: f64,
    #[serde(default)]
    additional_preliminary_materials: Vec<String>,
}

impl Draft {
    fn valid(&self) -> bool {
        let length = |text: &str, min, max| (min..=max).contains(&text.chars().count());
        length(&self.required_service, 5, 700)
            && length(&self.required_capability, 5, 700)
            && length(&self.scope_of_work, 10, 1800)
            && self
                .safety_requirements
                .as_ref()
                .is_none_or(|s| length(s, 0, 1200))
            && (1..=100).contains(&self.estimated_manpower_min)
            && (self.estimated_manpower_min..=100).contains(&self.estimated_manpower_max)
            && self.estimated_duration_days_min > 0.0
            && (self.estimated_duration_days_min..=365.0)
                .contains(&self.estimated_duration_days_max)
            && self.additional_preliminary_materials.len() <= 8
    }
}

fn items(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn keys(row: &Value, fields: &[(&str, &str)]) -> Value {
    Value::Object(
        fields
            .iter()
            .map(|(output, input)| ((*output).to_owned(), row[*input].clone()))
            .collect(),
    )
}

pub async fn generate(
    engine: &EngineState,
    report: Uuid,
    result: &Value,
    knowledge: &Value,
    job: Option<(Uuid, i32)>,
) -> Result<Value> {
    let a = &result["assessment"];
    let policy = &result["policy"];
    let category = a["category"]
        .as_str()
        .ok_or("A completed Facility Issue assessment is required.")?;
    let reference = &knowledge["category"];
    let duration = if knowledge["duration"].is_null() {
        Value::Null
    } else {
        keys(
            &knowledge["duration"],
            &[
                ("sample_count", "SampleCount"),
                ("median_hours", "MedianHours"),
                ("average_hours", "AverageHours"),
            ],
        )
    };
    let crew = if knowledge["crew"].is_null() {
        Value::Null
    } else {
        keys(
            &knowledge["crew"],
            &[
                ("sample_count", "SampleCount"),
                ("median_actual_crew_size", "MedianCrew"),
                ("average_actual_crew_size", "AverageCrew"),
            ],
        )
    };
    let skills: Vec<_> = items(&knowledge["skills"])
        .take(12)
        .map(|row| {
            keys(
                row,
                &[
                    ("skill_id", "SkillId"),
                    ("skill_name", "SkillName"),
                    ("minimum_proficiency_level", "MinimumProficiencyLevel"),
                    ("is_required", "IsRequired"),
                    ("is_lead_skill", "IsLeadSkill"),
                    ("notes", "Notes"),
                ],
            )
        })
        .collect();
    let materials: Vec<_> = items(&knowledge["materials"])
        .take(12)
        .map(|row| {
            keys(
                row,
                &[
                    ("material_id", "MaterialId"),
                    ("name", "Name"),
                    ("unit", "Unit"),
                    ("default_qty_min", "DefaultQtyMin"),
                    ("default_qty_max", "DefaultQtyMax"),
                    ("is_common", "IsCommon"),
                    ("notes", "Notes"),
                ],
            )
        })
        .collect();
    let historical: Vec<_> = items(&knowledge["historical_materials"])
        .map(|row| {
            keys(
                row,
                &[
                    ("material_name", "MaterialName"),
                    ("unit", "Unit"),
                    ("use_count", "UseCount"),
                    ("average_quantity", "AverageQuantity"),
                    ("median_quantity", "MedianQuantity"),
                ],
            )
        })
        .collect();
    let category_reference = keys(
        reference,
        &[
            ("id", "Id"),
            ("code", "Code"),
            ("name", "Name"),
            ("description", "Description"),
            ("default_urgency", "DefaultUrgency"),
            ("urgency_guidance", "UrgencyGuidance"),
            ("default_min_hours", "DefaultMinHours"),
            ("default_max_hours", "DefaultMaxHours"),
            ("default_required_service", "DefaultRequiredService"),
            ("default_required_capability", "DefaultRequiredCapability"),
            ("safety_guidance", "SafetyGuidance"),
            ("preferred_trade", "PreferredTrade"),
            ("requires_maintenance_review", "RequiresMaintenanceReview"),
        ],
    );
    let bounded = json!({
        "assessment":{"category":category,"summary":a["summary"],"observedEvidence":a["observed_evidence"],"riskFlags":a["risk_flags"],
            "estimatedMinHours":a["estimated_min_hours"],"estimatedMaxHours":a["estimated_max_hours"],"effectiveUrgency":policy["effective_urgency"]},
        "categoryReference":category_reference,"requiredSkills":skills,"categoryMaterials":materials,
        "historicalDuration":duration,"historicalManpower":crew,"historicalMaterials":historical.iter().take(10).collect::<Vec<_>>(),
        "recurrenceCount":knowledge["recurrence_count"],"verificationCount":knowledge["verification_count"]
    });
    let prompt = format!("Prepare a concise preliminary Maintenance Request draft from this bounded SEEFIX context.\nDo not change category/urgency, do not decide INTERNAL versus PROCUREMENT routing, and do not make worker/team/provider decisions.\n\n{}", serde_json::to_string_pretty(&bounded)?);
    let response = engine.ollama.corrective_chat(ChatRequest {
        messages:json!([{"role":"system","content":include_str!("../sql/draft_system.txt")},{"role":"user","content":prompt}]),
        schema:serde_json::from_str(include_str!("../sql/draft_schema.json"))?,
        context:engine.context,tokens:engine.tokens,keep_alive:&engine.keep_alive,
    }, |raw| model_json::parse::<Draft>(raw).filter(Draft::valid)).await;
    let model_id = response.as_ref().ok().map(|_| engine.ollama.model.as_str());
    let guidance = reference["SafetyGuidance"]
        .as_str()
        .filter(|s| !s.is_empty());
    let mut draft = response.unwrap_or_else(|_| fallback(a, category, reference, &duration, &crew));
    if draft
        .safety_requirements
        .as_deref()
        .is_none_or(str::is_empty)
    {
        draft.safety_requirements = guidance.map(str::to_owned);
    }
    let mut notes = Vec::new();
    let names: Vec<_> = materials
        .iter()
        .filter_map(|value| value["name"].as_str())
        .collect();
    if !names.is_empty() {
        notes.push(format!("Category references: {}.", names.join(", ")));
    }
    if !draft.additional_preliminary_materials.is_empty() {
        notes.push(format!(
            "Additional cautious Agent suggestions: {}.",
            draft.additional_preliminary_materials.join(", ")
        ));
    }
    notes.push("Final material specification and quantity remain subject to qualified field inspection and Maintenance Office/Procurement confirmation.".to_owned());
    let extras = &draft.additional_preliminary_materials;
    let mut payload = serde_json::to_value(&draft)?;
    payload["category"] = json!(category);
    payload["urgency"] = policy["effective_urgency"].clone();
    payload["min_hours"] = a["estimated_min_hours"].clone();
    payload["max_hours"] = a["estimated_max_hours"].clone();
    payload["material_notes"] = json!(notes.join(" "));
    payload["prompt_version"] = json!(VERSION);
    payload["model_id"] = json!(model_id);
    payload["recommendation"] = json!({
        "generationMode":if model_id.is_some() {"qwen"} else {"deterministic_fallback"},
        "sourceAssessmentPromptVersion":result["prompt_version"],"maintenanceRequestPromptVersion":VERSION,
        "rawUrgency":policy["raw_urgency"],"effectiveUrgency":policy["effective_urgency"],
        "policyReason":policy["reason"],"visibleEvidence":a["observed_evidence"],"riskFlags":a["risk_flags"]
    });
    payload["knowledge"] = json!({
        "policyVersion":policy["policy_version"],
        "categoryReference": keys(reference,&[("id","Id"),("code","Code"),("name","Name"),("defaultUrgency","DefaultUrgency"),
            ("defaultMinHours","DefaultMinHours"),("defaultMaxHours","DefaultMaxHours"),("preferredTrade","PreferredTrade")]),
        "recurrenceCount":knowledge["recurrence_count"],"verificationCount":knowledge["verification_count"],
        "historicalDuration":duration,"historicalManpower":crew,"skills":skills,"materials":materials,"historicalMaterials":historical
    });
    let mut tx = engine.db.begin().await?;
    let current: Option<String> =
        sqlx::query_scalar(r#"SELECT "Status" FROM "dbo"."Reports" WHERE "Id"=$1 FOR UPDATE"#)
            .bind(report)
            .fetch_optional(&mut *tx)
            .await?;
    if current.as_deref() != Some("PENDING_REVIEW") {
        return Err("Maintenance Request DRAFT is not allowed for this report state.".into());
    }
    if let Some((id, attempt)) = job {
        let current: Option<i32> = sqlx::query_scalar(
            r#"SELECT "AttemptCount" FROM "dbo"."MaintenanceRequestDraftJobs"
          WHERE "Id"=$1 AND "ReportId"=$2 AND "Status"='PROCESSING' FOR UPDATE"#,
        )
        .bind(id)
        .bind(report)
        .fetch_optional(&mut *tx)
        .await?;
        if current != Some(attempt) {
            return Err("Maintenance Request DRAFT job is no longer current.".into());
        }
        let review: bool = sqlx::query_scalar(r#"SELECT EXISTS(SELECT 1 FROM "dbo"."MaintenanceReviews" WHERE "ReportId"=$1 AND "Status"<>'CANCELLED')"#)
            .bind(report).fetch_one(&mut *tx).await?;
        if review {
            return Err("Maintenance Review has already been recorded.".into());
        }
    }
    let saved = sqlx::query(include_str!("../sql/draft_save.sql"))
        .bind(report)
        .bind(&payload)
        .fetch_optional(&mut *tx)
        .await?;
    let Some(saved) = saved else {
        let existing = sqlx::query(r#"SELECT "Id","RequestNo","Status" FROM "dbo"."MaintenanceRequests" WHERE "ReportId"=$1"#)
            .bind(report).fetch_one(&mut *tx).await?;
        return Ok(saved_json(&existing, false)?);
    };
    let id: Uuid = saved.try_get("Id")?;
    for table in ["MaintenanceRequestSkills", "MaintenanceRequestMaterials"] {
        sqlx::query(&format!(r#"DELETE FROM "dbo"."{table}" WHERE "MaintenanceRequestId"=$1 AND "Source" IN ('CATEGORY_REFERENCE','AGENT','HISTORICAL')"#))
            .bind(id).execute(&mut *tx).await?;
    }
    for skill in items(&knowledge["skills"]) {
        sqlx::query(r#"INSERT INTO "dbo"."MaintenanceRequestSkills" ("MaintenanceRequestId","SkillId","SkillName","MinimumProficiencyLevel","IsRequired","IsLeadSkill","Source","Notes")
            VALUES ($1,($2::jsonb->>'SkillId')::uuid,$2->>'SkillName',($2->>'MinimumProficiencyLevel')::integer,
                  ($2->>'IsRequired')::boolean,($2->>'IsLeadSkill')::boolean,'CATEGORY_REFERENCE',$2->>'Notes')
            ON CONFLICT ("MaintenanceRequestId","SkillName") DO NOTHING"#)
            .bind(id).bind(skill).execute(&mut *tx).await?;
    }
    let mut names = HashSet::new();
    for material in items(&knowledge["materials"]) {
        if let Some(name) = material["Name"].as_str() {
            names.insert(name.trim().to_lowercase());
        }
        sqlx::query(r#"INSERT INTO "dbo"."MaintenanceRequestMaterials" ("MaintenanceRequestId","MaterialId","MaterialName","Unit","QuantityMin","QuantityMax","IsPreliminary","Source","Notes")
            VALUES ($1,($2::jsonb->>'MaterialId')::uuid,$2->>'Name',$2->>'Unit',($2->>'DefaultQtyMin')::numeric,($2->>'DefaultQtyMax')::numeric,true,'CATEGORY_REFERENCE',$2->>'Notes')"#)
            .bind(id).bind(material).execute(&mut *tx).await?;
    }
    for material in &historical {
        let name = material["material_name"].as_str().unwrap_or_default();
        if name.trim().is_empty() || !names.insert(name.trim().to_lowercase()) {
            continue;
        }
        let quantity = |key: &str| {
            if material[key].is_null() {
                "None".to_owned()
            } else {
                material[key].to_string()
            }
        };
        let note = format!("Historical completed-work reference: {} use(s); average quantity={}; median quantity={}. Preliminary only; final specification/quantity requires field confirmation.",
            material["use_count"],quantity("average_quantity"),quantity("median_quantity"));
        sqlx::query(r#"INSERT INTO "dbo"."MaintenanceRequestMaterials" ("MaintenanceRequestId","MaterialName","Unit","IsPreliminary","Source","Notes")
            VALUES ($1,$2,$3,true,'HISTORICAL',$4)"#).bind(id).bind(name).bind(material["unit"].as_str()).bind(note).execute(&mut *tx).await?;
    }
    for name in extras {
        let name: String = name.trim().chars().take(200).collect();
        if name.is_empty() || !names.insert(name.to_lowercase()) {
            continue;
        }
        sqlx::query(r#"INSERT INTO "dbo"."MaintenanceRequestMaterials" ("MaintenanceRequestId","MaterialName","IsPreliminary","Source","Notes")
            VALUES ($1,$2,true,'AGENT','Cautious Agent suggestion only; final specification and quantity require qualified field confirmation.')"#)
            .bind(id).bind(name).execute(&mut *tx).await?;
    }
    sqlx::query(r#"INSERT INTO "dbo"."OutboxEvents" ("AggregateType","AggregateId","Transport","ChannelName","EventName","Payload","DeduplicationKey")
        VALUES ('MAINTENANCE_REQUEST',$1,'PUSHER',$2,'maintenance_request.draft_ready',$3,$4)
        ON CONFLICT ("DeduplicationKey") WHERE "DeduplicationKey" IS NOT NULL DO NOTHING"#)
        .bind(id).bind(format!("report-{report}"))
        .bind(json!({"maintenanceRequestId":id.to_string(),"reportId":report.to_string(),"status":"DRAFT"}))
        .bind(format!("maintenance_request:{id}:draft_ready:{VERSION}")).execute(&mut *tx).await?;
    if let Some((job, attempt)) = job {
        sqlx::query(r#"UPDATE "dbo"."MaintenanceRequestDraftJobs" SET "Status"='COMPLETED',"FinishedAt"=now(),"LastError"=NULL WHERE "Id"=$1 AND "AttemptCount"=$2"#)
            .bind(job).bind(attempt).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(saved_json(&saved, true)?)
}

fn saved_json(
    row: &sqlx::postgres::PgRow,
    updated: bool,
) -> std::result::Result<Value, sqlx::Error> {
    Ok(
        json!({"maintenanceRequestId":row.try_get::<Uuid,_>("Id")?.to_string(),
        "requestNo":row.try_get::<String,_>("RequestNo")?,"status":row.try_get::<String,_>("Status")?,"updated":updated}),
    )
}

fn fallback(a: &Value, category: &str, reference: &Value, duration: &Value, crew: &Value) -> Draft {
    let category = category.to_lowercase();
    let text = |field: &str| {
        reference[field]
            .as_str()
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    let mut safety =
        vec!["Use qualified personnel and verify field conditions before corrective work."];
    let flags = &a["risk_flags"];
    if flags["electrical_exposure"] == true || flags["fire_or_smoke_indicator"] == true {
        safety.push("Isolate electrical/fire hazards using approved site procedures before contact or repair.");
    }
    for (flag, instruction) in [
        ("structural_instability_indicator","Restrict access and obtain qualified structural assessment before work that could affect stability."),
        ("active_flooding","Control water source and prevent electrical contact with wet areas before repair."),
        ("blocked_access_or_exit","Maintain safe access/egress and establish temporary controls while correcting the obstruction."),
    ] { if flags[flag] == true { safety.push(instruction); } }
    let (min_crew, max_crew) = crew["median_actual_crew_size"]
        .as_f64()
        .map_or((1, 2), |value| {
            let median = (value.round_ties_even() as i32).clamp(1, i32::MAX - 1);
            ((median - 1).max(1), median + 1)
        });
    let hours_min = (a["estimated_min_hours"].as_f64().unwrap_or(2.0) / 8.0).max(0.25);
    let hours_max = a["estimated_max_hours"].as_f64().unwrap_or(2.0) / 8.0;
    let historical = duration["median_hours"]
        .as_f64()
        .filter(|_| duration["sample_count"].as_i64().unwrap_or_default() >= 2)
        .map(|hours| (hours / 8.0).max(0.25));
    let (min, max) = historical.map_or((hours_min, hours_max.max(hours_min)), |days| {
        (hours_min.min(days), hours_max.max(days))
    });
    Draft {
        required_service: text("DefaultRequiredService").unwrap_or_else(||format!("Inspection and corrective maintenance for the reported {category} condition.")),
        required_capability: text("DefaultRequiredCapability").unwrap_or_else(||format!("Qualified facility maintenance capability appropriate for {category}, including safe inspection and corrective work.")),
        scope_of_work:format!("Inspect and verify the reported visible condition: {} Make the area safe as required, perform corrective maintenance within the Maintenance Office-reviewed scope, and document the completed work and materials actually used.",a["summary"].as_str().unwrap_or_default()),
        safety_requirements:Some(text("SafetyGuidance").unwrap_or_else(||safety.join(" "))),
        estimated_manpower_min:min_crew,estimated_manpower_max:max_crew,
        estimated_duration_days_min:(min*100.0).round_ties_even()/100.0,
        estimated_duration_days_max:(max*100.0).round_ties_even()/100.0,
        additional_preliminary_materials:vec![],
    }
}
