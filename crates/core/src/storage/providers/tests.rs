use super::*;

#[test]
fn base_urls_are_checked_and_trimmed() {
    assert_eq!(
        clean_base_url(" https://api.example.com/v1/ ").unwrap(),
        "https://api.example.com/v1"
    );
    assert_eq!(
        clean_base_url("http://127.0.0.1:1234/v1").unwrap(),
        "http://127.0.0.1:1234/v1"
    );
    assert!(clean_base_url("ftp://example.com").is_err());
    assert!(clean_base_url("https://").is_err());
    assert!(clean_base_url("https://exa mple.com").is_err());
    assert!(clean_base_url("example.com").is_err());
    assert!(clean_base_url("https://user@example.com").is_err());
}

/// What tells a model the user runs from one a company hosts: the address, whatever the
/// scheme.
#[test]
fn a_url_is_local_on_this_computer_or_the_local_network() {
    for url in [
        "http://localhost:11434/v1",
        "http://127.0.0.1:1234/v1/",
        "https://127.0.0.1:8443/v1",
        "http://[::1]:8080/v1",
        "http://192.168.1.20:8000/v1",
        "http://studio.local:1234/v1",
    ] {
        assert!(url_is_local(url), "{url}");
    }
    for url in [
        "https://api.example.com/v1",
        "https://localhost.example.com/v1",
        "https://8.8.8.8/v1",
        "http://example.com/v1",
        "localhost:11434",
        "",
    ] {
        assert!(!url_is_local(url), "{url}");
    }
}

#[test]
fn plain_http_is_only_for_local_servers() {
    for url in [
        "http://localhost:11434/v1",
        "http://LOCALHOST/v1",
        "http://127.0.0.1:1234/v1",
        "http://[::1]:8080/v1",
        "http://192.168.1.20:8000/v1",
        "http://10.0.0.5/v1",
        "http://172.16.3.4/v1",
        "http://169.254.1.1/v1",
        "http://[fd00::1]/v1",
        "http://studio.local:1234/v1",
    ] {
        assert!(clean_base_url(url).is_ok(), "{url}");
    }
    for url in [
        "http://api.example.com/v1",
        "http://8.8.8.8/v1",
        "http://172.32.0.1/v1",
        "http://[2001:db8::1]/v1",
        "http://localhost.example.com/v1",
    ] {
        assert!(
            matches!(clean_base_url(url), Err(StorageError::Invalid(_))),
            "{url}"
        );
    }
    assert!(clean_base_url("https://api.example.com/v1").is_ok());
}

#[test]
fn overrides_win_over_the_catalogue() {
    let model = ProviderModel {
        provider_id: new_id(),
        model_id: "m".into(),
        listed: true,
        catalog: ModelLimits {
            context_tokens: Some(100),
            max_output_tokens: Some(10),
        },
        overrides: ModelLimits {
            context_tokens: None,
            max_output_tokens: Some(20),
        },
        prices: ModelPrices::default(),
        reasoning_effort: None,
        updated_at: 0,
    };
    assert_eq!(
        model.limits(),
        ModelLimits {
            context_tokens: Some(100),
            max_output_tokens: Some(20),
        }
    );
}

#[test]
fn origins_ignore_the_path_and_spell_the_port() {
    let origin = |url| url_origin(url).unwrap();
    assert_eq!(
        origin("https://API.example.com/v1"),
        "https://api.example.com:443"
    );
    assert_eq!(
        origin("https://api.example.com/v1"),
        origin("https://api.example.com:443/v2/")
    );
    assert_ne!(
        origin("https://api.example.com/v1"),
        origin("https://api.example.com:8443/v1")
    );
    assert_ne!(
        origin("https://api.example.com"),
        origin("https://evil.example.com")
    );
    assert_eq!(origin("http://[::1]:8080/v1"), "http://::1:8080");
    assert_eq!(origin("http://localhost/v1"), "http://localhost:80");
    assert_eq!(url_origin("ftp://example.com"), None);
}

#[test]
fn input_errors_have_codes() {
    use provider_input_error::*;
    assert_eq!(
        check_provider_input(" ", "https://x.example.com"),
        Some(NAME_REQUIRED)
    );
    assert_eq!(check_provider_input("X", "x.example.com"), Some(URL_SCHEME));
    assert_eq!(
        check_provider_input("X", "https://exa mple.com"),
        Some(URL_INVALID)
    );
    assert_eq!(
        check_provider_input("X", "http://api.example.com"),
        Some(URL_INSECURE)
    );
    assert_eq!(check_provider_input("X", "http://localhost:1234/v1"), None);
}

#[test]
fn costs_are_computed_from_prices_per_million_tokens() {
    let prices = ModelPrices {
        input_micros: Some(3_000_000),
        output_micros: Some(15_000_000),
    };
    // 1000 prompt tokens at 3 per million and 500 reply tokens at 15 per million.
    assert_eq!(prices.cost_micros(1000, 500), Some(3000 + 7500));
    assert_eq!(prices.cost_micros(0, 0), Some(0));
    let free = ModelPrices {
        input_micros: Some(0),
        output_micros: Some(0),
    };
    assert_eq!(free.cost_micros(1_000_000, 1_000_000), Some(0));
    let input_only = ModelPrices {
        input_micros: Some(1_000_000),
        output_micros: None,
    };
    assert_eq!(input_only.cost_micros(10, 0), Some(10));
    assert_eq!(input_only.cost_micros(10, 1), None);
    let huge = ModelPrices {
        input_micros: Some(u64::MAX),
        output_micros: Some(u64::MAX),
    };
    assert_eq!(huge.cost_micros(u64::MAX, u64::MAX), Some(u64::MAX));
}

#[test]
fn task_names_round_trip() {
    for task in ModelTask::ALL {
        assert_eq!(task.as_str().parse::<ModelTask>().unwrap(), *task);
    }
}

#[test]
fn negative_price_is_absent() {
    let db = rusqlite::Connection::open_in_memory().unwrap();
    assert_eq!(
        db.query_row("SELECT -1", [], |row| price_column(row, 0))
            .unwrap(),
        None
    );
}
