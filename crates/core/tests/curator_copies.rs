//! The copies step (#235): on a meeting read in parts, the model proposes which items are
//! copies of one another, and code folds only those nothing tells apart. Synthetic
//! meetings against a fake provider on localhost; no real provider is called.

mod common;

use std::cell::Cell;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::http::{MockServer, Recorded, Reply};
use common::{ManualClock, library};
use serde_json::{Value, json};
use tempfile::TempDir;
use trama_core::curator::copies::Skipped;
use trama_core::curator::{Copies, Curate, Folded, Report};
use trama_core::jobs::{EventSink, JobEvent, JobHandler, Runner, SharedLibrary, lock};
use trama_core::providers::{self, ClientConfig, MemorySecrets, RetryPolicy, Secret};
use trama_core::storage::*;
use trama_core::summary::Summarize;

const KEY: &str = "sk-test-curator-copies-0123";
/// Not calibrated: the review threshold is 0.9.
const MODEL: &str = "cheap-model";
const PATIENCE: Duration = Duration::from_secs(15);

fn config() -> ClientConfig {
    ClientConfig {
        timeout: Duration::from_secs(5),
        connect_timeout: Duration::from_secs(5),
        retry: RetryPolicy {
            base_delay: Duration::from_millis(1),
            max_delay: Duration::from_millis(5),
            ..RetryPolicy::default()
        },
    }
}

// --- The meeting ---

const PLAN: &str = "Paola Neri: preparo io il piano di comunicazione di Orsa entro venerdì.";
const POSTGRES: &str = "Per il database di Orsa usiamo Postgres, lo ha scelto il team.";
const BACKUP: &str = "Configuro io il backup notturno del database di Orsa.";
const MAILCHIMP: &str = "Per la newsletter di Orsa usiamo Mailchimp.";
const MARCO: &str = "Marco Bellini manda la stima al cliente.";
const PLAN_RECAP: &str = "Ricapitolando, il piano lo cura Paola.";
const POSTGRES_AGAIN: &str = "Sul database di Orsa: Postgres, confermato.";
const BACKUP_NEEDED: &str = "Ci serve un backup notturno del database.";
const NO_MAILCHIMP: &str = "Anzi, per la newsletter di Orsa non usiamo Mailchimp.";
const LUCA: &str = "Luca Ferri manda la stima al cliente.";

/// A meeting long enough to be read in parts: what is said first, three hundred lines
/// of nothing, then what is said again (in other words, or the other way round).
/// Another meeting than the default one: the lines said before the filler and after it,
/// and the items the fake model extracts (each part gets those it quotes).
#[derive(Clone)]
struct Script {
    head: Vec<&'static str>,
    tail: Vec<&'static str>,
    items: Value,
}

type Scripted = Arc<Mutex<Option<Script>>>;

fn lines_of(script: &Option<Script>) -> Vec<String> {
    let (head, tail) = match script {
        Some(script) => (script.head.clone(), script.tail.clone()),
        None => (
            vec![PLAN, POSTGRES, BACKUP, MAILCHIMP, MARCO],
            vec![
                PLAN_RECAP,
                POSTGRES_AGAIN,
                BACKUP_NEEDED,
                NO_MAILCHIMP,
                LUCA,
            ],
        ),
    };
    let mut lines: Vec<String> = head.iter().map(|l| (*l).to_owned()).collect();
    lines.extend((0..300).map(|i| {
        format!("Altro punto {i}: si parla del traffico, del meteo e delle ferie di dicembre, senza decidere.")
    }));
    lines.extend(tail.iter().map(|l| (*l).to_owned()));
    lines
}

/// The items, by their text: the five said first, then the five said again.
const A_PLAN: &str = "Preparare il piano di comunicazione di Orsa";
const A_PLAN_RECAP: &str = "Paola cura il piano";
const D_POSTGRES: &str = "Per il database di Orsa usiamo Postgres";
const D_POSTGRES_AGAIN: &str = "Orsa resta su Postgres";
const A_BACKUP: &str = "Configurare il backup notturno del database di Orsa";
const R_BACKUP: &str = "Serve un backup notturno del database";
const D_MAILCHIMP: &str = "Per la newsletter di Orsa usiamo Mailchimp";
const D_NO_MAILCHIMP: &str = "Per la newsletter di Orsa non usiamo Mailchimp";
const A_MARCO: &str = "Mandare la stima al cliente";
const A_LUCA: &str = "Mandare la stima aggiornata al cliente";

fn action(text: &str, owner: &str, evidence: &str, confidence: f64) -> Value {
    json!({"text": text, "owner": owner, "status": "open", "due_on": null,
           "evidence": evidence, "confidence": confidence, "project": null})
}

fn decision(text: &str, evidence: &str, confidence: f64) -> Value {
    json!({"text": text, "date": null, "reason": null, "supersedes": null, "evidence": evidence,
           "confidence": confidence, "project": null})
}

fn extraction_items() -> Value {
    json!({
        "people": [
            {"name": "Paola Neri", "role": null, "evidence": "Paola Neri: preparo io", "confidence": 0.95},
            {"name": "Marco Bellini", "role": null, "evidence": "Marco Bellini manda la stima", "confidence": 0.95},
            {"name": "Luca Ferri", "role": null, "evidence": "Luca Ferri manda la stima", "confidence": 0.95}
        ],
        "decisions": [
            decision(D_POSTGRES, "Per il database di Orsa usiamo Postgres", 0.9),
            decision(D_POSTGRES_AGAIN, "Sul database di Orsa: Postgres, confermato", 0.85),
            decision(D_MAILCHIMP, "Per la newsletter di Orsa usiamo Mailchimp", 0.9),
            decision(D_NO_MAILCHIMP, "per la newsletter di Orsa non usiamo Mailchimp", 0.9)
        ],
        "actions": [
            action(A_PLAN, "Paola Neri", "preparo io il piano di comunicazione di Orsa entro venerdì", 0.92),
            action(A_PLAN_RECAP, "Paola Neri", "il piano lo cura Paola", 0.85),
            action(A_BACKUP, "Io", "Configuro io il backup notturno del database di Orsa", 0.95),
            action(A_MARCO, "Marco Bellini", "Marco Bellini manda la stima al cliente", 0.9),
            action(A_LUCA, "Luca Ferri", "Luca Ferri manda la stima al cliente", 0.9)
        ],
        "requirements": [
            {"text": R_BACKUP, "evidence": "Ci serve un backup notturno del database", "confidence": 0.9,
             "project": null}
        ],
        "open_questions": []
    })
}

