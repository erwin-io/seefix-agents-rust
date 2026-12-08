//! Advisory scheduling estimates for reporter assessments and MR drafts.
//! No photograph or historical statistic establishes safe staffing or repair scope.
use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Serialize, PartialEq)]
pub(crate) struct Planning {
    pub labor_min: f64,
    pub labor_max: f64,
    pub crew_min: i32,
    pub crew_max: i32,
    pub duration_min: Option<f64>,
    pub duration_max: Option<f64>,
    pub labor_basis: &'static str,
    pub crew_basis: &'static str,
    pub duration_basis: &'static str,
    pub inspection_only: bool,
}
impl Planning {
    pub fn note(&self) -> &'static str {
        if self.crew_basis == "bounded_routine_poc_allowance" {
            "One-person scheduling allowance for the bounded supported routine tasks only; not a measured repair estimate or safe staffing certification. Stop and request review if actual work requires more time, people, equipment or safety controls."
        } else if self.inspection_only {
            "Estimates are an initial inspection/coordination planning allowance only, not a repair estimate, safe staffing minimum, or authorization to enter the hazard area. Confirm actual repair hours, crew, qualifications and schedule after field inspection; do not delay urgent safety response."
        } else {
            "Labor and crew are preliminary category planning references or scheduling allowances, not photo-derived measurements or safe staffing requirements. Maintenance Office must confirm the actual scope, qualifications, crew and schedule after field inspection."
        }
    }
}

fn range(value: &Value, min_key: &str, max_key: &str, limit: f64) -> Option<(f64, f64)> {
    let min = value[min_key].as_f64()?;
    let max = value[max_key].as_f64()?;
    (min >= 0.01 && max >= min && max <= limit).then_some((min, max))
}

