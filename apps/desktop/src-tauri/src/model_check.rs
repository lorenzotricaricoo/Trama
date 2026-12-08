//! "Check this model" in Settings › Providers and models (#375): the bundled invented
//! sources through the real steps of a task on the chosen model
//! ([`trama_core::curator::probe`]), with the step it is on sent as `model_check` events.
//!
//! The check runs on a blocking thread and the library is locked only to read the model
//! and to record the usage of each reply, never during a call. It stops between two calls
//! when the user cancels it ([`cancel_model_check`]), and each call is bounded by the
//! client's timeouts. One check per task at a time. The result is not stored: the
//! frontend keeps the last one while the app runs.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use trama_core::curator::probe::{self, Count, Progress, Reason, Report};
use trama_core::jobs::{SharedLibrary, lock};
use trama_core::providers::{ClientConfig, ErrorKind, Keychain, ProviderError, SecretStore};
use trama_core::storage::ModelTask;

use crate::command::{CommandError, CommandResult, blocking, core, with_library};
use crate::settings::{INVALID_SETTING, storage_code};

/// Name of the event sent when a check starts a step.
pub const MODEL_CHECK_EVENT: &str = "model_check";

/// A check of this task is already running.
pub const MODEL_CHECK_RUNNING: &str = "model_check_running";
/// The user cancelled the check.
pub const MODEL_CHECK_CANCELLED: &str = "cancelled";

/// The checks running, by task, with the flag that stops each.
static RUNNING: Mutex<BTreeMap<&'static str, Arc<AtomicBool>>> = Mutex::new(BTreeMap::new());

/// The step a check just started.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ModelCheckProgress {
    #[cfg_attr(test, specta(type = crate::bindings::unions::Task))]
    pub task: String,
    #[cfg_attr(test, specta(type = crate::bindings::unions::ModelCheckStep))]
    pub step: &'static str,
    /// The bundled source it reads, from 1, of how many.
    pub source: u32,
    pub sources: u32,
}

/// How many of something were found, of how many.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[cfg_attr(test, derive(specta::Type))]
pub struct ModelCheckCount {
    pub found: u32,
    pub of: u32,
}

impl From<Count> for ModelCheckCount {
    fn from(count: Count) -> Self {
        Self {
            found: count.found,
            of: count.of,
        }
    }
}

/// How the structured replies of one step went.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ModelCheckStepReport {
    #[cfg_attr(test, specta(type = crate::bindings::unions::ModelCheckStep))]
    pub step: &'static str,
    pub calls: u32,
    pub replies: u32,
    pub failed_calls: u32,
    /// The request format that gave the structure; `None` when none did.
    #[cfg_attr(test, specta(type = Option<crate::bindings::unions::RequestFormat>))]
    pub format: Option<&'static str>,
}

/// A reason for the verdict, with the numbers its message needs.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ModelCheckReason {
    #[cfg_attr(test, specta(type = crate::bindings::unions::ModelCheckReasonCode))]
    pub code: &'static str,
    #[cfg_attr(test, specta(type = Option<crate::bindings::unions::ModelCheckStep>))]
    pub step: Option<&'static str>,
    #[cfg_attr(test, specta(type = Option<crate::bindings::unions::RequestFormat>))]
    pub format: Option<&'static str>,
    pub count: Option<ModelCheckCount>,
    pub threshold_percent: Option<u32>,
}

impl From<&Reason> for ModelCheckReason {
    fn from(reason: &Reason) -> Self {
        let mut out = Self {
            code: reason.code(),
            step: None,
            format: None,
            count: None,
            threshold_percent: None,
        };
        match reason {
            Reason::NoStructure { step, .. } | Reason::Retried { step } => {
                out.step = Some(step.as_str());
            }
            Reason::FallbackFormat { format } => out.format = Some(format),
            Reason::QuotesNotFound(count)
            | Reason::CitationsNotGiven(count)
            | Reason::NothingFound(count)
            | Reason::SomeQuotesNotFound(count)
            | Reason::SomeCitationsNotGiven(count)
            | Reason::FactsMissed(count) => out.count = Some((*count).into()),
            Reason::NothingConfident { threshold_percent } => {
                out.threshold_percent = Some(*threshold_percent);
            }
        }
        out
    }
}

