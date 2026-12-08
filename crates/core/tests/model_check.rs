//! "Check this model" (#375): the bundled invented sources through the real steps of each
//! task, against a scripted provider on localhost, one script per verdict. No real
//! provider is called.

mod common;

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use common::http::{MockServer, Recorded, Reply};
use common::library;
use common::llm::{
    MODEL, chat, config, context_window, format, keep_all, linking_list, links, mock_provider,
    step, user,
};
use serde_json::{Value, json};
use tempfile::TempDir;
use trama_core::curator::probe::{self, Count, ProbeStep, Progress, Reason, Report, Verdict};
use trama_core::jobs::{SharedLibrary, lock};
use trama_core::providers::MemorySecrets;
use trama_core::storage::{ModelPrices, ModelTask, UsageRecord};

const KEY: &str = "sk-test-check-0123";

/// A library whose three tasks use `MODEL` on `url`, priced at 1 and 5 per million tokens.
fn configured(server: &MockServer) -> (TempDir, SharedLibrary, Arc<MemorySecrets>) {
    let (dir, _clock, mut library) = library();
    let secrets = Arc::new(MemorySecrets::new());
    let provider = mock_provider(
        &mut library,
        &secrets,
        server,
        KEY,
        &[MODEL],
        context_window(128_000),
    );
    for task in [
        ModelTask::Extraction,
        ModelTask::Summary,
        ModelTask::PageWriting,
    ] {
        library.set_task_model(task, provider.id, MODEL).unwrap();
    }
    library
        .set_model_prices(
            provider.id,
            MODEL,
            ModelPrices {
                input_micros: Some(1_000_000),
                output_micros: Some(5_000_000),
            },
        )
        .unwrap();
    (dir, Arc::new(Mutex::new(library)), secrets)
}

fn check(server: &MockServer, task: ModelTask, language: &str) -> Report {
    let (_dir, library, secrets) = configured(server);
    probe::run(
        &library,
        secrets.as_ref(),
        config(),
        task,
        language,
        Arc::new(|_| {}),
        &|| false,
    )
    .unwrap()
}

/// Which bundled source a request is about.
fn source_of(request: &Recorded) -> &'static str {
    let user = user(request);
    if user.contains("Kestrel") {
        "kestrel"
    } else if user.contains("li ho mandati giovedì") {
        "lanterna-2"
    } else {
        "lanterna-1"
    }
}

fn person(name: &str, evidence: &str) -> Value {
    json!({"name": name, "role": null, "evidence": evidence, "confidence": 0.95})
}

fn decision(text: &str, date: &str, evidence: &str, confidence: f64) -> Value {
    json!({"text": text, "date": date, "reason": null, "supersedes": null,
           "evidence": evidence, "confidence": confidence, "project": null})
}

fn action(
    text: &str,
    owner: &str,
    status: &str,
    due_on: Option<&str>,
    evidence: &str,
    confidence: f64,
) -> Value {
    json!({"text": text, "owner": owner, "status": status, "due_on": due_on,
           "evidence": evidence, "confidence": confidence, "project": null})
}

fn question(text: &str, evidence: &str, confidence: f64) -> Value {
    json!({"text": text, "evidence": evidence, "confidence": confidence, "project": null})
}