// --- The fake model ---

/// What the fake model answers to the copies request.
#[derive(Clone)]
enum CopiesAnswer {
    /// Groups of items, named by their text.
    Groups(Vec<Vec<&'static str>>),
    /// A server error, every time.
    Fails,
    /// A reply cut at the output limit, every time.
    Cut,
    /// No group, for this many output tokens: what Haiku spent in the run of 6 December
    /// 2026 (#235) to give no group, or some groups.
    Spending(u32),
}

fn chat(content: &Value) -> Reply {
    chat_finished(&content.to_string(), "stop")
}

fn chat_finished(content: &str, finish_reason: &str) -> Reply {
    chat_spending(content, finish_reason, 80)
}

fn chat_spending(content: &str, finish_reason: &str, completion_tokens: u32) -> Reply {
    Reply::json(
        200,
        json!({
            "model": "m",
            "choices": [{"message": {"content": content}, "finish_reason": finish_reason}],
            "usage": {"prompt_tokens": 400, "completion_tokens": completion_tokens}
        })
        .to_string(),
    )
}

/// The schema a request asks for, without the `curator_` prefix.
fn step(request: &Recorded) -> String {
    request.json()["response_format"]["json_schema"]["name"]
        .as_str()
        .unwrap_or_default()
        .trim_start_matches("curator_")
        .to_owned()
}

fn message(request: &Recorded, index: usize) -> String {
    request.json()["messages"][index]["content"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// The items a copies request lists.
fn listed(request: &Recorded) -> Vec<Value> {
    let user = message(request, 1);
    let (_, json) = user
        .split_once("\nITEMS (in the order the source says them)\n")
        .expect("a copies request");
    serde_json::from_str(json).unwrap()
}

/// The groups of `answer`, by the labels the request gives the items.
fn groups(request: &Recorded, answer: &[Vec<&str>]) -> Value {
    let items = listed(request);
    let label = |text: &str| -> Value {
        items
            .iter()
            .find(|i| i["text"] == text)
            .unwrap_or_else(|| panic!("{text} is not listed: {items:#?}"))["label"]
            .clone()
    };
    let groups: Vec<Value> = answer
        .iter()
        .map(|texts| {
            json!({"labels": texts.iter().map(|t| label(t)).collect::<Vec<_>>(), "confidence": 0.95,
                   "reason": "Dicono la stessa cosa"})
        })
        .collect();
    json!({ "groups": groups })
}

fn responder(
    answer: Arc<Mutex<CopiesAnswer>>,
    hidden: Arc<Mutex<Vec<&'static str>>>,
    script: Scripted,
) -> impl Fn(&Recorded) -> Reply + Send + 'static {
    move |request| match step(request).as_str() {
        "meeting_summary" => chat(&json!({
            "title": "Riunione",
            "summary": "Il team fa il punto sul lancio di Orsa e sulle prossime scadenze.",
            "key_points": [{"text": "Punto della situazione.", "time": "00:00:01"}]
        })),
        "assignment" => {
            let system = message(request, 0);
            let line = system
                .lines()
                .find(|l| l.starts_with("- p") && l.contains(": Orsa"))
                .expect("Orsa is listed");
            let id = line[2..].split(':').next().unwrap().to_owned();
            chat(
                &json!({"assignments": [{"project_id": id, "confidence": 0.95,
                         "reason": "Il progetto è citato in modo esplicito."}],
                         "decision_confidence": 0.9, "new_project": null}),
            )
        }
        "extraction" => {
            // Each part gets the items it quotes.
            let user = message(request, 1);
            let mut items = match script.lock().unwrap().as_ref() {
                Some(script) => script.items.clone(),
                None => extraction_items(),
            };
            for list in items.as_object_mut().unwrap().values_mut() {
                list.as_array_mut()
                    .unwrap()
                    .retain(|i| user.contains(i["evidence"].as_str().unwrap()));
                let hidden = hidden.lock().unwrap();
                list.as_array_mut()
                    .unwrap()
                    .retain(|i| i["text"].as_str().is_none_or(|t| !hidden.contains(&t)));
            }
            chat(&items)
        }
        "filter" => {
            let user = message(request, 1);
            let (_, list) = user.split_once("\nCANDIDATES\n").unwrap();
            let candidates: Value = serde_json::from_str(list).unwrap();
            let keep = |kind: &str| -> Vec<Value> {
                candidates[kind]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|c| {
                        json!({"index": c["index"], "keep": true,
                                    "reason": "Impegno chiaro.", "confidence": 0.9})
                    })
                    .collect()
            };
            chat(&json!({"actions": keep("actions"), "requirements": keep("requirements")}))
        }
        "linking" => chat(&json!({"links": []})),
        "copies" => match answer.lock().unwrap().clone() {
            CopiesAnswer::Groups(answer) => chat(&groups(request, &answer)),
            CopiesAnswer::Fails => Reply::json(500, "{\"error\": \"down\"}"),
            CopiesAnswer::Cut => chat_finished("{\"groups\": [{\"labels\": [\"i1\"", "length"),
            CopiesAnswer::Spending(tokens) => chat_spending("{\"groups\": []}", "stop", tokens),
        },
        other => panic!("unexpected request {other}"),
    }
}

// --- The app ---

struct Events(Receiver<JobEvent>);

impl Events {
    fn sink() -> (Arc<dyn EventSink>, Self) {
        let (tx, rx) = channel();
        let tx = Mutex::new(tx);
        let sink = move |event: JobEvent| {
            let _ = tx.lock().unwrap().send(event);
        };
        (Arc::new(sink), Self(rx))
    }

    /// Waits until a curate job finishes.
    #[track_caller]
    fn curation_done(&self) {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let event = self.0.recv_timeout(left).expect("the curation finishes");
            if event.job.kind == JobKind::Curate && event.progress.is_none() {
                match event.job.state {
                    JobState::Done => return,
                    JobState::Failed => panic!("the curation failed: {:?}", event.job),
                    JobState::Queued if event.job.error_code.is_some() => {
                        panic!("the curation waits: {:?}", event.job)
                    }
                    _ => {}
                }
            }
        }
    }
}

