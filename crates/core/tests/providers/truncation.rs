//! Replies cut at the output limit, and the raised limits they are asked again with.

use super::*;

#[test]
fn a_truncated_reply_is_an_error_and_is_not_retried() {
    let server = MockServer::start();
    server.push(Reply::json(200, chat_body("The meeting was ab", "length")));
    let (client, _) = fast_client(&server);
    let err = client.chat(&request(), limits()).unwrap_err();
    assert_eq!(err.kind, ErrorKind::Truncated);
    assert_eq!(err.code(), "truncated");
    assert!(!err.is_retryable());
    assert_eq!(server.requests().len(), 1);
}

#[test]
fn a_reply_that_spent_every_output_token_is_truncated_whatever_its_finish_reason() {
    // Some providers close a structured reply cut at the limit and say `stop`: it parses,
    // but its last fields are missing (#140). It must not read as off the schema.
    let server = MockServer::start();
    server.push(used(
        r#"{"title":"Kick-off","body":"We agreed"}"#,
        "stop",
        1000,
    ));
    let (client, _) = fast_client(&server);
    let err = client
        .chat_structured(&request(), &summary_schema(), limits())
        .unwrap_err();
    assert_eq!(err.kind, ErrorKind::Truncated, "{err}");
    assert!(err.detail.contains("1000 tokens"), "{}", err.detail);
    // The model's limit was already asked for: nothing larger to try.
    assert_eq!(server.requests().len(), 1);

    // A reply below the limit is read as usual.
    let server = MockServer::start();
    server.push(used(GOOD_SUMMARY, "stop", 999));
    let (client, _) = fast_client(&server);
    assert!(
        client
            .chat_structured(&request(), &summary_schema(), limits())
            .is_ok()
    );
}

#[test]
fn a_truncated_reply_is_asked_again_with_twice_the_limit_up_to_the_model_limit() {
    let server = MockServer::start();
    server.push(used(r#"{"title":"Kick"#, "length", 1000));
    server.push(used(r#"{"title":"Kick-off","body":"We"#, "length", 2000));
    server.push(used(GOOD_SUMMARY, "stop", 2100));
    let (client, _) = fast_client(&server);
    let request = ChatRequest {
        max_output_tokens: Some(1000),
        ..request()
    };
    let limits = ModelLimits {
        context_tokens: Some(20_000),
        max_output_tokens: Some(3000),
    };
    let reply = client
        .chat_structured(&request, &summary_schema(), limits)
        .unwrap();
    assert_eq!(reply.value["title"], "Kick-off");
    // Doubled, then capped at the model's limit.
    assert_eq!(sent_limits(&server), [1000, 2000, 3000]);

    // Still cut at the model's limit: the call fails as truncated.
    let server = MockServer::start();
    for tokens in [1000, 2000, 3000] {
        server.push(used("cut", "length", tokens));
    }
    let (client, _) = fast_client(&server);
    let err = client.chat(&request, limits).unwrap_err();
    assert_eq!(err.kind, ErrorKind::Truncated);
    assert_eq!(sent_limits(&server), [1000, 2000, 3000]);
}

#[test]
fn a_larger_limit_stays_within_the_context_and_a_known_ceiling() {
    // The model's limit is unknown: up to 16,384 tokens, within the context window.
    let server = MockServer::start();
    for tokens in [8192, 16_384] {
        server.push(used("cut", "length", tokens));
    }
    let (client, _) = fast_client(&server);
    let request = ChatRequest {
        max_output_tokens: Some(8192),
        ..request()
    };
    let unknown = ModelLimits {
        context_tokens: Some(100_000),
        max_output_tokens: None,
    };
    assert_eq!(
        client.chat(&request, unknown).unwrap_err().kind,
        ErrorKind::Truncated
    );
    assert_eq!(sent_limits(&server), [8192, 16_384]);

    // A small context leaves room for less than twice the limit.
    let server = MockServer::start();
    for tokens in [8192, 10_000] {
        server.push(used("cut", "length", tokens));
    }
    let (client, _) = fast_client(&server);
    // The prompt is about 21 tokens: "Be brief." and "Hello", 8 per message.
    let small = ModelLimits {
        context_tokens: Some(10_000 + 21),
        max_output_tokens: None,
    };
    assert_eq!(
        client.chat(&request, small).unwrap_err().kind,
        ErrorKind::Truncated
    );
    assert_eq!(sent_limits(&server), [8192, 10_000]);
}

#[test]
fn a_model_that_refuses_the_larger_limit_fails_as_truncated() {
    let server = MockServer::start();
    server.push(used(r#"{"title":"Kick"#, "length", 8192));
    server.push(Reply::json(
        400,
        r#"{"error":{"message":"max_tokens: 16384 > 8192, the maximum for this model"}}"#,
    ));
    let (client, _) = fast_client(&server);
    let request = ChatRequest {
        max_output_tokens: Some(8192),
        ..request()
    };
    let unknown = ModelLimits {
        context_tokens: Some(100_000),
        max_output_tokens: None,
    };
    let err = client
        .chat_structured(&request, &summary_schema(), unknown)
        .unwrap_err();
    assert_eq!(err.kind, ErrorKind::Truncated, "{err}");
    // No step down to another response format: the format was fine.
    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].json()["response_format"]["type"], "json_schema");
}

/// Raises are counted per call (#174): a reply asked again because it was not valid JSON
/// starts from the limit already raised, and does not get raises of its own.
#[test]
fn raises_are_counted_per_call_not_per_attempt() {
    let server = MockServer::start();
    server
        .push(used("cut", "length", 1000))
        // Below the raised limit, but not JSON: asked again, at the raised limit.
        .push(used("not json", "stop", 500))
        .push(used("cut", "length", 2000))
        .push(used("cut", "length", 4000))
        .push(used("cut", "length", 8000));
    let (client, _) = fast_client(&server);
    let request = ChatRequest {
        max_output_tokens: Some(1000),
        ..request()
    };
    let unknown = ModelLimits {
        context_tokens: Some(100_000),
        max_output_tokens: None,
    };
    let err = client
        .chat_structured(&request, &summary_schema(), unknown)
        .unwrap_err();
    assert_eq!(err.kind, ErrorKind::Truncated, "{err}");
    // Two raises in all: 1000 → 2000 in the first attempt, 2000 → 4000 in the second.
    assert_eq!(sent_limits(&server), [1000, 2000, 2000, 4000]);
    // The error says the limit the reply was cut at, and the client counts its raises.
    assert_eq!(err.output_limit, Some(4000));
    assert_eq!(client.raises(), 2);
}
