//! Bridge between the AI providers and the frontend: providers, their catalogue, limits
//! and prices, and the model of each task. API keys go from the frontend straight to the
//! Keychain; the frontend only ever learns whether a key is stored, never the key.

use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use trama_core::curator::thresholds;
use trama_core::jobs::lock;
use trama_core::providers::{self, ClientConfig, Keychain, ProviderError, Secret, SecretStore};
use trama_core::storage::{
    Id, ModelLimits, ModelPrices, ModelTask, NewProvider, Provider, ProviderModel,
    check_provider_input, reasoning_effort_word,
};

use crate::command::{CommandError, CommandResult, blocking, core};
use crate::settings::{INVALID_SETTING, storage_code};

/// A model of a provider, as the frontend sees it. Prices are per million tokens in
/// millionths of the currency unit.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
// Only the TypeScript name, which `models::ModelPayload` would also take; specta reads
// it from serde, and a struct's name never reaches its JSON.
#[cfg_attr(test, serde(rename = "ProviderModel"))]
pub struct ModelPayload {
    pub model_id: String,
    pub listed: bool,
    pub catalog_context_tokens: Option<u32>,
    pub catalog_max_output_tokens: Option<u32>,
    pub context_tokens_override: Option<u32>,
    pub max_output_tokens_override: Option<u32>,
    pub input_price_micros: Option<u64>,
    pub output_price_micros: Option<u64>,
    /// How much the user asks it to reason, in the provider's own word; `None` when the
    /// model decides.
    pub reasoning_effort: Option<String>,
    /// Whether the curator's review thresholds are calibrated for it
    /// (`trama_core::curator::thresholds`, which also knows `claude-haiku-5-5*`).
    pub calibrated: bool,
    /// The tasks it is the recommended model of.
    #[cfg_attr(test, specta(type = Vec<crate::bindings::unions::Task>))]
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
            reasoning_effort: model.reasoning_effort.clone(),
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
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct RecommendedModelPayload {
    #[cfg_attr(test, specta(type = crate::bindings::unions::Task))]
    pub task: String,
    pub model_id: String,
}

/// A provider, as the frontend sees it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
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
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct TaskModelPayload {
    #[cfg_attr(test, specta(type = crate::bindings::unions::Task))]
    pub task: String,
    pub provider_id: String,
    pub model_id: String,
}

/// A provider to add or change. `api_key` is set only when the user typed one.
#[derive(Deserialize)]
#[cfg_attr(test, derive(specta::Type))]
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

/// Limits, prices and reasoning the user set for a model; `None` clears one.
#[derive(Debug, Deserialize)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ModelSettingsInput {
    pub provider_id: String,
    pub model_id: String,
    pub context_tokens: Option<u32>,
    pub max_output_tokens: Option<u32>,
    pub input_price_micros: Option<u64>,
    pub output_price_micros: Option<u64>,
    /// The word sent to the provider as `reasoning_effort`; `None` or empty sends nothing.
    pub reasoning_effort: Option<String>,
}

/// A provider error as a code for the frontend and diagnostics.
fn provider_code(err: ProviderError) -> CommandError {
    trama_core::diagnostic!("WARN", "provider operation failed: {}", err.code());
    CommandError::new(err.code())
}

/// An id of Settings: one that is not an id is a value that can't be saved
/// (`invalid_setting`, which Settings translates).
fn parse_id(id: &str) -> CommandResult<Id> {
    crate::command::parse_id(id).map_err(|_| CommandError::new(INVALID_SETTING))
}

fn parse_task(task: &str) -> CommandResult<ModelTask> {
    task.parse().map_err(|_| CommandError::new(INVALID_SETTING))
}

fn has_key(provider: &Provider) -> bool {
    provider.key_ref.as_deref().is_some_and(|service| {
        Keychain
            .get(service)
            .inspect_err(|_| trama_core::diagnostic!("WARN", "cannot read a provider key"))
            .is_ok_and(|key| key.is_some())
    })
}

fn provider_payload(app: &AppHandle, provider: &Provider) -> CommandResult<ProviderPayload> {
    let models = {
        let core = core(app)?;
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
#[cfg_attr(test, specta::specta)]
pub async fn list_providers(app: AppHandle) -> CommandResult<Vec<ProviderPayload>> {
    blocking(app, |app| {
        let providers = {
            let core = core(app)?;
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
#[cfg_attr(test, specta::specta)]
pub async fn add_provider(app: AppHandle, input: ProviderInput) -> CommandResult<ProviderPayload> {
    blocking(app, move |app| {
        if let Some(code) = check_provider_input(&input.name, &input.base_url) {
            return Err(CommandError::new(code));
        }
        let provider = {
            let core = core(app)?;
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
#[cfg_attr(test, specta::specta)]
pub async fn update_provider(
    app: AppHandle,
    id: String,
    input: ProviderInput,
) -> CommandResult<ProviderPayload> {
    blocking(app, move |app| {
        let id = parse_id(&id)?;
        if let Some(code) = check_provider_input(&input.name, &input.base_url) {
            return Err(CommandError::new(code));
        }
        let provider = {
            let core = core(app)?;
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
#[cfg_attr(test, specta::specta)]
pub async fn remove_provider(app: AppHandle, id: String) -> CommandResult<()> {
    blocking(app, move |app| {
        let id = parse_id(&id)?;
        let core = core(app)?;
        let mut library = lock(&core.library);
        providers::remove_provider(&mut library, &Keychain, id).map_err(provider_code)
    })
    .await
}

/// Tests the connection by reading the provider's model catalogue, and stores it.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn test_provider(app: AppHandle, id: String) -> CommandResult<ProviderPayload> {
    blocking(app, move |app| {
        let id = parse_id(&id)?;
        let library = core(app)?.library.clone();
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

/// Sets the limits, the prices and the reasoning of a model, adding it if the catalogue
/// doesn't list it. A reasoning that is not one short word is refused before anything is
/// saved.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn set_model_settings(
    app: AppHandle,
    input: ModelSettingsInput,
) -> CommandResult<ModelPayload> {
    blocking(app, move |app| {
        let provider_id = parse_id(&input.provider_id)?;
        let effort =
            reasoning_effort_word(input.reasoning_effort.as_deref()).map_err(storage_code)?;
        let core = core(app)?;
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
        library
            .set_model_prices(
                provider_id,
                &input.model_id,
                ModelPrices {
                    input_micros: input.input_price_micros,
                    output_micros: input.output_price_micros,
                },
            )
            .map_err(storage_code)?;
        let model = library
            .set_model_reasoning(provider_id, &input.model_id, effort.as_deref())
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
#[cfg_attr(test, specta::specta)]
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
#[cfg_attr(test, specta::specta)]
pub async fn task_models(app: AppHandle) -> CommandResult<Vec<TaskModelPayload>> {
    blocking(app, |app| {
        let core = core(app)?;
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

/// Chooses the model of a task, or leaves the task without one; choosing the extraction
/// model may start the curator's backlog (`Library::choose_task_model`).
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn set_task_model(
    app: AppHandle,
    task: String,
    choice: Option<TaskModelPayload>,
) -> CommandResult<()> {
    blocking(app, move |app| {
        let task = parse_task(&task)?;
        let core = core(app)?;
        let chosen = choice.is_some();
        let choice = match &choice {
            Some(choice) => Some((parse_id(&choice.provider_id)?, choice.model_id.as_str())),
            None => None,
        };
        let backlog_started = lock(&core.library)
            .choose_task_model(task, choice)
            .map_err(storage_code)?;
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
                reasoning_effort: None,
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
}