/// A library with the project Orsa, a meeting on it and the fake model, and the reports
/// of the curator's runs.
struct App {
    _dir: TempDir,
    server: MockServer,
    reads: Cell<usize>,
    answer: Arc<Mutex<CopiesAnswer>>,
    /// Items the fake model leaves out of the extraction, by text.
    hidden: Arc<Mutex<Vec<&'static str>>>,
    script: Scripted,
    library: SharedLibrary,
    secrets: Arc<MemorySecrets>,
    reports: Arc<Mutex<Vec<Report>>>,
    meeting: Id,
}

impl App {
    fn new(answer: CopiesAnswer) -> Self {
        let answer = Arc::new(Mutex::new(answer));
        let hidden = Arc::new(Mutex::new(Vec::new()));
        let script: Scripted = Arc::new(Mutex::new(None));
        let server = MockServer::start_with(responder(
            Arc::clone(&answer),
            Arc::clone(&hidden),
            Arc::clone(&script),
        ));
        let (dir, _clock, mut library) = library();
        let secrets = Arc::new(MemorySecrets::new());
        let provider = providers::add_provider(
            &mut library,
            secrets.as_ref(),
            &NewProvider {
                name: "Mock".into(),
                base_url: server.url(),
                needs_key: true,
            },
            Some(&Secret::new(KEY)),
        )
        .unwrap();
        library
            .replace_catalog(
                provider.id,
                &[CatalogEntry {
                    model_id: MODEL.into(),
                    limits: ModelLimits {
                        context_tokens: Some(100_000),
                        max_output_tokens: None,
                    },
                }],
            )
            .unwrap();
        for task in [ModelTask::Summary, ModelTask::Extraction] {
            library.set_task_model(task, provider.id, MODEL).unwrap();
        }
        library
            .apply_change(NewChange::create(
                Actor::User,
                TargetKind::Project,
                json!({"name": "Orsa", "description": "Lancio del nuovo prodotto Orsa."})
                    .as_object()
                    .unwrap()
                    .clone(),
            ))
            .unwrap();
        let meeting = library.create_meeting("it", ManualClock::START).unwrap().id;
        transcribe(&mut library, meeting, &None);
        library
            .set_meeting_status(meeting, MeetingStatus::Ready, Some(60_000))
            .unwrap();
        Self {
            _dir: dir,
            server,
            reads: Cell::new(0),
            answer,
            hidden,
            script,
            library: Arc::new(Mutex::new(library)),
            secrets,
            reports: Arc::new(Mutex::new(Vec::new())),
            meeting,
        }
    }

    /// Reads the meeting (again, after the first time) and waits for the curator.
    fn read(&self) {
        if self.reads.get() > 0 {
            let script = self.script.lock().unwrap().clone();
            transcribe(&mut lock(&self.library), self.meeting, &script);
        }
        self.reads.set(self.reads.get() + 1);
        let curate = Curate::new(self.secrets.clone(), config())
            .with_utc_offset(|_| 60)
            .with_reports({
                let reports = Arc::clone(&self.reports);
                move |report: &Report| reports.lock().unwrap().push(report.clone())
            });
        let handlers: Vec<Arc<dyn JobHandler>> = vec![
            Arc::new(Summarize::new(self.secrets.clone(), config())),
            Arc::new(curate),
        ];
        let (sink, events) = Events::sink();
        let runner = Runner::start(Arc::clone(&self.library), handlers, sink);
        runner.enqueue(JobKind::Summarize, self.meeting).unwrap();
        events.curation_done();
        runner.stop();
    }

    /// Reads `script` from now on: the next read transcribes its lines.
    fn script(&self, script: Script) {
        *self.script.lock().unwrap() = Some(script);
        if self.reads.get() == 0 {
            // The first read does not transcribe again: the meeting is made with the
            // default lines.
            transcribe(
                &mut lock(&self.library),
                self.meeting,
                &self.script.lock().unwrap().clone(),
            );
        }
    }

    /// The quotes of an item.
    fn quotes(&self, id: Id) -> Vec<String> {
        let mut out: Vec<String> = lock(&self.library)
            .items_evidence(&[id])
            .unwrap()
            .remove(&id)
            .unwrap_or_default()
            .into_iter()
            .map(|e| e.quote)
            .collect();
        out.sort();
        out
    }

    fn last_report(&self) -> Report {
        self.reports.lock().unwrap().last().unwrap().clone()
    }

    fn answer(&self, answer: CopiesAnswer) {
        *self.answer.lock().unwrap() = answer;
    }

    /// The text and id of the items of `kind`, sorted by text.
    fn items(&self, kind: ItemKind) -> Vec<(String, Id)> {
        let mut out: Vec<(String, Id)> = lock(&self.library)
            .items(&ItemFilter {
                kind: Some(kind),
                ..ItemFilter::default()
            })
            .unwrap()
            .into_iter()
            .map(|i| (i.item.text, i.item.id))
            .collect();
        out.sort();
        out
    }

    fn texts(&self, kind: ItemKind) -> Vec<String> {
        self.items(kind).into_iter().map(|(text, _)| text).collect()
    }

    fn last_copies(&self) -> Copies {
        self.reports.lock().unwrap().last().unwrap().copies.clone()
    }

    fn copies_requests(&self) -> usize {
        self.server
            .requests()
            .iter()
            .filter(|r| step(r) == "copies")
            .count()
    }
}

fn transcribe(library: &mut Library, id: Id, script: &Option<Script>) {
    let segments: Vec<NewSegment> = lines_of(script)
        .into_iter()
        .enumerate()
        .map(|(i, text)| NewSegment {
            role: Role::Others,
            start_ms: i as i64 * 10_000,
            end_ms: i as i64 * 10_000 + 8_000,
            text,
        })
        .collect();
    library
        .add_transcription(id, "fake-engine", &segments)
        .unwrap();
}

fn sorted(texts: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = texts.iter().map(|t| (*t).to_owned()).collect();
    out.sort();
    out
}

fn folded(same_kind: usize, other_kind: usize) -> Folded {
    Folded {
        same_kind,
        other_kind,
    }
}

const ALL_ACTIONS: [&str; 5] = [A_PLAN, A_PLAN_RECAP, A_BACKUP, A_MARCO, A_LUCA];
const ALL_DECISIONS: [&str; 4] = [D_POSTGRES, D_POSTGRES_AGAIN, D_MAILCHIMP, D_NO_MAILCHIMP];

