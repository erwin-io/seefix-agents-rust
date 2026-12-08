use crate::{
    inspection,
    report_engine::{EngineState, Result},
};
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::Row;
use std::collections::HashSet;
use uuid::Uuid;

const VERSION: &str = "maintenance-request-v6-multi-trade-inspection";

#[derive(Serialize)]
struct Draft {
    required_service: String,
    required_capability: String,
    scope_of_work: String,
    safety_requirements: Option<String>,
    estimated_manpower_min: Option<i32>,
    estimated_manpower_max: Option<i32>,
    estimated_duration_days_min: Option<f64>,
    estimated_duration_days_max: Option<f64>,
    additional_preliminary_materials: Vec<String>,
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
    // The image model has already supplied the observations. Build the
    // draft from those findings instead of asking a text-only model to
    // reinterpret the scene and invent additional repairs or estimates.
    let planning = crate::report_planning::plan(a, knowledge);
    let mut draft = grounded_draft(a, category, reference, &planning);
    if let Some(unmapped) = knowledge["unmapped_categories"].as_array().filter(|v| !v.is_empty()) {
        let names = unmapped.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ");
        draft.required_capability = format!("Verified skill mapping required for: {names}. Qualified inspection and human authorization required before repair.");
    }
    let model_id = result["model_id"].as_str();
    eprintln!("SEEFIX report draft report_id={report} generation_mode=defect_grounded");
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
    notes.push(planning.note().to_owned());
    notes.push("Final material specification and quantity remain subject to qualified field inspection and Maintenance Office/Procurement confirmation.".to_owned());
    let extras = &draft.additional_preliminary_materials;
    let mut payload = serde_json::to_value(&draft)?;
    payload["category"] = json!(category);
    payload["urgency"] = policy["effective_urgency"].clone();
    payload["min_hours"] = json!(planning.labor_min);
    payload["max_hours"] = json!(planning.labor_max);
    payload["material_notes"] = json!(notes.join(" "));
    payload["prompt_version"] = json!(VERSION);
    payload["model_id"] = json!(model_id);
    payload["recommendation"] = json!({
        "generationMode":"defect_grounded","sourceModelId":model_id,
        "sourceAssessmentPromptVersion":result["prompt_version"],"maintenanceRequestPromptVersion":VERSION,
        "rawUrgency":policy["raw_urgency"],"effectiveUrgency":policy["effective_urgency"],
        "policyReason":policy["reason"],"routineCandidate":a["routine_candidate"],"visibleEvidence":defect_observations(a),"defectFindings":a["defect_findings"],"riskFlags":a["risk_flags"],"riskVerification":a["risk_verification"],
        "laborEstimateBasis":planning.labor_basis,
        "manpowerEstimateBasis":planning.crew_basis,
        "durationEstimateBasis":planning.duration_basis,
        "planningEstimate":planning,
        "inspectionOnly":planning.inspection_only,
        "requiredCategories":knowledge["required_categories"],"unmappedCategories":knowledge["unmapped_categories"]
    });
    payload["knowledge"] = json!({
        "policyVersion":policy["policy_version"],
        "categoryReference": keys(reference,&[("id","Id"),("code","Code"),("name","Name"),("defaultUrgency","DefaultUrgency"),
            ("defaultMinHours","DefaultMinHours"),("defaultMaxHours","DefaultMaxHours"),("preferredTrade","PreferredTrade")]),
        "recurrenceCount":knowledge["recurrence_count"],"verificationCount":knowledge["verification_count"],
        "historicalDuration":duration,"historicalManpower":crew,"historicalLabor":knowledge["labor"],"skills":skills,"materials":materials,"historicalMaterials":historical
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

/// AI-derived findings are used as inspection targets, never as authorization
/// for repair of every item in the photograph. Older persisted assessments
/// may have free-text evidence; retain only defect-like observations and ask
/// staff to confirm them before corrective work.
fn defect_observations(a: &Value) -> Vec<String> {
    let mut facts = Vec::new();
    if let Some(findings) = a["defect_findings"].as_array() {
        for finding in findings {
            if let (Some(part), Some(condition)) =
                (finding["component"].as_str(), finding["condition"].as_str())
            {
                if inspection::describes_defect(condition) {
                    facts.push(format!(
                        "{}: {}",
                        part.trim(),
                        condition.trim().trim_end_matches('.')
                    ));
                }
            }
        }
    } else {
        for observation in items(&a["observed_evidence"]).filter_map(Value::as_str) {
            if inspection::describes_defect(observation) {
                facts.push(observation.trim().trim_end_matches('.').to_owned());
            }
        }
    }
    let mut seen = HashSet::new();
    facts.retain(|fact| !fact.is_empty() && seen.insert(fact.to_lowercase()));
    facts.truncate(4);
    facts
}

fn grounded_draft(
    a: &Value,
    category: &str,
    reference: &Value,
    planning: &crate::report_planning::Planning,
) -> Draft {
    let text = |field: &str| {
        reference[field]
            .as_str()
            .filter(|value| !value.trim().is_empty())
            .map(str::to_owned)
    };
    let facts = defect_observations(a);
    let primary = facts.first().map(String::as_str);
    let mut safety = vec!["Maintenance Office must confirm the defect and establish appropriate safety controls before corrective work."];
    let flags = &a["risk_flags"];
    if a["field_safety_review_required"] == true {
        safety.push("Prompt qualified field safety review; restrict use of potentially affected supports as appropriate until verified. The maintenance urgency is not a safety clearance.");
    }
    if flags["immediate_danger"] == true {
        safety.push("Restrict access to the affected area promptly and arrange qualified inspection; follow campus emergency procedures if necessary.");
    }
    if flags["electrical_exposure"] == true || flags["fire_or_smoke_indicator"] == true {
        safety.push("Isolate electrical or fire hazards using approved site procedures; only qualified personnel may perform the work.");
    }
    if flags["structural_instability_indicator"] == true {
        safety.push("Restrict access and obtain qualified structural assessment of affected supports before repair or reopening.");
    }
    if flags["active_flooding"] == true {
        safety.push("Control the water hazard and prevent electrical contact with wet areas using approved site procedures.");
    }
    if flags["blocked_access_or_exit"] == true {
        safety.push(
            "Provide safe alternate access and egress and verify the route before reopening.",
        );
    }
    if flags["public_access_exposure"] == true {
        safety.push(
            "Protect pedestrians from the affected area during inspection and corrective work.",
        );
    }
    let mut safety = safety.join(" ");
    if let Some(guidance) = text("SafetyGuidance") {
        if safety.chars().count() + guidance.chars().count() < 1100 {
            safety.push_str(" Category guidance: ");
            safety.push_str(&guidance);
        }
    }
    let bounded_routine = planning.crew_basis == "bounded_routine_poc_allowance";
    let mut scope = if bounded_routine {
        let task = if category == "Sanitation and Environmental" {
            "Clean ordinary non-hazardous surface dirt or collect ordinary litter in the reported area."
        } else {
            "Inspect the reported loose or missing non-load-bearing furniture handle, knob, screw or fastener and adjust or replace only that small fitting if safe."
        };
        format!("{task} Visible findings: {}. Stop and request review if the actual condition, scope, resources or safety needs differ.", facts.join("; "))
    } else if planning.inspection_only && !facts.is_empty() {
        format!("Qualified inspection only: {}. Establish actual defect scope, required trades, site safety and repair authorization. Do not perform corrective work under this inspection allowance. Document findings for Maintenance Office review.", facts.join("; "))
    } else if facts.is_empty() {
        "Inspect the reported facility concern and establish a verified defect scope before proposing repair. No specific component is confirmed for repair by the available observations.".to_owned()
    } else {
        format!("Inspect and confirm these reported visible defects: {}. Determine the extent and affected components on site, then perform only Maintenance Office-approved corrective work. Do not include surrounding intact items. Document actual work and verify the condition before closure.", facts.join("; "))
    };
    scope.push_str(" ");
    scope.push_str(planning.note());
    Draft {
        required_service: if bounded_routine { text("DefaultRequiredService").expect("routine category service is required") } else if planning.inspection_only { primary.map(|fact|format!("Qualified inspection only — {fact}.")).unwrap_or_else(||format!("Qualified inspection of reported {category} concern; confirm corrective scope.")) } else { primary.map(|fact|format!("Inspection and corrective maintenance of reported defect — {fact}.")).unwrap_or_else(||format!("Qualified inspection of reported {category} concern; confirm corrective scope.")) },
        required_capability: if planning.inspection_only { format!("Qualified inspection for {category}; Maintenance Office must verify all affected trades before repair.") } else { text("DefaultRequiredCapability").unwrap_or_else(||format!("Qualified maintenance capability for {category}, including inspection and authorized corrective work.")) },
        scope_of_work: scope,
        safety_requirements: Some(safety),
        estimated_manpower_min: Some(planning.crew_min),
        estimated_manpower_max: Some(planning.crew_max),
        estimated_duration_days_min: planning.duration_min,
        estimated_duration_days_max: planning.duration_max,
        additional_preliminary_materials: vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s07_routine_draft_matches_s06_contract() {
        let flags=serde_json::json!({"immediate_danger":false,"electrical_exposure":false,"fire_or_smoke_indicator":false,"structural_instability_indicator":false,"active_flooding":false,"blocked_access_or_exit":false,"public_access_exposure":false});
        let reference=json!({"Name":"Sanitation and Environmental","RequiresMaintenanceReview":false,"DefaultUrgency":"Medium","DefaultRequiredService":"Routine cleaning","DefaultRequiredCapability":"General cleaning"});
        let mut result=json!({"scope_validation":{"decision":"Facility Issue"},"assessment":{
            "category":"Sanitation and Environmental","recommended_urgency":"Medium","analysis_certainty":"High","needs_review":true,
            "field_safety_review_required":false,"risk_flags":flags,"defect_findings":[{"component":"desk surface","condition":"ordinary dust","risk_flags":flags}],
            "risk_verification":{"status":"evidence_normalized","partial_evidence":false,"scope_conflict_corrected":false,"unsupported_claims":[]},"urgency_reasons":[]
        }});
        crate::inspection::apply_policy(&mut result,&reference,&crate::scoring::Context::default()).unwrap();
        let a=&result["assessment"];
        let planning=crate::report_planning::plan(a,&json!({"category":reference}));
        let draft=grounded_draft(a,"Sanitation and Environmental",&reference,&planning);
        assert_eq!(a["needs_review"],false);
        assert_eq!(draft.required_service,"Routine cleaning");
        assert_eq!(draft.required_capability,"General cleaning");
        assert_eq!((draft.estimated_manpower_min,draft.estimated_manpower_max),(Some(1),Some(1)));
        assert_eq!((planning.labor_min,planning.labor_max),(0.25,1.0));
        assert!(draft.scope_of_work.contains("ordinary dust") && draft.scope_of_work.contains("Stop and request review"));
    }

    #[test]
    fn stair_anchorage_draft_only_repairs_verified_damage_and_has_inspection_allowance() {
        let a = json!({
            "category":"Structural and Surface Damage","recommended_urgency":"High","analysis_certainty":"Medium",
            "risk_flags":{"structural_instability_indicator":true,"public_access_exposure":true},
            "summary":"Concrete damage, blue tank visible and wire fence.",
            "observed_evidence":["Concrete at stair railing post is cracked.","Blue pipe visible."],
            "defect_findings":[{"component":"concrete at stair railing post base","condition":"cracked and separated"}]
        });
        let reference = json!({"DefaultMinHours":1.0,"DefaultMaxHours":1.0,"SafetyGuidance":"Do not certify engineering compliance."});
        let planning = crate::report_planning::plan(
            &a,
            &json!({"category":reference,"crew":{"SampleCount":8,"MedianCrew":4,"AverageCrew":4}}),
        );
        let draft = grounded_draft(&a, "Structural and Surface Damage", &reference, &planning);
        assert!(draft.required_service.contains("railing post base"));
        assert!(draft.scope_of_work.contains("cracked and separated"));
        assert!(!draft.scope_of_work.contains("pipe"));
        assert!(!draft.scope_of_work.contains("tank"));
        assert!(!draft.scope_of_work.contains("fence"));
        assert!(draft
            .safety_requirements
            .unwrap()
            .contains("qualified structural assessment"));
        assert_eq!(draft.estimated_manpower_min, Some(2));
        assert_eq!(draft.estimated_manpower_max, Some(3));
        assert_eq!(draft.estimated_duration_days_min, None);
        assert!(draft
            .scope_of_work
            .contains("initial inspection/coordination planning allowance"));
        assert_eq!((planning.labor_min, planning.labor_max), (4.0, 8.0));
    }

    #[test]
    fn old_assessment_draft_ignores_incidental_objects_and_invented_hours() {
        let a = json!({"category":"Structural and Surface Damage","recommended_urgency":"Medium","analysis_certainty":"Medium",
            "observed_evidence":["Chipped concrete at stair edge.","Blue cylindrical pipe visible.","Metal fencing visible."],
            "estimated_min_hours":1.0,"estimated_max_hours":1.0,"risk_flags":{}});
        let planning = crate::report_planning::plan(&a, &Value::Null);
        let draft = grounded_draft(&a, "Structural and Surface Damage", &Value::Null, &planning);
        assert!(draft.scope_of_work.contains("Chipped concrete"));
        assert!(!draft.scope_of_work.contains("pipe"));
        assert!(!draft.scope_of_work.contains("fencing"));
        assert_eq!(draft.estimated_manpower_min, Some(1));
        assert_eq!((planning.labor_min, planning.labor_max), (2.0, 4.0));
    }
}
