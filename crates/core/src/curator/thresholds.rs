//! Review thresholds (ADR 0009, "What it may do on its own"; ADR 0010): an assignment to
//! a known project whose confidence is at or above the threshold is applied on its own,
//! one below it becomes a doubt. Closing or updating a known action and replacing a known
//! decision are made at or above it, and not made below it (the new item is recorded on
//! its own). New items are recorded whatever their confidence: their thresholds are kept
//! for the evaluation, which reports how right the items at or above them are.
//!
//! The threshold depends on the extraction model and on the kind of change. The values
//! are calibrated on the evaluation set (`evals/curator/thresholds.json`, kept equal to
//! this table by a test) for the models listed in [`CALIBRATIONS`]; any other model uses
//! the conservative [`UNCALIBRATED_THRESHOLD`], and Settings › Models says so. This
//! table is the only source of truth: the interface asks the core which models are
//! calibrated. The values come from the calibration runs of November 2026 (prompt
//! `curator-v4`, ADR 0009, "Calibration record") and are updated from new runs.
//!
//! Some gateways decorate the ids they list: a trailing `*` (`claude-haiku-5-5*`) is the
//! same model as far as its confidence goes, so the table is looked up without it
//! ([`calibration_id`]). The id sent to the provider and stored in the library never
//! changes.

use crate::storage::{ItemKind, ModelTask};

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

/// Models calibrated on the evaluation set: `claude-haiku-5-5`, the recommended
/// extraction model, with three repeats; `claude-sonnet-5-5` and `claude-opus-5-5` with
/// one repeat each. Models whose confidence does not separate errors from correct items
/// are left out on purpose and keep the conservative default.
pub const CALIBRATIONS: &[Calibration] = &[
    Calibration {
        model_id: "claude-haiku-5-5",
        threshold: 0.8,
        kinds: &[],
    },
    Calibration {
        model_id: "claude-sonnet-5-5",
        threshold: 0.8,
        kinds: &[],
    },
    Calibration {
        model_id: "claude-opus-5-5",
        threshold: 0.8,
        kinds: &[],
    },
];

/// The id a model is calibrated under: `model_id` without surrounding spaces and without
/// the one trailing `*` some gateways add to the ids they list. Only for looking up the
/// table: the provider still gets the id as it listed it.
pub fn calibration_id(model_id: &str) -> &str {
    let id = model_id.trim();
    id.strip_suffix('*').unwrap_or(id)
}

fn calibration(model_id: &str) -> Option<&'static Calibration> {
    let id = calibration_id(model_id);
    CALIBRATIONS.iter().find(|c| c.model_id == id)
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

/// The ids of the calibrated models. Settings asks about each listed model instead
/// ([`is_calibrated`]), so decorated ids count too.
pub fn calibrated_models() -> Vec<&'static str> {
    CALIBRATIONS.iter().map(|c| c.model_id).collect()
}

/// The model recommended for each task by the calibration runs (ADR 0009, "Models"). The
/// interface names it and proposes it when a provider offers it, also as
/// `claude-haiku-5-5*` ([`is_recommended`]).
pub const RECOMMENDED: &[(ModelTask, &str)] = &[
    (ModelTask::Extraction, "claude-haiku-5-5"),
    (ModelTask::PageWriting, "claude-sonnet-5-5"),
];

/// The model recommended for `task`, if there is one.
pub fn recommended_model(task: ModelTask) -> Option<&'static str> {
    RECOMMENDED
        .iter()
        .find(|(t, _)| *t == task)
        .map(|(_, model)| *model)
}