// --- What the step folds ---

#[test]
fn a_recap_in_other_words_is_folded_into_the_item_said_first() {
    let app = App::new(CopiesAnswer::Groups(vec![vec![A_PLAN, A_PLAN_RECAP]]));
    app.read();
    assert_eq!(app.copies_requests(), 1);
    assert_eq!(
        app.texts(ItemKind::Action),
        sorted(&[A_PLAN, A_BACKUP, A_MARCO, A_LUCA])
    );
    assert_eq!(
        app.last_copies(),
        Copies {
            skipped: None,
            proposed: 1,
            folded: folded(1, 0),
            refused: 0
        }
    );
}

#[test]
fn a_rewording_is_folded() {
    let app = App::new(CopiesAnswer::Groups(vec![vec![
        D_POSTGRES_AGAIN,
        D_POSTGRES,
    ]]));
    app.read();
    assert_eq!(
        app.texts(ItemKind::Decision),
        sorted(&[D_POSTGRES, D_MAILCHIMP, D_NO_MAILCHIMP])
    );
    assert_eq!(app.last_copies().folded, folded(1, 0));
}

#[test]
fn a_requirement_an_action_carries_out_is_folded_into_the_action() {
    let app = App::new(CopiesAnswer::Groups(vec![vec![R_BACKUP, A_BACKUP]]));
    app.read();
    assert!(app.texts(ItemKind::Requirement).is_empty());
    assert_eq!(app.texts(ItemKind::Action), sorted(&ALL_ACTIONS));
    assert_eq!(app.last_copies().folded, folded(0, 1));
}

// --- What the checks refuse ---

#[test]
fn a_reversal_proposed_as_a_copy_is_refused() {
    let app = App::new(CopiesAnswer::Groups(vec![vec![
        D_MAILCHIMP,
        D_NO_MAILCHIMP,
    ]]));
    app.read();
    assert_eq!(app.texts(ItemKind::Decision), sorted(&ALL_DECISIONS));
    assert_eq!(
        app.last_copies(),
        Copies {
            skipped: None,
            proposed: 1,
            folded: folded(0, 0),
            refused: 1
        }
    );
}

#[test]
fn two_owners_proposed_as_a_copy_are_refused() {
    let app = App::new(CopiesAnswer::Groups(vec![vec![A_MARCO, A_LUCA]]));
    app.read();
    assert_eq!(app.items(ItemKind::Action).len(), 5);
    assert_eq!(app.last_copies().refused, 1);
    assert_eq!(app.last_copies().folded, folded(0, 0));
}

#[test]
fn every_group_is_checked_on_its_own() {
    let app = App::new(CopiesAnswer::Groups(vec![
        vec![A_PLAN, A_PLAN_RECAP],
        vec![D_POSTGRES, D_POSTGRES_AGAIN],
        vec![A_BACKUP, R_BACKUP],
        vec![D_MAILCHIMP, D_NO_MAILCHIMP],
        vec![A_MARCO, A_LUCA],
    ]));
    app.read();
    assert_eq!(
        app.texts(ItemKind::Action),
        sorted(&[A_PLAN, A_BACKUP, A_MARCO, A_LUCA])
    );
    assert_eq!(
        app.texts(ItemKind::Decision),
        sorted(&[D_POSTGRES, D_MAILCHIMP, D_NO_MAILCHIMP])
    );
    assert!(app.texts(ItemKind::Requirement).is_empty());
    assert_eq!(
        app.last_copies(),
        Copies {
            skipped: None,
            proposed: 5,
            folded: folded(2, 1),
            refused: 2
        }
    );
}

// --- Later reads ---

#[test]
fn an_item_the_user_edited_is_never_folded_away() {
    // The first read folds nothing: the recap is an item of its own.
    let app = App::new(CopiesAnswer::Groups(Vec::new()));
    app.read();
    assert_eq!(app.texts(ItemKind::Action), sorted(&ALL_ACTIONS));
    let recap = app
        .items(ItemKind::Action)
        .into_iter()
        .find(|(text, _)| text == A_PLAN_RECAP)
        .unwrap()
        .1;
    lock(&app.library)
        .apply_change(NewChange::update(
            Actor::User,
            TargetKind::Item,
            recap,
            json!({"text": "Paola cura il piano, con la stampa"})
                .as_object()
                .unwrap()
                .clone(),
        ))
        .unwrap();

    // The next read proposes it as a copy of the plan: it stays, as the user wrote it.
    app.answer(CopiesAnswer::Groups(vec![vec![A_PLAN, A_PLAN_RECAP]]));
    app.read();
    let actions = app.items(ItemKind::Action);
    assert_eq!(actions.len(), 5, "{actions:#?}");
    assert!(actions.contains(&("Paola cura il piano, con la stampa".to_owned(), recap)));
    assert_eq!(app.last_copies().refused, 1);
    assert_eq!(app.last_copies().folded, folded(0, 0));
    let report = app.reports.lock().unwrap().last().unwrap().clone();
    assert_eq!(report.retracted, 0);
}

#[test]
fn a_second_read_folds_the_same_and_brings_nothing_back() {
    let app = App::new(CopiesAnswer::Groups(vec![
        vec![A_PLAN, A_PLAN_RECAP],
        vec![A_BACKUP, R_BACKUP],
    ]));
    app.read();
    let actions = app.items(ItemKind::Action);
    assert_eq!(actions.len(), 4);
    assert!(app.items(ItemKind::Requirement).is_empty());

    // The same answer: the same items, none new, none taken back.
    app.read();
    assert_eq!(app.items(ItemKind::Action), actions);
    assert!(app.items(ItemKind::Requirement).is_empty());
    let report = app.reports.lock().unwrap().last().unwrap().clone();
    assert_eq!((report.applied, report.retracted), (0, 0), "{report:?}");

    // The model finds no copy this time: the copies come back as the items they went
    // into, found again by their quotes, not as new items.
    app.answer(CopiesAnswer::Groups(Vec::new()));
    app.read();
    assert_eq!(app.items(ItemKind::Action), actions);
    let report = app.reports.lock().unwrap().last().unwrap().clone();
    assert_eq!(report.retracted, 0, "{report:?}");
    assert_eq!(app.copies_requests(), 3);
    // Known limit (ADR 0009): a copy of another kind is found again only among the
    // items of its kind, so the requirement the action carried out comes back as a new
    // item when the model does not propose it again.
    assert_eq!(app.texts(ItemKind::Requirement), [R_BACKUP]);
    assert_eq!(report.applied, 1, "{report:?}");
}

