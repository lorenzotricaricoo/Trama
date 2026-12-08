//! Timeouts, server errors, rate limits and the budget guard: when a call is asked again.

use super::*;

/// A timed-out completion may be billed and records no usage, and each attempt waits the
/// whole timeout: it is asked again once, not up to `max_attempts` times.
#[test]
fn a_timeout_is_retried_once_and_then_reported() {
    let server = MockServer::start();
    for _ in 0..3 {
        server.push(ok("late").delayed(Duration::from_secs(2)));
    }
    let (client, sleeps) = timing_out_client(&server);
    let err = client.chat(&request(), limits()).unwrap_err();
    assert_eq!(err.kind, ErrorKind::Timeout);
    assert_eq!(err.code(), "timeout");
    assert!(err.is_retryable());
    assert_eq!(server.requests().len(), 2);
    assert_eq!(sleeps.lock().unwrap().len(), 1);
}

/// A call asked again with a raised output limit already waits a multiple of the
/// timeout: when it times out, it is not asked again.
#[test]
fn a_raised_call_that_times_out_is_not_retried() {
    let server = MockServer::start();
    server.push(used("cut", "length", 100));
    for _ in 0..3 {
        server.push(ok("late").delayed(Duration::from_secs(2)));
    }
    let (client, sleeps) = timing_out_client(&server);
    let mut req = request();
    req.max_output_tokens = Some(100);
    let err = client.chat(&req, limits()).unwrap_err();
    assert_eq!(err.kind, ErrorKind::Timeout);
    assert_eq!(sent_limits(&server), [100, 200]);
    assert!(sleeps.lock().unwrap().is_empty());
}

/// A model on this computer is not asked again after a timeout
/// (`ClientConfig::for_local_model`): the policy says how many times.
#[test]
fn a_timeout_is_not_retried_when_the_policy_allows_none() {
    let server = MockServer::start();
    for _ in 0..2 {
        server.push(ok("late").delayed(Duration::from_secs(2)));
    }
    let mut config = config(Duration::from_millis(300));
    config.retry.timeout_retries = 0;
    let (client, sleeps) = client_with(&server, config);
    let err = client.chat(&request(), limits()).unwrap_err();
    assert_eq!(err.kind, ErrorKind::Timeout);
    assert!(err.is_retryable(), "the job may still try later");
    assert_eq!(server.requests().len(), 1);
    assert!(sleeps.lock().unwrap().is_empty());
}

#[test]
fn a_timeout_followed_by_a_reply_succeeds() {
    let server = MockServer::start();
    server.push(ok("late").delayed(Duration::from_secs(2)));
    server.push(ok("on time"));
    let (client, _) = timing_out_client(&server);
    assert_eq!(
        client.chat(&request(), limits()).unwrap().content,
        "on time"
    );
}

