//! AI providers, their model catalogue and the model chosen for each task.
//!
//! Only configuration lives here. API keys are kept in the macOS Keychain: a provider
//! stores the name of its Keychain item ([`Provider::key_ref`]), never the key. The HTTP
//! client and the Keychain access live in [`crate::providers`].

use rusqlite::{Connection, OptionalExtension, Row, params};

use super::{Id, Library, Result, StorageError, Timestamp, enum_column, id_column, new_id};

/// Prefix of the Keychain service that holds a provider's API key; the provider id follows.
pub const PROVIDER_KEY_SERVICE_PREFIX: &str = "trama-provider-";

text_enum! {
    /// Work that needs a language model; each task uses the model the user chose for it.
    ModelTask {
        /// Title, summary and key points of a source.
        Summary = "summary",
        /// The curator's assignment, extraction and filter (ADR 0009), on a cheap model.
        Extraction = "extraction",
        /// The overviews of the project and person pages (ADR 0009, "Pages"), on a strong
        /// model.
        PageWriting = "page_writing",
        /// Answers to the user's questions, with their sources (#432, *Ask*).
        Answers = "answers",
        /// The vectors of the library's pieces and of the questions, to find what is said
        /// in other words (#432). The only task that does not chat: an embedding model.
        Embeddings = "embeddings",
    }
}

impl ModelTask {
    /// Every task, in the order the interface lists them.
    pub const ALL: &[ModelTask] = &[
        ModelTask::Summary,
        ModelTask::Extraction,
        ModelTask::PageWriting,
        ModelTask::Answers,
        ModelTask::Embeddings,
    ];

    /// Whether the task's model writes replies: every task but *Embeddings*, whose model
    /// only reads. A model that writes needs its context window known and, under an
    /// enforced budget, a price for what it writes.
    pub fn writes(self) -> bool {
        self != ModelTask::Embeddings
    }
}

/// An OpenAI-compatible endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Provider {
    pub id: Id,
    /// Chosen by the user.
    pub name: String,
    /// Base URL of the API, without a trailing slash, for example `https://api.example.com/v1`.
    pub base_url: String,
    /// Keychain service that holds the API key; `None` for providers that need no key
    /// (a local server).
    pub key_ref: Option<String>,
    /// Last successful read of the model catalogue.
    pub catalog_fetched_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// A provider to add.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewProvider {
    pub name: String,
    pub base_url: String,
    /// Whether the provider needs an API key, kept in the Keychain.
    pub needs_key: bool,
}

/// Token limits of a model. Never hard-coded (principle A4): they come from the
/// provider's catalogue or from the user.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ModelLimits {
    /// Context window: prompt and reply together.
    pub context_tokens: Option<u32>,
    /// Longest reply.
    pub max_output_tokens: Option<u32>,
}

impl ModelLimits {
    /// Each limit of `self`, or of `fallback` where `self` has none.
    pub fn or(self, fallback: ModelLimits) -> ModelLimits {
        ModelLimits {
            context_tokens: self.context_tokens.or(fallback.context_tokens),
            max_output_tokens: self.max_output_tokens.or(fallback.max_output_tokens),
        }
    }
}

/// Prices of a model, set by the user to track what calls cost. Per million tokens, in
/// millionths of the currency unit (see [`crate::storage::UsageSettings::currency`]): 3
/// dollars per million tokens is `3_000_000`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ModelPrices {
    /// Price of a million prompt tokens.
    pub input_micros: Option<u64>,
    /// Price of a million reply tokens.
    pub output_micros: Option<u64>,
}

impl ModelPrices {
    /// What a call costs, in millionths of the currency unit, rounded to the nearest; `None`
    /// if a price it needs is unknown.
    pub fn cost_micros(self, input_tokens: u64, output_tokens: u64) -> Option<u64> {
        let part = |tokens: u64, price: Option<u64>| match (tokens, price) {
            (0, _) => Some(0u128),
            (tokens, Some(price)) => Some(u128::from(tokens) * u128::from(price)),
            (_, None) => None,
        };
        let total = part(input_tokens, self.input_micros)?
            .saturating_add(part(output_tokens, self.output_micros)?)
            .saturating_add(500_000);
        Some(u64::try_from(total / 1_000_000).unwrap_or(u64::MAX))
    }
}