/// A copy grouped on a later read leaves its quote on the item it went into, once: the
/// same reads again add no change, and a read where the model finds no copy finds both
/// items again by their quotes.
#[test]
fn a_copy_grouped_on_a_later_read_leaves_its_quote_once() {
    // The first read misses the recap.
    let app = App::new(CopiesAnswer::Groups(Vec::new()));
    *app.hidden.lock().unwrap() = vec![A_PLAN_RECAP];
    app.read();
    let actions = app.items(ItemKind::Action);
    assert_eq!(actions.len(), 4);
    let plan = actions.iter().find(|(t, _)| t == A_PLAN).unwrap().1;
    let quotes = |app: &App| -> Vec<String> {
        let mut out: Vec<String> = lock(&app.library)
            .items_evidence(&[plan])
            .unwrap()
            .remove(&plan)
            .unwrap_or_default()
            .into_iter()
            .map(|e| e.quote)
            .collect();
        out.sort();
        out
    };
    assert_eq!(quotes(&app).len(), 1, "{:?}", quotes(&app));

    // The next one finds it, as a copy of the plan, found again: the plan takes its quote.
    app.hidden.lock().unwrap().clear();
    app.answer(CopiesAnswer::Groups(vec![vec![A_PLAN, A_PLAN_RECAP]]));
    app.read();
    assert_eq!(app.last_copies().folded, folded(1, 0));
    let with_recap = quotes(&app);
    assert_eq!(with_recap.len(), 2, "{with_recap:?}");
    assert!(
        with_recap
            .iter()
            .any(|q| q.contains("il piano lo cura Paola"))
    );
    let report = app.reports.lock().unwrap().last().unwrap().clone();
    assert_eq!((report.applied, report.retracted), (1, 0), "{report:?}");
    assert_eq!(app.items(ItemKind::Action), actions);

    // The same read again: nothing to add.
    app.read();
    let report = app.reports.lock().unwrap().last().unwrap().clone();
    assert_eq!((report.applied, report.retracted), (0, 0), "{report:?}");
    assert_eq!(quotes(&app), with_recap);

    // No copy this time: the recap is found again by its quote on the plan, not new.
    app.answer(CopiesAnswer::Groups(Vec::new()));
    app.read();
    let report = app.reports.lock().unwrap().last().unwrap().clone();
    assert_eq!((report.applied, report.retracted), (0, 0), "{report:?}");
    assert_eq!(app.items(ItemKind::Action), actions);
}

/// Known limit (#235): an item the user undid, found again, swallows the copies folded
/// into it: they stay undone with it.
#[test]
fn copies_folded_into_an_item_the_user_undid_stay_undone_with_it() {
    let app = App::new(CopiesAnswer::Groups(vec![vec![A_PLAN, A_PLAN_RECAP]]));
    app.read();
    let plan = app
        .items(ItemKind::Action)
        .into_iter()
        .find(|(t, _)| t == A_PLAN)
        .unwrap()
        .1;
    {
        let mut library = lock(&app.library);
        let creation = library.creation(TargetKind::Item, plan).unwrap().unwrap();
        library.undo_change(creation.id).unwrap();
    }
    assert_eq!(
        app.texts(ItemKind::Action),
        sorted(&[A_BACKUP, A_MARCO, A_LUCA])
    );
    app.read();
    assert_eq!(
        app.texts(ItemKind::Action),
        sorted(&[A_BACKUP, A_MARCO, A_LUCA])
    );
    assert_eq!(app.last_copies().folded, folded(1, 0));
}

// --- When the step makes no call, or its call fails ---

#[test]
fn a_failed_copies_call_leaves_the_items_as_the_fold_left_them() {
    let app = App::new(CopiesAnswer::Fails);
    app.read();
    assert!(app.copies_requests() >= 1);
    assert_eq!(app.texts(ItemKind::Action), sorted(&ALL_ACTIONS));
    assert_eq!(app.texts(ItemKind::Decision), sorted(&ALL_DECISIONS));
    let copies = app.last_copies();
    assert!(
        matches!(copies.skipped, Some(Skipped::Failed(_))),
        "{copies:?}"
    );
    assert_eq!(copies.folded, folded(0, 0));
}

#[test]
fn a_cut_copies_reply_leaves_the_items_as_the_fold_left_them() {
    let app = App::new(CopiesAnswer::Cut);
    app.read();
    assert!(app.copies_requests() >= 1);
    assert_eq!(app.texts(ItemKind::Action), sorted(&ALL_ACTIONS));
    let copies = app.last_copies();
    assert!(
        matches!(copies.skipped, Some(Skipped::Failed(_))),
        "{copies:?}"
    );
}

/// A model that spends more output tokens than its reply shows (Haiku spent up to some
/// 6,100 in the run of 6 December 2026, #235) is not cut and asked again, sending the
/// whole request each time: one request, and its reply used.
#[test]
fn a_reply_that_spends_many_output_tokens_is_asked_once() {
    let app = App::new(CopiesAnswer::Spending(6_200));
    app.read();
    assert_eq!(app.copies_requests(), 1);
    let copies = app.last_copies();
    assert_eq!(copies.skipped, None, "{copies:?}");
}

#[test]
fn the_copies_call_is_counted_in_the_usage() {
    let app = App::new(CopiesAnswer::Groups(vec![vec![A_PLAN, A_PLAN_RECAP]]));
    app.read();
    let requests = app.server.requests();
    assert_eq!(app.copies_requests(), 1);
    let usage = lock(&app.library).usage_since(0).unwrap();
    assert_eq!(
        usage.requests,
        requests.len() as u64,
        "every call, the copies one too"
    );
}

// --- Copies' quotes on later reads (#235, third review) ---

const MARCO_LINE: &str = "Marco Bellini segue il cliente.";
const ESTIMATE_FRIDAY: &str = "Mandare il preventivo entro venerdì";
const ESTIMATE_MONDAY: &str = "Mandare il preventivo entro lunedì";
const ESTIMATE_RECAP: &str = "Marco cura il preventivo";

fn marco() -> Value {
    json!({"name": "Marco Bellini", "role": null, "evidence": "Marco Bellini segue",
           "confidence": 0.95})
}

