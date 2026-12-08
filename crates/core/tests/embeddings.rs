//! The embeddings call (#432) against a fake provider on localhost whose vectors are made
//! from the text (a deterministic stand-in for an embedding model): batches, order, usage,
//! and a provider that has no embeddings. No real provider is called.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use common::http::{MockServer, Recorded, Reply};
use common::llm::config;
use serde_json::json;
use trama_core::providers::{Client, EMBEDDING_BATCH, ErrorKind, TokenUsage, UsageHook};

/// Four numbers from the bytes of `text`: the same text, the same vector.
fn stand_in(text: &str) -> Vec<f32> {
    let mut vector = [1.0_f32; 4];
    for (i, byte) in text.bytes().enumerate() {
        vector[i % 4] += f32::from(byte) / 255.0;
    }
    vector.to_vec()
}

fn embeddings_server() -> MockServer {
    MockServer::start_with(|request: &Recorded| {
        if request.path != "/v1/embeddings" {
            return Reply::json(404, r#"{"error": {"message": "no such route"}}"#);
        }
        let body = request.json();
        let data: Vec<_> = body["input"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .rev() // out of order: the client puts them back by index
            .map(|(index, text)| json!({"index": index, "embedding": stand_in(text.as_str().unwrap())}))
            .collect();
        Reply::json(
            200,
            json!({"data": data, "usage": {"prompt_tokens": 3, "total_tokens": 3}}).to_string(),
        )
    })
}

#[test]
fn texts_are_embedded_in_batches_in_their_order_and_their_usage_counted() {
    let server = embeddings_server();
    let tokens = Arc::new(AtomicU64::new(0));
    let counted = Arc::clone(&tokens);
    let hook: UsageHook = Arc::new(move |usage: TokenUsage| {
        counted.fetch_add(usage.input_tokens, Ordering::SeqCst);
    });
    let client = Client::new(&server.url(), None, config()).with_usage_hook(hook);
    let texts: Vec<String> = (0..EMBEDDING_BATCH + 6)
        .map(|n| format!("passage number {n}"))
        .collect();

    let vectors = client.embed("embed-model", &texts).unwrap();

    assert_eq!(vectors.len(), texts.len());
    for (text, vector) in texts.iter().zip(&vectors) {
        assert_eq!(vector, &stand_in(text));
    }
    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].json()["model"], "embed-model");
    assert_eq!(
        requests[0].json()["input"].as_array().unwrap().len(),
        EMBEDDING_BATCH
    );
    assert_eq!(tokens.load(Ordering::SeqCst), 6);
}

#[test]
fn a_provider_without_embeddings_says_not_found() {
    let server = MockServer::start();
    server.push(Reply::json(404, r#"{"error": {"message": "Not Found"}}"#));
    let client = Client::new(&server.url(), None, config());
    let err = client
        .embed("chat-model", &["text".to_owned()])
        .unwrap_err();
    assert_eq!(err.kind, ErrorKind::NotFound);
}

#[test]
fn a_reply_missing_a_vector_is_invalid() {
    let server = MockServer::start();
    server.push(Reply::json(
        200,
        json!({"data": [{"index": 0, "embedding": [1.0, 2.0]}]}).to_string(),
    ));
    let client = Client::new(&server.url(), None, config());
    let err = client
        .embed("embed-model", &["one".to_owned(), "two".to_owned()])
        .unwrap_err();
    assert_eq!(err.kind, ErrorKind::InvalidResponse);
}
