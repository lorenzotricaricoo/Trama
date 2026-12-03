//! Bridge between the AI providers and the frontend: providers, their catalogue, limits
//! and prices, and the model of each task. API keys go from the frontend straight to the
//! Keychain; the frontend only ever learns whether a key is stored, never the key.

use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use trama_core::curator::thresholds;
use trama_core::jobs::lock;
use trama_core::providers::{self, ClientConfig, Keychain, ProviderError, Secret, SecretStore};
use trama_core::storage::{
    Id, Library, ModelLimits, ModelPrices, ModelTask, NewProvider, Provider, ProviderModel,
    check_provider_input,
};

use crate::settings::{INVALID_SETTING, blocking, storage_code};

/// A model of a provider, as the frontend sees it. Prices are per million tokens in
/// millionths of the currency unit.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ModelPayload {
    pub model_id: String,
    pub listed: bool,
    pub catalog_context_tokens: Option<u32>,
    pub catalog_max_output_tokens: Option<u32>,
    pub context_tokens_override: Option<u32>,
    pub max_output_tokens_override: Option<u32>,
    pub input_price_micros: Option<u64>,
    pub output_price_micros: Option<u64>,
    /// Whether the curator's review thresholds are calibrated for it
    /// (`trama_core::curator::thresholds`, which also knows `claude-haiku-5-5*`).
    pub calibrated: bool,
    /// The tasks it is the recommended model of.
    pub recommended_for: Vec<String>,
}

impl From<&ProviderModel> for ModelPayload {
    fn from(model: &ProviderModel) -> Self {
        Self {
            model_id: model.model_id.clone(),
            listed: model.listed,
            catalog_context_tokens: model.catalog.context_tokens,
            catalog_max_output_tokens: model.catalog.max_output_tokens,
            context_tokens_override: model.overrides.context_tokens,
            max_output_tokens_override: model.overrides.max_output_tokens,
            input_price_micros: model.prices.input_micros,
            output_price_micros: model.prices.output_micros,
            calibrated: thresholds::is_calibrated(&model.model_id),
            recommended_for: ModelTask::ALL
                .iter()
                .filter(|task| thresholds::is_recommended(**task, &model.model_id))
                .map(|task| task.as_str().to_owned())
                .collect(),
        }
    }
}

/// The model recommended for a task, by its canonical id, for Settings to name it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RecommendedModelPayload {
    pub task: String,
    pub model_id: String,
}

/// A provider, as the frontend sees it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderPayload {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub needs_key: bool,
    /// Whether the Keychain holds its key. The key itself never leaves the core.
    pub has_key: bool,
    pub catalog_fetched_at: Option<i64>,
    pub models: Vec<ModelPayload>,
}

/// The model chosen for a task.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TaskModelPayload {
    pub task: String,
    pub provider_id: String,
    pub model_id: String,
}

/// A provider to add or change. `api_key` is set only when the user typed one.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderInput {
    pub name: String,
    pub base_url: String,
    #[serde(default)]
    pub needs_key: bool,
    #[serde(default)]
    pub api_key: Option<String>,
}

// Hand-written, so the key can never reach a log through `{:?}`.
impl std::fmt::Debug for ProviderInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderInput")
            .field("name", &self.name)
            .field("base_url", &self.base_url)
            .field("needs_key", &self.needs_key)
            .field("has_api_key", &self.api_key.is_some())
            .finish()
    }
}

impl ProviderInput {
    /// The key typed by the user, if any.
    fn secret(&self) -> Option<Secret> {
        self.api_key
            .as_deref()
            .map(str::trim)
            .filter(|key| !key.is_empty())
            .map(Secret::new)
    }
}

/// Limits and prices the user set for a model; `None` clears one.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelSettingsInput {
    pub provider_id: String,
    pub model_id: String,
    pub context_tokens: Option<u32>,
    pub max_output_tokens: Option<u32>,
    pub input_price_micros: Option<u64>,
    pub output_price_micros: Option<u64>,
}

/// A provider error as a code for the frontend and diagnostics.
fn provider_code(err: ProviderError) -> String {
    trama_core::diagnostic!("WARN", "provider operation failed: {}", err.code());
    err.code().to_owned()
}

fn parse_id(id: &str) -> Result<Id, String> {
    Id::parse_str(id).map_err(|_| INVALID_SETTING.to_owned())
}

fn parse_task(task: &str) -> Result<ModelTask, String> {
    task.parse().map_err(|_| INVALID_SETTING.to_owned())
}

fn has_key(provider: &Provider) -> bool {
    provider.key_ref.as_deref().is_some_and(|service| {
        Keychain
            .get(service)
            .inspect_err(|_| trama_core::diagnostic!("WARN", "cannot read a provider key"))
            .is_ok_and(|key| key.is_some())
    })
}