/// A model offered by a provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderModel {
    pub provider_id: Id,
    /// The model id as the provider names it.
    pub model_id: String,
    /// Listed by the provider at the last catalogue read. A model that disappears is
    /// kept, with the user's overrides, so a task that uses it fails with a clear error.
    pub listed: bool,
    /// Limits read from the catalogue.
    pub catalog: ModelLimits,
    /// Limits set by the user, for providers that don't expose them or expose wrong ones.
    pub overrides: ModelLimits,
    /// Prices set by the user.
    pub prices: ModelPrices,
    /// How much the user asks the model to reason: the word sent to the provider as
    /// `reasoning_effort` with every request (`low`, `high`, `off`, as the provider names
    /// its levels). `None` sends nothing and the model decides.
    pub reasoning_effort: Option<String>,
    pub updated_at: Timestamp,
}

impl ProviderModel {
    /// The limits in effect: the user's overrides, then the catalogue.
    pub fn limits(&self) -> ModelLimits {
        self.overrides.or(self.catalog)
    }
}

/// One model read from a provider's catalogue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogEntry {
    pub model_id: String,
    pub limits: ModelLimits,
}

/// The model chosen for a task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskModel {
    pub task: ModelTask,
    pub provider_id: Id,
    pub model_id: String,
    pub updated_at: Timestamp,
}

const PROVIDER_COLUMNS: &str =
    "id, name, base_url, key_ref, catalog_fetched_at, created_at, updated_at";

const MODEL_COLUMNS: &str = "provider_id, model_id, listed, context_tokens, max_output_tokens, \
     context_tokens_override, max_output_tokens_override, updated_at, input_price_micros, \
     output_price_micros, reasoning_effort";

fn provider_row(row: &Row<'_>) -> rusqlite::Result<Provider> {
    Ok(Provider {
        id: id_column(row, 0)?,
        name: row.get(1)?,
        base_url: row.get(2)?,
        key_ref: row.get(3)?,
        catalog_fetched_at: row.get(4)?,
        created_at: row.get(5)?,
        updated_at: row.get(6)?,
    })
}

/// A price column; the schema keeps prices non-negative.
fn price_column(row: &Row<'_>, index: usize) -> rusqlite::Result<Option<u64>> {
    Ok(row
        .get::<_, Option<i64>>(index)?
        .and_then(|price| u64::try_from(price).ok()))
}

fn model_row(row: &Row<'_>) -> rusqlite::Result<ProviderModel> {
    Ok(ProviderModel {
        provider_id: id_column(row, 0)?,
        model_id: row.get(1)?,
        listed: row.get(2)?,
        catalog: ModelLimits {
            context_tokens: row.get(3)?,
            max_output_tokens: row.get(4)?,
        },
        overrides: ModelLimits {
            context_tokens: row.get(5)?,
            max_output_tokens: row.get(6)?,
        },
        prices: ModelPrices {
            input_micros: price_column(row, 8)?,
            output_micros: price_column(row, 9)?,
        },
        reasoning_effort: row.get(10)?,
        updated_at: row.get(7)?,
    })
}

fn task_model_row(row: &Row<'_>) -> rusqlite::Result<TaskModel> {
    Ok(TaskModel {
        task: enum_column(row, 0)?,
        provider_id: id_column(row, 1)?,
        model_id: row.get(2)?,
        updated_at: row.get(3)?,
    })
}

/// Why a provider's name or URL is refused, as a stable code the interface translates.
pub mod provider_input_error {
    /// The name is empty.
    pub const NAME_REQUIRED: &str = "name_required";
    /// The URL doesn't start with `http://` or `https://`.
    pub const URL_SCHEME: &str = "url_scheme";
    /// The URL has no host, or has credentials or spaces in it.
    pub const URL_INVALID: &str = "url_invalid";
    /// Plain `http://` to a host that isn't local.
    pub const URL_INSECURE: &str = "url_insecure";

    /// Every code, for the translation tests.
    pub const ALL: &[&str] = &[NAME_REQUIRED, URL_SCHEME, URL_INVALID, URL_INSECURE];
}

/// The longest word a provider is sent as `reasoning_effort`.
const REASONING_EFFORT_MAX: usize = 32;

/// The word to store for a model's reasoning: trimmed and in lower case, `None` when there
/// is none. Providers name their levels differently (`low`, `high`, `off`, `none`,
/// `minimal`, `xhigh`), so any short word of letters, digits, `-` and `_` is kept; anything
/// else is not a level and is refused.
pub fn reasoning_effort_word(effort: Option<&str>) -> Result<Option<String>> {
    let word = effort.map(str::trim).filter(|word| !word.is_empty());
    let Some(word) = word else {
        return Ok(None);
    };
    let short = word.len() <= REASONING_EFFORT_MAX;
    let plain = word
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !(short && plain) {
        return Err(StorageError::Invalid(
            "a reasoning effort is one short word",
        ));
    }
    Ok(Some(word.to_ascii_lowercase()))
}