fn marcos(text: &str, due_on: Option<&str>, evidence: &str) -> Value {
    json!({"text": text, "owner": "Marco Bellini", "status": "open", "due_on": due_on,
           "evidence": evidence, "confidence": 0.95, "project": null})
}

fn items_of(people: Value, actions: Value) -> Value {
    json!({"people": people, "decisions": [], "actions": actions, "requirements": [],
           "open_questions": []})
}

/// The estimate, said in `line`, and its recaps: one item each, quoting `recaps`.
fn estimate(
    line: &'static str,
    text: &str,
    due_on: Option<&str>,
    tail: Vec<&'static str>,
    recaps: &[&str],
) -> Script {
    let quote = line.trim_end_matches('.');
    let mut actions = vec![marcos(text, due_on, quote)];
    actions.extend(recaps.iter().map(|q| marcos(ESTIMATE_RECAP, None, q)));
    Script {
        head: vec![MARCO_LINE, line],
        tail,
        items: items_of(json!([marco()]), Value::Array(actions)),
    }
}

/// The estimate due Friday, and its recap folded into it by the copies step: the item
/// carries the recap's short quote.
fn estimate_with_recap(app: &App, recap_quote: &str) -> Id {
    estimate_due_with_recap(app, recap_quote, Some("2026-12-11"))
}

/// [`estimate_with_recap`], due `due_on`.
fn estimate_due_with_recap(app: &App, recap_quote: &str, due_on: Option<&str>) -> Id {
    app.script(estimate(
        "Marco manda il preventivo entro venerdì.",
        ESTIMATE_FRIDAY,
        due_on,
        vec!["Ricapitolando, Marco manda il preventivo al cliente."],
        &[recap_quote],
    ));
    app.answer(CopiesAnswer::Groups(vec![vec![
        ESTIMATE_FRIDAY,
        ESTIMATE_RECAP,
    ]]));
    app.read();
    assert_eq!(app.last_copies().folded, folded(1, 0));
    let actions = app.items(ItemKind::Action);
    assert_eq!(
        app.texts(ItemKind::Action),
        [ESTIMATE_FRIDAY],
        "{actions:?}"
    );
    let id = actions[0].1;
    assert_eq!(app.quotes(id).len(), 2, "{:?}", app.quotes(id));
    id
}

/// A correction of the transcript changes the deadline. The new item's quote holds the
/// short recap quote the old item carries, but something tells them apart: it is not that
/// item (#235, third review). The old item's own sentence is gone, and the recap sentence
/// still said keeps only the copy's quote: the old item is no longer said, so the new one
/// takes its place. Told apart by the deadline and its words, by the words alone (no
/// deadline on either), and by the deadline alone (the new text says no day).
#[test]
fn a_recap_quote_does_not_find_an_item_whose_deadline_was_corrected() {
    let cases = [
        (ESTIMATE_MONDAY, Some("2026-12-11"), Some("2026-12-14")),
        (ESTIMATE_MONDAY, None, None),
        (
            "Mandare il preventivo al cliente",
            Some("2026-12-11"),
            Some("2026-12-14"),
        ),
    ];
    for (text, first, second) in cases {
        let app = App::new(CopiesAnswer::Groups(Vec::new()));
        estimate_due_with_recap(&app, "Marco manda il preventivo", first);
        app.script(estimate(
            "Marco manda il preventivo entro lunedì.",
            text,
            second,
            vec!["Ricapitolando, Marco manda il preventivo al cliente."],
            &[],
        ));
        app.answer(CopiesAnswer::Groups(Vec::new()));
        app.read();
        assert_eq!(app.texts(ItemKind::Action), [text], "{text} due {second:?}");
    }
}

/// The same on the copies step's side: the corrected item is not pinned to the old one by
/// the recap quote the old one carries, so the step folds it into a more detailed copy of
/// it, as it would on a first read.
#[test]
fn a_recap_quote_does_not_pin_an_item_whose_deadline_was_corrected() {
    const DETAILED: &str = "Preparare e inviare il preventivo al cliente entro lunedì";
    let app = App::new(CopiesAnswer::Groups(Vec::new()));
    estimate_with_recap(&app, "Marco manda il preventivo");
    app.script(Script {
        head: vec![MARCO_LINE, "Marco manda il preventivo entro lunedì."],
        tail: vec!["Ricapitolando, il preventivo al cliente parte lunedì."],
        items: items_of(
            json!([marco()]),
            json!([
                marcos(
                    ESTIMATE_MONDAY,
                    Some("2026-12-14"),
                    "Marco manda il preventivo entro lunedì"
                ),
                marcos(
                    DETAILED,
                    Some("2026-12-14"),
                    "il preventivo al cliente parte lunedì"
                )
            ]),
        ),
    });
    app.answer(CopiesAnswer::Groups(vec![vec![ESTIMATE_MONDAY, DETAILED]]));
    app.read();
    assert_eq!(
        app.last_copies().folded,
        folded(1, 0),
        "{:?}",
        app.last_copies()
    );
    assert_eq!(app.texts(ItemKind::Action), [DETAILED]);
}

/// The same recap sentence cut at other bounds on a later read is a quote the item has:
/// no change, read after read.
#[test]
fn a_recap_quote_cut_at_other_bounds_adds_no_change() {
    let app = App::new(CopiesAnswer::Groups(Vec::new()));
    let id = estimate_with_recap(&app, "Ricapitolando, Marco manda il preventivo");
    let quotes = app.quotes(id);
    app.script(estimate(
        "Marco manda il preventivo entro venerdì.",
        ESTIMATE_FRIDAY,
        Some("2026-12-11"),
        vec!["Ricapitolando, Marco manda il preventivo al cliente."],
        &["Marco manda il preventivo al cliente"],
    ));
    for _ in 0..2 {
        app.read();
        let report = app.last_report();
        assert_eq!(app.last_copies().folded, folded(1, 0), "{report:?}");
        assert_eq!((report.applied, report.retracted), (0, 0), "{report:?}");
        assert_eq!(app.quotes(id), quotes);
    }
}

