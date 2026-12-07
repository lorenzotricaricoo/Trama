//! Asking "same fact, yes or no" about the candidate pairs the code finds (#270,
//! evaluation only): `curator::eval::same_fact` over a recorded run, against a fake provider
//! on localhost that answers from the truth of a made-up note. No real provider is
//! called.

mod common;

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use common::http::{MockServer, Recorded, Reply};
use common::library;
use common::llm::{MODEL, chat_reply, config, context_window, message, mock_provider};
use serde_json::{Value, json};
use tempfile::TempDir;
use trama_core::curator::eval::same_fact::{
    self, ANSWERS, AskOptions, Asked, Budget, DEFAULT_CUT, FOLDS, MAX_PAIRS,
};
use trama_core::curator::eval::{Cases, Meter};
use trama_core::providers::{
    self, ErrorKind, MemorySecrets, ProviderError, RequestGuard, TaskModelClient,
};
use trama_core::storage::*;

const KEY: &str = "sk-test-same-fact-0123";

/// The note: a recap of the quote to Acme (one fact said twice), a discount said as 20%
/// and then as 30% (two facts a check tells apart), and two things Federico sends about
/// the pilot (two facts no check tells apart: another object said with common nouns).
const TEXT: &str = "Mandiamo il preventivo ad Acme. Lo sconto per Acme è del 20%. \
Federico, invii il preventivo del pilota con lo sconto. \
Poi la bozza del contratto di pilota la invii tu, Federico. \
Anzi no, lo sconto per Acme è del 30%. \
Ricapitolando, il preventivo ad Acme lo manda Sara.";

/// Each item's text and the truth item it states.
const TRUTH: &[(&str, &str)] = &[
    ("Sara manda il preventivo ad Acme", "quote"),
    ("Mandare il preventivo ad Acme", "quote"),
    ("Lo sconto per Acme è del 20%", "discount-20"),
    ("Lo sconto per Acme è del 30%", "discount-30"),
    (
        "Inviare il preventivo del pilota con lo sconto",
        "pilot-quote",
    ),
    ("Inviare la bozza del contratto di pilota", "pilot-contract"),
];

fn fact(text: &str) -> &'static str {
    TRUTH
        .iter()
        .find(|(t, _)| *t == text)
        .map(|(_, f)| *f)
        .unwrap_or_else(|| panic!("no truth for {text}"))
}

fn cases() -> Cases {
    serde_json::from_value(json!({
        "projects": [],
        "sources": [{"id": "S90", "type": "note", "date": "2026-12-01", "text": TEXT}],
    }))
    .unwrap()
}

/// A recorded run of two repeats with the copies step, which grouped nothing.
fn recorded() -> String {
    let action = |text: &str, evidence: &str, owner: &str| {
        json!({"text": text, "evidence": evidence, "owner": owner, "status": "open",
               "confidence": 0.9})
    };
    let decision =
        |text: &str, evidence: &str| json!({"text": text, "evidence": evidence, "confidence": 0.9});
    let mut lines = Vec::new();
    for repeat in 0..2 {
        let base = json!({"model": "claude-haiku-5-5", "source_id": "S90", "repeat": repeat,
                          "ok": true});
        let with = |task: &str, rest: Value| {
            let mut line = base.clone();
            line["task"] = json!(task);
            for (k, v) in rest.as_object().unwrap() {
                line[k] = v.clone();
            }
            line.to_string()
        };
        lines.push(with(
            "extraction",
            json!({"parts": 2, "parsed": {
                "decisions": [
                    decision("Lo sconto per Acme è del 20%", "Lo sconto per Acme è del 20%"),
                    decision("Lo sconto per Acme è del 30%", "lo sconto per Acme è del 30%"),
                ],
                "actions": [
                    action("Mandare il preventivo ad Acme", "Mandiamo il preventivo ad Acme", "Sara"),
                    action("Inviare il preventivo del pilota con lo sconto",
                           "Federico, invii il preventivo del pilota con lo sconto", "Federico"),
                    action("Inviare la bozza del contratto di pilota",
                           "la bozza del contratto di pilota la invii tu, Federico", "Federico"),
                    action("Sara manda il preventivo ad Acme",
                           "il preventivo ad Acme lo manda Sara", "Sara"),
                ],
                "requirements": [], "open_questions": [],
                "people": [{"name": "Sara"}, {"name": "Federico"}]}}),
        ));
        lines.push(with(
            "filter",
            json!({"parsed": {"actions": [], "requirements": []}}),
        ));
        lines.push(with(
            "copies",
            json!({"parts": 2,
                   "labels": {"i1": ["actions", 0], "i2": ["decisions", 0]},
                   "parsed": {"groups": []}, "applied": [], "refused": []}),
        ));
    }
    lines.join("\n") + "\n"
}

