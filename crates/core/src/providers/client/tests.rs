use super::*;

fn request(max_output_tokens: Option<u32>, prompt: &str) -> ChatRequest {
    ChatRequest {
        model: "m".into(),
        messages: vec![Message::user(prompt)],
        max_output_tokens,
        temperature: None,
    }
}

fn limits(context: Option<u32>, output: Option<u32>) -> ModelLimits {
    ModelLimits {
        context_tokens: context,
        max_output_tokens: output,
    }
}

#[test]
fn output_budget_respects_the_catalogue() {
    let req = request(None, "hello");
    let msgs = &req.messages;
    assert_eq!(
        output_budget(&req, msgs, limits(Some(1000), Some(100))).unwrap(),
        Some(100)
    );
    assert_eq!(
        output_budget(&req, msgs, limits(Some(1000), None)).unwrap(),
        None
    );
    // Room left in the context caps the reply.
    assert_eq!(
        output_budget(&req, msgs, limits(Some(50), Some(100))).unwrap(),
        Some(40)
    );

    let req = request(Some(500), "hello");
    let msgs = &req.messages;
    assert_eq!(
        output_budget(&req, msgs, limits(Some(1000), Some(100))).unwrap(),
        Some(100)
    );
    assert_eq!(
        output_budget(&req, msgs, limits(Some(1000), None)).unwrap(),
        Some(500)
    );
}

#[test]
fn output_budget_refuses_unknown_or_exceeded_contexts() {
    let req = request(None, "hello");
    let err = output_budget(&req, &req.messages, limits(None, Some(100))).unwrap_err();
    assert_eq!(err.kind, ErrorKind::LimitsUnknown);

    let long = "x".repeat(3000);
    let req = request(None, &long);
    let err = output_budget(&req, &req.messages, limits(Some(1000), None)).unwrap_err();
    assert_eq!(err.kind, ErrorKind::ContextExceeded);

    let req = request(Some(900), "hello");
    let err = output_budget(&req, &req.messages, limits(Some(500), None)).unwrap_err();
    assert_eq!(err.kind, ErrorKind::ContextExceeded);
}

#[test]
fn token_estimate_is_conservative() {
    assert_eq!(estimate_tokens(""), 0);
    assert_eq!(estimate_tokens("abcd"), 2);
    assert_eq!(estimate_tokens("perché"), 2);
}

/// A model on this computer answers at the speed of the user's hardware: five times the
/// time for each exchange, and a completion that timed out is not asked again, where a
/// hosted one is asked again once.
#[test]
fn a_local_model_gets_more_time_and_no_second_attempt_after_a_timeout() {
    let hosted = ClientConfig::default();
    assert_eq!(hosted.timeout, Duration::from_secs(120));
    assert_eq!(hosted.retry.timeout_retries, 1);

    let local = hosted.clone().for_local_model();
    assert_eq!(local.timeout, Duration::from_secs(600));
    assert_eq!(local.retry.timeout_retries, 0);
    // Nothing else changes: the wait to connect, the other retries.
    assert_eq!(
        ClientConfig {
            timeout: hosted.timeout,
            retry: RetryPolicy {
                timeout_retries: 1,
                ..local.retry.clone()
            },
            ..local
        },
        hosted
    );
}
