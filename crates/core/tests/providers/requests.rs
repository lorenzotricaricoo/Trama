//! Listing models and chat requests, and the manual check against a real provider.

use super::*;

#[test]
fn lists_models_with_limits_and_sends_the_key() {
    let server = MockServer::start();
    server.push(Reply::json(
        200,
        r#"{"object":"list","data":[
            {"id":"cheap-model","context_length":200000,"max_output_tokens":8192},
            {"id":"plain-model","object":"model"}]}"#,
    ));
    let (client, _) = fast_client(&server);
    let models = client.list_models().unwrap();
    assert_eq!(models.len(), 2);
    assert_eq!(models[0].model_id, "cheap-model");
    assert_eq!(models[0].limits.context_tokens, Some(200_000));
    assert_eq!(models[1].limits, ModelLimits::default());

    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "GET");
    assert_eq!(requests[0].path, "/v1/models");
    assert_eq!(
        requests[0].header("authorization"),
        Some(format!("Bearer {KEY}").as_str())
    );
}

#[test]
fn chat_sends_the_request_and_clamps_the_reply_to_the_model_limit() {
    let server = MockServer::start();
    server.push(ok("Hi there"));
    let (client, sleeps) = fast_client(&server);
    let mut req = request();
    req.max_output_tokens = Some(50_000);
    let reply = client.chat(&req, limits()).unwrap();
    assert_eq!(reply.content, "Hi there");
    assert_eq!(reply.finish_reason.as_deref(), Some("stop"));

    let sent = server.requests()[0].json();
    assert_eq!(server.requests()[0].path, "/v1/chat/completions");
    assert_eq!(sent["model"], "cheap-model");
    assert_eq!(sent["max_tokens"], 1000);
    assert!(sent.get("max_completion_tokens").is_none());
    assert_eq!(sent["temperature"], 0.0);
    assert_eq!(sent["messages"][0]["role"], "system");
    assert_eq!(sent["messages"][1]["content"], "Hello");
    assert!(sent.get("response_format").is_none());
    assert!(sleeps.lock().unwrap().is_empty());
}

/// The manual check of issue #28 against a real provider. Ignored: it needs the
/// maintainer's own key and network access. Store the key once (it is asked at the
/// prompt, never typed on the command line):
///
/// ```sh
/// security add-generic-password -U -a api-key -s trama-provider-manual-test -w
/// TRAMA_TEST_PROVIDER_URL=https://<openai-compatible>/v1 TRAMA_TEST_MODEL=claude-haiku-5-5 \
///   cargo test -p trama-core --test providers real_provider -- --ignored --nocapture
/// ```
#[test]
#[ignore = "calls a real provider with the maintainer's key"]
fn real_provider_lists_models_and_answers() {
    use trama_core::providers::{Keychain, SecretStore};

    let url = std::env::var("TRAMA_TEST_PROVIDER_URL").expect("TRAMA_TEST_PROVIDER_URL");
    let model = std::env::var("TRAMA_TEST_MODEL").unwrap_or_else(|_| "claude-haiku-5-5".into());
    let service = std::env::var("TRAMA_TEST_KEYCHAIN_SERVICE")
        .unwrap_or_else(|_| "trama-provider-manual-test".into());
    let key = Keychain.get(&service).unwrap();
    let client = Client::new(&url, key, ClientConfig::default());

    let models = client.list_models().unwrap();
    println!("{} models listed", models.len());
    let entry = models
        .iter()
        .find(|m| m.model_id == model)
        .unwrap_or_else(|| panic!("{model} is not in the catalogue"));
    println!("{model}: {:?}", entry.limits);
    // The catalogue may not expose a context window: assume a small one for this check.
    let limits = entry.limits.or(ModelLimits {
        context_tokens: Some(8000),
        max_output_tokens: None,
    });

    let req = ChatRequest {
        model: model.clone(),
        messages: vec![Message::user("Reply with the single word: pong")],
        max_output_tokens: Some(20),
        temperature: Some(0.0),
    };
    let reply = client.chat(&req, limits).unwrap();
    println!("chat: {:?}", reply.content);

    let reply = client
        .chat_structured(
            &ChatRequest {
                messages: vec![Message::user(
                    "Summarize: Anna and Luca agreed to ship the beta in May. Luca writes the notes.",
                )],
                max_output_tokens: Some(400),
                ..req
            },
            &summary_schema(),
            limits,
        )
        .unwrap();
    println!("structured: {}", reply.value);
}

/// The reasoning the user set for a model goes with every chat request, in the provider's
/// own word. Without one the field is not sent, and the model decides as before.
#[test]
fn chat_sends_the_reasoning_effort_only_when_one_is_set() {
    let server = MockServer::start();
    server.push(ok("Hi"));
    server.push(ok("Hi"));
    server.push(ok(r#"{"title":"T","body":"B","key_points":["k"]}"#));
    let (client, _) = fast_client(&server);
    client.chat(&request(), limits()).unwrap();
    let client = client.with_reasoning_effort(Some("low".into()));
    client.chat(&request(), limits()).unwrap();
    client
        .chat_structured(&request(), &summary_schema(), limits())
        .unwrap();

    let requests = server.requests();
    assert!(requests[0].json().get("reasoning_effort").is_none());
    assert_eq!(requests[1].json()["reasoning_effort"], "low");
    assert_eq!(requests[2].json()["reasoning_effort"], "low");
    assert_eq!(requests[2].json()["response_format"]["type"], "json_schema");
}