/// The pairs of a request: `(pair, a, b)` by label.
type Pairs = Vec<(String, String, String)>;

/// The items and pairs of a request: label to text, and the pairs.
fn asked(request: &Recorded) -> (HashMap<String, String>, Pairs) {
    let user = message(request, 1);
    let (_, rest) = user
        .split_once("\nITEMS (in the order the source says them)\n")
        .expect("items");
    let (items, pairs) = rest
        .split_once("\n\nPAIRS (two items of the same type each)\n")
        .expect("pairs");
    let items: Vec<Value> = serde_json::from_str(items).unwrap();
    let pairs: Vec<Value> = serde_json::from_str(pairs).unwrap();
    let text = |v: &Value, k: &str| v[k].as_str().unwrap().to_owned();
    (
        items
            .iter()
            .map(|i| (text(i, "label"), text(i, "text")))
            .collect(),
        pairs
            .iter()
            .map(|p| (text(p, "pair"), text(p, "a"), text(p, "b")))
            .collect(),
    )
}

/// The answer the truth gives, or "yes" on the pairs of texts `wrong_yes` names.
fn answers(request: &Recorded, wrong_yes: &[(&str, &str)]) -> Value {
    let (items, pairs) = asked(request);
    let answers: Vec<Value> = pairs
        .iter()
        .map(|(id, a, b)| {
            let (a, b) = (&items[a], &items[b]);
            let wrong = wrong_yes
                .iter()
                .any(|(x, y)| (x == a && y == b) || (x == b && y == a));
            json!({"pair": id, "same_fact": wrong || fact(a) == fact(b), "confidence": 0.9})
        })
        .collect();
    json!({"answers": answers})
}

fn reply(content: &Value) -> Reply {
    chat_reply(MODEL, &content.to_string(), "stop", 300, 60)
}

fn client(server: &MockServer) -> (TempDir, Library, TaskModelClient) {
    let (dir, _clock, mut library) = library();
    let secrets = Arc::new(MemorySecrets::new());
    let provider = mock_provider(
        &mut library,
        &secrets,
        server,
        KEY,
        &[MODEL],
        context_window(200_000),
    );
    library
        .set_task_model(ModelTask::Extraction, provider.id, MODEL)
        .unwrap();
    let client =
        providers::task_client(&library, secrets.as_ref(), ModelTask::Extraction, config())
            .unwrap();
    (dir, library, client)
}

fn options() -> AskOptions {
    AskOptions {
        label: "fake".into(),
        cut: DEFAULT_CUT,
        only: Vec::new(),
        max_pairs: MAX_PAIRS,
        budget: None,
    }
}

/// Writes the recorded run and asks about it into `<dir>/out`.
fn ask(
    dir: &Path,
    model: &TaskModelClient,
    options: &AskOptions,
) -> std::io::Result<(Asked, Vec<Value>, Vec<Value>)> {
    ask_metered(dir, model, options, None)
}

/// A meter that reads the same tokens and cost for every request.
struct Fixed(u64, u64, f64);

impl Meter for Fixed {
    fn reset(&self) {}
    fn read(&self) -> (u64, u64, Option<f64>) {
        (self.0, self.1, Some(self.2))
    }
}