/// The confidences of the items found, in percent.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ModelCheckConfidences {
    pub items: u32,
    pub min_percent: u32,
    pub median_percent: u32,
    pub max_percent: u32,
    /// Items at or above the review threshold.
    pub confident: u32,
    pub threshold_percent: u32,
}

/// The result of a check.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ModelCheckPayload {
    #[cfg_attr(test, specta(type = crate::bindings::unions::Task))]
    pub task: String,
    pub model_id: String,
    #[cfg_attr(test, specta(type = crate::bindings::unions::ModelCheckVerdict))]
    pub verdict: &'static str,
    /// Those that make a model not usable first; empty for a good one.
    pub reasons: Vec<ModelCheckReason>,
    pub steps: Vec<ModelCheckStepReport>,
    /// Extraction: the quotes found in the source.
    pub quotes: Option<ModelCheckCount>,
    /// Page writing: the citations to facts the page was given.
    pub citations: Option<ModelCheckCount>,
    /// The expected content found.
    pub facts: ModelCheckCount,
    pub confidences: Option<ModelCheckConfidences>,
    pub requests: u32,
    pub input_tokens: u64,
    pub output_tokens: u64,
    /// In millionths of the currency of Settings; `None` when the model has no price.
    pub cost_micros: Option<u64>,
    pub elapsed_ms: u64,
}

fn percent(value: f64) -> u32 {
    // Confidences and thresholds are between 0 and 1.
    (value * 100.0).round().clamp(0.0, 100.0) as u32
}

impl From<&Report> for ModelCheckPayload {
    fn from(report: &Report) -> Self {
        Self {
            task: report.task.as_str().to_owned(),
            model_id: report.model_id.clone(),
            verdict: report.verdict.as_str(),
            reasons: report.reasons.iter().map(ModelCheckReason::from).collect(),
            steps: report
                .steps
                .iter()
                .map(|s| ModelCheckStepReport {
                    step: s.step.as_str(),
                    calls: s.calls,
                    replies: s.replies,
                    failed_calls: s.failed_calls,
                    format: s.format,
                })
                .collect(),
            quotes: report.quotes.map(Into::into),
            citations: report.citations.map(Into::into),
            facts: report.facts.into(),
            confidences: report.confidences.map(|c| ModelCheckConfidences {
                items: c.items,
                min_percent: percent(c.min),
                median_percent: percent(c.median),
                max_percent: percent(c.max),
                confident: c.confident,
                threshold_percent: percent(c.threshold),
            }),
            requests: report.usage.requests,
            input_tokens: report.usage.input_tokens,
            output_tokens: report.usage.output_tokens,
            cost_micros: report.usage.cost_micros,
            elapsed_ms: report.usage.elapsed_ms,
        }
    }
}

/// About what a check costs, before it starts.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ModelCheckEstimate {
    pub requests: u32,
    pub input_tokens: u64,
    pub output_tokens: u64,
    /// `None` when the model has no price.
    pub cost_micros: Option<u64>,
}

fn parse_task(task: &str) -> CommandResult<ModelTask> {
    task.parse().map_err(|_| CommandError::new(INVALID_SETTING))
}

fn provider_code(err: &ProviderError) -> CommandError {
    trama_core::diagnostic!("WARN", "model check failed: {}", err.code());
    CommandError::code_of(err.code())
}

/// The estimate of a check of the model chosen for `task`; `no_model_for_task` without one.
fn estimate(
    library: &SharedLibrary,
    task: ModelTask,
    language: &str,
) -> CommandResult<ModelCheckEstimate> {
    let (_, model) = lock(library)
        .resolve_task_model(task)
        .map_err(storage_code)?
        .ok_or_else(|| {
            provider_code(&ProviderError::new(
                ErrorKind::NoModelForTask,
                format!("no model chosen for {}", task.as_str()),
            ))
        })?;
    let estimate = probe::estimate(task, &model, language);
    Ok(ModelCheckEstimate {
        requests: estimate.requests,
        input_tokens: estimate.input_tokens,
        output_tokens: estimate.output_tokens,
        cost_micros: estimate.cost_micros,
    })
}