/// What a model that reads the sources right extracts, sure at `confidence`.
fn extraction(source: &str, confidence: f64) -> Value {
    let c = confidence;
    match source {
        "lanterna-1" => json!({
            "people": [
                person("Bianca Ferrante", "sono Bianca Ferrante, seguo il design dell'app"),
                person("Tommaso Ruggeri", "io sono Tommaso Ruggeri, sviluppo il backend"),
            ],
            "decisions": [decision(
                "La prima versione di Lanterna esce solo su Android; iOS arriva dopo",
                "2026-03-02",
                "la prima versione di Lanterna esce solo su Android, iOS arriva dopo",
                c,
            )],
            "actions": [
                action("Mandare i mockup della schermata di prenotazione", "Bianca Ferrante",
                       "open", Some("2026-03-05"),
                       "Ti mando io i mockup della schermata di prenotazione entro giovedì", c),
                action("Preparare le API delle prenotazioni", "Tommaso Ruggeri", "open",
                       Some("2026-03-31"),
                       "Preparo io le API delle prenotazioni, contate che sono pronte entro la fine del mese", c),
            ],
            "requirements": [],
            "open_questions": [question(
                "Le palestre vogliono i pagamenti in app o alla reception?",
                "le palestre vogliono i pagamenti dentro l'app o alla reception?",
                c,
            )],
        }),
        "lanterna-2" => json!({
            "people": [],
            "decisions": [decision(
                "Il colore principale dell'app resta il verde Ardesia",
                "2026-03-09",
                "il colore principale dell'app resta il verde Ardesia",
                c,
            )],
            "actions": [
                action("Mandare i mockup della schermata di prenotazione", "Bianca", "closed",
                       None, "I mockup della schermata di prenotazione li ho mandati giovedì", c),
                action("Scrivere alle Palestre Ardesia per la questione dei pagamenti", "Io",
                       "open", Some("2026-03-11"),
                       "Per la questione dei pagamenti scrivo io alle Palestre Ardesia entro mercoledì", c),
            ],
            "requirements": [],
            "open_questions": [],
        }),
        _ => json!({
            "people": [
                person("Priya Nandakumar", "Priya Nandakumar here, I look after the data pipeline"),
                person("Callum Hughes", "Callum Hughes, I run operations at the Northfield depot"),
            ],
            "decisions": [decision(
                "Kestrel alerts go out by SMS first; email comes later",
                "2026-04-14",
                "Kestrel alerts go out by SMS first, email comes later",
                c,
            )],
            "actions": [action(
                "Connect the temperature feed to the dashboard", "Priya Nandakumar", "open",
                Some("2026-04-17"), "I will connect the temperature feed by Friday", c,
            )],
            "requirements": [],
            "open_questions": [question(
                "Does the night shift need its own list of alert contacts?",
                "does the night shift need its own list of alert contacts?",
                c,
            )],
        }),
    }
}

fn assignment(request: &Recorded) -> Value {
    let project = if source_of(request) == "kestrel" {
        "kestrel"
    } else {
        "lanterna"
    };
    json!({"assignments": [{"project_id": project, "confidence": 0.95,
                            "reason": "Il progetto è nominato."}],
           "decision_confidence": 0.9, "new_project": null})
}

/// The linking step closes the known action of the mockups with the new one.
fn linking(request: &Recorded) -> Reply {
    let id_of = |list: &Value| -> String {
        list.as_array()
            .unwrap()
            .iter()
            .find(|i| i["text"].as_str().unwrap().contains("mockup"))
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let known = id_of(&linking_list(request, "KNOWN ITEMS"));
    let new = id_of(&linking_list(request, "NEW ITEMS"));
    links(&[(&new, &known, "closes", 0.93)])
}

/// The summary of the source in the request.
fn summary(request: &Recorded) -> Value {
    if user(request).contains("Kestrel") {
        json!({"title": "Kestrel check-in",
               "summary": "Alerts go out by SMS first. Priya connects the temperature feed by Friday. Whether the night shift needs its own contacts is open.",
               "key_points": [{"text": "SMS alerts first", "time": "00:00:30"}]})
    } else {
        json!({"title": "Lanterna, punto veloce",
               "summary": "La prima versione esce solo su Android. Bianca manda i mockup giovedì, Tommaso prepara le API entro fine mese. Resta aperta la questione dei pagamenti.",
               "key_points": [{"text": "Solo Android all'inizio", "time": "00:00:33"}]})
    }
}

/// A page that cites every fact it was given, by its label.
fn page(request: &Recorded) -> Value {
    let input: Value = serde_json::from_str(&user(request)).unwrap();
    let sections: Vec<Value> = input["sections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|section| {
            let sentences: Vec<Value> = section["facts"]
                .as_array()
                .unwrap()
                .iter()
                .map(|fact| {
                    json!({"text": format!("Il fatto {} è riportato qui.", fact["id"]),
                                    "citations": [fact["id"]]})
                })
                .collect();
            json!({"key": section["key"], "sentences": sentences})
        })
        .collect();
    json!({"sections": sections})
}

/// The reply of a model that does everything right, with `reply` to adjust each
/// extraction.
fn answer(request: &Recorded, reply: &dyn Fn(&str, Value) -> Value) -> Reply {
    match step(request).as_str() {
        "assignment" => chat(&assignment(request)),
        "extraction" => {
            let source = source_of(request);
            chat(&reply(source, extraction(source, 0.95)))
        }
        "filter" => keep_all(request),
        "linking" => linking(request),
        _ if user(request).starts_with('{') => chat(&page(request)),
        _ => chat(&summary(request)),
    }
}