#[test]
fn server_errors_are_retried_with_growing_backoff() {
    let server = MockServer::start();
    server.push(Reply::json(503, r#"{"error":"overloaded"}"#));
    server.push(Reply::json(502, "bad gateway"));
    server.push(ok("finally"));
    let (client, sleeps) = fast_client(&server);
    assert_eq!(
        client.chat(&request(), limits()).unwrap().content,
        "finally"
    );
    let sleeps = sleeps.lock().unwrap();
    assert_eq!(sleeps.len(), 2);
    assert!(sleeps[0] >= Duration::from_millis(100) && sleeps[0] <= Duration::from_millis(125));
    assert!(sleeps[1] >= Duration::from_millis(200) && sleeps[1] <= Duration::from_millis(250));
}

#[test]
fn server_errors_on_every_attempt_are_reported() {
    let server = MockServer::start();
    for _ in 0..3 {
        server.push(Reply::json(500, "boom"));
    }
    let (client, _) = fast_client(&server);
    let err = client.chat(&request(), limits()).unwrap_err();
    assert_eq!(err.kind, ErrorKind::Server { status: 500 });
    assert_eq!(err.code(), "server_error");
    assert_eq!(server.requests().len(), 3);
}

#[test]
fn rate_limits_honour_retry_after() {
    let server = MockServer::start();
    server.push(Reply::json(429, r#"{"error":"slow down"}"#).header("Retry-After", "7"));
    server.push(Reply::json(429, "{}").header("retry-after-ms", "1500"));
    server.push(ok("ok"));
    let (client, sleeps) = fast_client(&server);
    assert_eq!(client.chat(&request(), limits()).unwrap().content, "ok");
    assert_eq!(
        *sleeps.lock().unwrap(),
        [Duration::from_secs(7), Duration::from_millis(1500)]
    );
}

#[test]
fn a_rate_limit_without_retry_after_uses_backoff() {
    let server = MockServer::start();
    server.push(Reply::json(429, "{}"));
    server.push(ok("ok"));
    let (client, sleeps) = fast_client(&server);
    client.chat(&request(), limits()).unwrap();
    let sleeps = sleeps.lock().unwrap();
    assert!(sleeps[0] >= Duration::from_millis(100) && sleeps[0] <= Duration::from_millis(125));
}

#[test]
fn a_long_retry_after_fails_at_once_for_the_job_to_retry_later() {
    let server = MockServer::start();
    server.push(Reply::json(429, "{}").header("Retry-After", "3600"));
    let (client, sleeps) = fast_client(&server);
    let err = client.chat(&request(), limits()).unwrap_err();
    assert_eq!(
        err.kind,
        ErrorKind::RateLimited {
            retry_after: Some(Duration::from_secs(3600))
        }
    );
    assert_eq!(err.code(), "rate_limited");
    assert!(err.is_retryable());
    assert_eq!(server.requests().len(), 1);
    assert!(sleeps.lock().unwrap().is_empty());
}

/// Sends one 429 with `name: value` and returns the error and the recorded delays.
fn rate_limited_once(name: &str, value: &str) -> (Result<(), ErrorKind>, usize, Vec<Duration>) {
    let server = MockServer::start();
    server.push(Reply::json(429, "{}").header(name, value));
    server.push(ok("ok"));
    let (client, sleeps) = fast_client(&server);
    let kind = client
        .chat(&request(), limits())
        .map(drop)
        .map_err(|err| err.kind);
    let sleeps = sleeps.lock().unwrap().clone();
    (kind, server.requests().len(), sleeps)
}

#[test]
fn zero_retry_after_waits_at_least_the_base_delay() {
    let (kind, requests, sleeps) = rate_limited_once("Retry-After", "0");
    assert_eq!(kind, Ok(()));
    assert_eq!(requests, 2);
    assert_eq!(sleeps.len(), 1);
    assert!(sleeps[0] >= Duration::from_millis(100));
}

#[test]
fn huge_or_unreadable_waits_fail_at_once_without_panicking() {
    for (name, value) in [
        ("retry-after-ms", "1e30"),
        ("Retry-After", "86400"),
        ("Retry-After", "1e300"),
        ("Retry-After", "soon"),
        ("Retry-After", "-5"),
    ] {
        let (kind, requests, sleeps) = rate_limited_once(name, value);
        assert!(
            matches!(kind, Err(ErrorKind::RateLimited { retry_after: Some(wait) }) if wait >= Duration::from_secs(86_400)),
            "{name}: {value} gave {kind:?}"
        );
        assert_eq!(requests, 1, "{name}: {value} was retried");
        assert!(sleeps.is_empty());
    }
}

#[test]
fn retry_after_can_be_an_http_date() {
    let tomorrow = std::time::SystemTime::now() + Duration::from_secs(86_400);
    let (kind, requests, _) = rate_limited_once("Retry-After", &httpdate::fmt_http_date(tomorrow));
    assert!(
        matches!(kind, Err(ErrorKind::RateLimited { retry_after: Some(wait) }) if wait > Duration::from_secs(80_000)),
        "{kind:?}"
    );
    assert_eq!(requests, 1);

    let soon = std::time::SystemTime::now() + Duration::from_secs(5);
    let (kind, requests, sleeps) = rate_limited_once("Retry-After", &httpdate::fmt_http_date(soon));
    assert_eq!(kind, Ok(()), "retried and succeeded");
    assert_eq!(requests, 2);
    assert!(sleeps[0] <= Duration::from_secs(5));
}

#[test]
fn a_budget_guard_can_stop_a_transport_retry() {
    use trama_core::providers::ProviderError;
    let server = MockServer::start();
    server.push(Reply::json(503, "{}")).push(ok("unexpected"));
    let (client, _) = fast_client(&server);
    let calls = Mutex::new(0);
    let client = client.with_request_guard(Arc::new(move || {
        let mut n = calls.lock().unwrap();
        *n += 1;
        if *n == 1 {
            Ok(())
        } else {
            Err(ProviderError::new(
                ErrorKind::BudgetExceeded,
                "budget reached",
            ))
        }
    }));
    assert_eq!(
        client.chat(&request(), limits()).unwrap_err().kind,
        ErrorKind::BudgetExceeded
    );
    assert_eq!(server.requests().len(), 1);
}

/// Raised twice, the limit is four times the first one, and so is the timeout: a reply
/// that takes twice the base timeout still arrives, with a margin of two base timeouts
/// for a loaded runner.
#[test]
fn a_raised_output_limit_allows_a_longer_exchange() {
    let server = MockServer::start();
    server
        .push(used("cut", "length", 100))
        .push(used("cut", "length", 200))
        .push(ok("done").delayed(Duration::from_millis(1000)));
    let (client, _) = client_with(&server, config(Duration::from_millis(500)));
    let mut req = request();
    req.max_output_tokens = Some(100);
    assert_eq!(client.chat(&req, limits()).unwrap().content, "done");
    assert_eq!(sent_limits(&server), [100, 200, 400]);
}
