//! Errors a provider returns: keys never leaked, codes, unreachable providers.

use super::*;

#[test]
fn a_key_cut_by_the_detail_limit_never_leaks_a_prefix() {
    // The key starts a few characters before the 300-character cut.
    let body = format!("{}{KEY}", "x".repeat(295));
    let server = MockServer::start();
    server.push(Reply::json(401, body));
    let (client, _) = fast_client(&server);
    let err = client.chat(&request(), limits()).unwrap_err();
    assert!(!err.detail.contains(&KEY[..5]), "{}", err.detail);
}

#[test]
fn a_refused_key_is_not_retried_and_never_echoed() {
    let server = MockServer::start();
    server.push(Reply::json(
        401,
        format!(r#"{{"error":"invalid key {KEY}"}}"#),
    ));
    let (client, _) = fast_client(&server);
    let err = client.chat(&request(), limits()).unwrap_err();
    assert_eq!(err.kind, ErrorKind::AuthFailed);
    assert!(!err.is_retryable());
    assert_eq!(server.requests().len(), 1);
    assert!(!err.detail.contains(KEY), "{}", err.detail);
    assert!(!format!("{err:?} {err}").contains(KEY));
    assert!(!format!("{client:?}").contains(KEY));
}

#[test]
fn an_error_object_in_a_successful_reply_is_redacted_and_shortened() {
    let server = MockServer::start();
    let long = "x".repeat(2000);
    let body = json!({"error": {"message": format!("bad key {KEY} {long}")}}).to_string();
    for _ in 0..3 {
        server.push(Reply::json(200, body.clone()));
    }
    let (client, _) = fast_client(&server);
    let err = client.chat(&request(), limits()).unwrap_err();
    assert_eq!(err.kind, ErrorKind::InvalidResponse);
    assert!(!err.detail.contains(KEY), "{}", err.detail);
    assert!(err.detail.chars().count() <= 301, "{}", err.detail.len());
}

#[test]
fn http_errors_map_to_codes() {
    let cases = [
        (404, ErrorKind::NotFound, "not_found"),
        (400, ErrorKind::BadRequest, "bad_request"),
        (403, ErrorKind::AuthFailed, "auth_failed"),
        (418, ErrorKind::InvalidResponse, "invalid_response"),
    ];
    for (status, kind, code) in cases {
        let server = MockServer::start();
        server.push(Reply::json(status, "{}"));
        let (client, _) = fast_client(&server);
        let err = client.chat(&request(), limits()).unwrap_err();
        assert_eq!(err.kind, kind, "{status}");
        assert_eq!(err.code(), code);
        assert_eq!(server.requests().len(), 1, "{status} is not retried");
    }
}

#[test]
fn an_unreachable_provider_is_a_network_error() {
    // Bind and drop to find a port nobody listens on.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let sleeps = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&sleeps);
    let client = Client::new(
        &format!("http://127.0.0.1:{port}/v1"),
        None,
        ClientConfig {
            retry: RetryPolicy {
                max_attempts: 2,
                base_delay: Duration::from_millis(1),
                ..RetryPolicy::default()
            },
            ..ClientConfig::default()
        },
    )
    .with_sleeper(move |d| recorded.lock().unwrap().push(d));
    let err = client.list_models().unwrap_err();
    assert_eq!(err.kind, ErrorKind::Network);
    assert!(err.is_retryable());
    assert_eq!(sleeps.lock().unwrap().len(), 1);
}

/// A provider that does not know the reasoning level set for the model says so in a 400.
/// That is not an unsupported response format: the call fails at once with its own code,
/// which the user can act on, instead of stepping down through the formats.
#[test]
fn a_refused_reasoning_effort_fails_at_once_with_its_own_code() {
    let answers = [
        r#"{"error":{"type":"invalid_request_error","message":"unknown reasoning effort 'minimal': use off, low, high or xhigh"}}"#,
        r#"{"error":{"message":"Unsupported value: 'reasoning_effort' does not support 'minimal' with this model."}}"#,
        r#"{"error":{"message":"invalid reasoning value: 'minimal' (must be \"high\", \"medium\", \"low\", \"max\", or \"none\")","type":"invalid_request_error","param":null,"code":null}}"#,
        r#"{"error":{"message":"this model does not support thinking"}}"#,
    ];
    for answer in answers {
        let server = MockServer::start();
        server.push(Reply::json(400, answer));
        let (client, sleeps) = fast_client(&server);
        let client = client.with_reasoning_effort(Some("minimal".into()));
        let err = client
            .chat_structured(&request(), &summary_schema(), limits())
            .unwrap_err();
        assert_eq!(err.kind, ErrorKind::ReasoningRejected, "{answer}");
        assert_eq!(err.code(), "reasoning_rejected");
        assert!(!err.is_retryable());
        assert_eq!(server.requests().len(), 1, "asked once: {answer}");
        assert!(sleeps.lock().unwrap().is_empty());
    }
}

/// A refusal is about the reasoning only when the request asked for one and the answer
/// names it: any other refused request is the bad request it always was.
#[test]
fn a_bad_request_is_about_reasoning_only_when_it_asked_for_one() {
    // No reasoning asked: whatever the answer says.
    let server = MockServer::start();
    server.push(Reply::json(
        400,
        r#"{"error":{"message":"reasoning_effort is not supported"}}"#,
    ));
    let (client, _) = fast_client(&server);
    let err = client.chat(&request(), limits()).unwrap_err();
    assert_eq!(err.kind, ErrorKind::BadRequest);

    // Reasoning asked, refused for something else.
    let server = MockServer::start();
    server.push(Reply::json(
        400,
        r#"{"error":{"message":"this model's maximum context length is 8000 tokens"}}"#,
    ));
    let (client, _) = fast_client(&server);
    let client = client.with_reasoning_effort(Some("low".into()));
    let err = client.chat(&request(), limits()).unwrap_err();
    assert_eq!(err.kind, ErrorKind::BadRequest);
    assert_eq!(err.code(), "bad_request");
}