fn provider_payload(app: &AppHandle, provider: &Provider) -> Result<ProviderPayload, String> {
    let models = {
        let core = crate::jobs::core_state(app)?;
        let library = lock(&core.library);
        library.provider_models(provider.id).map_err(storage_code)?
    };
    Ok(ProviderPayload {
        id: provider.id.to_string(),
        name: provider.name.clone(),
        base_url: provider.base_url.clone(),
        needs_key: provider.key_ref.is_some(),
        has_key: has_key(provider),
        catalog_fetched_at: provider.catalog_fetched_at,
        models: models.iter().map(ModelPayload::from).collect(),
    })
}

/// Every provider with its models.
#[tauri::command]
pub async fn list_providers(app: AppHandle) -> Result<Vec<ProviderPayload>, String> {
    blocking(app, |app| {
        let providers = {
            let core = crate::jobs::core_state(app)?;
            let library = lock(&core.library);
            library.providers().map_err(storage_code)?
        };
        providers
            .iter()
            .map(|provider| provider_payload(app, provider))
            .collect()
    })
    .await
}

/// Adds a provider; its key, if typed, goes to the Keychain.
#[tauri::command]
pub async fn add_provider(app: AppHandle, input: ProviderInput) -> Result<ProviderPayload, String> {
    blocking(app, move |app| {
        if let Some(code) = check_provider_input(&input.name, &input.base_url) {
            return Err(code.to_owned());
        }
        let provider = {
            let core = crate::jobs::core_state(app)?;
            let mut library = lock(&core.library);
            let new = NewProvider {
                name: input.name.clone(),
                base_url: input.base_url.clone(),
                needs_key: input.needs_key,
            };
            providers::add_provider(&mut library, &Keychain, &new, input.secret().as_ref())
                .map_err(provider_code)?
        };
        provider_payload(app, &provider)
    })
    .await
}

/// Renames a provider, changes its URL and, if one is typed, replaces its key. A URL on
/// another origin needs a new key (`key_required_for_new_url`): the stored key is never
/// sent to a server it wasn't entered for.
#[tauri::command]
pub async fn update_provider(
    app: AppHandle,
    id: String,
    input: ProviderInput,
) -> Result<ProviderPayload, String> {
    blocking(app, move |app| {
        let id = parse_id(&id)?;
        if let Some(code) = check_provider_input(&input.name, &input.base_url) {
            return Err(code.to_owned());
        }
        let provider = {
            let core = crate::jobs::core_state(app)?;
            let mut library = lock(&core.library);
            providers::update_provider(
                &mut library,
                &Keychain,
                id,
                &input.name,
                &input.base_url,
                input.secret().as_ref(),
            )
            .map_err(provider_code)?
        };
        provider_payload(app, &provider)
    })
    .await
}

/// Removes a provider, its models, its task choices and its Keychain item.
#[tauri::command]
pub async fn remove_provider(app: AppHandle, id: String) -> Result<(), String> {
    blocking(app, move |app| {
        let id = parse_id(&id)?;
        let core = crate::jobs::core_state(app)?;
        let mut library = lock(&core.library);
        providers::remove_provider(&mut library, &Keychain, id).map_err(provider_code)
    })
    .await
}

/// Tests the connection by reading the provider's model catalogue, and stores it.
#[tauri::command]
pub async fn test_provider(app: AppHandle, id: String) -> Result<ProviderPayload, String> {
    blocking(app, move |app| {
        let id = parse_id(&id)?;
        let library = crate::jobs::core_state(app)?.library.clone();
        // A quick answer matters more than retries while the user waits.
        let config = ClientConfig {
            timeout: std::time::Duration::from_secs(20),
            retry: providers::RetryPolicy {
                max_attempts: 1,
                ..providers::RetryPolicy::default()
            },
            ..ClientConfig::default()
        };
        providers::refresh_catalog(&library, &Keychain, id, config).map_err(provider_code)?;
        let provider = lock(&library).provider(id).map_err(storage_code)?;
        provider_payload(app, &provider)
    })
    .await
}

/// Sets the limits and prices of a model, adding it if the catalogue doesn't list it.
#[tauri::command]
pub async fn set_model_settings(
    app: AppHandle,
    input: ModelSettingsInput,
) -> Result<ModelPayload, String> {
    blocking(app, move |app| {
        let provider_id = parse_id(&input.provider_id)?;
        let core = crate::jobs::core_state(app)?;
        let mut library = lock(&core.library);
        library
            .set_model_overrides(
                provider_id,
                &input.model_id,
                ModelLimits {
                    context_tokens: input.context_tokens,
                    max_output_tokens: input.max_output_tokens,
                },
            )
            .map_err(storage_code)?;
        let model = library
            .set_model_prices(
                provider_id,
                &input.model_id,
                ModelPrices {
                    input_micros: input.input_price_micros,
                    output_micros: input.output_price_micros,
                },
            )
            .map_err(storage_code)?;
        Ok(ModelPayload::from(&model))
    })
    .await
}