/// A copy said again in another sentence leaves its quote on the item found again, once;
/// never on an item the user edited.
#[test]
fn a_copys_new_quote_is_added_once_and_never_to_an_item_the_user_edited() {
    for edited in [false, true] {
        let app = App::new(CopiesAnswer::Groups(Vec::new()));
        let id = estimate_with_recap(&app, "Marco manda il preventivo al cliente");
        if edited {
            lock(&app.library)
                .apply_change(NewChange::update(
                    Actor::User,
                    TargetKind::Item,
                    id,
                    json!({"text": "Mandare il preventivo firmato entro venerdì"})
                        .as_object()
                        .unwrap()
                        .clone(),
                ))
                .unwrap();
        }
        let quotes = app.quotes(id);
        app.script(estimate(
            "Marco manda il preventivo entro venerdì.",
            ESTIMATE_FRIDAY,
            Some("2026-12-11"),
            vec!["Ripeto, il preventivo lo cura Marco."],
            &["il preventivo lo cura Marco"],
        ));
        for read in 0..2 {
            app.read();
            let report = app.last_report();
            let added = usize::from(!edited);
            assert_eq!(
                report.applied,
                if read == 0 { added } else { 0 },
                "edited {edited}, read {read}: {report:?}"
            );
            assert_eq!(
                app.quotes(id).len(),
                quotes.len() + added,
                "edited {edited}"
            );
        }
    }
}

const DOCS_ALPHA: &str = "Aggiornare la documentazione di Alpha";
const DOCS_BETA: &str = "Aggiornare la documentazione di Beta";
const DOCS_RECAP: &str = "Luca si occupa della documentazione";

/// An item that carries the short quote of a recap ("aggiorno la documentazione") does not
/// swallow an item about another object whose quote holds it.
#[test]
fn a_recap_quote_does_not_swallow_another_objects_item() {
    let luca = json!({"name": "Luca Ferri", "role": null, "evidence": "Luca Ferri segue",
                      "confidence": 0.95});
    let docs = |text: &str, evidence: &str| {
        json!({"text": text, "owner": "Luca Ferri", "status": "open", "due_on": null,
               "evidence": evidence, "confidence": 0.95, "project": null})
    };
    let app = App::new(CopiesAnswer::Groups(vec![vec![DOCS_ALPHA, DOCS_RECAP]]));
    app.script(Script {
        head: vec![
            "Luca Ferri segue i manuali.",
            "Luca: sistemo io la documentazione di Alpha.",
        ],
        tail: vec!["Quindi, aggiorno la documentazione."],
        items: items_of(
            json!([luca.clone()]),
            json!([
                docs(DOCS_ALPHA, "sistemo io la documentazione di Alpha"),
                docs(DOCS_RECAP, "aggiorno la documentazione")
            ]),
        ),
    });
    app.read();
    assert_eq!(app.texts(ItemKind::Action), [DOCS_ALPHA]);

    app.script(Script {
        head: vec![
            "Luca Ferri segue i manuali.",
            "Luca: sistemo io la documentazione di Alpha.",
            "Poi aggiorno la documentazione di Beta.",
        ],
        tail: vec!["Quindi, aggiorno la documentazione."],
        items: items_of(
            json!([luca]),
            json!([
                docs(DOCS_ALPHA, "sistemo io la documentazione di Alpha"),
                docs(DOCS_BETA, "aggiorno la documentazione di Beta"),
                docs(DOCS_RECAP, "Quindi, aggiorno la documentazione")
            ]),
        ),
    });
    app.answer(CopiesAnswer::Groups(vec![vec![DOCS_ALPHA, DOCS_RECAP]]));
    app.read();
    let texts = app.texts(ItemKind::Action);
    assert_eq!(texts, [DOCS_ALPHA, DOCS_BETA], "{texts:?}");
}

// --- A recap read again after a correction (#235, fourth review) ---

/// The deadline is corrected and the recap, still in the transcript, is read again with
/// the quote the old item carries as a copy's. The old item's own sentence is gone: the
/// recap does not keep it alive, nor pin it, so the corrected item takes its place, with
/// the recap folded into it when the model groups them, next to it when not.
#[test]
fn a_recap_read_again_does_not_keep_alive_an_item_whose_deadline_was_corrected() {
    for grouped in [true, false] {
        let app = App::new(CopiesAnswer::Groups(Vec::new()));
        estimate_with_recap(&app, "Marco manda il preventivo");
        app.script(estimate(
            "Marco manda il preventivo entro lunedì.",
            ESTIMATE_MONDAY,
            Some("2026-12-14"),
            vec!["Ricapitolando, Marco manda il preventivo al cliente."],
            &["Marco manda il preventivo"],
        ));
        app.answer(CopiesAnswer::Groups(if grouped {
            vec![vec![ESTIMATE_MONDAY, ESTIMATE_RECAP]]
        } else {
            Vec::new()
        }));
        app.read();
        let texts = app.texts(ItemKind::Action);
        if grouped {
            assert_eq!(
                app.last_copies().folded,
                folded(1, 0),
                "{:?} {:?} {:?}",
                app.last_copies(),
                app.last_report(),
                app.items(ItemKind::Action)
            );
            assert_eq!(texts, [ESTIMATE_MONDAY]);
        } else {
            assert!(texts.contains(&ESTIMATE_MONDAY.to_owned()), "{texts:?}");
            assert!(!texts.contains(&ESTIMATE_FRIDAY.to_owned()), "{texts:?}");
        }
    }
}

/// Nothing corrected: the recap read again, not grouped this time, finds the item by the
/// copy's quote, and nothing is written.
#[test]
fn a_recap_read_again_with_nothing_corrected_finds_the_same_item() {
    let app = App::new(CopiesAnswer::Groups(Vec::new()));
    let id = estimate_with_recap(&app, "Marco manda il preventivo al cliente");
    app.script(estimate(
        "Marco manda il preventivo entro venerdì.",
        ESTIMATE_FRIDAY,
        Some("2026-12-11"),
        vec!["Ricapitolando, Marco manda il preventivo al cliente."],
        &["manda il preventivo al cliente"],
    ));
    app.answer(CopiesAnswer::Groups(Vec::new()));
    app.read();
    let report = app.last_report();
    assert_eq!((report.applied, report.retracted), (0, 0), "{report:?}");
    let actions = app.items(ItemKind::Action);
    assert_eq!(app.texts(ItemKind::Action), [ESTIMATE_FRIDAY]);
    assert_eq!(actions[0].1, id);
}

