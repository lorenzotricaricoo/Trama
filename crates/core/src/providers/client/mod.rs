//! The OpenAI-compatible HTTP client.
//!
//! Blocking on purpose: provider calls run inside background jobs, on the runner's worker
//! thread. Every call has a timeout; transient failures (timeouts, network errors, HTTP 429
//! and 5xx) are retried with exponential backoff, honouring `Retry-After`; a timed-out
//! completion at most once, and never for a model on this computer
//! ([`ClientConfig::for_local_model`]). Replies are
//! checked before they are returned: truncated, filtered or empty replies become coded
//! errors, and structured replies go through [`super::structured`] (principle A4).
//!
//! A reply is truncated when the provider says it stopped at the output limit
//! (`finish_reason` `length` or `max_tokens`) or when its usage shows it spent every
//! output token it was allowed: some providers close a cut structured reply and report
//! `stop`, so it reads as valid JSON missing its last fields (#140). A truncated reply is
//! asked again with twice the output limit, while the model allows it
//! (`MAX_OUTPUT_RAISES` times per call, across its attempts: [`OutputLimit`]), before
//! the call fails with `truncated`.

mod embeddings;
pub use embeddings::EMBEDDING_BATCH;
mod reply;
#[cfg(test)]
mod tests;
mod types;

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig};

use super::catalog::parse_catalog;
use super::error::{ErrorKind, ProviderError};
use super::secrets::Secret;
use super::structured::parse_structured;
use crate::storage::{CatalogEntry, ModelLimits};

use reply::{parse_chat_reply, parse_usage, retry_after};
pub use types::{
    BadReply, BadReplyHook, ChatReply, ChatRequest, ClientConfig, JsonSchema, Message, MessageRole,
    RequestGuard, RetryPolicy, StructuredCall, StructuredHook, StructuredReply, TokenUsage,
    UsageHook,
};

/// Largest reply body read, to protect memory from a misbehaving endpoint.
const MAX_BODY_BYTES: u64 = 32 * 1024 * 1024;

/// Characters of a failed reply kept in an error's detail.
const DETAIL_CHARS: usize = 300;

/// Tokens added per message for the chat format's framing, in the prompt estimate.
const MESSAGE_OVERHEAD_TOKENS: u32 = 8;

/// How many times a truncated reply is asked again with twice the output limit.
pub(crate) const MAX_OUTPUT_RAISES: u32 = 2;

/// Largest output limit a truncated reply is asked again with when the model's own
/// limit is unknown. A model that refuses it (HTTP 400) fails the call as `truncated`.
pub(crate) const UNKNOWN_OUTPUT_CEILING: u32 = 16_384;

/// The output limit of a call, and how many times a truncated reply may be asked again
/// with twice the limit. The raises are counted per call: a reply asked again because it
/// was not valid JSON starts from the limit already raised, with the raises left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputLimit {
    /// Longest reply asked for first.
    pub tokens: u32,
    /// How many times a truncated reply may be asked again with twice the limit.
    pub raises: u32,
    /// The limit the call's timeout is sized for: a request with a larger limit waits
    /// longer, in proportion. The first limit, before any raise.
    pub base: u32,
}

impl OutputLimit {
    /// `tokens` first, raised up to `MAX_OUTPUT_RAISES` times.
    pub fn new(tokens: u32) -> Self {
        Self {
            tokens,
            raises: MAX_OUTPUT_RAISES,
            base: tokens,
        }
    }

    /// For the halves of a request whose reply `err` was still cut after its raises:
    /// they start at the limit it was cut at, with no raise of their own, so a halved
    /// request never climbs from its first limit again (#174). The timeout stays sized
    /// on the first limit of the whole call.
    pub fn for_halves(self, err: &ProviderError) -> Self {
        Self {
            tokens: err.output_limit.unwrap_or(self.tokens).max(self.tokens),
            raises: 0,
            base: self.base,
        }
    }

