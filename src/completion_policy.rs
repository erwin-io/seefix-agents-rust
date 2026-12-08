use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DefectComparison {
    pub id: usize,
    pub outcome: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Model {
    pub visible_issue_improved: bool,
    // Missing in older results: never infer disappearance from improvement alone.
    #[serde(default)]
    pub visible_issue_no_longer_observed: bool,
    pub visible_issue_still_present: bool,
    pub insufficient_completion_image: bool,
    pub additional_visible_concern: bool,
    pub summary: String,
    #[serde(default)]
    pub observed_changes: Vec<String>,
    #[serde(default)]
    pub defect_comparisons: Vec<DefectComparison>,
    #[serde(default)]
    pub limitations: Vec<String>,
    pub needs_maintenance_supervisor_review: bool,
}

const REVIEW: &str =
    "Visual comparison only; final acceptance requires authorized SEEFIX policy or qualified review.";
const LIMITATION: &str = "Images cannot establish hidden repair quality, safety, code compliance, installation quality, or final completion acceptance.";

static REPLACEMENTS: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    [
        (
            r"(?i)\bthe repair is complete\b",
            "the visible repair appears improved",
        ),
        (
            r"(?i)\bthe work is complete\b",
            "the visible work appears improved",
        ),
        (
            r"(?i)\bwork is ready for inspection\b",
            "the visible result is ready for Maintenance Supervisor review",
        ),
        (
            r"(?i)\brepair is ready for inspection\b",
            "the visible result is ready for Maintenance Supervisor review",
        ),
        (
            r"(?i)\bthe repair is in the final stage of completion\b",
            "the visible repair appears substantially improved",
        ),
        (
            r"(?i)\bthe images? (?:are|is) sufficient to confirm the repair\b",
            "the images support a visible before/after comparison",
        ),
        (
            r"(?i)\bconfirm(?:s|ed)? the repair\b",
            "supports the visible repair comparison",
        ),
        (
            r"(?i)\bthe repair has been completed\b",
            "the submitted image shows visible repair work",
        ),
        (
            r"(?i)\bthe work has been completed\b",
            "the submitted image shows visible work",
        ),
        (
            r"(?i)\bclean and safe\b",
            "visibly cleaner; safety cannot be confirmed from images",
        ),
        (
            r"(?i)\bproperly installed\b",
            "appears installed in the submitted image",
        ),
        (
            r"(?i)\bcorrectly installed\b",
            "appears installed in the submitted image",
        ),
        (
            r"(?i)\bis no longer damaged\b",
            "no longer shows the previously visible damage in the submitted image",
        ),
        (
            r"(?i)\bappears safe\b",
            "appears visually improved; safety cannot be confirmed from images",
        ),
    ]
    .into_iter()
    .map(|(pattern, text)| (Regex::new(pattern).unwrap(), text))
    .collect()
});

fn normalize(value: &str) -> String {
    let mut text = value.split_whitespace().collect::<Vec<_>>().join(" ");
    for (pattern, replacement) in &*REPLACEMENTS {
        text = pattern.replace_all(&text, *replacement).into_owned();
    }
    text.trim().to_owned()
}

impl Model {
    pub fn valid(&self) -> bool {
        (5..=500).contains(&self.summary.chars().count())
            && self.observed_changes.len() <= 8
            && self.limitations.len() <= 8
            && self.defect_comparisons.len() <= 4
    }

    pub fn enforce_human_authority(mut self) -> Self {
        let normalized = normalize(&self.summary);
        let body = normalized.replace(REVIEW, "");
        let (body, mut incomplete) =
            crate::model_json::complete_prefix(&body, 500 - REVIEW.chars().count() - 1);
        self.summary = if body.is_empty() {
            incomplete = true;
            format!("The visual narrative is incomplete. {REVIEW}")
        } else {
            format!("{body} {REVIEW}")
        };
        self.observed_changes = self
            .observed_changes
            .into_iter()
            .filter(|item| !item.trim().is_empty())
            .filter_map(|item| {
                let normalized = normalize(&item);
                if crate::model_json::dangling_end(&normalized)
                    || normalized.ends_with("...") || normalized.ends_with('…')
                    || normalized.chars().count() > 300 {
                    incomplete = true;
                    return None;
                }
                Some(normalized)
            })
            .take(8)
            .collect();
        self.limitations = self
            .limitations
            .into_iter()
            .filter(|item| !item.trim().is_empty())
            .map(|item| item.split_whitespace().collect::<Vec<_>>().join(" "))
            .collect();
        if !self
            .limitations
            .iter()
            .any(|item| item.to_lowercase().contains("final completion"))
        {
            self.limitations.truncate(7);
            self.limitations.push(LIMITATION.to_owned());
        }
        if incomplete {
            // A damaged narrative cannot establish full disappearance. Keep the
            // original positive/negative observations but require independent review.
            self.insufficient_completion_image = true;
            self.visible_issue_no_longer_observed = false;
            self.limitations.truncate(6);
            self.limitations.retain(|item| item != LIMITATION);
            self.limitations.push("The model narrative was incomplete; independently compare the original before and after photographs.".to_owned());
            self.limitations.push(LIMITATION.to_owned());
        }
        // Inconsistent or incomplete evidence cannot be an affirmative disappearance observation.
        if !self.visible_issue_improved || self.visible_issue_still_present || self.insufficient_completion_image || self.additional_visible_concern {
            self.visible_issue_no_longer_observed = false;
        }
        self.needs_maintenance_supervisor_review = true;
        self
    }