/// An item about another object that quotes exactly the copy's quote an earlier item
/// carries is not that item: a copy's quote is no key, it goes through the strict check.
#[test]
fn an_exact_copy_quote_does_not_swallow_another_objects_item() {
    let luca = json!({"name": "Luca Ferri", "role": null, "evidence": "Luca Ferri segue",
                      "confidence": 0.95});
    let docs = |text: &str, evidence: &str| {
        json!({"text": text, "owner": "Luca Ferri", "status": "open", "due_on": null,
               "evidence": evidence, "confidence": 0.95, "project": null})
    };
    let app = App::new(CopiesAnswer::Groups(vec![vec![DOCS_ALPHA, DOCS_RECAP]]));
    app.script(Script {
        head: vec![
            "Luca Ferri segue i manuali.",
            "Luca: sistemo io la documentazione di Alpha.",
        ],
        tail: vec!["Quindi, aggiorno la documentazione."],
        items: items_of(
            json!([luca.clone()]),
            json!([
                docs(DOCS_ALPHA, "sistemo io la documentazione di Alpha"),
                docs(DOCS_RECAP, "aggiorno la documentazione")
            ]),
        ),
    });
    app.read();
    assert_eq!(app.texts(ItemKind::Action), [DOCS_ALPHA]);
    app.script(Script {
        head: vec![
            "Luca Ferri segue i manuali.",
            "Luca: sistemo io la documentazione di Alpha.",
            "Poi aggiorno la documentazione, quella di Beta.",
        ],
        tail: vec!["Quindi, aggiorno la documentazione."],
        items: items_of(
            json!([luca]),
            json!([
                docs(DOCS_ALPHA, "sistemo io la documentazione di Alpha"),
                docs(DOCS_BETA, "aggiorno la documentazione"),
            ]),
        ),
    });
    app.answer(CopiesAnswer::Groups(Vec::new()));
    app.read();
    assert_eq!(app.texts(ItemKind::Action), [DOCS_ALPHA, DOCS_BETA]);
}

/// Two candidates of one read are the same earlier item, and each takes a copy said in the
/// same sentence, cut at other bounds: the item takes that sentence once.
#[test]
fn two_candidates_of_one_item_add_a_copys_sentence_once() {
    const SENDS: &str = "Inviare al cliente il preventivo entro venerdì";
    const RECAP_B: &str = "Il preventivo è compito di Marco";
    let app = App::new(CopiesAnswer::Groups(Vec::new()));
    let id = estimate_with_recap(&app, "Marco manda il preventivo al cliente");
    let quotes = app.quotes(id);
    app.script(Script {
        head: vec![MARCO_LINE, "Marco manda il preventivo entro venerdì."],
        tail: vec!["Ripeto, il preventivo lo cura Marco."],
        items: items_of(
            json!([marco()]),
            json!([
                marcos(
                    ESTIMATE_FRIDAY,
                    Some("2026-12-11"),
                    "Marco manda il preventivo entro venerdì"
                ),
                marcos(
                    SENDS,
                    Some("2026-12-11"),
                    "Marco manda il preventivo entro venerdì"
                ),
                marcos(ESTIMATE_RECAP, None, "il preventivo lo cura Marco"),
                marcos(RECAP_B, None, "Ripeto, il preventivo lo cura Marco")
            ]),
        ),
    });
    app.answer(CopiesAnswer::Groups(vec![
        vec![ESTIMATE_FRIDAY, ESTIMATE_RECAP],
        vec![SENDS, RECAP_B],
    ]));
    app.read();
    assert_eq!(
        app.texts(ItemKind::Action),
        [ESTIMATE_FRIDAY],
        "{:?}",
        app.last_copies()
    );
    assert_eq!(
        app.quotes(id).len(),
        quotes.len() + 1,
        "{:?}",
        app.quotes(id)
    );
}

/// An item that carries a copy's quote, whose own sentence lost a word in a
/// retranscription, quoted shorter by the model: no copy's quote holds the new quote, so it
/// is no recap, and the item is found again as before #235.
#[test]
fn a_shorter_quote_of_a_retranscribed_sentence_finds_an_item_with_copies() {
    let app = App::new(CopiesAnswer::Groups(Vec::new()));
    let id = estimate_with_recap(&app, "Marco manda il preventivo");
    app.script(Script {
        head: vec![MARCO_LINE, "Marco manda poi il preventivo entro venerdì."],
        tail: vec!["Ricapitolando, Marco manda il preventivo al cliente."],
        items: items_of(
            json!([marco()]),
            json!([marcos(
                "Inviare il preventivo entro venerdì",
                Some("2026-12-11"),
                "il preventivo entro venerdì"
            )]),
        ),
    });
    app.answer(CopiesAnswer::Groups(Vec::new()));
    app.read();
    let report = app.last_report();
    assert_eq!((report.applied, report.reworded), (0, 0), "{report:?}");
    let actions = app.items(ItemKind::Action);
    assert_eq!(app.texts(ItemKind::Action), [ESTIMATE_FRIDAY]);
    assert_eq!(actions[0].1, id);
}

/// While the item's own sentence is still said, a quote it holds finds it as before #235,
/// even one a copy's quote holds too and that the strict check would refuse (another
/// deadline): the "still said" exception is only for a sentence that is gone.
#[test]
fn a_quote_held_by_a_sentence_still_said_finds_the_item_as_before() {
    let app = App::new(CopiesAnswer::Groups(Vec::new()));
    let id = estimate_with_recap(&app, "Marco manda il preventivo");
    app.script(Script {
        head: vec![MARCO_LINE, "Marco manda il preventivo entro venerdì."],
        tail: vec!["Ricapitolando, Marco manda il preventivo al cliente."],
        items: items_of(
            json!([marco()]),
            json!([
                marcos(
                    ESTIMATE_FRIDAY,
                    Some("2026-12-11"),
                    "Marco manda il preventivo entro venerdì"
                ),
                marcos(
                    ESTIMATE_RECAP,
                    Some("2026-12-14"),
                    "Marco manda il preventivo"
                )
            ]),
        ),
    });
    app.answer(CopiesAnswer::Groups(Vec::new()));
    app.read();
    let actions = app.items(ItemKind::Action);
    assert_eq!(
        app.texts(ItemKind::Action),
        [ESTIMATE_FRIDAY],
        "{:?}",
        app.last_report()
    );
    assert_eq!(actions[0].1, id);
}
