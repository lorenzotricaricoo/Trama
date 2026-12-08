//! What a client is configured with, what it sends and what it returns.

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::Value;

use super::super::error::ProviderError;

/// How often and how long to retry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetryPolicy {
    /// Attempts per HTTP request, including the first.
    pub max_attempts: u32,
    /// Delay before the first retry; it doubles with each attempt, plus up to 25% jitter.
    pub base_delay: Duration,
    /// Longest delay between two attempts.
    pub max_delay: Duration,
    /// Longest `Retry-After` the client waits for; a longer one fails the call with
    /// `rate_limited`, so the job is retried later instead of blocking the runner.
    pub max_retry_after: Duration,
    /// Requests per call when the reply is empty, not JSON or degenerate.
    pub content_attempts: u32,
    /// How many times a completion that timed out is asked again within the call.
    pub timeout_retries: u32,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 4,
            base_delay: Duration::from_secs(1),
            max_delay: Duration::from_secs(30),
            max_retry_after: Duration::from_secs(60),
            content_attempts: 3,
            timeout_retries: 1,
        }
    }
}

impl RetryPolicy {
    /// Delay after `attempt` failed attempts (1-based), with jitter.
    pub(super) fn backoff(&self, attempt: u32) -> Duration {
        let doublings = attempt.saturating_sub(1).min(16);
        let delay = self
            .base_delay
            .saturating_mul(1 << doublings)
            .min(self.max_delay);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        delay + delay.mul_f64(f64::from(nanos % 250) / 1000.0)
    }
}

/// Timeouts and retries of a client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientConfig {
    /// Longest wait for one HTTP exchange, from connecting to reading the whole reply.
    pub timeout: Duration,
    /// Longest wait to connect (DNS, TCP, TLS).
    pub connect_timeout: Duration,
    pub retry: RetryPolicy,
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(120),
            connect_timeout: Duration::from_secs(10),
            retry: RetryPolicy::default(),
        }
    }
}

/// How many times longer than a hosted model a model on this computer may take to answer.
const LOCAL_TIMEOUT_FACTOR: u32 = 5;

impl ClientConfig {
    /// The same limits for a model served on this computer or on the local network. It
    /// answers one request at a time, at the speed of the user's own hardware: an answer a
    /// hosted model gives in seconds can take minutes, so each exchange may last five
    /// times as long. A completion that timed out is not asked again within the call: the
    /// server is often still writing the first answer, and a second request would wait
    /// behind it and time out too.
    pub fn for_local_model(mut self) -> Self {
        self.timeout = self.timeout.saturating_mul(LOCAL_TIMEOUT_FACTOR);
        self.retry.timeout_retries = 0;
        self
    }
}

/// Who wrote a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MessageRole {
    System,
    User,
    Assistant,
}

/// One message of a conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Message {
    pub role: MessageRole,
    pub content: String,
}

impl Message {
    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: MessageRole::System,
            content: content.into(),
        }
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: MessageRole::User,
            content: content.into(),
        }
    }
}

/// A chat completion request.
#[derive(Debug, Clone, PartialEq)]
pub struct ChatRequest {
    pub model: String,
    pub messages: Vec<Message>,
    /// Longest reply wanted; `None` uses the model's limit. Clamped to the model's limit
    /// and to the room left in the context window.
    pub max_output_tokens: Option<u32>,
    pub temperature: Option<f32>,
}

/// The JSON schema a structured reply must follow.
#[derive(Debug, Clone, PartialEq)]
pub struct JsonSchema {
    /// Name sent to the provider, for example `"summary"`.
    pub name: String,
    pub schema: Value,
    /// Ask the provider to enforce the schema strictly (OpenAI `strict`).
    pub strict: bool,
}

/// A checked reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatReply {
    /// The reply text, never empty.
    pub content: String,
    /// The model that answered, as the provider reports it.
    pub model: Option<String>,
    pub finish_reason: Option<String>,
    /// The tokens the provider says the reply used, if it says.
    pub usage: Option<TokenUsage>,
}

/// A checked structured reply.
#[derive(Debug, Clone, PartialEq)]
pub struct StructuredReply {
    /// The reply, valid against the schema and not degenerate.
    pub value: Value,
    pub reply: ChatReply,
}

/// Tokens a provider reported for one reply (the `usage` object of a chat completion).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TokenUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
}

/// Called with the usage of every chat reply the provider sends, retried and refused
/// replies included, since they are billed too.
pub type UsageHook = Arc<dyn Fn(TokenUsage) + Send + Sync>;

/// A structured reply that failed its checks (not JSON, off the schema, degenerate), for
/// the developer evaluation only ([`super::Client::with_bad_reply_hook`]): it holds what
/// the model wrote, which in the app comes from the user's sources, so the app never sets
/// the hook.
#[derive(Debug)]
pub struct BadReply<'a> {
    /// The name of the schema asked for.
    pub schema: &'a str,
    /// The attempt of the call, from 1.
    pub attempt: u32,
    /// How the reply was asked for: `json_schema`, `json_object` or `prompted`.
    pub format: &'static str,
    pub error: &'a ProviderError,
    pub reply: &'a ChatReply,
    pub request: &'a ChatRequest,
}

/// Called with every structured reply that failed its checks; see [`BadReply`].
pub type BadReplyHook = Arc<dyn Fn(&BadReply<'_>) + Send + Sync>;

/// The start or the end of one structured call, with no text of the request or the reply:
/// for the check of a model in Settings (`curator::probe`), which reports the step it is
/// on and, for each step, how the reply was finally asked for and how many replies it took.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StructuredCall<'a> {
    /// A call for `schema` (its name) starts.
    Started { schema: &'a str },
    /// It ended: `format` is how its last reply was asked for (`json_schema`,
    /// `json_object` or `prompted`), `replies` how many replies it got (none when the
    /// provider never answered), and `ok` whether the last one passed every check.
    Ended {
        schema: &'a str,
        format: &'static str,
        replies: u32,
        ok: bool,
    },
}

/// Called at the start and the end of every structured call; see [`StructuredCall`].
pub type StructuredHook = Arc<dyn Fn(&StructuredCall<'_>) + Send + Sync>;

/// Called before every chat request; an error refuses the request without sending it.
/// Used to stop at the monthly budget between the calls of one task.
pub type RequestGuard = Arc<dyn Fn() -> Result<(), ProviderError> + Send + Sync>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_doubles_with_jitter_and_a_cap() {
        let policy = RetryPolicy {
            base_delay: Duration::from_millis(100),
            max_delay: Duration::from_millis(350),
            ..RetryPolicy::default()
        };
        for (attempt, base) in [(1, 100), (2, 200), (3, 350), (10, 350)] {
            let delay = policy.backoff(attempt).as_millis();
            assert!((base..=base * 5 / 4).contains(&delay), "{attempt}: {delay}");
        }
    }
}