/// The model recommended for each task that has one (the core's table,
/// `trama_core::curator::thresholds`), for Settings to name it. Whether a listed model is
/// that model, or calibrated, comes with the model itself ([`ModelPayload`]), so the
/// frontend never matches ids on its own.
#[tauri::command]
pub fn recommended_models() -> Vec<RecommendedModelPayload> {
    thresholds::RECOMMENDED
        .iter()
        .map(|(task, model_id)| RecommendedModelPayload {
            task: task.as_str().to_owned(),
            model_id: (*model_id).to_owned(),
        })
        .collect()
}

/// The model chosen for each task that has one.
#[tauri::command]
pub async fn task_models(app: AppHandle) -> Result<Vec<TaskModelPayload>, String> {
    blocking(app, |app| {
        let core = crate::jobs::core_state(app)?;
        let choices = lock(&core.library).task_models().map_err(storage_code)?;
        Ok(choices
            .into_iter()
            .map(|choice| TaskModelPayload {
                task: choice.task.as_str().to_owned(),
                provider_id: choice.provider_id.to_string(),
                model_id: choice.model_id,
            })
            .collect())
    })
    .await
}

/// Chooses the model of a task (`Some((provider, model))`), or leaves the task without
/// one. Choosing a model for `extraction` also starts the curator's backlog if it never
/// started (#117), as answering the phase 2 welcome does: a library upgraded from 0.1.0
/// whose welcome was never shown (the user already had a name) would otherwise never
/// read its phase 1 sources. A new library has no backlog, so there it changes nothing.
/// Returns whether the backlog started now.
fn save_task_model(
    library: &mut Library,
    task: ModelTask,
    choice: Option<(Id, &str)>,
) -> trama_core::storage::Result<bool> {
    let Some((provider_id, model_id)) = choice else {
        library.clear_task_model(task)?;
        return Ok(false);
    };
    library.set_task_model(task, provider_id, model_id)?;
    if task != ModelTask::Extraction || library.curator_backlog_ready()? {
        return Ok(false);
    }
    library.set_curator_backlog_ready()?;
    Ok(true)
}

