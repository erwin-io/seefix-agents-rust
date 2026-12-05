use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
pub enum Urgency {
    Low,
    Medium,
    High,
    Critical,
}
#[derive(Serialize, Debug, PartialEq, Eq)]
pub struct PriorityBreakdown {
    pub urgency_points: u32,
    pub recurrence_points: u32,
    pub verification_points: u32,
    pub age_points: u32,
    pub public_exposure_points: u32,
    pub total: u32,
}
pub struct Context {
    pub recurrence_count: u32,
    pub verification_count: u32,
    pub age_days: f64,
    pub recurrence_threshold: u32,
    pub verification_threshold: u32,
}
impl Default for Context {
    fn default() -> Self {
        Self {
            recurrence_count: 0,
            verification_count: 0,
            age_days: 0.0,
            recurrence_threshold: 2,
            verification_threshold: 2,
        }
    }
}
pub fn calculate(urgency: Urgency, public: bool, c: &Context) -> PriorityBreakdown {
    let urgency_points = match urgency {
        Urgency::Low => 25,
        Urgency::Medium => 50,
        Urgency::High => 75,
        Urgency::Critical => 100,
    };
    let recurrence_points = if c.recurrence_count >= c.recurrence_threshold {
        15
    } else {
        0
    };
    let verification_points = if c.verification_count >= c.verification_threshold {
        10
    } else {
        0
    };
    let age_points = if c.age_days > 7.0 {
        20
    } else if c.age_days > 3.0 {
        10
    } else {
        0
    };
    let public_exposure_points = if public { 10 } else { 0 };
    PriorityBreakdown {
        urgency_points,
        recurrence_points,
        verification_points,
        age_points,
        public_exposure_points,
        total: urgency_points
            + recurrence_points
            + verification_points
            + age_points
            + public_exposure_points,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn urgency_is_not_inflated_by_uncorroborated_repeated_submissions() {
        let clean = Context::default();
        assert_eq!(calculate(Urgency::Medium, false, &clean).total, 50);
        assert_eq!(calculate(Urgency::High, false, &clean).total, 75);
        assert_eq!(calculate(Urgency::Low, false, &clean).total, 25);
        let historical = Context {
            recurrence_count: 2,
            ..Context::default()
        };
        assert_eq!(calculate(Urgency::Medium, false, &historical).total, 65);
        assert_eq!(calculate(Urgency::Medium, true, &historical).total, 75);
    }

    #[test]
    fn boundaries() {
        for (age, expected) in [(3.0, 0), (3.01, 10), (7.0, 10), (7.01, 20)] {
            assert_eq!(
                calculate(
                    Urgency::Low,
                    false,
                    &Context {
                        age_days: age,
                        ..Default::default()
                    }
                )
                .age_points,
                expected
            );
        }
    }
    #[test]
    fn uncapped() {
        assert_eq!(
            calculate(
                Urgency::Critical,
                true,
                &Context {
                    age_days: 8.0,
                    recurrence_count: 2,
                    verification_count: 2,
                    ..Default::default()
                }
            )
            .total,
            155
        );
    }
    #[test]
    fn urgency() {
        for (u, n) in [
            (Urgency::Low, 25),
            (Urgency::Medium, 50),
            (Urgency::High, 75),
            (Urgency::Critical, 100),
        ] {
            assert_eq!(calculate(u, false, &Context::default()).total, n);
        }
    }
}