/// A server answering as [`answer`] does.
fn model(reply: impl Fn(&str, Value) -> Value + Send + 'static) -> MockServer {
    MockServer::start_with(move |request| answer(request, &reply))
}

/// The perfect model: the structure at once, every quote word for word, every fact.
#[test]
fn a_model_that_reads_the_sources_right_is_good() {
    let server = model(|_, reply| reply);
    let (_dir, library, secrets) = configured(&server);
    let seen = Arc::new(Mutex::new(Vec::<Progress>::new()));
    let progress = Arc::clone(&seen);
    let report = probe::run(
        &library,
        secrets.as_ref(),
        config(),
        ModelTask::Extraction,
        "it",
        Arc::new(move |p| progress.lock().unwrap().push(p)),
        &|| false,
    )
    .unwrap();
    assert_eq!(report.verdict, Verdict::Good, "{:?}", report.reasons);
    assert!(report.reasons.is_empty());
    assert_eq!(report.facts, Count { found: 23, of: 23 });
    // 10 items, 4 people, and no quote dropped.
    assert_eq!(report.quotes, Some(Count { found: 14, of: 14 }));
    let confidences = report.confidences.unwrap();
    assert_eq!(confidences.items, 10);
    assert_eq!(confidences.confident, 10);
    assert!((confidences.threshold - 0.9).abs() < 1e-9);
    // Three steps per source and the linking of the second: ten requests.
    let steps: Vec<(ProbeStep, u32, u32, Option<&str>)> = report
        .steps
        .iter()
        .map(|s| (s.step, s.calls, s.replies, s.format))
        .collect();
    assert_eq!(
        steps,
        [
            (ProbeStep::Assignment, 3, 3, Some("json_schema")),
            (ProbeStep::Extraction, 3, 3, Some("json_schema")),
            (ProbeStep::Filter, 3, 3, Some("json_schema")),
            (ProbeStep::Linking, 1, 1, Some("json_schema")),
        ]
    );
    assert_eq!(server.requests().len(), 10);
    // 400 tokens in and 80 out per reply, at 1 and 5 per million.
    assert_eq!(report.usage.requests, 10);
    assert_eq!(report.usage.input_tokens, 4_000);
    assert_eq!(report.usage.output_tokens, 800);
    assert_eq!(report.usage.cost_micros, Some(8_000));
    // Counted against the budget like any call.
    let totals = lock(&library).budget_status().unwrap().totals;
    assert_eq!(totals.requests, 10);
    assert_eq!(totals.cost_micros, 8_000);
    // The progress names each step as it starts, source by source.
    let seen: Vec<(ProbeStep, usize, usize)> = seen
        .lock()
        .unwrap()
        .iter()
        .map(|p| (p.step, p.source, p.sources))
        .collect();
    use ProbeStep::*;
    assert_eq!(
        seen,
        [
            (Assignment, 1, 3),
            (Extraction, 1, 3),
            (Filter, 1, 3),
            (Assignment, 2, 3),
            (Extraction, 2, 3),
            (Filter, 2, 3),
            (Linking, 2, 3),
            (Assignment, 3, 3),
            (Extraction, 3, 3),
            (Filter, 3, 3),
        ]
    );
}

/// The estimate counts the same ten requests, and prices them.
#[test]
fn the_estimate_counts_one_request_per_step() {
    let server = MockServer::start();
    let (_dir, library, _secrets) = configured(&server);
    let library = lock(&library);
    let (_, model) = library
        .resolve_task_model(ModelTask::Extraction)
        .unwrap()
        .unwrap();
    let estimate = probe::estimate(ModelTask::Extraction, &model, "it");
    assert_eq!(estimate.requests, 10);
    assert!(estimate.input_tokens > 10_000, "{estimate:?}");
    assert_eq!(
        estimate.cost_micros,
        model
            .prices
            .cost_micros(estimate.input_tokens, estimate.output_tokens)
    );
    assert_eq!(
        probe::estimate(ModelTask::Summary, &model, "en").requests,
        1
    );
    assert_eq!(
        probe::estimate(ModelTask::PageWriting, &model, "it").requests,
        1
    );
    assert!(server.requests().is_empty());
}