    /// An aggregate improvement cannot establish that every original defect
    /// disappeared. The original IDs are assigned by Rust, not the model.
    pub fn enforce_defect_coverage(mut self, count: usize, reused_before: bool) -> Self {
        let covered = count > 0 && self.defect_comparisons.len() == count
            && (1..=count).all(|id| self.defect_comparisons.iter().filter(|d| d.id == id).count() == 1)
            && self.defect_comparisons.iter().all(|d| matches!(d.outcome.as_str(), "not_visible" | "improved" | "remains" | "unverifiable"));
        if covered {
            if self.defect_comparisons.iter().any(|d| d.outcome == "remains") {
                self.visible_issue_still_present = true;
            }
            if self.defect_comparisons.iter().any(|d| d.outcome == "improved" || d.outcome == "remains") {
                self.visible_issue_no_longer_observed = false;
            }
        }
        if !covered || reused_before || self.defect_comparisons.iter().any(|d| d.outcome == "unverifiable") {
            self.insufficient_completion_image = true;
            self.visible_issue_no_longer_observed = false;
            self.limitations.truncate(6);
            self.limitations.push(if reused_before {
                "An original image was reused as completion evidence; a new comparable view is required."
            } else {
                "Not every recorded original defect has a distinct, verifiable completion comparison."
            }.to_owned());
            self.limitations.push(LIMITATION.to_owned());
        }
        self.needs_maintenance_supervisor_review = true;
        self
    }

    pub fn visual_result(&self) -> &'static str {
        if self.insufficient_completion_image {
            "INSUFFICIENT_IMAGE"
        } else if self.visible_issue_still_present {
            "ISSUE_STILL_VISIBLE"
        } else if self.additional_visible_concern {
            "ADDITIONAL_CONCERN"
        } else if self.visible_issue_improved {
            "VISIBLE_IMPROVEMENT"
        } else {
            "SUPERVISOR_REVIEW_REQUIRED"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipped_completion_narrative_cannot_authorize_disappearance() {
        let model = Model {
            visible_issue_improved: true,
            visible_issue_no_longer_observed: true,
            visible_issue_still_present: false,
            insufficient_completion_image: false,
            additional_visible_concern: false,
            summary: "The wall surface appears improved. The area is covered, and the exposed.".into(),
            observed_changes: vec!["The original defect appears improved".into(),
                "The original defect with a visible".into()],
            limitations: vec![],
            defect_comparisons: vec![],
            needs_maintenance_supervisor_review: false,
        }.enforce_human_authority();
        assert_eq!(model.visual_result(), "INSUFFICIENT_IMAGE");
        assert!(model.needs_maintenance_supervisor_review);
        assert!(!model.visible_issue_no_longer_observed);
        assert!(model.visible_issue_improved);
        assert_eq!(model.summary, format!("The wall surface appears improved. {REVIEW}"));
        assert_eq!(model.observed_changes, vec!["The original defect appears improved"]);
        assert!(model.limitations.iter().any(|s| s.contains("narrative was incomplete")));
    }

    #[test]
    fn incomplete_and_reused_defect_evidence_cannot_claim_disappearance() {
        let model = || Model {
            visible_issue_improved: true, visible_issue_no_longer_observed: true,
            visible_issue_still_present: false, insufficient_completion_image: false,
            additional_visible_concern: false, summary: "The visible condition improved.".into(),
            observed_changes: vec![], limitations: vec![], needs_maintenance_supervisor_review: true,
            defect_comparisons: vec![DefectComparison {id: 1, outcome: "not_visible".into()}],
        };
        assert_eq!(model().enforce_defect_coverage(2, false).visual_result(), "INSUFFICIENT_IMAGE");
        assert_eq!(model().enforce_defect_coverage(1, true).visual_result(), "INSUFFICIENT_IMAGE");
        let mut m = model();
        m.defect_comparisons.push(DefectComparison {id: 2, outcome: "remains".into()});
        let m = m.enforce_defect_coverage(2, false);
        assert_eq!(m.visual_result(), "ISSUE_STILL_VISIBLE");
        assert!(!m.visible_issue_no_longer_observed);
    }

    #[test]
    fn visible_improvement_does_not_waive_human_acceptance() {
        let model = Model {
            visible_issue_improved: true,
            visible_issue_no_longer_observed: false,
            visible_issue_still_present: false,
            insufficient_completion_image: false,
            additional_visible_concern: false,
            summary: "The repair is complete and properly installed.".to_owned(),
            observed_changes: vec!["The work is complete".to_owned()],
            limitations: vec!["Limited detail".to_owned(); 8],
            defect_comparisons: vec![],
            needs_maintenance_supervisor_review: false,
        }
        .enforce_human_authority();
        assert!(model.needs_maintenance_supervisor_review);
        assert_eq!(model.visual_result(), "VISIBLE_IMPROVEMENT");
        assert!(model.summary.contains(REVIEW));
        assert!(!model.summary.contains("properly installed"));
        assert!(model.limitations.iter().any(|value| value == LIMITATION));
        assert!(!model.visible_issue_no_longer_observed);
    }
}