/// Checks a provider's name and URL as [`Library::add_provider`] does, and says what is
/// wrong as a [`provider_input_error`] code; `None` when both are acceptable.
pub fn check_provider_input(name: &str, base_url: &str) -> Option<&'static str> {
    if name.trim().is_empty() {
        return Some(provider_input_error::NAME_REQUIRED);
    }
    base_url_error(base_url).err()
}

/// Trims a provider name and refuses an empty one.
fn clean_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(StorageError::Invalid("a provider needs a name"));
    }
    Ok(name.to_owned())
}

/// Checks a base URL and removes trailing slashes. Plain `http://` would send the API key
/// and the user's text in clear, so it is accepted only for local servers (Ollama, LM
/// Studio, a gateway on the local network): loopback, private and link-local addresses,
/// `localhost` and `.local` names. Every other host needs `https://`.
fn clean_base_url(url: &str) -> Result<String> {
    base_url_error(url).map_err(|code| {
        StorageError::Invalid(match code {
            provider_input_error::URL_SCHEME => {
                "a provider URL must start with http:// or https://"
            }
            provider_input_error::URL_INSECURE => {
                "plain http:// is allowed only for local servers; use https://"
            }
            _ => "invalid provider URL",
        })
    })
}

/// The cleaned base URL, or the [`provider_input_error`] code that refuses it.
fn base_url_error(url: &str) -> std::result::Result<String, &'static str> {
    let url = url.trim().trim_end_matches('/');
    let (secure, rest) = if let Some(rest) = url.strip_prefix("https://") {
        (true, rest)
    } else if let Some(rest) = url.strip_prefix("http://") {
        (false, rest)
    } else {
        return Err(provider_input_error::URL_SCHEME);
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() || authority.contains('@') || rest.chars().any(char::is_whitespace) {
        return Err(provider_input_error::URL_INVALID);
    }
    if !secure && !is_local_host(host_of(authority)) {
        return Err(provider_input_error::URL_INSECURE);
    }
    Ok(url.to_owned())
}

/// The origin of a provider URL: scheme, host (lowercase) and port, with the default port
/// written out, for example `https://api.example.com:443`. `None` for a URL a provider
/// can't have. An API key belongs to one origin and is never sent to another.
pub fn url_origin(url: &str) -> Option<String> {
    let url = base_url_error(url).ok()?;
    let (scheme, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = host_of(authority).to_ascii_lowercase();
    let port = match authority.strip_prefix('[') {
        Some(v6) => v6.split_once("]:").map(|(_, port)| port),
        None => authority.rsplit_once(':').map(|(_, port)| port),
    }
    .filter(|port| !port.is_empty())
    .map(str::to_owned)
    .unwrap_or_else(|| if scheme == "https" { "443" } else { "80" }.to_owned());
    Some(format!("{scheme}://{host}:{port}"))
}

/// Whether a provider URL points to this computer or to the local network (loopback,
/// private and link-local addresses, `localhost` and `.local` names): a model the user
/// runs on their own hardware. `false` for a URL a provider can't have.
pub fn url_is_local(url: &str) -> bool {
    let Ok(url) = base_url_error(url) else {
        return false;
    };
    let rest = url.split_once("://").map_or("", |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    is_local_host(host_of(authority))
}

/// The host of an authority (`host:port`, `[v6]:port`), without brackets or port.
fn host_of(authority: &str) -> &str {
    if let Some(v6) = authority.strip_prefix('[') {
        return v6.split(']').next().unwrap_or_default();
    }
    authority
        .rsplit_once(':')
        .map_or(authority, |(host, _)| host)
}

/// Whether a host is this machine or the local network.
fn is_local_host(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    if host == "localhost" || host.ends_with(".localhost") || host.ends_with(".local") {
        return true;
    }
    match host.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(ip)) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
        Ok(std::net::IpAddr::V6(ip)) => {
            ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local()
        }
        Err(_) => false,
    }
}

/// Refuses a limit of zero, which would make every call fail.
fn check_limits(limits: ModelLimits) -> Result<()> {
    if limits.context_tokens == Some(0) || limits.max_output_tokens == Some(0) {
        return Err(StorageError::Invalid("model limits must be positive"));
    }
    Ok(())
}