/// Takes the slot of `task` for one check; `model_check_running` when a check of it runs.
fn start(task: ModelTask) -> CommandResult<Arc<AtomicBool>> {
    let mut running = RUNNING.lock().unwrap_or_else(PoisonError::into_inner);
    if running.contains_key(task.as_str()) {
        return Err(CommandError::new(MODEL_CHECK_RUNNING));
    }
    let stop = Arc::new(AtomicBool::new(false));
    running.insert(task.as_str(), Arc::clone(&stop));
    Ok(stop)
}

fn finish(task: ModelTask) {
    RUNNING
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(task.as_str());
}

/// Asks the check of `task` to stop; nothing when none runs.
fn cancel(task: ModelTask) {
    if let Some(stop) = RUNNING
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(task.as_str())
    {
        stop.store(true, Ordering::SeqCst);
    }
}

/// Runs a check of `task`, telling `progress` each step. A stop is `cancelled`; any other
/// failure keeps its code (`no_model_for_task`, `budget_exceeded`, `network`, …).
fn run(
    library: &SharedLibrary,
    secrets: &dyn SecretStore,
    config: ClientConfig,
    task: ModelTask,
    language: &str,
    progress: impl Fn(ModelCheckProgress) + Send + Sync + 'static,
) -> CommandResult<ModelCheckPayload> {
    let stop = start(task)?;
    let name = task.as_str();
    let hook = Arc::new(move |p: Progress| {
        progress(ModelCheckProgress {
            task: name.to_owned(),
            step: p.step.as_str(),
            source: u32::try_from(p.source).unwrap_or(u32::MAX),
            sources: u32::try_from(p.sources).unwrap_or(u32::MAX),
        });
    });
    let result = probe::run(library, secrets, config, task, language, hook, &|| {
        stop.load(Ordering::SeqCst)
    });
    finish(task);
    match result {
        Ok(report) => Ok(ModelCheckPayload::from(&report)),
        Err(err) if err.code == "stopped" => Err(CommandError::new(MODEL_CHECK_CANCELLED)),
        Err(err) => {
            trama_core::diagnostic!("WARN", "model check failed: {}", err.code);
            Err(CommandError::code_of(err.code))
        }
    }
}

fn app_language(app: &AppHandle) -> String {
    app.try_state::<crate::AppState>()
        .map_or_else(|| "en".to_owned(), |state| state.locale())
}

/// About what checking the model of `task` costs: the requests, the tokens and, when the
/// model has prices, the cost.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn model_check_estimate(
    app: AppHandle,
    task: String,
) -> CommandResult<ModelCheckEstimate> {
    blocking(app, move |app| {
        let task = parse_task(&task)?;
        let library = core(app)?.library.clone();
        estimate(&library, task, &app_language(app))
    })
    .await
}

/// Checks the model chosen for `task` on a few short invented sources, through the real
/// steps of the task; each step is sent as a `model_check` event as it starts. Rejects
/// with `cancelled` when the user cancels it, `model_check_running` when a check of the
/// task already runs, and the provider's code when the provider fails.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn check_model(app: AppHandle, task: String) -> CommandResult<ModelCheckPayload> {
    blocking(app, move |app| {
        let task = parse_task(&task)?;
        let library = core(app)?.library.clone();
        let language = app_language(app);
        let events = app.clone();
        run(
            &library,
            &Keychain,
            ClientConfig::default(),
            task,
            &language,
            move |progress| {
                if events.emit(MODEL_CHECK_EVENT, progress).is_err() {
                    trama_core::diagnostic!("WARN", "cannot send a model check event");
                }
            },
        )
    })
    .await
}

