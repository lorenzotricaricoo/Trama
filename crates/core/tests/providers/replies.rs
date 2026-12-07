//! Empty, filtered and structured replies, and the limits checked before sending.

use super::*;

#[test]
fn a_filtered_reply_is_an_error() {
    let server = MockServer::start();
    server.push(Reply::json(200, chat_body("", "content_filter")));
    let (client, _) = fast_client(&server);
    let err = client.chat(&request(), limits()).unwrap_err();
    assert_eq!(err.kind, ErrorKind::ContentFiltered);
    assert!(!err.is_retryable());
}

#[test]
fn an_empty_reply_is_asked_again() {
    let server = MockServer::start();
    server.push(ok("   "));
    server.push(ok("Now with text"));
    let (client, _) = fast_client(&server);
    assert_eq!(
        client.chat(&request(), limits()).unwrap().content,
        "Now with text"
    );
    assert_eq!(server.requests().len(), 2);
}

#[test]
fn empty_replies_on_every_attempt_are_reported() {
    let server = MockServer::start();
    for _ in 0..3 {
        server.push(ok(""));
    }
    let (client, _) = fast_client(&server);
    let err = client.chat(&request(), limits()).unwrap_err();
    assert_eq!(err.kind, ErrorKind::EmptyReply);
    assert_eq!(server.requests().len(), 3);
}

#[test]
fn structured_replies_use_the_json_schema() {
    let server = MockServer::start();
    server.push(ok(GOOD_SUMMARY));
    let (client, _) = fast_client(&server);
    let reply = client
        .chat_structured(&request(), &summary_schema(), limits())
        .unwrap();
    assert_eq!(reply.value["title"], "Kick-off");

    let sent = server.requests()[0].json();
    assert_eq!(sent["response_format"]["type"], "json_schema");
    assert_eq!(sent["response_format"]["json_schema"]["name"], "summary");
    assert_eq!(sent["response_format"]["json_schema"]["strict"], true);
}

#[test]
fn a_degenerate_structured_reply_is_asked_again() {
    let server = MockServer::start();
    server.push(ok(EMPTY_SUMMARY));
    server.push(ok(GOOD_SUMMARY));
    let (client, _) = fast_client(&server);
    let reply = client
        .chat_structured(&request(), &summary_schema(), limits())
        .unwrap();
    assert_eq!(reply.value["body"], "We agreed on May.");
    assert_eq!(server.requests().len(), 2);
}

#[test]
fn degenerate_structured_replies_on_every_attempt_are_reported() {
    let server = MockServer::start();
    for _ in 0..3 {
        server.push(ok(EMPTY_SUMMARY));
    }
    let (client, _) = fast_client(&server);
    let err = client
        .chat_structured(&request(), &summary_schema(), limits())
        .unwrap_err();
    let ErrorKind::Degenerate { fields } = &err.kind else {
        panic!("expected degenerate output, got {err:?}");
    };
    assert_eq!(fields, &["$.body", "$.title"]);
    assert_eq!(err.code(), "degenerate_output");
    assert!(err.is_retryable());
    assert_eq!(server.requests().len(), 3);
}

#[test]
fn invalid_json_and_schema_mismatches_are_asked_again() {
    let server = MockServer::start();
    server.push(ok("Sure! Here is the summary: {"));
    server.push(ok(r#"{"title":"T","body":"B"}"#));
    server.push(ok(GOOD_SUMMARY));
    let (client, _) = fast_client(&server);
    client
        .chat_structured(&request(), &summary_schema(), limits())
        .unwrap();
    assert_eq!(server.requests().len(), 3);

    let server = MockServer::start();
    for _ in 0..3 {
        server.push(ok(r#"{"title":"T","body":"B"}"#));
    }
    let (client, _) = fast_client(&server);
    let err = client
        .chat_structured(&request(), &summary_schema(), limits())
        .unwrap_err();
    assert_eq!(err.kind, ErrorKind::SchemaMismatch);
}

#[test]
fn providers_without_json_schema_get_a_json_object_request() {
    let server = MockServer::start();
    server.push(Reply::json(
        400,
        r#"{"error":"response_format json_schema unsupported"}"#,
    ));
    server.push(ok(&format!("```json\n{GOOD_SUMMARY}\n```")));
    let (client, _) = fast_client(&server);
    let reply = client
        .chat_structured(&request(), &summary_schema(), limits())
        .unwrap();
    assert_eq!(reply.value["title"], "Kick-off");

    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    let fallback = requests[1].json();
    assert_eq!(fallback["response_format"]["type"], "json_object");
    let messages = fallback["messages"].as_array().unwrap();
    assert!(
        messages.last().unwrap()["content"]
            .as_str()
            .unwrap()
            .contains("JSON schema")
    );
}

#[test]
fn a_prompt_too_long_for_the_context_is_refused_before_sending() {
    let server = MockServer::start();
    let (client, _) = fast_client(&server);
    let mut req = request();
    req.messages.push(Message::user("word ".repeat(10_000)));
    let err = client.chat(&req, limits()).unwrap_err();
    assert_eq!(err.kind, ErrorKind::ContextExceeded);
    assert!(!err.is_retryable());
    assert!(server.requests().is_empty());
}

#[test]
fn unknown_limits_are_refused_before_sending() {
    let server = MockServer::start();
    let (client, _) = fast_client(&server);
    let err = client.chat(&request(), ModelLimits::default()).unwrap_err();
    assert_eq!(err.kind, ErrorKind::LimitsUnknown);
    assert!(server.requests().is_empty());
}

#[test]
fn client_remembers_accepted_format() {
    let server = MockServer::start();
    server
        .push(Reply::json(400, "{}"))
        .push(ok(GOOD_SUMMARY))
        .push(ok(GOOD_SUMMARY));
    let (client, _) = fast_client(&server);
    for _ in 0..2 {
        client
            .chat_structured(&request(), &summary_schema(), limits())
            .unwrap();
    }
    assert_eq!(
        server.requests()[2].json()["response_format"]["type"],
        "json_object"
    );
}

#[test]
fn prompted_reply_reads_first_object_among_prose() {
    let server = MockServer::start();
    server
        .push(Reply::json(400, "{}"))
        .push(Reply::json(400, "{}"))
        .push(ok(&format!("My reply: {GOOD_SUMMARY} and another {{}}")));
    let (client, _) = fast_client(&server);
    let reply = client
        .chat_structured(&request(), &summary_schema(), limits())
        .unwrap();
    assert_eq!(reply.value["title"], "Kick-off");
}

#[test]
fn short_name_and_label_can_match_placeholder_words() {
    let server = MockServer::start();
    server.push(ok(r#"{"name":"Na","title":"TODO","label":"TODO"}"#));
    let schema = JsonSchema {
        strict: true,
        name: "item".into(),
        schema: json!({"type":"object","required":["name","title","label"],"properties":{"name":{"type":"string"},"label":{"type":"string"}}}),
    };
    let (client, _) = fast_client(&server);
    assert!(
        client
            .chat_structured(&request(), &schema, limits())
            .is_ok()
    );
}
