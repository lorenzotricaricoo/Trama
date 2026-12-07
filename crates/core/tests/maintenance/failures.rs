//! A pass without a key or over the budget, and what its diagnostics hold.

use super::*;

#[test]
fn a_missing_key_is_reported_by_the_maintenance_job() {
    let server = MockServer::start();
    let setup = Setup::new(&server, true);
    let job = setup.pass_with(Maintain::new(Arc::new(MemorySecrets::new()), config()));
    assert_eq!(job.error_code.as_deref(), Some("missing_key"));
}

/// The Espositos, who need the model, and Marea, a project that is another's alias: an
/// exact duplicate that needs none.
fn duplicates_with_and_without_a_model(library: &mut Library) {
    two_espositos(library);
    project(library, "Marea", &[]);
    project(library, "Data warehouse", &["Marea"]);
}

/// The kinds of the open doubts, sorted.
fn open_kinds(library: &Library) -> Vec<String> {
    let mut kinds: Vec<String> = library
        .open_doubts()
        .unwrap()
        .iter()
        .map(|d| format!("{:?}", d.kind))
        .collect();
    kinds.sort();
    kinds
}

/// Without the key the pass still asks what needs no model, then fails with
/// `missing_key`; its retries and later passes do not ask it again (CU-15).
#[test]
fn without_the_key_what_needs_no_model_is_asked_once_and_the_pass_fails() {
    let server = MockServer::start_with(judge);
    let setup = Setup::new(&server, true);
    duplicates_with_and_without_a_model(&mut setup.lib());
    let no_key = || Maintain::new(Arc::new(MemorySecrets::new()), config());

    let job = setup.pass_with(no_key());
    assert_eq!(job.state, JobState::Failed);
    assert_eq!(job.error_code.as_deref(), Some("missing_key"));
    assert!(server.requests().is_empty());
    assert_eq!(open_kinds(&setup.lib()), ["SameProject"]);

    // Again without the key: the same doubt, not a second one.
    assert_eq!(
        setup.pass_with(no_key()).error_code.as_deref(),
        Some("missing_key")
    );
    assert_eq!(open_kinds(&setup.lib()), ["SameProject"]);

    // With the key, the model is asked about the Espositos only.
    assert_eq!(setup.pass().state, JobState::Done);
    assert!(!server.requests().is_empty());
    assert_eq!(open_kinds(&setup.lib()), ["SamePerson", "SameProject"]);
}

/// Over the budget the pass still asks what needs no model, then waits for the budget
/// without calling the model; once the budget allows it, the same pass goes on without
/// asking it again (CU-15).
#[test]
fn over_the_budget_what_needs_no_model_is_asked_and_the_pass_waits() {
    let server = MockServer::start_with(judge);
    let setup = Setup::new(&server, true);
    {
        let mut library = setup.lib();
        duplicates_with_and_without_a_model(&mut library);
        let provider = library.providers().unwrap()[0].id;
        library
            .set_model_prices(
                provider,
                MODEL,
                ModelPrices {
                    input_micros: Some(1_000_000),
                    output_micros: Some(1_000_000),
                },
            )
            .unwrap();
        // A million tokens cost 1, over a budget of 0.5.
        library
            .record_usage(&UsageRecord {
                provider_id: provider,
                model_id: MODEL.into(),
                task: Some(ModelTask::Extraction),
                input_tokens: 1_000_000,
                output_tokens: 0,
            })
            .unwrap();
        let mut settings = library.library_settings().unwrap();
        settings.usage.monthly_budget_micros = Some(500_000);
        settings.usage.enforce_budget = true;
        library.set_library_settings(&settings).unwrap();
    }

    let paused = setup.pass();
    assert_eq!(paused.state, JobState::Queued);
    assert_eq!(
        paused.error_code.as_deref(),
        Some(JOB_ERROR_BUDGET_EXCEEDED)
    );
    assert!(server.requests().is_empty(), "no call over the budget");
    assert_eq!(open_kinds(&setup.lib()), ["SameProject"]);

    // Raising the budget makes the paused pass due again, and the next runner picks it
    // up as it starts: the pass that finishes is that one, not a new one.
    {
        let mut library = setup.lib();
        let mut settings = library.library_settings().unwrap();
        settings.usage.monthly_budget_micros = Some(50_000_000);
        library.set_library_settings(&settings).unwrap();
    }
    let resumed = setup.resume(&paused);
    assert_eq!(resumed.id, paused.id);
    assert_eq!(resumed.state, JobState::Done);
    assert_eq!(setup.lib().job(paused.id).unwrap().state, JobState::Done);
    assert!(!server.requests().is_empty());
    assert_eq!(open_kinds(&setup.lib()), ["SamePerson", "SameProject"]);
}

#[test]
fn diagnostics_do_not_contain_provider_or_source_data() {
    // The child runs this test again by its full name, module included.
    const TEST: &str = "failures::diagnostics_do_not_contain_provider_or_source_data";
    const CHILD: &str = "TRAMA_TEST_DIAGNOSTICS_CHILD";
    const SOURCE: &str = "private-source-body-for-diagnostics";
    const QUOTE: &str = "private-evidence-quote-for-diagnostics";
    const RESPONSE: &str = "private-provider-response-for-diagnostics";

    if std::env::var_os(CHILD).is_some() {
        let server = MockServer::start_with(|_: &Recorded| {
            Reply::json(400, json!({"error": {"message": RESPONSE}}).to_string())
        });
        let setup = Setup::new(&server, true);
        {
            let mut library = setup.lib();
            let project = project(&mut library, "Diagnostics", &[]);
            let first = meeting(&mut library, ManualClock::START, SOURCE, Some(project));
            let second = meeting(
                &mut library,
                ManualClock::START + DAY,
                SOURCE,
                Some(project),
            );
            person(&mut library, "Roberto Esposito", "", &first, QUOTE);
            person(&mut library, "Bob Esposito", "", &second, QUOTE);
        }
        let job = setup.pass();
        assert_eq!(job.state, JobState::Failed);
        assert!(!server.requests().is_empty());
        return;
    }

    // The logger resolves the override once per process.
    let logs = tempfile::tempdir().unwrap();
    let result = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", TEST])
        .env("TRAMA_LOGS", logs.path())
        .env(CHILD, "1")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stdout)
    );
    let contents = std::fs::read_dir(logs.path())
        .unwrap()
        .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(contents.contains("(maintain) failed:"), "{contents}");
    common::assert_no_fixture_words(
        &contents,
        &[
            SOURCE,
            QUOTE,
            KEY,
            RESPONSE,
            "Diagnostics",
            "Roberto Esposito",
            "Bob Esposito",
        ],
        // The key's word that the log uses on its own, in the pass's report line.
        &["maintenance"],
    );
}