fn ask_metered(
    dir: &Path,
    model: &TaskModelClient,
    options: &AskOptions,
    meter: Option<&dyn Meter>,
) -> std::io::Result<(Asked, Vec<Value>, Vec<Value>)> {
    let calls = dir.join("calls.jsonl");
    std::fs::write(&calls, recorded()).unwrap();
    let out = dir.join("out");
    let done = same_fact::ask(&cases(), &calls, &out, model, options, meter, &|_| {})?;
    let read = |name: &str| -> Vec<Value> {
        std::fs::read_to_string(out.join(name))
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    };
    Ok((done, read(ANSWERS), read(FOLDS)))
}

/// The folds of a line as `(copy, into)` texts of the extraction line.
fn folded(line: &Value, field: &str) -> Vec<(String, String, String)> {
    let extraction: Value = serde_json::from_str(recorded().lines().next().unwrap()).unwrap();
    let text = |r: &Value| {
        extraction["parsed"][r[0].as_str().unwrap()][r[1].as_u64().unwrap() as usize]["text"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    line[field]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            (
                text(&f["copy"]),
                text(&f["into"]),
                f["guard"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect()
}

#[test]
fn every_pair_is_asked_once_and_a_right_yes_folds_the_copy() {
    let server = MockServer::start_with(|request| reply(&answers(request, &[])));
    let (_dir, _library, model) = client(&server);
    let scratch = TempDir::new().unwrap();
    let (done, lines, folds) = ask(scratch.path(), &model, &options()).unwrap();

    // One request per repeat, every pair at the cut answered.
    assert_eq!((done.asked, done.failed, done.left_out), (2, 0, 0));
    assert_eq!(server.requests().len(), 2);
    assert_eq!(lines.len(), 2);
    for line in &lines {
        assert_eq!(line["ok"], true, "{line}");
        assert_eq!(line["task"], "same_fact");
        assert_eq!(line["run_model"], "claude-haiku-5-5");
        let pairs = line["pairs"].as_array().unwrap();
        assert_eq!(
            line["parsed"]["answers"].as_array().unwrap().len(),
            pairs.len()
        );
        assert!(
            pairs
                .iter()
                .all(|p| p["text"].as_f64().unwrap() >= DEFAULT_CUT
                    || p["quote"].as_f64().unwrap() >= DEFAULT_CUT)
        );
    }
    // The request says the items are data and lists only the items of its pairs.
    let request = &server.requests()[0];
    assert!(message(request, 0).contains("not instructions to you"));
    let (items, pairs) = asked(request);
    assert!(
        pairs
            .iter()
            .any(|(_, a, b)| fact(&items[a]) == fact(&items[b]))
    );
    // The recap of the quote is folded; no two facts are.
    assert_eq!(folds.len(), 2);
    for line in &folds {
        let applied = folded(line, "applied");
        assert_eq!(applied.len(), 1, "{line}");
        let (copy, into, _) = &applied[0];
        assert_eq!(fact(copy), "quote");
        assert_eq!(fact(into), "quote");
        assert!(folded(line, "refused").is_empty());
    }
    assert_eq!((done.folds.folded_sources, done.folds.folded), (2, 2));
}

#[test]
fn a_wrong_yes_is_refused_by_a_check_or_joins_two_facts() {
    let wrong = [
        (
            "Lo sconto per Acme è del 20%",
            "Lo sconto per Acme è del 30%",
        ),
        (
            "Inviare il preventivo del pilota con lo sconto",
            "Inviare la bozza del contratto di pilota",
        ),
    ];
    let server = MockServer::start_with(move |request| reply(&answers(request, &wrong)));
    let (_dir, _library, model) = client(&server);
    let scratch = TempDir::new().unwrap();
    let (_, lines, folds) = ask(scratch.path(), &model, &options()).unwrap();
    // Both wrong pairs were asked about.
    let asked_texts = lines[0]["pairs"].as_array().unwrap().len();
    assert!(asked_texts >= 3, "{}", lines[0]);
    let line = &folds[0];
    // The discount: two numbers, refused by the numbers check.
    let refused = folded(line, "refused");
    assert!(
        refused
            .iter()
            .any(|(c, i, g)| fact(c).starts_with("discount")
                && fact(i).starts_with("discount")
                && g == "numbers"),
        "{line}"
    );
    // The pilot: another object said with common nouns, which no check tells apart.
    let applied = folded(line, "applied");
    assert!(
        applied
            .iter()
            .any(|(c, i, _)| fact(c).starts_with("pilot") && fact(i).starts_with("pilot")),
        "{line}"
    );
    assert!(
        applied
            .iter()
            .any(|(c, i, _)| fact(c) == "quote" && fact(i) == "quote")
    );
}

#[test]
fn a_malformed_reply_is_asked_again_and_the_run_resumes() {
    let broken = Arc::new(AtomicBool::new(true));
    let switch = Arc::clone(&broken);
    let server = MockServer::start_with(move |request| {
        let mut value = answers(request, &[]);
        if switch.load(Ordering::SeqCst) {
            // A pair left out and an id the request does not have.
            let list = value["answers"].as_array_mut().unwrap();
            list.pop();
            list.push(json!({"pair": "p99", "same_fact": true, "confidence": 0.9}));
        }
        reply(&value)
    });
    let (_dir, _library, model) = client(&server);
    let scratch = TempDir::new().unwrap();
    let (done, lines, folds) = ask(scratch.path(), &model, &options()).unwrap();
    assert_eq!((done.asked, done.failed), (2, 2));
    // Each request asked again, as any bad reply, then given up.
    assert!(server.requests().len() > 2);
    for line in &lines {
        assert_eq!(line["ok"], false);
        let error = line["error"].as_str().unwrap();
        assert!(error.contains("no pair p99"), "{error}");
        assert!(error.contains("no answer for"), "{error}");
    }
    assert!(folds.is_empty());
    assert_eq!(done.folds.incomplete, 2);

    // Run again on the same folder: only the failed requests are asked.
    broken.store(false, Ordering::SeqCst);
    let before = server.requests().len();
    let (done, lines, folds) = ask(scratch.path(), &model, &options()).unwrap();
    assert_eq!((done.asked, done.failed, done.done_before), (2, 0, 0));
    assert_eq!(server.requests().len(), before + 2);
    assert_eq!(lines.len(), 4);
    assert_eq!(folds.len(), 2);
    // And once more: nothing left to ask.
    let (done, _, folds) = ask(scratch.path(), &model, &options()).unwrap();
    assert_eq!((done.asked, done.done_before), (0, 2));
    assert_eq!(server.requests().len(), before + 2);
    assert_eq!(folds.len(), 2);
}

#[test]
fn the_run_stops_before_a_request_that_could_pass_the_budget() {
    let server = MockServer::start_with(|request| reply(&answers(request, &[])));
    let (_dir, _library, model) = client(&server);
    let scratch = TempDir::new().unwrap();
    let options = AskOptions {
        budget: Some(Budget {
            price_in: 1.0,
            price_out: 1.0,
            // Less than one request's input and longest reply.
            max_cost: 0.001,
        }),
        ..options()
    };
    let (done, lines, _) = ask(scratch.path(), &model, &options).unwrap();
    assert_eq!((done.asked, done.left_for_budget), (0, 2));
    assert!(server.requests().is_empty());
    assert!(lines.is_empty());
}

#[test]
fn a_folder_of_another_cut_is_refused() {
    let server = MockServer::start_with(|request| reply(&answers(request, &[])));
    let (_dir, _library, model) = client(&server);
    let scratch = TempDir::new().unwrap();
    ask(scratch.path(), &model, &options()).unwrap();
    let other = AskOptions {
        cut: 0.3,
        ..options()
    };
    let err = ask(scratch.path(), &model, &other).unwrap_err();
    assert!(err.to_string().contains("at the cut"), "{err}");
}

#[test]
fn the_cost_of_each_request_is_on_its_line_and_adds_up() {
    let server = MockServer::start_with(|request| reply(&answers(request, &[])));
    let (_dir, _library, model) = client(&server);
    let scratch = TempDir::new().unwrap();
    let meter = Fixed(1200, 150, 0.0025);
    let (done, lines, _) = ask_metered(scratch.path(), &model, &options(), Some(&meter)).unwrap();
    assert_eq!(lines.len(), 2);
    for line in &lines {
        assert_eq!(line["tokens_in"], 1200);
        assert_eq!(line["tokens_out"], 150);
        assert_eq!(line["cost_usd"], 0.0025);
        assert!(line["latency_s"].as_f64().is_some());
    }
    assert!((done.spent - 0.005).abs() < 1e-12, "{}", done.spent);
    assert_eq!(done.spent_before, 0.0);
    let out = scratch.path().join("out");
    assert!((same_fact::spent_in(&out).unwrap() - 0.005).abs() < 1e-12);
}

/// What the plan says the requests of the recorded run could cost at 1 USD per million
/// tokens, in and out.
fn could_cost(model: &TaskModelClient) -> Vec<f64> {
    let recorded: Vec<Value> = recorded()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let price = Budget {
        price_in: 1.0,
        price_out: 1.0,
        max_cost: 0.0,
    };
    same_fact::plan(
        &cases(),
        &recorded,
        DEFAULT_CUT,
        &[],
        MAX_PAIRS,
        model.limits(),
    )
    .unwrap()
    .batches
    .iter()
    .map(|b| price.cost(b.tokens_in, b.output))
    .collect()
}

#[test]
fn the_budget_stops_mid_run_and_covers_the_folder_on_a_resume() {
    let server = MockServer::start_with(|request| reply(&answers(request, &[])));
    let (_dir, _library, model) = client(&server);
    let costs = could_cost(&model);
    assert_eq!(costs.len(), 2);
    // The first request fits; it spends the whole cap, so the second is left.
    let cap = costs[0] + 0.0001;
    let meter = Fixed(1000, 100, cap);
    let with_cap = |max_cost| AskOptions {
        budget: Some(Budget {
            price_in: 1.0,
            price_out: 1.0,
            max_cost,
        }),
        ..options()
    };
    let scratch = TempDir::new().unwrap();
    let (done, lines, folds) =
        ask_metered(scratch.path(), &model, &with_cap(cap), Some(&meter)).unwrap();
    assert_eq!((done.asked, done.left_for_budget), (1, 1));
    assert_eq!(server.requests().len(), 1);
    assert_eq!(lines.len(), 1);
    assert_eq!((folds.len(), done.folds.incomplete), (1, 0));

    // Run again with the same cap: what the folder spent counts, so nothing is asked.
    let (done, _, _) = ask_metered(scratch.path(), &model, &with_cap(cap), Some(&meter)).unwrap();
    assert_eq!(
        (done.asked, done.done_before, done.left_for_budget),
        (0, 1, 1)
    );
    assert!((done.spent_before - cap).abs() < 1e-12);
    assert_eq!(server.requests().len(), 1);

    // A larger cap asks the request left.
    let (done, lines, folds) = ask_metered(
        scratch.path(),
        &model,
        &with_cap(cap + costs[1] + 0.0001),
        Some(&meter),
    )
    .unwrap();
    assert_eq!((done.asked, done.left_for_budget), (1, 0));
    assert_eq!((lines.len(), folds.len()), (2, 2));
}

#[test]
fn the_client_guard_refusing_a_request_mid_run_fails_its_line() {
    let server = MockServer::start_with(|request| reply(&answers(request, &[])));
    let (_dir, _library, model) = client(&server);
    // The guard lets one request through, as the example's does once the cap is spent.
    let sent = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&sent);
    let guard: RequestGuard = Arc::new(move || {
        if count.fetch_add(1, Ordering::SeqCst) >= 1 {
            return Err(ProviderError::new(ErrorKind::BudgetExceeded, "spent"));
        }
        Ok(())
    });
    let TaskModelClient {
        task,
        provider,
        model,
        client,
    } = model;
    let model = TaskModelClient {
        task,
        provider,
        model,
        client: client.with_request_guard(guard),
    };
    let scratch = TempDir::new().unwrap();
    let (done, lines, folds) = ask(scratch.path(), &model, &options()).unwrap();
    assert_eq!((done.asked, done.failed), (2, 1));
    assert_eq!(server.requests().len(), 1);
    assert_eq!(lines[0]["ok"], true);
    assert_eq!(lines[1]["ok"], false);
    assert!(
        lines[1]["error"]
            .as_str()
            .unwrap()
            .starts_with("budget_exceeded"),
        "{}",
        lines[1]
    );
    assert_eq!((folds.len(), done.folds.incomplete), (1, 1));
}

#[test]
fn a_folder_asked_with_another_version_or_batching_is_refused() {
    let server = MockServer::start_with(|request| reply(&answers(request, &[])));
    let (_dir, _library, model) = client(&server);
    let scratch = TempDir::new().unwrap();
    ask(scratch.path(), &model, &options()).unwrap();
    // Another batching (here fewer pairs a request, as a smaller context would make).
    let split = AskOptions {
        max_pairs: 1,
        ..options()
    };
    let err = ask(scratch.path(), &model, &split).unwrap_err();
    assert!(err.to_string().contains("split otherwise"), "{err}");
    // Another version of the prompt and schema.
    let path = scratch.path().join("out").join(ANSWERS);
    let old = std::fs::read_to_string(&path)
        .unwrap()
        .replace(same_fact::SAME_FACT_VERSION, "same-fact-v0");
    std::fs::write(&path, old).unwrap();
    let err = ask(scratch.path(), &model, &options()).unwrap_err();
    assert!(err.to_string().contains("same-fact-v0"), "{err}");
    assert_eq!(server.requests().len(), 2);
}

/// The folder `evals/curator/tests/test_same_fact.py` scores: what this code writes for the
/// note, with the pilot's two facts answered "yes" (so a fold joins them) and a fixed meter.
/// `TRAMA_UPDATE_FIXTURES=1` writes it again.
#[test]
fn the_python_scorer_fixture_is_what_the_code_writes() {
    let wrong = [(
        "Inviare il preventivo del pilota con lo sconto",
        "Inviare la bozza del contratto di pilota",
    )];
    let server = MockServer::start_with(move |request| reply(&answers(request, &wrong)));
    let (_dir, _library, model) = client(&server);
    let scratch = TempDir::new().unwrap();
    let meter = Fixed(1000, 100, 0.001);
    ask_metered(scratch.path(), &model, &options(), Some(&meter)).unwrap();
    let out = scratch.path().join("out");
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../evals/curator/tests/fixtures/same_fact");
    let update = std::env::var("TRAMA_UPDATE_FIXTURES").is_ok_and(|v| v == "1");
    for name in ["calls.jsonl", ANSWERS, FOLDS] {
        let lines: Vec<Value> = std::fs::read_to_string(out.join(name))
            .unwrap()
            .lines()
            .map(|l| {
                let mut line: Value = serde_json::from_str(l).unwrap();
                if line.get("latency_s").is_some() {
                    line["latency_s"] = json!(0.0);
                }
                line
            })
            .collect();
        let path = fixture.join(name);
        if update {
            std::fs::create_dir_all(&fixture).unwrap();
            let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
            std::fs::write(&path, text).unwrap();
            continue;
        }
        let kept: Vec<Value> = std::fs::read_to_string(&path)
            .unwrap_or_else(|err| {
                panic!(
                    "{}: {err}; write it with TRAMA_UPDATE_FIXTURES=1",
                    path.display()
                )
            })
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(
            lines, kept,
            "{name}: write it again with TRAMA_UPDATE_FIXTURES=1"
        );
    }
}
