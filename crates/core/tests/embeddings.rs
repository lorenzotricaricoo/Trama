//! The embeddings call (#432) against a fake provider on localhost whose vectors are made
//! from the text (a deterministic stand-in for an embedding model): batches, order, usage,
//! and a provider that has no embeddings; the check of the model chosen for *Embeddings*.
//! No real provider is called.

mod common;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use common::http::{MockServer, Recorded, Reply};
use common::llm::{config, mock_provider};
use serde_json::json;
use trama_core::jobs::{SharedLibrary, lock};
use trama_core::providers::{
    self, Client, EMBEDDING_BATCH, EmbeddingsCheck, ErrorKind, MemorySecrets, TokenUsage, UsageHook,
};
use trama_core::storage::{ModelLimits, ModelPrices, ModelTask};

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
fn a_provider_without_embeddings_says_so() {
    for status in [404, 405] {
        let server = MockServer::start();
        server.push(Reply::json(
            status,
            r#"{"error": {"message": "Not Found"}}"#,
        ));
        let client = Client::new(&server.url(), None, config());
        let err = client
            .embed("chat-model", &["text".to_owned()])
            .unwrap_err();
        assert_eq!(err.kind, ErrorKind::NoEmbeddings, "{status}");
        assert_eq!(err.code(), "no_embeddings");
    }
}

#[test]
fn a_chat_model_refused_for_embeddings_says_so_without_the_text_sent() {
    let server = MockServer::start();
    // A provider that quotes the input in its error.
    server.push(Reply::json(
        400,
        r#"{"error": {"message": "model chat-model does not support embeddings: 'The launch moves to May'"}}"#,
    ));
    let client = Client::new(&server.url(), None, config());
    let err = client
        .embed("chat-model", &["The launch moves to May".to_owned()])
        .unwrap_err();
    assert_eq!(err.kind, ErrorKind::NotEmbeddingModel);
    assert_eq!(err.code(), "not_embedding_model");
    assert_eq!(err.detail, "embeddings: HTTP 400");
    assert!(!err.to_string().contains("launch"), "{err}");
}

/// A library with the provider "Mock" on `server` and its model `embed-model`, whose
/// context window the catalogue does not give, chosen for *Embeddings*.
fn embeddings_library(server: &MockServer) -> (tempfile::TempDir, SharedLibrary, MemorySecrets) {
    let (dir, _clock, mut library) = common::library();
    let secrets = MemorySecrets::new();
    let provider = mock_provider(
        &mut library,
        &secrets,
        server,
        "sk-test",
        &["embed-model"],
        ModelLimits::default(),
    );
    library
        .set_task_model(ModelTask::Embeddings, provider.id, "embed-model")
        .unwrap();
    (dir, Arc::new(Mutex::new(library)), secrets)
}

#[test]
fn choosing_a_model_for_embeddings_checks_it_with_one_invented_text() {
    let server = embeddings_server();
    let (_dir, library, secrets) = embeddings_library(&server);

    let check = providers::check_embeddings(&library, &secrets, config()).unwrap();

    // A model that only reads needs no context window to be known.
    assert_eq!(check, EmbeddingsCheck { dimensions: 4 });
    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].json()["model"], "embed-model");
    assert_eq!(
        requests[0].json()["input"],
        json!([providers::EMBEDDINGS_CHECK_TEXT])
    );
    // Its usage is recorded like any task's.
    let totals = lock(&library).usage_since(0).unwrap();
    assert_eq!((totals.requests, totals.input_tokens), (1, 3));
}

#[test]
fn an_enforced_budget_needs_only_the_price_of_what_an_embedding_model_reads() {
    let server = embeddings_server();
    let (_dir, library, secrets) = embeddings_library(&server);
    {
        let mut library = lock(&library);
        let mut settings = library.library_settings().unwrap();
        settings.usage.monthly_budget_micros = Some(5_000_000);
        settings.usage.enforce_budget = true;
        library.set_library_settings(&settings).unwrap();
    }
    let provider = lock(&library).providers().unwrap()[0].id;

    // No price at all: its cost could not be counted.
    let err = providers::check_embeddings(&library, &secrets, config()).unwrap_err();
    assert_eq!(err.code(), "price_missing");
    assert!(server.requests().is_empty());

    // The price of the input is enough: an embedding writes no tokens.
    lock(&library)
        .set_model_prices(
            provider,
            "embed-model",
            ModelPrices {
                input_micros: Some(20_000),
                output_micros: None,
            },
        )
        .unwrap();
    providers::check_embeddings(&library, &secrets, config()).unwrap();
}

#[test]
fn a_check_of_a_provider_without_embeddings_says_so() {
    let server = MockServer::start();
    server.push(Reply::json(404, r#"{"error": {"message": "Not Found"}}"#));
    let (_dir, library, secrets) = embeddings_library(&server);
    let err = providers::check_embeddings(&library, &secrets, config()).unwrap_err();
    assert_eq!(err.code(), "no_embeddings");
    // Without a model chosen, nothing is called.
    let unset = MockServer::start();
    let (_dir, library, secrets) = embeddings_library(&unset);
    lock(&library)
        .choose_task_model(ModelTask::Embeddings, None)
        .unwrap();
    let err = providers::check_embeddings(&library, &secrets, config()).unwrap_err();
    assert_eq!(err.code(), "no_model_for_task");
    assert!(unset.requests().is_empty());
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