pub(crate) fn plan(a: &Value, knowledge: &Value) -> Planning {
    let flags = &a["risk_flags"];
    let inspection_required = a["field_safety_review_required"] == true
        || !matches!(a["recommended_urgency"].as_str(), Some("Low" | "Medium"))
        || !matches!(a["analysis_certainty"].as_str(), Some("Medium" | "High"))
        || a["category"] == "Other or Uncertain"
        || knowledge["unmapped_categories"].as_array().is_some_and(|v| !v.is_empty())
        || a["risk_verification"]["finding_category_conflict"] == true
        || a["risk_verification"]["category_conflict_corrected"] == true
        || (a["needs_review"] == true && a["defect_findings"].as_array().is_some_and(|f| f.len() > 1))
        || [
            "immediate_danger",
            "structural_instability_indicator",
            "electrical_exposure",
            "fire_or_smoke_indicator",
            "active_flooding",
            "blocked_access_or_exit",
        ]
        .iter()
        .any(|flag| flags[*flag] == true);
    // Hazardous or uncertain cases reserve resources for initial qualified
    // inspection/coordination only. These are policy planning placeholders
    // (not empirically measured durations, or minimum/maximum safe crew).
    if inspection_required {
        return Planning {
            labor_min: 4.0,
            labor_max: 8.0,
            crew_min: 2,
            crew_max: 3,
            duration_min: None,
            duration_max: None,
            labor_basis: "initial_inspection_allowance",
            crew_basis: "initial_inspection_allowance",
            duration_basis: "deferred_pending_field_inspection",
            inspection_only: true,
        };
    }
    // Use a bounded per-finding scheduling allowance for supported routine
    // work only. Do not treat it as a measured estimate for larger repairs.
    if a["routine_candidate"] == true && a["needs_review"] == false
        && crate::inspection::routine_task(a, &knowledge["category"]) {
        let count = a["defect_findings"].as_array().map_or(1, Vec::len) as f64;
        return Planning {
            labor_min: 0.25 * count,
            labor_max: count,
            crew_min: 1,
            crew_max: 1,
            duration_min: None,
            duration_max: None,
            labor_basis: "bounded_routine_poc_allowance",
            crew_basis: "bounded_routine_poc_allowance",
            duration_basis: "deferred_pending_actual_work",
            inspection_only: false,
        };
    }
    let labor_history = &knowledge["labor"];
    let reference = &knowledge["category"];
    let history_range = (labor_history["SampleCount"].as_i64().unwrap_or(0) >= 3)
        .then(|| range(labor_history, "LowerLaborHours", "UpperLaborHours", 1440.0))
        .flatten();
    let (labor_min, labor_max, labor_basis) =
        if let Some((min, max)) = range(reference, "DefaultMinHours", "DefaultMaxHours", 1440.0) {
            (min, max, "category_reference_only")
        } else if let Some((min, max)) = history_range {
            (min, max, "category_actual_labor_history")
        } else {
            // No reliable repair baseline: give a routine inspection resource
            // reservation, explicitly not an estimate of unknown repair work.
            return Planning {
                labor_min: 2.0,
                labor_max: 4.0,
                crew_min: 1,
                crew_max: 2,
                duration_min: None,
                duration_max: None,
                labor_basis: "initial_inspection_allowance",
                crew_basis: "initial_inspection_allowance",
                duration_basis: "deferred_pending_field_inspection",
                inspection_only: true,
            };
        };
    let crew = &knowledge["crew"];
    let (crew_min, crew_max, crew_basis) = if crew["SampleCount"].as_i64().unwrap_or(0) >= 2 {
        match (crew["MedianCrew"].as_f64(), crew["AverageCrew"].as_f64()) {
            (Some(m), Some(avg)) if (1.0..=100.0).contains(&m) && (1.0..=100.0).contains(&avg) => (
                m.min(avg).floor() as i32,
                m.max(avg).ceil() as i32,
                "category_completed_work_history",
            ),
            _ => (1, 2, "provisional_crew_scheduling_allowance"),
        }
    } else {
        (1, 2, "provisional_crew_scheduling_allowance")
    };
    let duration = &knowledge["duration"];
    let (duration_min, duration_max) = if duration["SampleCount"].as_i64().unwrap_or(0) >= 2 {
        match (
            duration["MedianHours"].as_f64(),
            duration["AverageHours"].as_f64(),
        ) {
            (Some(m), Some(avg)) if m > 0.0 && avg > 0.0 && m.max(avg) <= 365.0 * 24.0 => (
                Some((m.min(avg) / 24.0 * 100.0).floor().max(1.0) / 100.0),
                Some((m.max(avg) / 24.0 * 100.0).ceil() / 100.0),
            ),
            _ => (None, None),
        }
    } else {
        (None, None)
    };
    Planning {
        labor_min,
        labor_max,
        crew_min,
        crew_max,
        duration_min,
        duration_max,
        labor_basis,
        crew_basis,
        duration_basis: if duration_min.is_some() {
            "category_completed_work_elapsed_history"
        } else {
            "deferred_pending_field_inspection"
        },
        inspection_only: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn routine() -> Value {
        json!({"category":"Structural and Surface Damage","recommended_urgency":"Medium","analysis_certainty":"Medium","risk_flags":{}})
    }
    #[test]
    fn serious_hazard_gets_initial_inspection_not_repair_estimate() {
        let mut a = routine();
        a["recommended_urgency"] = json!("High");
        a["risk_flags"]["structural_instability_indicator"] = json!(true);
        let p = plan(
            &a,
            &json!({"category":{"DefaultMinHours":1,"DefaultMaxHours":1},"crew":{"SampleCount":10,"MedianCrew":4,"AverageCrew":4}}),
        );
        assert_eq!(
            (p.labor_min, p.labor_max, p.crew_min, p.crew_max),
            (4.0, 8.0, 2, 3)
        );
        assert!(p.inspection_only && p.note().contains("not a repair estimate"));
        assert_eq!(p.duration_min, None);
        a["recommended_urgency"] = json!("Critical");
        assert!(plan(&a, &Value::Null).inspection_only);
    }
    #[test]
    fn routine_uses_reference_or_actual_labor_history_never_elapsed_as_labor() {
        let a = routine();
        let p = plan(
            &a,
            &json!({"category":{"DefaultMinHours":3,"DefaultMaxHours":9},"crew":{"SampleCount":5,"MedianCrew":2,"AverageCrew":2.5},"duration":{"SampleCount":5,"MedianHours":48,"AverageHours":72}}),
        );
        assert_eq!(
            (p.labor_min, p.labor_max, p.crew_min, p.crew_max),
            (3.0, 9.0, 2, 3)
        );
        assert_eq!(p.labor_basis, "category_reference_only");
        assert_eq!(p.duration_min, Some(2.0));
        let p = plan(
            &a,
            &json!({"labor":{"SampleCount":4,"LowerLaborHours":2,"UpperLaborHours":7},"duration":{"SampleCount":4,"MedianHours":100,"AverageHours":100}}),
        );
        assert_eq!((p.labor_min, p.labor_max), (2.0, 7.0));
        assert_eq!(p.labor_basis, "category_actual_labor_history");
        assert_eq!(p.crew_basis, "provisional_crew_scheduling_allowance");
    }
    #[test]
    fn unmapped_or_mixed_trades_require_inspection_not_repair_planning() {
        let mut a = routine();
        assert!(plan(&a, &json!({"category":{"DefaultMinHours":1,"DefaultMaxHours":2},"unmapped_categories":["Plumbing and Water Damage"]})).inspection_only);
        a["risk_verification"] = json!({"finding_category_conflict":true});
        assert!(plan(&a, &json!({"category":{"DefaultMinHours":1,"DefaultMaxHours":2}})).inspection_only);
    }
    #[test]
    fn absent_invalid_reference_or_low_confidence_still_has_labeled_reservation() {
        let mut a = routine();
        let p = plan(
            &a,
            &json!({"category":{"DefaultMinHours":9,"DefaultMaxHours":1},"labor":{"SampleCount":1,"LowerLaborHours":1,"UpperLaborHours":1}}),
        );
        assert!(p.inspection_only);
        assert_eq!(
            (p.labor_min, p.labor_max, p.crew_min, p.crew_max),
            (2.0, 4.0, 1, 2)
        );
        a["analysis_certainty"] = json!("Low");
        assert_eq!(plan(&a, &Value::Null).labor_min, 4.0);
    }
}
