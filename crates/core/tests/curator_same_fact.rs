//! Asking "same fact, yes or no" about the candidate pairs the code finds (#270,
//! evaluation only): `curator::eval::same_fact` over a recorded run, against a fake provider
//! on localhost that answers from the truth of a made-up note. No real provider is
//! called.

mod common;

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use common::http::{MockServer, Recorded, Reply};
use common::library;
use common::llm::{MODEL, chat_reply, config, context_window, message, mock_provider};
use serde_json::{Value, json};
use tempfile::TempDir;
use trama_core::curator::eval::Cases;
use trama_core::curator::eval::same_fact::{
    self, ANSWERS, AskOptions, Asked, Budget, DEFAULT_CUT, FOLDS, MAX_PAIRS,
};
use trama_core::providers::{self, MemorySecrets, TaskModelClient};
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
    let calls = dir.join("calls.jsonl");
    std::fs::write(&calls, recorded()).unwrap();
    let out = dir.join("out");
    let done = same_fact::ask(&cases(), &calls, &out, model, options, None, &|_| {})?;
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