    /// The largest output limit a request of `messages` may reach from this one, its
    /// raises included, as the client raises it: within the model's limit
    /// (`UNKNOWN_OUTPUT_CEILING` when unknown) and the room the messages leave in the
    /// context window. The client may add the schema to the prompt, which leaves less
    /// room: this never says less than the client would reach.
    pub fn highest(self, messages: &[Message], limits: ModelLimits) -> u32 {
        let room = limits.context_tokens.map_or(u32::MAX, |context| {
            context.saturating_sub(estimate_prompt_tokens(messages))
        });
        let mut sent = limits
            .max_output_tokens
            .map_or(self.tokens, |limit| self.tokens.min(limit))
            .min(room);
        for _ in 0..self.raises {
            let ceiling = limits
                .max_output_tokens
                .unwrap_or_else(|| UNKNOWN_OUTPUT_CEILING.max(sent));
            let larger = sent.saturating_mul(2).min(ceiling).min(room);
            if larger <= sent {
                break;
            }
            sent = larger;
        }
        sent
    }
}

/// One call, across its attempts: the request with its output limit as raised so far, and
/// the raises it has left.
struct Call {
    request: ChatRequest,
    raises_left: u32,
    /// [`OutputLimit::base`].
    base: Option<u32>,
}

impl Call {
    fn new(request: &ChatRequest) -> Self {
        Self {
            request: request.clone(),
            raises_left: MAX_OUTPUT_RAISES,
            base: request.max_output_tokens,
        }
    }

    fn within(request: &ChatRequest, output: OutputLimit) -> Self {
        Self {
            request: ChatRequest {
                max_output_tokens: Some(output.tokens),
                ..request.clone()
            },
            raises_left: output.raises,
            base: Some(output.base),
        }
    }
}

/// A conservative estimate of the tokens in `text` (about three characters per token,
/// where real tokenizers average about four for English and Italian prose).
pub fn estimate_tokens(text: &str) -> u32 {
    u32::try_from(text.chars().count().div_ceil(3)).unwrap_or(u32::MAX)
}

/// Estimated prompt size of `messages`.
pub fn estimate_prompt_tokens(messages: &[Message]) -> u32 {
    messages.iter().fold(0u32, |sum, message| {
        sum.saturating_add(estimate_tokens(&message.content))
            .saturating_add(MESSAGE_OVERHEAD_TOKENS)
    })
}

/// How a structured reply is requested. Providers that refuse JSON schemas get a JSON
/// object request, and then a plain request, with the schema in the prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Text,
    JsonSchema,
    JsonObject,
    Prompted,
}

impl Format {
    fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::JsonSchema => "json_schema",
            Self::JsonObject => "json_object",
            Self::Prompted => "prompted",
        }
    }

    /// The next format down, after the provider refused this one.
    fn step_down(self) -> Self {
        match self {
            Self::JsonSchema => Self::JsonObject,
            _ => Self::Prompted,
        }
    }

    /// The format to ask again with after a reply off the schema: one that also puts the
    /// schema in the prompt, since some providers take a JSON schema request without
    /// holding the model to it (#342).
    fn with_schema_in_prompt(self) -> Self {
        match self {
            Self::JsonSchema => Self::JsonObject,
            other => other,
        }
    }
}

/// Pauses between retries; replaced in tests.
type Sleeper = Arc<dyn Fn(Duration) + Send + Sync>;

/// The field of a chat request that says how much the model should reason.
const REASONING_FIELD: &str = "reasoning_effort";

/// Whether a refused request was refused for its reasoning level: it asked for one, and the
/// provider's answer speaks of reasoning or of thinking ("unknown reasoning effort",
/// "invalid reasoning value", "does not support thinking": each service has its own
/// sentence). Providers name their levels differently, so the word the user set may not be
/// one this provider knows; without this the client would take the refusal for an
/// unsupported response format and step down through them all.
fn refuses_reasoning(body: Option<&Value>, answer: &str) -> bool {
    let answer = answer.to_ascii_lowercase();
    body.is_some_and(|body| body.get(REASONING_FIELD).is_some())
        && (answer.contains("reasoning") || answer.contains("thinking"))
}

