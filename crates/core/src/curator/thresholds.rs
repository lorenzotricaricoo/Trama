//! Review thresholds (ADR 0009, "What it may do on its own"): a change whose confidence
//! is at or above the threshold is applied on its own, one below it becomes a doubt.
//!
//! The threshold depends on the extraction model and on the kind of change. The values
//! are calibrated on the evaluation set (`evals/curator/thresholds.json`, kept equal to
//! this table by a test) for the models listed in [`CALIBRATIONS`]; any other model uses
//! the conservative [`UNCALIBRATED_THRESHOLD`], and Settings › Models says so. This
//! table is the only source of truth: the interface asks the core which models are
//! calibrated. Every value is provisional, to be updated from more calibration runs.

use crate::storage::ItemKind;

/// The threshold of a model that was not calibrated.
pub const UNCALIBRATED_THRESHOLD: f64 = 0.9;

/// What a threshold applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReviewKind {
    /// Assigning the source to a known project.
    Assignment,
    /// A new decision, action, requirement or open question.
    Item(ItemKind),
    /// Closing a known action.
    CloseAction,
    /// Updating a known action (a new deadline, owner or scope).
    UpdateAction,
    /// Replacing a known decision.
    ReplaceDecision,
}

/// The thresholds calibrated for one model.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Calibration {
    /// The model id, as the provider lists it.
    pub model_id: &'static str,
    /// The threshold of every kind not listed in `kinds`.
    pub threshold: f64,
    /// Thresholds of single kinds, where they differ.
    pub kinds: &'static [(ReviewKind, f64)],
}

/// Models calibrated on the evaluation set.
pub const CALIBRATIONS: &[Calibration] = &[Calibration {
    model_id: "claude-haiku-5-5",
    threshold: 0.8,
    kinds: &[],
}];

fn calibration(model_id: &str) -> Option<&'static Calibration> {
    CALIBRATIONS.iter().find(|c| c.model_id == model_id.trim())
}

/// The threshold for a change of `kind` proposed by `model_id`.
pub fn review_threshold(model_id: &str, kind: ReviewKind) -> f64 {
    match calibration(model_id) {
        Some(calibration) => calibration
            .kinds
            .iter()
            .find(|(k, _)| *k == kind)
            .map_or(calibration.threshold, |(_, t)| *t),
        None => UNCALIBRATED_THRESHOLD,
    }
}

/// Whether the thresholds of `model_id` were calibrated.
pub fn is_calibrated(model_id: &str) -> bool {
    calibration(model_id).is_some()
}

/// The ids of the calibrated models, for Settings.
pub fn calibrated_models() -> Vec<&'static str> {
    CALIBRATIONS.iter().map(|c| c.model_id).collect()
}

/// Whether a change with `confidence` is applied on its own.
pub fn applies_on_its_own(model_id: &str, kind: ReviewKind, confidence: f64) -> bool {
    confidence >= review_threshold(model_id, kind)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn calibrated_models_use_their_threshold_and_others_the_conservative_one() {
        for kind in [
            ReviewKind::Assignment,
            ReviewKind::Item(ItemKind::Action),
            ReviewKind::Item(ItemKind::OpenQuestion),
            ReviewKind::CloseAction,
            ReviewKind::ReplaceDecision,
        ] {
            assert_eq!(review_threshold("claude-haiku-5-5", kind), 0.8);
            assert_eq!(review_threshold("some-other-model", kind), 0.9);
        }
        assert!(is_calibrated("claude-haiku-5-5"));
        assert!(!is_calibrated("claude-haiku"));
        assert!(applies_on_its_own(
            "claude-haiku-5-5",
            ReviewKind::Assignment,
            0.8
        ));
        assert!(!applies_on_its_own("other", ReviewKind::Assignment, 0.89));
        assert_eq!(calibrated_models(), ["claude-haiku-5-5"]);
    }

    /// The evaluation reports what applies at these thresholds: the two must not drift.
    #[test]
    fn the_table_matches_the_evaluation() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../evals/curator/thresholds.json");
        let file: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        assert_eq!(file["default"].as_f64(), Some(UNCALIBRATED_THRESHOLD));
        let calibrated = file["calibrated"].as_object().unwrap();
        assert_eq!(calibrated.len(), CALIBRATIONS.len());
        for calibration in CALIBRATIONS {
            assert_eq!(
                calibrated[calibration.model_id].as_f64(),
                Some(calibration.threshold),
                "{}",
                calibration.model_id
            );
        }
    }
}