/// Whether `model_id`, as a provider lists it, is the model recommended for `task`.
pub fn is_recommended(task: ModelTask, model_id: &str) -> bool {
    recommended_model(task) == Some(calibration_id(model_id))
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
        assert_eq!(
            calibrated_models(),
            ["claude-haiku-5-5", "claude-sonnet-5-5", "claude-opus-5-5"]
        );
    }

    #[test]
    fn the_calibration_runs_set_0_8_for_claude_and_leave_the_others_at_0_9() {
        for model in ["claude-haiku-5-5", "claude-sonnet-5-5", "claude-opus-5-5"] {
            assert_eq!(
                review_threshold(model, ReviewKind::Assignment),
                0.8,
                "{model}"
            );
            assert!(is_calibrated(model), "{model}");
        }
        // Their confidence is 0.9 or more almost always, so no threshold separates errors.
        for model in [
            "gpt-6-luna",
            "gemini-3.5-flash-lite",
            "deepseek-v4-flash-sovereign",
            "gpt-5-nano",
        ] {
            assert_eq!(
                review_threshold(model, ReviewKind::Assignment),
                0.9,
                "{model}"
            );
            assert!(!is_calibrated(model), "{model}");
        }
    }

    /// A gateway that lists `claude-haiku-5-5*` serves the calibrated model: before this
    /// lookup its changes went through the 0.9 of a model that was not calibrated.
    #[test]
    fn a_trailing_asterisk_from_the_gateway_is_ignored() {
        assert_eq!(calibration_id("claude-haiku-5-5*"), "claude-haiku-5-5");
        assert_eq!(calibration_id(" claude-sonnet-5-5* "), "claude-sonnet-5-5");
        assert_eq!(calibration_id("gpt-6-luna"), "gpt-6-luna");
        for kind in [
            ReviewKind::Assignment,
            ReviewKind::Item(ItemKind::Requirement),
            ReviewKind::UpdateAction,
        ] {
            assert_eq!(review_threshold("claude-haiku-5-5*", kind), 0.8);
            assert_eq!(review_threshold("claude-sonnet-5-5*", kind), 0.8);
            assert_eq!(review_threshold("claude-opus-5-5*", kind), 0.8);
        }
        assert!(is_calibrated("claude-haiku-5-5*"));
        assert!(applies_on_its_own(
            "claude-haiku-5-5*",
            ReviewKind::Item(ItemKind::Action),
            0.8
        ));
        // One trailing asterisk is taken off, nothing else.
        assert!(!is_calibrated("claude-haiku-5-5**"));
        assert!(!is_calibrated("*claude-haiku-5-5"));
        assert!(!is_calibrated("anthropic/claude-haiku-5-5"));
        assert_eq!(review_threshold("gpt-6-luna*", ReviewKind::Assignment), 0.9);
    }

    #[test]
    fn haiku_is_recommended_for_extraction_and_sonnet_for_pages() {
        assert_eq!(
            recommended_model(ModelTask::Extraction),
            Some("claude-haiku-5-5")
        );
        assert_eq!(
            recommended_model(ModelTask::PageWriting),
            Some("claude-sonnet-5-5")
        );
        assert_eq!(recommended_model(ModelTask::Summary), None);
        assert!(is_recommended(ModelTask::Extraction, "claude-haiku-5-5*"));
        assert!(is_recommended(ModelTask::PageWriting, "claude-sonnet-5-5*"));
        assert!(!is_recommended(ModelTask::PageWriting, "claude-haiku-5-5"));
        assert!(!is_recommended(ModelTask::Summary, "claude-haiku-5-5"));
        // A recommended model is always a calibrated one.
        for (_, model) in RECOMMENDED {
            assert!(is_calibrated(model), "{model}");
        }
    }

    /// The evaluation reports what applies at these thresholds: the two must not drift.
    #[test]
    fn the_table_matches_the_evaluation() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../evals/curator/thresholds.json");
        let file: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        // The thresholds were measured with this prompt: a new one is a new measurement
        // (ADR 0009, "Calibration record"), so the table cannot go on saying it is
        // calibrated for a prompt it was not measured with.
        assert_eq!(
            file["prompt"].as_str(),
            Some(crate::curator::PROMPT_VERSION),
            "the thresholds were calibrated with another prompt: measure again, then update \
             `prompt` in evals/curator/thresholds.json"
        );
        // The prompt the values were measured with, which may be older than `prompt` while
        // a run is pending (#250).
        assert!(
            file["measured_with"]
                .as_str()
                .is_some_and(|v| v.starts_with("curator-v"))
        );
        assert_eq!(file["default"].as_f64(), Some(UNCALIBRATED_THRESHOLD));
        let calibrated = file["calibrated"].as_object().unwrap();
        assert_eq!(calibrated.len(), CALIBRATIONS.len());
        for calibration in CALIBRATIONS {
            // The file holds one number per model, so a threshold of a single kind has
            // no counterpart there: add it to the file and to `scoring.py` first.
            assert!(
                calibration.kinds.is_empty(),
                "{}: per-kind thresholds are not in thresholds.json",
                calibration.model_id
            );
            assert_eq!(
                calibrated[calibration.model_id].as_f64(),
                Some(calibration.threshold),
                "{}",
                calibration.model_id
            );
        }
    }
}
