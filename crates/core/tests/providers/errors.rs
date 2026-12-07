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