/// What the check of the model chosen for *Embeddings* found.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct EmbeddingsCheckPayload {
    /// The length of its vectors.
    pub dimensions: u32,
}

/// Checks the model chosen for *Embeddings* by embedding one short invented text (#432),
/// as Settings does when the model is chosen: it costs one small request, so nothing is
/// estimated or asked first. Rejects with the provider's code: `no_embeddings` for a
/// provider that does not make them with this model, `not_embedding_model` for a model
/// that is not one, `no_model_for_task` without a model.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn check_embeddings(app: AppHandle) -> CommandResult<EmbeddingsCheckPayload> {
    blocking(app, move |app| {
        let library = core(app)?.library.clone();
        let check =
            trama_core::providers::check_embeddings(&library, &Keychain, ClientConfig::default())
                .map_err(|err| provider_code(&err))?;
        Ok(EmbeddingsCheckPayload {
            dimensions: check.dimensions,
        })
    })
    .await
}

/// How far the library is indexed for the model chosen for *Embeddings* (#432).
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct IndexProgressPayload {
    /// The pieces cut so far, and those with a vector of the model.
    pub pieces: u32,
    pub embedded: u32,
    /// Sources and items written since they were last cut.
    pub stale: u32,
    /// A pass is queued or running.
    pub active: bool,
    /// The code of the last pass's error, when it failed.
    pub error_code: Option<String>,
}

/// How far the indexing is; `null` when no model is chosen for *Embeddings*.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn embedding_progress(app: AppHandle) -> CommandResult<Option<IndexProgressPayload>> {
    with_library(app, |library| {
        let progress = trama_core::embed::progress(library).map_err(storage_code)?;
        Ok(progress.map(|progress| IndexProgressPayload {
            pieces: progress.coverage.pieces,
            embedded: progress.coverage.embedded,
            stale: progress.coverage.stale,
            active: progress.active,
            error_code: progress.error_code,
        }))
    })
    .await
}