/// A client for one provider.
#[derive(Clone)]
pub struct Client {
    base_url: String,
    key: Option<Secret>,
    agent: Agent,
    config: ClientConfig,
    sleep: Sleeper,
    usage_hook: Option<UsageHook>,
    request_guard: Option<RequestGuard>,
    bad_reply_hook: Option<BadReplyHook>,
    structured_hook: Option<StructuredHook>,
    structured_format: Arc<Mutex<Format>>,
    /// Truncated replies asked again with a larger limit, by this client and its clones.
    raises: Arc<AtomicU32>,
    /// Sent as `reasoning_effort` with every chat request: how much the user asks the model
    /// to reason. `None` sends nothing.
    reasoning_effort: Option<String>,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Client")
            .field("base_url", &self.base_url)
            .field("has_key", &self.key.is_some())
            .finish_non_exhaustive()
    }
}

pub(crate) fn http_agent_builder() -> ureq::config::ConfigBuilder<ureq::typestate::AgentScope> {
    Agent::config_builder()
        .http_status_as_error(false)
        // Trust the certificates the user trusts in macOS, company CAs included.
        .tls_config(
            TlsConfig::builder()
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .user_agent(concat!("Trama/", env!("CARGO_PKG_VERSION")))
}

impl Client {
    /// A client for the API at `base_url` (for example `https://api.example.com/v1`).
    pub fn new(base_url: &str, key: Option<Secret>, config: ClientConfig) -> Self {
        let agent = http_agent_builder()
            .timeout_per_call(Some(config.timeout))
            .timeout_connect(Some(config.connect_timeout))
            .build()
            .new_agent();
        Self {
            base_url: base_url.trim_end_matches('/').to_owned(),
            key,
            agent,
            config,
            sleep: Arc::new(std::thread::sleep),
            usage_hook: None,
            request_guard: None,
            bad_reply_hook: None,
            structured_hook: None,
            structured_format: Arc::new(Mutex::new(Format::JsonSchema)),
            raises: Arc::new(AtomicU32::new(0)),
            reasoning_effort: None,
        }
    }

    /// Asks the model to reason as much as `effort` says, in the provider's own word
    /// (`low`, `high`, `off`): it is sent as `reasoning_effort` with every chat request.
    /// `None` sends nothing and the model decides. A provider that refuses the word fails
    /// the call with `reasoning_rejected`.
    pub fn with_reasoning_effort(mut self, effort: Option<String>) -> Self {
        self.reasoning_effort = effort;
        self
    }

    /// How many truncated replies this client and its clones asked again with a larger
    /// output limit, for the log of a job.
    pub fn raises(&self) -> u32 {
        self.raises.load(Ordering::Relaxed)
    }

    /// Replaces how the client waits between retries; tests record the delays instead.
    pub fn with_sleeper(mut self, sleep: impl Fn(Duration) + Send + Sync + 'static) -> Self {
        self.sleep = Arc::new(sleep);
        self
    }

    /// Reports the tokens of every chat reply to `hook`, to track usage and cost.
    pub fn with_usage_hook(mut self, hook: UsageHook) -> Self {
        self.usage_hook = Some(hook);
        self
    }

    /// Reports the tokens of every chat reply to `hook` too, after the hook already set
    /// (the one that records them in the library, say), which keeps working.
    pub fn also_on_usage(mut self, hook: UsageHook) -> Self {
        self.usage_hook = Some(match self.usage_hook.take() {
            Some(first) => Arc::new(move |usage: TokenUsage| {
                first(usage);
                hook(usage);
            }),
            None => hook,
        });
        self
    }

    /// Tells `hook` when each structured call starts and how it ended; see
    /// [`StructuredCall`].
    pub fn with_structured_hook(mut self, hook: StructuredHook) -> Self {
        self.structured_hook = Some(hook);
        self
    }

    /// Asks `guard` before every chat request, retries included; a request it refuses is
    /// not sent and fails with the guard's error.
    pub fn with_request_guard(mut self, guard: RequestGuard) -> Self {
        self.request_guard = Some(guard);
        self
    }

    /// Hands every structured reply that fails its checks to `hook`, with what the model
    /// wrote. For the developer evaluation, which runs on invented sources: the app never
    /// sets it.
    pub fn with_bad_reply_hook(mut self, hook: BadReplyHook) -> Self {
        self.bad_reply_hook = Some(hook);
        self
    }

    /// The provider's model catalogue.
    pub fn list_models(&self) -> Result<Vec<CatalogEntry>, ProviderError> {
        let body = self.request("models", None, self.config.timeout)?;
        parse_catalog(&body).map_err(|err| self.scrub(err))
    }

    /// A chat completion, checked: never truncated, filtered or empty. A truncated reply
    /// is asked again with a larger output limit when the model allows it.
    pub fn chat(
        &self,
        request: &ChatRequest,
        limits: ModelLimits,
    ) -> Result<ChatReply, ProviderError> {
        let mut call = Call::new(request);
        self.with_content_retries(|| self.complete_raising(&mut call, limits, Format::Text, None))
    }

    /// A chat completion whose reply must be JSON following `schema`. Empty, invalid and
    /// degenerate replies are asked again, up to [`RetryPolicy::content_attempts`].
    pub fn chat_structured(
        &self,
        request: &ChatRequest,
        schema: &JsonSchema,
        limits: ModelLimits,
    ) -> Result<StructuredReply, ProviderError> {
        self.chat_structured_checked(request, schema, limits, &|_| Ok(()))
    }

    /// [`Self::chat_structured`] with a check of the task's own, run on the reply after
    /// the schema and the generic degenerate checks. A reply the check refuses with a bad
    /// content error (for example [`ErrorKind::Degenerate`]) is asked again, like an
    /// invalid one; any other error from the check ends the call.
    pub fn chat_structured_checked(
        &self,
        request: &ChatRequest,
        schema: &JsonSchema,
        limits: ModelLimits,
        check: &dyn Fn(&Value) -> Result<(), ProviderError>,
    ) -> Result<StructuredReply, ProviderError> {
        self.structured_call(Call::new(request), schema, limits, check)
    }

    /// [`Self::chat_structured_checked`] with `output` in place of the request's output
    /// limit: where it starts, and how many raises the call may make.
    pub fn chat_structured_within(
        &self,
        request: &ChatRequest,
        schema: &JsonSchema,
        limits: ModelLimits,
        output: OutputLimit,
        check: &dyn Fn(&Value) -> Result<(), ProviderError>,
    ) -> Result<StructuredReply, ProviderError> {
        self.structured_call(Call::within(request, output), schema, limits, check)
    }

    /// The attempts of a structured call. The attempts after a reply off the schema ask in
    /// the format that also puts the schema in the prompt
    /// ([`Format::with_schema_in_prompt`]), for this call only: the format the client
    /// keeps for its later calls is the one the provider accepted, stepped down only when
    /// it refused one. The reply key of the curator is made before this, from the
    /// messages and the schema, so it does not change with the format (#342).
    ///
    /// A call that ends on a bad reply says what each attempt got, in its detail: the
    /// format, the finish reason, the tokens and the check that failed (the paths missing
    /// or of the wrong type); the reply's text, which comes from the user's sources, is not
    /// added to it.
    fn structured_call(
        &self,
        mut call: Call,
        schema: &JsonSchema,
        limits: ModelLimits,
        check: &dyn Fn(&Value) -> Result<(), ProviderError>,
    ) -> Result<StructuredReply, ProviderError> {
        let mut format = *self.structured_format.lock().unwrap();
        let mut off_schema = false;
        let mut attempts: Vec<String> = Vec::new();
        // For the structured hook: how the last request was asked, and the replies got.
        let last_asked = std::cell::Cell::new(format);
        let replies = std::cell::Cell::new(0u32);
        if let Some(hook) = &self.structured_hook {
            hook(&StructuredCall::Started {
                schema: &schema.name,
            });
        }
        let result = self.with_content_retries(|| {
            let mut asked = if off_schema {
                format.with_schema_in_prompt()
            } else {
                format
            };
            loop {
                last_asked.set(asked);
                let completed = self.complete_raising(&mut call, limits, asked, Some(schema));
                if completed.is_ok() {
                    replies.set(replies.get() + 1);
                }
                match completed {
                    Err(err) if err.kind == ErrorKind::BadRequest && asked != Format::Prompted => {
                        // The provider may not support this response format: step down.
                        asked = asked.step_down();
                        if !off_schema {
                            format = asked;
                        }
                    }
                    Err(err) => {
                        if err.is_bad_content() {
                            let attempt = attempts.len() + 1;
                            attempts.push(format!("attempt {attempt} ({}): {err}", asked.as_str()));
                        }
                        return Err(err);
                    }
                    Ok(reply) => {
                        let content = if asked == Format::Prompted {
                            super::structured::prompted_object(&reply.content)
                        } else {
                            &reply.content
                        };
                        let checked = parse_structured(content, &schema.schema)
                            .and_then(|value| check(&value).map(|()| value))
                            .map_err(|err| self.scrub(err));
                        let err = match checked {
                            Ok(value) => {
                                if !off_schema {
                                    *self.structured_format.lock().unwrap() = asked;
                                }
                                return Ok(StructuredReply { value, reply });
                            }
                            Err(err) => err,
                        };
                        if err.is_bad_content() {
                            let attempt = attempts.len() + 1;
                            attempts.push(describe_attempt(attempt, asked, &reply, &err));
                            if let Some(hook) = &self.bad_reply_hook {
                                hook(&BadReply {
                                    schema: &schema.name,
                                    attempt: u32::try_from(attempt).unwrap_or(u32::MAX),
                                    format: asked.as_str(),
                                    error: &err,
                                    reply: &reply,
                                    request: &call.request,
                                });
                            }
                        }
                        off_schema |= err.kind == ErrorKind::SchemaMismatch;
                        return Err(err);
                    }
                }
            }
        });
        if let Some(hook) = &self.structured_hook {
            hook(&StructuredCall::Ended {
                schema: &schema.name,
                format: last_asked.get().as_str(),
                replies: replies.get(),
                ok: result.is_ok(),
            });
        }
        result.map_err(|mut err| {
            if err.is_bad_content() && !attempts.is_empty() {
                err.detail = attempts.join(" | ");
            }
            err
        })
    }

    /// [`Self::complete`], asking again with twice the output limit while the reply is
    /// truncated, the call has raises left (at most [`MAX_OUTPUT_RAISES`]), and the
    /// model's output limit (or [`UNKNOWN_OUTPUT_CEILING`]) and the context window allow a
    /// larger one. The raised limit and the raises left stay in `call` for the caller's
    /// later attempts. If the provider refuses the larger limit as a bad request, the call
    /// fails with the truncation.
    fn complete_raising(
        &self,
        call: &mut Call,
        limits: ModelLimits,
        format: Format,
        schema: Option<&JsonSchema>,
    ) -> Result<ChatReply, ProviderError> {
        let mut cut: Option<ProviderError> = None;
        loop {
            let request = &mut call.request;
            match self.complete(request, limits, format, schema, call.base) {
                Err(err) if err.kind == ErrorKind::Truncated => {
                    let larger = (call.raises_left > 0)
                        .then(|| larger_output(request, &prompt(request, format, schema), limits))
                        .flatten();
                    let Some(larger) = larger else {
                        return Err(err);
                    };
                    request.max_output_tokens = Some(larger);
                    call.raises_left -= 1;
                    self.raises.fetch_add(1, Ordering::Relaxed);
                    cut = Some(err);
                }
                Err(err) if err.kind == ErrorKind::BadRequest => return Err(cut.unwrap_or(err)),
                result => return result,
            }
        }
    }

    fn with_content_retries<T>(
        &self,
        mut call: impl FnMut() -> Result<T, ProviderError>,
    ) -> Result<T, ProviderError> {
        let attempts = self.config.retry.content_attempts.max(1);
        let mut attempt = 1;
        loop {
            match call() {
                Err(err) if err.is_bad_content() && attempt < attempts => attempt += 1,
                result => return result,
            }
        }
    }

    /// One checked completion (with transport retries).
    fn complete(
        &self,
        request: &ChatRequest,
        limits: ModelLimits,
        format: Format,
        schema: Option<&JsonSchema>,
        initial_output: Option<u32>,
    ) -> Result<ChatReply, ProviderError> {
        let messages = prompt(request, format, schema);
        let max_tokens = output_budget(request, &messages, limits)?;

        let mut body = json!({
            "model": request.model,
            "messages": messages,
        });
        if let Some(max_tokens) = max_tokens {
            body["max_tokens"] = json!(max_tokens);
        }
        if let Some(temperature) = request.temperature {
            body["temperature"] = json!(temperature);
        }
        if let Some(effort) = &self.reasoning_effort {
            body[REASONING_FIELD] = json!(effort);
        }
        match (format, schema) {
            (Format::JsonSchema, Some(schema)) => {
                body["response_format"] = json!({
                    "type": "json_schema",
                    "json_schema": {
                        "name": schema.name,
                        "strict": schema.strict,
                        "schema": schema.schema,
                    }
                });
            }
            (Format::JsonObject, Some(_)) => {
                body["response_format"] = json!({"type": "json_object"});
            }
            _ => {}
        }

        let scale = max_tokens
            .zip(initial_output)
            .map_or(1, |(actual, initial)| {
                actual
                    .div_ceil(initial.max(1))
                    .clamp(1, 1 << MAX_OUTPUT_RAISES)
            });
        let text = self.request(
            "chat/completions",
            Some(&body),
            self.config.timeout.saturating_mul(scale),
        )?;
        let usage = parse_usage(&text);
        if let (Some(hook), Some(usage)) = (&self.usage_hook, usage) {
            hook(usage);
        }
        let limit =
            max_tokens.map_or_else(|| "the output limit".to_owned(), |m| format!("{m} tokens"));
        // A reply that spent every token it was allowed was cut, whatever the provider
        // says: some close a cut structured reply and report `stop` (#140).
        let spent = match (max_tokens, usage) {
            (Some(max), Some(usage)) => usage.output_tokens >= u64::from(max),
            _ => false,
        };
        let truncated = match parse_chat_reply(&text) {
            Err(err) if err.kind == ErrorKind::Truncated => {
                format!("{} (limit {limit})", err.detail)
            }
            Ok(reply) if spent => format!(
                "reply spent all {limit} of output (finish_reason {:?}, {} characters)",
                reply.finish_reason,
                reply.content.chars().count()
            ),
            Err(err) if spent && err.kind == ErrorKind::EmptyReply => {
                format!("{} after spending all {limit} of output", err.detail)
            }
            result => {
                return result
                    .map(|reply| ChatReply { usage, ..reply })
                    .map_err(|err| self.scrub(err));
            }
        };
        Err(ProviderError::new(ErrorKind::Truncated, truncated).cut_at(max_tokens))
    }

    /// Sends a request with transport retries; returns the body of a 2xx reply.
    ///
    /// A completion that timed out is asked again at most `RetryPolicy::timeout_retries`
    /// times (once, by default), and not at all when its timeout was already raised with
    /// its output limit: each attempt waits the whole timeout, and the provider may bill a
    /// reply the client never reads, so its usage is never recorded.
    fn request(
        &self,
        path: &str,
        body: Option<&Value>,
        timeout: Duration,
    ) -> Result<String, ProviderError> {
        let policy = &self.config.retry;
        let mut attempt = 1;
        let mut timeout_retries = match body {
            Some(_) if timeout > self.config.timeout => 0,
            Some(_) => policy.timeout_retries,
            None => u32::MAX,
        };
        loop {
            if body.is_some()
                && let Some(guard) = &self.request_guard
            {
                guard()?;
            }
            let err = match self.request_once(path, body, timeout) {
                Ok(text) => return Ok(text),
                Err(err) => err,
            };
            if !err.is_transient() || attempt >= policy.max_attempts.max(1) {
                return Err(err);
            }
            if err.kind == ErrorKind::Timeout {
                if timeout_retries == 0 {
                    return Err(err);
                }
                timeout_retries -= 1;
            }
            let delay = match err.kind {
                ErrorKind::RateLimited {
                    retry_after: Some(wait),
                } => {
                    if wait > policy.max_retry_after {
                        return Err(err);
                    }
                    wait.max(policy.base_delay.min(policy.max_retry_after))
                }
                _ => policy.backoff(attempt),
            };
            (self.sleep)(delay);
            attempt += 1;
        }
    }

    fn request_once(
        &self,
        path: &str,
        body: Option<&Value>,
        timeout: Duration,
    ) -> Result<String, ProviderError> {
        let url = format!("{}/{path}", self.base_url);
        let auth = self
            .key
            .as_ref()
            .map(|key| format!("Bearer {}", key.expose()));
        let result = match body {
            Some(body) => {
                let mut request = self
                    .agent
                    .post(&url)
                    .config()
                    .timeout_per_call(Some(timeout))
                    .build()
                    .header("Accept", "application/json")
                    .content_type("application/json");
                if let Some(auth) = &auth {
                    request = request.header("Authorization", auth);
                }
                request.send(body.to_string())
            }
            None => {
                let mut request = self.agent.get(&url).header("Accept", "application/json");
                if let Some(auth) = &auth {
                    request = request.header("Authorization", auth);
                }
                request.call()
            }
        };
        let mut response = result.map_err(|err| self.transport_error(&err))?;
        let status = response.status().as_u16();
        let retry_after = retry_after(&response);
        let text = response
            .body_mut()
            .with_config()
            .limit(MAX_BODY_BYTES)
            .read_to_string()
            .map_err(|err| self.transport_error(&err))?;
        if (200..300).contains(&status) {
            return Ok(text);
        }
        let detail = format!("HTTP {status}: {}", self.snippet(&text));
        let kind = match status {
            429 => ErrorKind::RateLimited { retry_after },
            401 | 403 => ErrorKind::AuthFailed,
            // 405: the address takes no such request, as a provider without an
            // embeddings endpoint answers.
            404 | 405 => ErrorKind::NotFound,
            408 => ErrorKind::Timeout,
            400 | 422 if refuses_reasoning(body, &text) => ErrorKind::ReasoningRejected,
            400 | 413 | 422 => ErrorKind::BadRequest,
            500..=599 => ErrorKind::Server { status },
            _ => ErrorKind::InvalidResponse,
        };
        Err(ProviderError::new(kind, detail))
    }

    fn transport_error(&self, err: &ureq::Error) -> ProviderError {
        let timed_out = match err {
            ureq::Error::Timeout(_) => true,
            ureq::Error::Io(io) => io.kind() == std::io::ErrorKind::TimedOut,
            _ => false,
        };
        let kind = if timed_out {
            ErrorKind::Timeout
        } else {
            ErrorKind::Network
        };
        ProviderError::new(kind, self.redact(&err.to_string()))
    }

    /// The start of a reply body, for an error's detail, without the key.
    /// Shortens an error's detail and removes the key from it: details built from a reply
    /// (a provider's error object, for example) may echo what was sent.
    fn scrub(&self, mut err: ProviderError) -> ProviderError {
        err.detail = self.snippet(&err.detail);
        err
    }

    fn snippet(&self, text: &str) -> String {
        // Redact first: a key straddling the cut would otherwise leak its start.
        let text = self.redact(text);
        let mut snippet: String = text.chars().take(DETAIL_CHARS).collect();
        if text.chars().nth(DETAIL_CHARS).is_some() {
            snippet.push('…');
        }
        snippet
    }

    /// Removes the key from text that may echo it (an error page, a URL).
    fn redact(&self, text: &str) -> String {
        match &self.key {
            Some(key) if !key.expose().is_empty() => text.replace(key.expose(), "<redacted>"),
            _ => text.to_owned(),
        }
    }
}

/// One attempt of a structured call whose reply failed its checks, for the detail of the
/// call's error: how it was asked, how the reply ended and what failed (for a schema
/// check, the paths missing or of the wrong type). The reply's text is not added.
fn describe_attempt(
    attempt: usize,
    format: Format,
    reply: &ChatReply,
    err: &ProviderError,
) -> String {
    let finish = reply.finish_reason.as_deref().unwrap_or("none");
    let usage = reply.usage.map_or_else(
        || "no usage".to_owned(),
        |u| format!("{} tokens in, {} out", u.input_tokens, u.output_tokens),
    );
    format!(
        "attempt {attempt} ({}, finish_reason {finish}, {usage}): {err}",
        format.as_str()
    )
}

/// The messages sent for `request`: a JSON object or plain request carries the schema
/// in a last system message.
fn prompt(request: &ChatRequest, format: Format, schema: Option<&JsonSchema>) -> Vec<Message> {
    let mut messages = request.messages.clone();
    if let (Format::JsonObject | Format::Prompted, Some(schema)) = (format, schema) {
        messages.push(Message::system(format!(
            "Reply with one JSON object only, no other text, following this JSON schema:\n{}",
            schema.schema
        )));
    }
    messages
}

/// The output limit to ask again with after a truncated reply: twice the one sent,
/// within the model's limit ([`UNKNOWN_OUTPUT_CEILING`] when unknown) and the room the
/// prompt leaves in the context window. `None` when it would not be larger, or when no
/// limit was sent (the provider's default is unknown).
fn larger_output(request: &ChatRequest, messages: &[Message], limits: ModelLimits) -> Option<u32> {
    let sent = output_budget(request, messages, limits).ok().flatten()?;
    let context = limits.context_tokens?;
    let room = context.saturating_sub(estimate_prompt_tokens(messages));
    let ceiling = limits
        .max_output_tokens
        .unwrap_or_else(|| UNKNOWN_OUTPUT_CEILING.max(sent));
    let larger = sent.saturating_mul(2).min(ceiling).min(room);
    (larger > sent).then_some(larger)
}

/// `max_tokens` to send: what the request wants, within the model's output limit and the
/// room the prompt leaves in the context window. Fails if the prompt doesn't fit.
fn output_budget(
    request: &ChatRequest,
    messages: &[Message],
    limits: ModelLimits,
) -> Result<Option<u32>, ProviderError> {
    let Some(context) = limits.context_tokens else {
        return Err(ProviderError::new(
            ErrorKind::LimitsUnknown,
            format!("context window of {} unknown", request.model),
        ));
    };
    let prompt = estimate_prompt_tokens(messages);
    let room = context.saturating_sub(prompt);
    let wanted = match (request.max_output_tokens, limits.max_output_tokens) {
        (Some(wanted), Some(limit)) => Some(wanted.min(limit)),
        (wanted, limit) => wanted.or(limit),
    };
    // The reply needs some room; asking for more than is left is the caller's mistake.
    let needed = request.max_output_tokens.map_or(1, |w| wanted.unwrap_or(w));
    if room < needed.max(1) {
        return Err(ProviderError::new(
            ErrorKind::ContextExceeded,
            format!(
                "prompt of about {prompt} tokens plus a reply of {needed} exceeds the context of {context}"
            ),
        ));
    }
    Ok(wanted.map(|w| w.min(room)))
}