fn load_provider(conn: &Connection, id: Id) -> Result<Provider> {
    conn.query_row(
        &format!("SELECT {PROVIDER_COLUMNS} FROM provider WHERE id = ?1"),
        [id.to_string()],
        provider_row,
    )
    .optional()?
    .ok_or_else(|| StorageError::not_found("provider", id))
}

fn load_model(conn: &Connection, provider_id: Id, model_id: &str) -> Result<ProviderModel> {
    conn.query_row(
        &format!(
            "SELECT {MODEL_COLUMNS} FROM provider_model WHERE provider_id = ?1 AND model_id = ?2"
        ),
        params![provider_id.to_string(), model_id],
        model_row,
    )
    .optional()?
    .ok_or_else(|| StorageError::not_found("model", format!("{provider_id}/{model_id}")))
}

/// The prices of a model, `None` if the library doesn't know the model.
pub(super) fn load_model_prices(
    conn: &Connection,
    provider_id: Id,
    model_id: &str,
) -> Result<Option<ModelPrices>> {
    Ok(conn
        .query_row(
            "SELECT input_price_micros, output_price_micros FROM provider_model
             WHERE provider_id = ?1 AND model_id = ?2",
            params![provider_id.to_string(), model_id],
            |row| {
                Ok(ModelPrices {
                    input_micros: price_column(row, 0)?,
                    output_micros: price_column(row, 1)?,
                })
            },
        )
        .optional()?)
}

impl Library {
    /// Adds a provider. If it needs a key, the caller stores the key in the Keychain
    /// under [`Provider::key_ref`].
    pub fn add_provider(&mut self, new: &NewProvider) -> Result<Provider> {
        let name = clean_name(&new.name)?;
        let base_url = clean_base_url(&new.base_url)?;
        let id = new_id();
        let key_ref = new
            .needs_key
            .then(|| format!("{PROVIDER_KEY_SERVICE_PREFIX}{id}"));
        let now = self.now();
        self.conn.execute(
            "INSERT INTO provider (id, name, base_url, key_ref, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
            params![id.to_string(), name, base_url, key_ref, now],
        )?;
        load_provider(&self.conn, id)
    }

    /// A provider.
    pub fn provider(&self, id: Id) -> Result<Provider> {
        load_provider(&self.conn, id)
    }