/// A provider that refuses a JSON schema request: the structure comes with the schema in
/// the prompt (`json_object`), which works but is a fallback.
#[test]
fn a_model_that_needs_the_schema_in_the_prompt_is_usable_with_a_warning() {
    let refusals = Arc::new(AtomicU32::new(0));
    let counted = Arc::clone(&refusals);
    let server = MockServer::start_with(move |request| {
        if format(request) == "json_schema" {
            counted.fetch_add(1, Ordering::SeqCst);
            return Reply::json(
                400,
                r#"{"error":{"message":"response_format not supported"}}"#,
            );
        }
        answer(request, &|_, reply| reply)
    });
    let report = check(&server, ModelTask::Extraction, "it");
    assert_eq!(report.verdict, Verdict::Warning, "{:?}", report.reasons);
    assert_eq!(
        report.reasons,
        [Reason::FallbackFormat {
            format: "json_object"
        }]
    );
    assert!(report.steps.iter().all(|s| s.format == Some("json_object")));
    // Only the first request is refused: the client keeps the format that worked.
    assert_eq!(refusals.load(Ordering::SeqCst), 1);
    assert_eq!(report.facts, Count { found: 23, of: 23 });
}

/// A model that writes a list as a JSON string: the client decodes it, so the check is
/// as good as for a model that writes it right.
#[test]
fn a_list_written_as_a_string_is_repaired_and_good() {
    let server = model(|_, mut reply| {
        reply["actions"] = json!(reply["actions"].to_string());
        reply
    });
    let report = check(&server, ModelTask::Extraction, "it");
    assert_eq!(report.verdict, Verdict::Good, "{:?}", report.reasons);
    assert_eq!(report.facts, Count { found: 23, of: 23 });
}

/// A model that leaves out the open questions misses two facts of 23.
#[test]
fn a_model_that_misses_facts_is_usable_with_a_warning() {
    let server = model(|_, mut reply| {
        reply["open_questions"] = json!([]);
        reply
    });
    let report = check(&server, ModelTask::Extraction, "it");
    assert_eq!(report.verdict, Verdict::Warning);
    assert_eq!(
        report.reasons,
        [Reason::FactsMissed(Count { found: 21, of: 23 })]
    );
}

/// A model whose items are all below the review threshold: nothing would be confident.
#[test]
fn a_model_never_sure_is_usable_with_a_warning() {
    let server = model(|source, _| extraction(source, 0.6));
    let report = check(&server, ModelTask::Extraction, "it");
    assert_eq!(report.verdict, Verdict::Warning);
    assert_eq!(
        report.reasons,
        [Reason::NothingConfident {
            threshold_percent: 90
        }]
    );
    let confidences = report.confidences.unwrap();
    assert_eq!(confidences.confident, 0);
    assert!((confidences.max - 0.6).abs() < 1e-9);
}

/// A model that paraphrases its quotes: none is found in the source, so nothing it says
/// could be shown where it was said.
#[test]
fn a_model_that_paraphrases_its_quotes_is_not_usable() {
    let server = model(|_, mut reply| {
        for list in ["people", "decisions", "actions", "open_questions"] {
            for item in reply[list].as_array_mut().unwrap() {
                item["evidence"] = json!("Secondo quanto detto, il gruppo ne ha parlato a lungo");
            }
        }
        reply
    });
    let report = check(&server, ModelTask::Extraction, "it");
    assert_eq!(report.verdict, Verdict::NotUsable);
    assert_eq!(
        report.reasons[0],
        Reason::QuotesNotFound(Count { found: 0, of: 14 })
    );
}

/// A model that never writes JSON: the first step never gets the structure.
#[test]
fn a_model_that_never_gives_the_structure_is_not_usable() {
    let server = MockServer::start_with(|_| {
        common::llm::chat_reply(
            MODEL,
            "Certo! Ecco cosa ho trovato nella riunione.",
            "stop",
            400,
            80,
        )
    });
    let report = check(&server, ModelTask::Extraction, "it");
    assert_eq!(report.verdict, Verdict::NotUsable);
    assert_eq!(
        report.reasons,
        [Reason::NoStructure {
            step: ProbeStep::Assignment,
            code: "invalid_json".into()
        }]
    );
    let assignment = &report.steps[0];
    assert_eq!(
        (
            assignment.calls,
            assignment.replies,
            assignment.failed_calls
        ),
        (1, 3, 1)
    );
    assert_eq!(assignment.format, None);
    // It stops there: three replies, paid for.
    assert_eq!(server.requests().len(), 3);
    assert_eq!(report.usage.requests, 3);
}

