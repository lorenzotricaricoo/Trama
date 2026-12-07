//! Reading a provider's reply: the wait it asks for, and a chat completion checked.

use std::time::{Duration, SystemTime};

use serde_json::Value;
use ureq::http::Response;

use super::super::error::{ErrorKind, ProviderError};
use super::{ChatReply, DETAIL_CHARS, TokenUsage};

/// How long the provider asked to wait: `retry-after-ms`, or `Retry-After` in seconds or
/// as an HTTP date. Huge values saturate instead of overflowing, so a long wait fails the
/// call at once (`max_retry_after`); a `Retry-After` that can't be read counts as a long
/// wait too, rather than as permission to retry at once.
pub(super) fn retry_after<B>(response: &Response<B>) -> Option<Duration> {
    let header = |name: &str| {
        response
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::trim)
    };
    if let Some(ms) = header("retry-after-ms").and_then(|v| v.parse::<f64>().ok())
        && ms.is_finite()
        && ms >= 0.0
    {
        return Some(seconds(ms / 1000.0));
    }
    let value = header("retry-after")?;
    if let Ok(secs) = value.parse::<f64>() {
        return Some(if secs.is_finite() && secs >= 0.0 {
            seconds(secs)
        } else {
            Duration::MAX
        });
    }
    match httpdate::parse_http_date(value) {
        Ok(at) => Some(
            at.duration_since(SystemTime::now())
                .unwrap_or(Duration::ZERO),
        ),
        Err(_) => Some(Duration::MAX),
    }
}

/// A non-negative number of seconds as a duration, saturating at [`Duration::MAX`].
fn seconds(secs: f64) -> Duration {
    Duration::try_from_secs_f64(secs).unwrap_or(Duration::MAX)
}

/// Reads a chat completion and checks it.
pub(super) fn parse_chat_reply(text: &str) -> Result<ChatReply, ProviderError> {
    let value: Value = serde_json::from_str(text).map_err(|err| {
        ProviderError::new(
            ErrorKind::InvalidResponse,
            format!("chat reply is not JSON: {err}"),
        )
    })?;
    let Some(choice) = value
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|c| c.first())
    else {
        let detail = value.get("error").map_or_else(
            || "chat reply has no choices".to_owned(),
            |e| format!("provider error: {e}"),
        );
        return Err(ProviderError::new(ErrorKind::InvalidResponse, detail));
    };
    let message = choice.get("message");
    let finish_reason = choice
        .get("finish_reason")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let content = message
        .and_then(|m| m.get("content"))
        .map(content_text)
        .unwrap_or_default();
    let refusal = message
        .and_then(|m| m.get("refusal"))
        .and_then(Value::as_str)
        .filter(|r| !r.trim().is_empty());

    match finish_reason.as_deref() {
        Some("length" | "max_tokens") => {
            return Err(ProviderError::new(
                ErrorKind::Truncated,
                format!(
                    "reply stopped at the output limit after {} characters",
                    content.chars().count()
                ),
            ));
        }
        Some("content_filter") => {
            return Err(ProviderError::new(
                ErrorKind::ContentFiltered,
                "finish_reason content_filter",
            ));
        }
        _ => {}
    }
    if let Some(refusal) = refusal {
        let refusal: String = refusal.chars().take(DETAIL_CHARS).collect();
        return Err(ProviderError::new(
            ErrorKind::ContentFiltered,
            format!("refusal: {refusal}"),
        ));
    }
    if content.trim().is_empty() {
        return Err(ProviderError::new(
            ErrorKind::EmptyReply,
            format!("empty reply (finish_reason {finish_reason:?})"),
        ));
    }
    Ok(ChatReply {
        content,
        model: value
            .get("model")
            .and_then(Value::as_str)
            .map(str::to_owned),
        finish_reason,
        usage: None,
    })
}

/// The tokens a chat completion reports in its `usage` object, under the OpenAI names
/// (`prompt_tokens`, `completion_tokens`) or the Anthropic-style ones (`input_tokens`,
/// `output_tokens`). `None` when the reply has no usage.
pub(super) fn parse_usage(text: &str) -> Option<TokenUsage> {
    let value: Value = serde_json::from_str(text).ok()?;
    let usage = value.get("usage")?;
    let count = |names: [&str; 2]| {
        names
            .iter()
            .find_map(|name| usage.get(*name).and_then(Value::as_u64))
    };
    let input = count(["prompt_tokens", "input_tokens"]);
    let output = count(["completion_tokens", "output_tokens"]);
    if input.is_none() && output.is_none() {
        return None;
    }
    Some(TokenUsage {
        input_tokens: input.unwrap_or(0),
        output_tokens: output.unwrap_or(0),
    })
}

/// Message content as text: a string, or the text parts of a list.
fn content_text(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part.get("text").and_then(Value::as_str))
            .collect(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usage_is_read_under_both_naming_styles() {
        let openai = r#"{"usage":{"prompt_tokens":120,"completion_tokens":30,"total_tokens":150}}"#;
        assert_eq!(
            parse_usage(openai),
            Some(TokenUsage {
                input_tokens: 120,
                output_tokens: 30
            })
        );
        let anthropic = r#"{"usage":{"input_tokens":7,"output_tokens":2}}"#;
        assert_eq!(
            parse_usage(anthropic),
            Some(TokenUsage {
                input_tokens: 7,
                output_tokens: 2
            })
        );
        assert_eq!(parse_usage(r#"{"choices":[]}"#), None);
        assert_eq!(parse_usage(r#"{"usage":{}}"#), None);
        assert_eq!(parse_usage("not json"), None);
    }

    #[test]
    fn chat_replies_are_checked() {
        let ok =
            r#"{"model":"m-1","choices":[{"message":{"content":"Hi"},"finish_reason":"stop"}]}"#;
        let reply = parse_chat_reply(ok).unwrap();
        assert_eq!(reply.content, "Hi");
        assert_eq!(reply.model.as_deref(), Some("m-1"));

        let parts = r#"{"choices":[{"message":{"content":[{"type":"text","text":"A"},{"type":"text","text":"B"}]}}]}"#;
        assert_eq!(parse_chat_reply(parts).unwrap().content, "AB");

        let cases = [
            (
                r#"{"choices":[{"message":{"content":"par"},"finish_reason":"length"}]}"#,
                ErrorKind::Truncated,
            ),
            (
                r#"{"choices":[{"message":{"content":"x"},"finish_reason":"max_tokens"}]}"#,
                ErrorKind::Truncated,
            ),
            (
                r#"{"choices":[{"message":{"content":""},"finish_reason":"content_filter"}]}"#,
                ErrorKind::ContentFiltered,
            ),
            (
                r#"{"choices":[{"message":{"content":null,"refusal":"No."},"finish_reason":"stop"}]}"#,
                ErrorKind::ContentFiltered,
            ),
            (
                r#"{"choices":[{"message":{"content":"  "},"finish_reason":"stop"}]}"#,
                ErrorKind::EmptyReply,
            ),
            (r#"{"choices":[]}"#, ErrorKind::InvalidResponse),
            (
                r#"{"error":{"message":"overloaded"}}"#,
                ErrorKind::InvalidResponse,
            ),
            ("<html>", ErrorKind::InvalidResponse),
        ];
        for (body, kind) in cases {
            assert_eq!(parse_chat_reply(body).unwrap_err().kind, kind, "{body}");
        }
    }
}
