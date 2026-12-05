//! The fake AI provider's side: a provider on the mock server, the client settings, and
//! the replies and requests of a chat.

use std::time::Duration;

use serde_json::{Value, json};
use trama_core::providers::{self, ClientConfig, MemorySecrets, RetryPolicy, Secret};
use trama_core::storage::{CatalogEntry, Library, ModelLimits, NewProvider, Provider};

use super::http::{MockServer, Recorded, Reply};

/// A model with no calibration: the review threshold is 0.9.
pub const MODEL: &str = "cheap-model";

/// The client settings of the tests: short timeouts, retries after 1 ms and at most 5 ms.
pub fn config() -> ClientConfig {
    ClientConfig {
        timeout: Duration::from_secs(5),
        connect_timeout: Duration::from_secs(5),
        retry: RetryPolicy {
            base_delay: Duration::from_millis(1),
            max_delay: Duration::from_millis(5),
            ..RetryPolicy::default()
        },
    }
}

/// [`config`] with the default cap on the delay between retries.
pub fn config_default_cap() -> ClientConfig {
    ClientConfig {
        timeout: Duration::from_secs(5),
        connect_timeout: Duration::from_secs(5),
        retry: RetryPolicy {
            base_delay: Duration::from_millis(1),
            ..RetryPolicy::default()
        },
    }
}

/// Adds the provider "Mock" on `server`, with `key`, and its catalog: `models`, each
/// with `limits`.
pub fn mock_provider(
    library: &mut Library,
    secrets: &MemorySecrets,
    server: &MockServer,
    key: &str,
    models: &[&str],
    limits: ModelLimits,
) -> Provider {
    let provider = providers::add_provider(
        library,
        secrets,
        &NewProvider {
            name: "Mock".into(),
            base_url: server.url(),
            needs_key: true,
        },
        Some(&Secret::new(key)),
    )
    .unwrap();
    let catalog: Vec<CatalogEntry> = models
        .iter()
        .map(|model| CatalogEntry {
            model_id: (*model).into(),
            limits,
        })
        .collect();
    library.replace_catalog(provider.id, &catalog).unwrap();
    provider
}

/// A context window of `tokens`, with no limit on the output.
pub fn context_window(tokens: u32) -> ModelLimits {
    ModelLimits {
        context_tokens: Some(tokens),
        max_output_tokens: None,
    }
}

/// A chat completion of `model` with `content`, and the tokens it says it used.
pub fn chat_reply(
    model: &str,
    content: &str,
    finish_reason: &str,
    prompt_tokens: u64,
    completion_tokens: u64,
) -> Reply {
    Reply::json(
        200,
        json!({
            "model": model,
            "choices": [{"message": {"content": content}, "finish_reason": finish_reason}],
            "usage": {"prompt_tokens": prompt_tokens, "completion_tokens": completion_tokens}
        })
        .to_string(),
    )
}

/// A chat completion with `content` as JSON: 400 tokens in, 80 out.
pub fn chat(content: &Value) -> Reply {
    chat_reply("m", &content.to_string(), "stop", 400, 80)
}

/// The schema a request asks for, without the `curator_` prefix.
pub fn step(request: &Recorded) -> String {
    request.json()["response_format"]["json_schema"]["name"]
        .as_str()
        .unwrap_or_default()
        .trim_start_matches("curator_")
        .to_owned()
}

/// The message at `index` of a request (0: system, 1: user).
pub fn message(request: &Recorded, index: usize) -> String {
    request.json()["messages"][index]["content"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// The user message of a request.
pub fn user(request: &Recorded) -> String {
    message(request, 1)
}

/// The system message of a request.
pub fn system(request: &Recorded) -> String {
    message(request, 0)
}

/// The id the assignment prompt gives the project called `name` (`p1`…).
pub fn prompt_id(request: &Recorded, name: &str) -> String {
    let system = system(request);
    let line = system
        .lines()
        .find(|l| l.starts_with("- p") && l.contains(&format!(": {name}")))
        .unwrap_or_else(|| panic!("{name} is not listed:\n{system}"));
    line[2..].split(':').next().unwrap().to_owned()
}

/// The JSON list after `heading` in a linking request.
pub fn linking_list(request: &Recorded, heading: &str) -> Value {
    let user = user(request);
    let start = user.find(heading).unwrap() + heading.len();
    let rest = user[start..].split_once('\n').unwrap().1;
    let end = rest.find("\n\n").unwrap_or(rest.len());
    serde_json::from_str(&rest[..end]).unwrap()
}

/// The filter keeps every candidate, sure at 0.9.
pub fn keep_all(request: &Recorded) -> Reply {
    keep_all_at(request, 0.9)
}

/// The filter keeps every candidate, sure at `confidence`.
pub fn keep_all_at(request: &Recorded, confidence: f64) -> Reply {
    let user = user(request);
    let (_, list) = user.split_once("\nCANDIDATES\n").unwrap();
    let candidates: Value = serde_json::from_str(list).unwrap();
    let verdicts = |kind: &str| -> Vec<Value> {
        candidates[kind]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| json!({"index": c["index"], "keep": true, "reason": "Impegno chiaro con un responsabile.", "confidence": confidence}))
            .collect()
    };
    chat(&json!({"actions": verdicts("actions"), "requirements": verdicts("requirements")}))
}

/// The linking step's reply: `(new, known, relation, confidence)` for each link.
pub fn links(rows: &[(&str, &str, &str, f64)]) -> Reply {
    let links: Vec<Value> = rows
        .iter()
        .map(|(new, known, relation, confidence)| json!({"new_id": new, "known_id": known, "relation": relation,
                                                          "confidence": confidence, "reason": "È la stessa attività."}))
        .collect();
    chat(&json!({"links": links}))
}

/// The summary of a meeting, as the model writes it.
pub fn summary() -> Reply {
    chat(&json!({
        "title": "Riunione",
        "summary": "Il team fa il punto sul lavoro della settimana e sulle prossime scadenze.",
        "key_points": [{"text": "Punto della situazione.", "time": "00:00:01"}]
    }))
}

/// A person the extraction step found.
pub fn person(name: &str, evidence: &str) -> Value {
    json!({"name": name, "role": null, "evidence": evidence, "confidence": 0.95})
}

/// The output limit (`max_tokens`) of each request the server received.
pub fn sent_limits(server: &MockServer) -> Vec<u64> {
    server
        .requests()
        .iter()
        .map(|r| r.json()["max_tokens"].as_u64().unwrap())
        .collect()
}