/// Stops the check of `task` before its next call; the call under way ends within the
/// client's timeouts.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub fn cancel_model_check(task: String) -> CommandResult<()> {
    cancel(parse_task(&task)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use trama_core::curator::probe::{Confidences, ProbeStep, StepReport, Usage, Verdict};
    use trama_core::providers::MemorySecrets;

    use crate::test_support::test_library;

    fn shared() -> (tempfile::TempDir, SharedLibrary) {
        let (dir, library) = test_library();
        (dir, Arc::new(Mutex::new(library)))
    }

    #[test]
    fn a_report_reaches_the_frontend_in_percent_and_codes() {
        let report = Report {
            task: ModelTask::Extraction,
            model_id: "cheap".into(),
            steps: vec![StepReport {
                step: ProbeStep::Filter,
                calls: 3,
                replies: 4,
                failed_calls: 0,
                format: Some("json_object"),
            }],
            quotes: Some(Count { found: 13, of: 14 }),
            citations: None,
            facts: Count { found: 20, of: 23 },
            confidences: Some(Confidences {
                items: 10,
                min: 0.6,
                median: 0.855,
                max: 0.95,
                confident: 4,
                threshold: 0.9,
            }),
            usage: Usage {
                requests: 11,
                input_tokens: 4_400,
                output_tokens: 880,
                cost_micros: Some(8_800),
                elapsed_ms: 1_234,
            },
            verdict: Verdict::Warning,
            reasons: vec![
                Reason::SomeQuotesNotFound(Count { found: 13, of: 14 }),
                Reason::FallbackFormat {
                    format: "json_object",
                },
                Reason::Retried {
                    step: ProbeStep::Filter,
                },
            ],
        };
        let payload = ModelCheckPayload::from(&report);
        let json = serde_json::to_value(&payload).unwrap();
        assert_eq!(json["task"], "extraction");
        assert_eq!(json["verdict"], "warning");
        assert_eq!(json["reasons"][0]["code"], "some_quotes_not_found");
        assert_eq!(json["reasons"][0]["count"]["found"], 13);
        assert_eq!(json["reasons"][1]["format"], "json_object");
        assert_eq!(json["reasons"][2]["step"], "filter");
        assert_eq!(json["steps"][0]["failedCalls"], 0);
        assert_eq!(json["confidences"]["medianPercent"], 86);
        assert_eq!(json["confidences"]["thresholdPercent"], 90);
        assert_eq!(json["costMicros"], 8_800);
        assert_eq!(json["citations"], serde_json::Value::Null);
    }

    #[test]
    fn a_task_without_a_model_is_refused_before_any_call() {
        let (_dir, library) = shared();
        let err = run(
            &library,
            &MemorySecrets::new(),
            ClientConfig::default(),
            ModelTask::Summary,
            "en",
            |_| {},
        )
        .unwrap_err();
        assert_eq!(err.code(), "no_model_for_task");
        let err = estimate(&library, ModelTask::Summary, "en").unwrap_err();
        assert_eq!(err.code(), "no_model_for_task");
        // The slot is free again.
        assert!(!RUNNING.lock().unwrap().contains_key("summary"));
    }

    #[test]
    fn one_check_per_task_at_a_time_and_a_cancel_raises_its_flag() {
        let stop = start(ModelTask::PageWriting).unwrap();
        assert_eq!(
            start(ModelTask::PageWriting).unwrap_err().code(),
            MODEL_CHECK_RUNNING
        );
        cancel(ModelTask::PageWriting);
        assert!(stop.load(Ordering::SeqCst));
        finish(ModelTask::PageWriting);
        let again = start(ModelTask::PageWriting).unwrap();
        assert!(!again.load(Ordering::SeqCst));
        finish(ModelTask::PageWriting);
        // A cancel with nothing running does nothing.
        cancel(ModelTask::PageWriting);
        assert_eq!(
            cancel_model_check("nonsense".into()).unwrap_err().code(),
            INVALID_SETTING
        );
    }

    /// Every step and reason the core can send is in the unions of the bindings; the
    /// `match`es have no `_` arm, so a new variant does not compile until it is listed.
    #[test]
    fn every_step_and_reason_is_in_the_unions() {
        use crate::bindings::unions::{ModelCheckReasonCode, ModelCheckStep};
        let steps = [
            ProbeStep::Assignment,
            ProbeStep::Extraction,
            ProbeStep::Filter,
            ProbeStep::Linking,
            ProbeStep::Summary,
            ProbeStep::Page,
        ];
        for step in steps {
            match step {
                ProbeStep::Assignment
                | ProbeStep::Extraction
                | ProbeStep::Filter
                | ProbeStep::Linking
                | ProbeStep::Summary
                | ProbeStep::Page => {}
            }
            assert!(ModelCheckStep::VALUES.contains(&step.as_str()));
        }
        let count = Count { found: 1, of: 2 };
        let reasons = [
            Reason::NoStructure {
                step: ProbeStep::Filter,
                code: "invalid_json".into(),
            },
            Reason::QuotesNotFound(count),
            Reason::CitationsNotGiven(count),
            Reason::NothingFound(count),
            Reason::FallbackFormat { format: "prompted" },
            Reason::Retried {
                step: ProbeStep::Filter,
            },
            Reason::SomeQuotesNotFound(count),
            Reason::SomeCitationsNotGiven(count),
            Reason::FactsMissed(count),
            Reason::NothingConfident {
                threshold_percent: 90,
            },
        ];
        for reason in &reasons {
            match reason {
                Reason::NoStructure { .. }
                | Reason::QuotesNotFound(_)
                | Reason::CitationsNotGiven(_)
                | Reason::NothingFound(_)
                | Reason::FallbackFormat { .. }
                | Reason::Retried { .. }
                | Reason::SomeQuotesNotFound(_)
                | Reason::SomeCitationsNotGiven(_)
                | Reason::FactsMissed(_)
                | Reason::NothingConfident { .. } => {}
            }
            assert!(ModelCheckReasonCode::VALUES.contains(&reason.code()));
        }
        assert_eq!(ModelCheckReasonCode::VALUES.len(), reasons.len());
    }
}