/// The budget is spent and enforced: the check says so and calls nothing.
#[test]
fn a_spent_budget_stops_the_check_before_any_call() {
    let server = model(|_, reply| reply);
    let (_dir, library, secrets) = configured(&server);
    {
        let mut library = lock(&library);
        let provider = library.providers().unwrap()[0].id;
        library
            .record_usage(&UsageRecord {
                provider_id: provider,
                model_id: MODEL.into(),
                task: Some(ModelTask::Summary),
                input_tokens: 1_000_000,
                output_tokens: 0,
            })
            .unwrap();
        let mut settings = library.library_settings().unwrap();
        settings.usage.monthly_budget_micros = Some(500_000);
        settings.usage.enforce_budget = true;
        library.set_library_settings(&settings).unwrap();
    }
    let err = probe::run(
        &library,
        secrets.as_ref(),
        config(),
        ModelTask::Extraction,
        "it",
        Arc::new(|_| {}),
        &|| false,
    )
    .unwrap_err();
    assert_eq!(err.code, "budget_exceeded");
    assert!(server.requests().is_empty());
}

/// A provider that can't be reached ends the check with the provider's code, not a
/// verdict on the model.
#[test]
fn an_unreachable_provider_ends_the_check_with_its_code() {
    // A port that was free a moment ago: nothing listens there.
    let closed = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap()
    };
    let server = MockServer::start();
    let (_dir, library, secrets) = configured(&server);
    {
        let mut library = lock(&library);
        let provider = library.providers().unwrap()[0].clone();
        library
            .update_provider(provider.id, &provider.name, &format!("http://{closed}/v1"))
            .unwrap();
    }
    let err = probe::run(
        &library,
        secrets.as_ref(),
        config(),
        ModelTask::Extraction,
        "it",
        Arc::new(|_| {}),
        &|| false,
    )
    .unwrap_err();
    assert_eq!(err.code, "network");
}

/// A stop asked while the check runs ends it between two calls.
#[test]
fn a_check_can_be_stopped() {
    let server = model(|_, reply| reply);
    let (_dir, library, secrets) = configured(&server);
    let stop = Arc::new(Mutex::new(false));
    let flag = Arc::clone(&stop);
    let err = probe::run(
        &library,
        secrets.as_ref(),
        config(),
        ModelTask::Extraction,
        "it",
        // Stops once the extraction of the first source starts.
        Arc::new(move |p| {
            if p.step == ProbeStep::Extraction {
                *flag.lock().unwrap() = true;
            }
        }),
        &|| *stop.lock().unwrap(),
    )
    .unwrap_err();
    assert_eq!(err.code, "stopped");
    assert_eq!(server.requests().len(), 2);
}

/// The summary task writes one summary of the source in the app's language.
#[test]
fn the_summary_task_checks_one_summary() {
    let server = model(|_, reply| reply);
    for (language, facts) in [("it", 4), ("en", 3)] {
        let report = check(&server, ModelTask::Summary, language);
        assert_eq!(
            report.verdict,
            Verdict::Good,
            "{language}: {:?}",
            report.reasons
        );
        assert_eq!(
            report.facts,
            Count {
                found: facts,
                of: facts
            }
        );
        assert_eq!(report.quotes, None);
        assert_eq!(report.confidences, None);
        assert_eq!(report.steps.len(), 1);
        assert_eq!(report.steps[0].step, ProbeStep::Summary);
    }
    assert_eq!(server.requests().len(), 2);
}

/// The page task writes one page from fixed facts, and counts its citations.
#[test]
fn the_page_task_checks_one_page() {
    let server = model(|_, reply| reply);
    let report = check(&server, ModelTask::PageWriting, "it");
    assert_eq!(report.verdict, Verdict::Good, "{:?}", report.reasons);
    assert_eq!(report.facts, Count { found: 4, of: 4 });
    assert_eq!(report.citations, Some(Count { found: 4, of: 4 }));
    assert_eq!(report.steps[0].step, ProbeStep::Page);
    assert_eq!(server.requests().len(), 1);
}