    /// Every provider, in the order they were added.
    pub fn providers(&self) -> Result<Vec<Provider>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {PROVIDER_COLUMNS} FROM provider ORDER BY created_at, id"
        ))?;
        let rows = stmt.query_map([], provider_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Renames a provider or changes its URL. The model catalogue is kept: read it again
    /// if the URL now points elsewhere. The Keychain key is not touched: clients use
    /// [`crate::providers::update_provider`], which refuses to keep a key when the URL moves
    /// to another origin.
    pub fn update_provider(&mut self, id: Id, name: &str, base_url: &str) -> Result<Provider> {
        let name = clean_name(name)?;
        let base_url = clean_base_url(base_url)?;
        let now = self.now();
        let changed = self.conn.execute(
            "UPDATE provider SET name = ?2, base_url = ?3, updated_at = ?4 WHERE id = ?1",
            params![id.to_string(), name, base_url, now],
        )?;
        if changed == 0 {
            return Err(StorageError::not_found("provider", id));
        }
        load_provider(&self.conn, id)
    }

    /// Removes a provider with its models; tasks that used one of them are left without a
    /// model. Returns the removed provider, so the caller can delete its Keychain item.
    pub fn remove_provider(&mut self, id: Id) -> Result<Provider> {
        let tx = self.conn.savepoint()?;
        let provider = load_provider(&tx, id)?;
        tx.execute("DELETE FROM provider WHERE id = ?1", [id.to_string()])?;
        tx.commit()?;
        Ok(provider)
    }

    /// Stores a catalogue just read from the provider. Listed models get the catalogue's
    /// limits; models no longer listed are kept, marked as not listed. The user's
    /// overrides are never touched.
    pub fn replace_catalog(&mut self, provider_id: Id, entries: &[CatalogEntry]) -> Result<()> {
        let now = self.now();
        let tx = self.conn.savepoint()?;
        load_provider(&tx, provider_id)?;
        let provider = provider_id.to_string();
        tx.execute(
            "UPDATE provider_model SET listed = 0, updated_at = ?2
             WHERE provider_id = ?1 AND listed = 1",
            params![provider, now],
        )?;
        {
            let mut upsert = tx.prepare(
                "INSERT INTO provider_model
                     (provider_id, model_id, listed, context_tokens, max_output_tokens, updated_at)
                 VALUES (?1, ?2, 1, ?3, ?4, ?5)
                 ON CONFLICT (provider_id, model_id) DO UPDATE SET
                     listed = 1,
                     context_tokens = excluded.context_tokens,
                     max_output_tokens = excluded.max_output_tokens,
                     updated_at = excluded.updated_at",
            )?;
            for entry in entries {
                if entry.model_id.trim().is_empty() {
                    return Err(StorageError::Invalid("a model needs an id"));
                }
                // A provider reporting 0 means "unknown", not a real limit.
                let limits = ModelLimits {
                    context_tokens: entry.limits.context_tokens.filter(|&n| n > 0),
                    max_output_tokens: entry.limits.max_output_tokens.filter(|&n| n > 0),
                };
                upsert.execute(params![
                    provider,
                    entry.model_id,
                    limits.context_tokens,
                    limits.max_output_tokens,
                    now
                ])?;
            }
        }
        tx.execute(
            "UPDATE provider SET catalog_fetched_at = ?2, updated_at = ?2 WHERE id = ?1",
            params![provider, now],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The models of a provider, listed ones first, then by id.
    pub fn provider_models(&self, provider_id: Id) -> Result<Vec<ProviderModel>> {
        load_provider(&self.conn, provider_id)?;
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {MODEL_COLUMNS} FROM provider_model WHERE provider_id = ?1
             ORDER BY listed DESC, model_id"
        ))?;
        let rows = stmt.query_map([provider_id.to_string()], model_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// One model of a provider.
    pub fn provider_model(&self, provider_id: Id, model_id: &str) -> Result<ProviderModel> {
        load_model(&self.conn, provider_id, model_id)
    }

    /// Sets the user's limits for a model (`None` clears one). A model the catalogue
    /// doesn't list is added, for providers without a usable catalogue.
    pub fn set_model_overrides(
        &mut self,
        provider_id: Id,
        model_id: &str,
        overrides: ModelLimits,
    ) -> Result<ProviderModel> {
        let model_id = model_id.trim();
        if model_id.is_empty() {
            return Err(StorageError::Invalid("a model needs an id"));
        }
        check_limits(overrides)?;
        let now = self.now();
        let tx = self.conn.savepoint()?;
        load_provider(&tx, provider_id)?;
        tx.execute(
            "INSERT INTO provider_model (provider_id, model_id, listed,
                 context_tokens_override, max_output_tokens_override, updated_at)
             VALUES (?1, ?2, 0, ?3, ?4, ?5)
             ON CONFLICT (provider_id, model_id) DO UPDATE SET
                 context_tokens_override = excluded.context_tokens_override,
                 max_output_tokens_override = excluded.max_output_tokens_override,
                 updated_at = excluded.updated_at",
            params![
                provider_id.to_string(),
                model_id,
                overrides.context_tokens,
                overrides.max_output_tokens,
                now
            ],
        )?;
        let model = load_model(&tx, provider_id, model_id)?;
        tx.commit()?;
        Ok(model)
    }

    /// Sets the user's prices for a model (`None` clears one). A model the catalogue doesn't
    /// list is added, as [`Library::set_model_overrides`] does. Usage already recorded keeps
    /// the cost computed when it happened.
    pub fn set_model_prices(
        &mut self,
        provider_id: Id,
        model_id: &str,
        prices: ModelPrices,
    ) -> Result<ProviderModel> {
        let model_id = model_id.trim();
        if model_id.is_empty() {
            return Err(StorageError::Invalid("a model needs an id"));
        }
        let to_sql = |price: Option<u64>| {
            price
                .map(i64::try_from)
                .transpose()
                .map_err(|_| StorageError::Invalid("price too large"))
        };
        let (input, output) = (to_sql(prices.input_micros)?, to_sql(prices.output_micros)?);
        let now = self.now();
        let tx = self.conn.savepoint()?;
        load_provider(&tx, provider_id)?;
        tx.execute(
            "INSERT INTO provider_model (provider_id, model_id, listed,
                 input_price_micros, output_price_micros, updated_at)
             VALUES (?1, ?2, 0, ?3, ?4, ?5)
             ON CONFLICT (provider_id, model_id) DO UPDATE SET
                 input_price_micros = excluded.input_price_micros,
                 output_price_micros = excluded.output_price_micros,
                 updated_at = excluded.updated_at",
            params![provider_id.to_string(), model_id, input, output, now],
        )?;
        let model = load_model(&tx, provider_id, model_id)?;
        tx.commit()?;
        Ok(model)
    }

    /// Sets how much a model is asked to reason (`None` or an empty word: the model
    /// decides). The word is the provider's own and is sent as it is, so it is only checked
    /// to be one short word ([`reasoning_effort_word`]). A model the catalogue doesn't list
    /// is added, as [`Library::set_model_overrides`] does.
    pub fn set_model_reasoning(
        &mut self,
        provider_id: Id,
        model_id: &str,
        effort: Option<&str>,
    ) -> Result<ProviderModel> {
        let model_id = model_id.trim();
        if model_id.is_empty() {
            return Err(StorageError::Invalid("a model needs an id"));
        }
        let effort = reasoning_effort_word(effort)?;
        let now = self.now();
        let tx = self.conn.savepoint()?;
        load_provider(&tx, provider_id)?;
        tx.execute(
            "INSERT INTO provider_model (provider_id, model_id, listed, reasoning_effort,
                 updated_at)
             VALUES (?1, ?2, 0, ?3, ?4)
             ON CONFLICT (provider_id, model_id) DO UPDATE SET
                 reasoning_effort = excluded.reasoning_effort,
                 updated_at = excluded.updated_at",
            params![provider_id.to_string(), model_id, effort, now],
        )?;
        let model = load_model(&tx, provider_id, model_id)?;
        tx.commit()?;
        Ok(model)
    }

    /// Chooses the model for a task. The model must be known (read from the catalogue or
    /// added with [`Library::set_model_overrides`]).
    pub fn set_task_model(
        &mut self,
        task: ModelTask,
        provider_id: Id,
        model_id: &str,
    ) -> Result<TaskModel> {
        let now = self.now();
        let tx = self.conn.savepoint()?;
        load_model(&tx, provider_id, model_id)?;
        tx.execute(
            "INSERT INTO task_model (task, provider_id, model_id, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (task) DO UPDATE SET
                 provider_id = excluded.provider_id,
                 model_id = excluded.model_id,
                 updated_at = excluded.updated_at",
            params![task.as_str(), provider_id.to_string(), model_id, now],
        )?;
        tx.commit()?;
        // Jobs that waited for a model of this task can run now.
        self.resume_jobs_waiting_for_model()?;
        Ok(TaskModel {
            task,
            provider_id,
            model_id: model_id.to_owned(),
            updated_at: now,
        })
    }

    /// The model chosen for a task, if any.
    pub fn task_model(&self, task: ModelTask) -> Result<Option<TaskModel>> {
        Ok(self
            .conn
            .query_row(
                "SELECT task, provider_id, model_id, updated_at FROM task_model WHERE task = ?1",
                [task.as_str()],
                task_model_row,
            )
            .optional()?)
    }

    /// Every task that has a model.
    pub fn task_models(&self) -> Result<Vec<TaskModel>> {
        let mut stmt = self.conn.prepare(
            "SELECT task, provider_id, model_id, updated_at FROM task_model ORDER BY task",
        )?;
        let rows = stmt.query_map([], task_model_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The user chooses the model of a task (`Some((provider, model))`), or leaves the
    /// task without one, in one transaction. Choosing a model for `extraction` also
    /// starts the curator's backlog if it never started (#117), as answering the phase 2
    /// welcome does: a library upgraded from 0.1.0 whose welcome was never shown (the user
    /// already had a name) would otherwise never read its phase 1 sources. A new library
    /// has no backlog, so there it changes nothing. Returns whether the backlog started
    /// now: the caller then asks the runner for a sweep.
    pub fn choose_task_model(
        &mut self,
        task: ModelTask,
        choice: Option<(Id, &str)>,
    ) -> Result<bool> {
        self.transaction(|library| {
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
        })
    }

    /// Leaves a task without a model.
    pub fn clear_task_model(&mut self, task: ModelTask) -> Result<()> {
        self.conn
            .execute("DELETE FROM task_model WHERE task = ?1", [task.as_str()])?;
        Ok(())
    }

    /// The provider and model chosen for a task, if any.
    pub fn resolve_task_model(&self, task: ModelTask) -> Result<Option<(Provider, ProviderModel)>> {
        let Some(choice) = self.task_model(task)? else {
            return Ok(None);
        };
        let provider = load_provider(&self.conn, choice.provider_id)?;
        let model = load_model(&self.conn, choice.provider_id, &choice.model_id)?;
        Ok(Some((provider, model)))
    }
}

#[cfg(test)]
mod tests;
