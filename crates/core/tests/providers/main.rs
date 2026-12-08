//! Provider client tests against a local mock server: no real provider is called.

#[path = "../common/mod.rs"]
mod common;
mod errors;
mod replies;
mod requests;
mod retries;
mod truncation;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::http::{MockServer, Reply};
use common::llm::sent_limits;
use serde_json::json;
use trama_core::providers::{
    ChatRequest, Client, ClientConfig, ErrorKind, JsonSchema, Message, RetryPolicy, Secret,
};
use trama_core::storage::ModelLimits;

const KEY: &str = "sk-test-0123456789";

/// A client that records its retry delays instead of sleeping, with timeouts generous
/// enough for a loaded CI runner.
fn fast_client(server: &MockServer) -> (Client, Arc<Mutex<Vec<Duration>>>) {
    client_with(server, config(Duration::from_secs(5)))
}

/// Like [`fast_client`], with a short timeout, for the tests that delay replies on purpose.
fn timing_out_client(server: &MockServer) -> (Client, Arc<Mutex<Vec<Duration>>>) {
    client_with(server, config(Duration::from_millis(300)))
}

fn config(timeout: Duration) -> ClientConfig {
    ClientConfig {
        timeout,
        connect_timeout: timeout,
        retry: RetryPolicy {
            max_attempts: 3,
            base_delay: Duration::from_millis(100),
            max_delay: Duration::from_secs(1),
            max_retry_after: Duration::from_secs(60),
            content_attempts: 3,
            timeout_retries: 1,
        },
    }
}

fn client_with(server: &MockServer, config: ClientConfig) -> (Client, Arc<Mutex<Vec<Duration>>>) {
    let sleeps = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&sleeps);
    let client = Client::new(&server.url(), Some(Secret::new(KEY)), config)
        .with_sleeper(move |d| recorded.lock().unwrap().push(d));
    (client, sleeps)
}

fn limits() -> ModelLimits {
    ModelLimits {
        context_tokens: Some(8000),
        max_output_tokens: Some(1000),
    }
}

fn request() -> ChatRequest {
    ChatRequest {
        model: "cheap-model".into(),
        messages: vec![Message::system("Be brief."), Message::user("Hello")],
        max_output_tokens: None,
        temperature: Some(0.0),
    }
}

fn chat_body(content: &str, finish_reason: &str) -> String {
    json!({
        "id": "x",
        "model": "cheap-model",
        "choices": [{"index": 0, "message": {"role": "assistant", "content": content},
                     "finish_reason": finish_reason}]
    })
    .to_string()
}

fn ok(content: &str) -> Reply {
    Reply::json(200, chat_body(content, "stop"))
}

fn summary_schema() -> JsonSchema {
    JsonSchema {
        name: "summary".into(),
        strict: true,
        schema: json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["title", "body", "key_points"],
            "properties": {
                "title": {"type": "string"},
                "body": {"type": "string"},
                "key_points": {"type": "array", "items": {"type": "string"}}
            }
        }),
    }
}

const GOOD_SUMMARY: &str =
    r#"{"title":"Kick-off","body":"We agreed on May.","key_points":["Ship in May"]}"#;
const EMPTY_SUMMARY: &str = r#"{"title":"","body":"","key_points":[]}"#;

/// A reply with the output tokens it reports.
fn used(content: &str, finish_reason: &str, completion_tokens: u32) -> Reply {
    Reply::json(
        200,
        json!({
            "model": "cheap-model",
            "choices": [{"index": 0, "message": {"role": "assistant", "content": content},
                         "finish_reason": finish_reason}],
            "usage": {"prompt_tokens": 50, "completion_tokens": completion_tokens}
        })
        .to_string(),
    )
}