/// Chooses the model of a task, or leaves the task without one.
#[tauri::command]
pub async fn set_task_model(
    app: AppHandle,
    task: String,
    choice: Option<TaskModelPayload>,
) -> Result<(), String> {
    blocking(app, move |app| {
        let task = parse_task(&task)?;
        let core = crate::jobs::core_state(app)?;
        let chosen = choice.is_some();
        let choice = match &choice {
            Some(choice) => Some((parse_id(&choice.provider_id)?, choice.model_id.as_str())),
            None => None,
        };
        let backlog_started =
            save_task_model(&mut lock(&core.library), task, choice).map_err(storage_code)?;
        // Jobs that waited for a model (the curator's) run now, not at the next check.
        if chosen {
            core.runner.notify();
        }
        // The backlog just started: its first source is queued when nothing else is due.
        if backlog_started {
            core.runner.request_sweep();
        }
        // The pages left stale while there was no page writer are queued now.
        if chosen && task == ModelTask::PageWriting {
            core.runner.request_sweep();
        }
        Ok(())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_typed_key_never_shows_in_debug_output() {
        let input = ProviderInput {
            name: "Work".into(),
            base_url: "https://api.example.com/v1".into(),
            needs_key: true,
            api_key: Some("sk-secret-value".into()),
        };
        let debug = format!("{input:?}");
        assert!(!debug.contains("sk-secret-value"), "{debug}");
        assert!(debug.contains("has_api_key: true"));
    }

    /// The frontend learns from the core whether a listed model is calibrated and
    /// recommended, also when a gateway lists it with a trailing `*`.
    #[test]
    fn a_model_says_whether_it_is_calibrated_and_recommended() {
        let payload = |model_id: &str| {
            ModelPayload::from(&ProviderModel {
                provider_id: Id::parse_str("0190b1c2-0000-7000-8000-000000000001").unwrap(),
                model_id: model_id.into(),
                listed: true,
                catalog: ModelLimits::default(),
                overrides: ModelLimits::default(),
                prices: ModelPrices::default(),
                updated_at: 0,
            })
        };
        let haiku = payload("claude-haiku-5-5*");
        assert_eq!(haiku.model_id, "claude-haiku-5-5*");
        assert!(haiku.calibrated);
        assert_eq!(haiku.recommended_for, ["extraction"]);
        let sonnet = payload("claude-sonnet-5-5*");
        assert!(sonnet.calibrated);
        assert_eq!(sonnet.recommended_for, ["page_writing"]);
        let opus = payload("claude-opus-5-5");
        assert!(opus.calibrated);
        assert!(opus.recommended_for.is_empty());
        let luna = payload("gpt-6-luna");
        assert!(!luna.calibrated);
        assert!(luna.recommended_for.is_empty());

        let json = serde_json::to_value(&haiku).unwrap();
        assert_eq!(json["calibrated"], true);
        assert_eq!(json["recommendedFor"], serde_json::json!(["extraction"]));
    }

    #[test]
    fn the_recommended_models_are_named_by_their_canonical_id() {
        assert_eq!(
            recommended_models(),
            [
                RecommendedModelPayload {
                    task: "extraction".into(),
                    model_id: "claude-haiku-5-5".into(),
                },
                RecommendedModelPayload {
                    task: "page_writing".into(),
                    model_id: "claude-sonnet-5-5".into(),
                },
            ]
        );
    }

    #[test]
    fn a_blank_key_is_no_key() {
        let input = ProviderInput {
            name: "Work".into(),
            base_url: "https://api.example.com/v1".into(),
            needs_key: true,
            api_key: Some("   ".into()),
        };
        assert!(input.secret().is_none());
    }

    /// A library with a provider that lists one model, `cheap`, and a meeting recorded
    /// before the curator when `phase_1` (the backlog of a library upgraded from 0.1.0).
    fn library(phase_1: bool) -> (tempfile::TempDir, Library, Id, Option<Id>) {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(dir.path()).unwrap();
        let meeting = phase_1.then(|| {
            let meeting = library.create_meeting("it", 1_000).unwrap().id;
            // Sources created before `curator.since` are the backlog.
            let since = library.now() + 1;
            library
                .set_setting(
                    trama_core::storage::setting_key::CURATOR_SINCE,
                    &since.to_string(),
                )
                .unwrap();
            meeting
        });
        let provider = library
            .add_provider(&NewProvider {
                name: "Local".into(),
                base_url: "http://127.0.0.1:9/v1".into(),
                needs_key: false,
            })
            .unwrap();
        library
            .replace_catalog(
                provider.id,
                &[trama_core::storage::CatalogEntry {
                    model_id: "cheap".into(),
                    limits: Default::default(),
                }],
            )
            .unwrap();
        (dir, library, provider.id, meeting)
    }

    #[test]
    fn choosing_the_extraction_model_starts_a_backlog_that_never_started() {
        let (_dir, mut library, provider, meeting) = library(true);
        assert_eq!(library.next_backlog_source().unwrap(), None);

        // Other tasks, and leaving `extraction` without a model, start nothing.
        for (task, choice) in [
            (ModelTask::Summary, Some((provider, "cheap"))),
            (ModelTask::PageWriting, Some((provider, "cheap"))),
            (ModelTask::Extraction, None),
        ] {
            assert!(!save_task_model(&mut library, task, choice).unwrap());
            assert!(!library.curator_backlog_ready().unwrap());
        }

        let cheap = Some((provider, "cheap"));
        assert!(save_task_model(&mut library, ModelTask::Extraction, cheap).unwrap());
        assert!(library.curator_backlog().unwrap().started);
        assert_eq!(library.next_backlog_source().unwrap(), meeting);
        // The welcome is not shown any more, and choosing again changes nothing.
        assert!(!library.needs_curator_welcome().unwrap());
        assert!(!save_task_model(&mut library, ModelTask::Extraction, cheap).unwrap());
        // Leaving the task without a model later does not stop the backlog: its jobs wait
        // for a model.
        save_task_model(&mut library, ModelTask::Extraction, None).unwrap();
        assert!(library.curator_backlog_ready().unwrap());
    }

    #[test]
    fn a_backlog_started_by_the_welcome_is_left_as_it_is() {
        let (_dir, mut library, provider, _) = library(true);
        library.set_curator_backlog_ready().unwrap();
        let cheap = Some((provider, "cheap"));
        assert!(!save_task_model(&mut library, ModelTask::Extraction, cheap).unwrap());
        assert!(library.curator_backlog_ready().unwrap());
    }

    #[test]
    fn on_a_new_library_choosing_the_extraction_model_is_harmless() {
        let (_dir, mut library, provider, _) = library(false);
        let cheap = Some((provider, "cheap"));
        assert!(save_task_model(&mut library, ModelTask::Extraction, cheap).unwrap());
        let backlog = library.curator_backlog().unwrap();
        assert_eq!((backlog.total, backlog.remaining()), (0, 0));
        assert_eq!(library.next_backlog_source().unwrap(), None);
        // Nothing to read again either, and no pass is recorded.
        assert_eq!(library.next_backlog_reread().unwrap(), None);
        assert_eq!(
            library
                .setting(trama_core::storage::setting_key::CURATOR_BACKLOG_REREAD)
                .unwrap(),
            None
        );
        assert!(library.active_jobs().unwrap().is_empty());
    }
}
