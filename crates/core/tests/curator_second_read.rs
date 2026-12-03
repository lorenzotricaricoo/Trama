//! A source read a second time (an edited note, a meeting transcribed again, the pass
//! after the backlog) against what the user answered after the first read: a refused
//! change stays refused, an ambiguous name does not make a new person on every read, and
//! a question answered about one source does not silence it for another. Synthetic
//! meetings against a fake provider on localhost; no real provider is called.

mod common;

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::http::{MockServer, Recorded, Reply};
use common::{DAY, MINUTE, ManualClock, library};
use serde_json::{Value, json};
use tempfile::TempDir;
use trama_core::curator::{Curate, Report};
use trama_core::jobs::{EventSink, JobEvent, JobHandler, Runner, SharedLibrary, lock};
use trama_core::providers::{self, ClientConfig, MemorySecrets, RetryPolicy, Secret};
use trama_core::storage::*;
use trama_core::summary::Summarize;

const KEY: &str = "sk-test-curator-second-read-0123";
/// Not calibrated: the review threshold is 0.9.
const MODEL: &str = "cheap-model";
/// Below the threshold: a doubt.
const UNSURE: f64 = 0.85;
/// Above it: applied on its own.
const SURE: f64 = 0.95;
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

/// Events from a runner, and a way to wait for a curation to finish.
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

    #[track_caller]
    fn curation_settles(&self) -> Job {
        let deadline = Instant::now() + PATIENCE;
        let mut seen = Vec::new();
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let Ok(event) = self.0.recv_timeout(left) else {
                panic!("event not received; seen: {seen:#?}");
            };
            let done = event.job.kind == JobKind::Curate
                && event.progress.is_none()
                && match event.job.state {
                    JobState::Done | JobState::Failed => true,
                    JobState::Queued => event.job.error_code.is_some(),
                    _ => false,
                };
            if done {
                return event.job;
            }
            seen.push(event);
        }
    }
}

/// A library whose summary and extraction tasks use `MODEL` on the mock server, and a
/// runner on it.
struct Setup {
    _dir: TempDir,
    clock: ManualClock,
    library: SharedLibrary,
    runner: Runner,
    events: Events,
    /// The report of each curation that ended done, in order.
    reports: Arc<Mutex<Vec<Report>>>,
}

impl Setup {
    fn new(server: &MockServer) -> Self {
        let (dir, clock, mut library) = library();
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
        let library = Arc::new(Mutex::new(library));
        let reports = Arc::new(Mutex::new(Vec::new()));
        let curate = Curate::new(secrets.clone(), config())
            .with_utc_offset(|_| 60)
            .with_reports({
                let reports = Arc::clone(&reports);
                move |report: &Report| reports.lock().unwrap().push(report.clone())
            });
        let handlers: Vec<Arc<dyn JobHandler>> = vec![
            Arc::new(Summarize::new(secrets, config())),
            Arc::new(curate),
        ];
        let (sink, events) = Events::sink();
        let runner = Runner::start(Arc::clone(&library), handlers, sink);
        Self {
            _dir: dir,
            clock,
            library,
            runner,
            events,
            reports,
        }
    }

    /// The report of the last curation that ended done.
    fn last_report(&self) -> Report {
        self.reports.lock().unwrap().last().cloned().unwrap()
    }

    fn lib(&self) -> std::sync::MutexGuard<'_, Library> {
        lock(&self.library)
    }

    /// Transcribes the meeting (again) with these lines and waits for its curation.
    #[track_caller]
    fn read(&self, meeting: Id, lines: &[&str]) {
        transcribe(&mut self.lib(), meeting, lines);
        self.runner.enqueue(JobKind::Summarize, meeting).unwrap();
        assert_eq!(self.events.curation_settles().state, JobState::Done);
    }

    /// Curates a note, once nobody has edited it for ten minutes.
    #[track_caller]
    fn read_note(&self, note: Id) {
        self.clock.advance(10 * MINUTE);
        trama_core::curator::job::enqueue(&self.runner, note).unwrap();
        assert_eq!(self.events.curation_settles().state, JobState::Done);
    }
}

fn fields(value: Value) -> Fields {
    value.as_object().unwrap().clone()
}

fn create(library: &mut Library, kind: TargetKind, value: Value) -> Id {
    library
        .apply_change(NewChange::create(Actor::User, kind, fields(value)))
        .unwrap()
        .applied()
        .unwrap()
        .target_id
}

fn transcribe(library: &mut Library, id: Id, lines: &[&str]) {
    let segments: Vec<NewSegment> = lines
        .iter()
        .enumerate()
        .map(|(i, text)| NewSegment {
            role: Role::Others,
            start_ms: i as i64 * 10_000,
            end_ms: i as i64 * 10_000 + 8_000,
            text: (*text).into(),
        })
        .collect();
    library
        .add_transcription(id, "fake-engine", &segments)
        .unwrap();
}

fn chat(content: &Value) -> Reply {
    Reply::json(
        200,
        json!({
            "model": "m",
            "choices": [{"message": {"content": content.to_string()}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 400, "completion_tokens": 80}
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

fn user(request: &Recorded) -> String {
    request.json()["messages"][1]["content"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn system(request: &Recorded) -> String {
    request.json()["messages"][0]["content"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn summary() -> Reply {
    chat(&json!({
        "title": "Riunione",
        "summary": "Il team fa il punto sul lavoro della settimana e sulle prossime scadenze.",
        "key_points": [{"text": "Punto della situazione.", "time": "00:00:01"}]
    }))
}

/// The filter keeps every candidate.
fn keep_all(request: &Recorded) -> Reply {
    let user = user(request);
    let (_, list) = user.split_once("\nCANDIDATES\n").unwrap();
    let candidates: Value = serde_json::from_str(list).unwrap();
    let verdicts = |kind: &str| -> Vec<Value> {
        candidates[kind]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| json!({"index": c["index"], "keep": true, "reason": "Impegno chiaro con un responsabile.", "confidence": 0.9}))
            .collect()
    };
    chat(&json!({"actions": verdicts("actions"), "requirements": verdicts("requirements")}))
}

/// The id the assignment prompt gives the project called `name` (`p1`…).
fn prompt_id(request: &Recorded, name: &str) -> String {
    let system = system(request);
    let line = system
        .lines()
        .find(|l| l.starts_with("- p") && l.contains(&format!(": {name}")))
        .unwrap_or_else(|| panic!("{name} is not listed:\n{system}"));
    line[2..].split(':').next().unwrap().to_owned()
}

fn assignment(projects: &[(String, f64)]) -> Reply {
    let rows: Vec<Value> = projects
        .iter()
        .map(|(id, confidence)| json!({"project_id": id, "confidence": confidence, "reason": "Il progetto è citato in modo esplicito."}))
        .collect();
    chat(&json!({"assignments": rows, "decision_confidence": 0.9, "new_project": null}))
}

fn extraction(people: Value, actions: Value) -> Reply {
    extraction_with_decisions(people, json!([]), actions)
}

fn extraction_with_decisions(people: Value, decisions: Value, actions: Value) -> Reply {
    chat(&json!({
        "people": people,
        "decisions": decisions,
        "actions": actions,
        "requirements": [],
        "open_questions": []
    }))
}

fn person(name: &str, evidence: &str) -> Value {
    json!({"name": name, "role": null, "evidence": evidence, "confidence": 0.95})
}

fn person_with_role(name: &str, role: &str, evidence: &str) -> Value {
    json!({"name": name, "role": role, "evidence": evidence, "confidence": 0.95})
}

fn decision(text: &str, evidence: &str, confidence: f64) -> Value {
    json!({"text": text, "date": null, "reason": null, "supersedes": null, "evidence": evidence,
           "confidence": confidence, "project": null})
}

fn action(text: &str, owner: &str, status: &str, evidence: &str, confidence: f64) -> Value {
    json!({"text": text, "owner": owner, "status": status, "due_on": null, "evidence": evidence,
           "confidence": confidence, "project": null})
}

/// The JSON list after a heading of the linking request.
fn linking_list(request: &Recorded, heading: &str) -> Value {
    let user = user(request);
    let start = user.find(heading).unwrap() + heading.len();
    let rest = &user[start..];
    let rest = rest.split_once('\n').unwrap().1;
    let end = rest.find("\n\n").unwrap_or(rest.len());
    serde_json::from_str(&rest[..end]).unwrap()
}

fn id_of(list: &Value, text: &str) -> String {
    list.as_array()
        .unwrap()
        .iter()
        .find(|i| i["text"].as_str().unwrap().contains(text))
        .unwrap_or_else(|| panic!("{text} not in {list}"))["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// The id of the item whose text is exactly `text`.
fn id_exact(list: &Value, text: &str) -> String {
    list.as_array()
        .unwrap()
        .iter()
        .find(|i| i["text"].as_str() == Some(text))
        .unwrap_or_else(|| panic!("{text} not in {list}"))["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn links(rows: &[(&str, &str, &str, f64)]) -> Reply {
    let links: Vec<Value> = rows
        .iter()
        .map(|(new, known, relation, confidence)| json!({"new_id": new, "known_id": known, "relation": relation,
                                                          "confidence": confidence, "reason": "È la stessa attività."}))
        .collect();
    chat(&json!({"links": links}))
}

/// The confidence the fake model gives: unsure until `sure` is set.
fn confidence(sure: &AtomicBool) -> f64 {
    if sure.load(Ordering::SeqCst) {
        SURE
    } else {
        UNSURE
    }
}

/// An open doubt about creating an item with this text.
fn item_doubt<'a>(doubts: &'a [Doubt], text: &str) -> &'a Doubt {
    doubts
        .iter()
        .find(|d| {
            d.kind == DoubtKind::Item
                && d.question.options[0].changes[0].after["text"].as_str() == Some(text)
        })
        .unwrap_or_else(|| panic!("no doubt about {text}: {doubts:#?}"))
}

fn actions_with_text(library: &Library, text: &str) -> Vec<Item> {
    library
        .items(&ItemFilter {
            kind: Some(ItemKind::Action),
            ..ItemFilter::default()
        })
        .unwrap()
        .into_iter()
        .map(|i| i.item)
        .filter(|i| i.text == text)
        .collect()
}

fn project(library: &mut Library, name: &str) -> Id {
    create(
        library,
        TargetKind::Project,
        json!({"name": name, "description": "Lancio del nuovo prodotto."}),
    )
}

fn meetings(library: &mut Library, count: i64) -> Vec<Id> {
    (0..count)
        .map(|week| {
            library
                .create_meeting("it", ManualClock::START + week * 7 * DAY)
                .unwrap()
                .id
        })
        .collect()
}

const FAIR: &str = "Per Orsa prenoto io lo stand alla fiera e stampo io i volantini.";
/// The same meeting transcribed again, one word lost: not the user's edit.
const FAIR_RETRANSCRIBED: &str = "Per Orsa prenoto lo stand alla fiera e stampo io i volantini.";
const STAND: &str = "Prenotare lo stand alla fiera";
const STAND_REWORDED: &str = "Prenotare lo stand per la fiera";
const FLYERS: &str = "Stampare i volantini per la fiera";
const FLYERS_REWORDED: &str = "Stampare i volantini della fiera";

/// X-02: the doubts of the first read (as 0.2.2 asked them) are answered; the second read
/// is sure of the same changes, in other words. What the user refused stays refused; what
/// they accepted is found again. A meeting transcribed again with other words is not the
/// user's edit: the same change stays refused, and one that may be it is left out, never
/// applied on its own nor asked (ADR 0010).
#[test]
fn a_change_refused_on_a_doubt_is_not_applied_on_its_own_by_a_later_read() {
    let round = Arc::new(AtomicU32::new(0));
    let server = MockServer::start_with({
        let round = Arc::clone(&round);
        move |request: &Recorded| {
            let round = round.load(Ordering::SeqCst);
            let confidence = if round == 0 { UNSURE } else { SURE };
            let (stand, said, flyers) = match round {
                0 => (STAND, "prenoto io lo stand", FLYERS),
                1 => (STAND_REWORDED, "prenoto io lo stand", FLYERS_REWORDED),
                2 => (STAND, "prenoto lo stand", FLYERS),
                _ => (STAND_REWORDED, "prenoto lo stand", FLYERS),
            };
            match step(request).as_str() {
                "meeting_summary" => summary(),
                "assignment" => assignment(&[(prompt_id(request, "Orsa"), confidence)]),
                "extraction" => extraction(
                    json!([]),
                    json!([
                        action(stand, "Io", "open", said, confidence),
                        action(flyers, "Io", "open", "stampo io i volantini", confidence),
                    ]),
                ),
                "filter" => keep_all(request),
                "linking" => links(&[]),
                other => panic!("unexpected request {other}"),
            }
        }
    });
    let setup = Setup::new(&server);
    let (orsa, id) = {
        let mut library = setup.lib();
        (project(&mut library, "Orsa"), meetings(&mut library, 1)[0])
    };
    setup.read(id, &[FAIR]);
    {
        let doubts = asked_in_0_2_2(&setup, id);
        let mut library = setup.lib();
        assert_eq!(doubts.len(), 3, "{doubts:#?}");
        let assign = doubts
            .iter()
            .find(|d| d.kind == DoubtKind::Assignment)
            .unwrap()
            .id;
        let stand = item_doubt(&doubts, STAND).id;
        let flyers = item_doubt(&doubts, FLYERS).id;
        library
            .answer_doubt(assign, DoubtAnswer::choose("no"))
            .unwrap();
        library
            .answer_doubt(stand, DoubtAnswer::choose("no"))
            .unwrap();
        library
            .answer_doubt(flyers, DoubtAnswer::choose("yes"))
            .unwrap();
        assert_eq!(actions_with_text(&library, FLYERS).len(), 1);
    }
    let stands = |library: &Library| -> Vec<Item> {
        library
            .items(&ItemFilter::default())
            .unwrap()
            .into_iter()
            .map(|i| i.item)
            .filter(|i| i.text.contains("stand"))
            .collect()
    };
    let assigned = |library: &Library| {
        library
            .assignments(id)
            .unwrap()
            .iter()
            .any(|a| a.project_id == orsa)
    };

    // Read again, now sure of everything, and the model words it differently.
    round.store(1, Ordering::SeqCst);
    setup.read(id, &[FAIR]);
    {
        let library = setup.lib();
        assert!(
            !assigned(&library),
            "the meeting was assigned to the project the user refused"
        );
        assert!(
            stands(&library).is_empty(),
            "the action the user refused was created: {:#?}",
            stands(&library)
        );
        // The accepted one is the same item, found again.
        assert_eq!(actions_with_text(&library, FLYERS).len(), 1);
        assert!(library.open_doubts().unwrap().is_empty());
    }

    // Transcribed again, one word lost: the refused quote is gone word for word, but the
    // same action is still refused.
    round.store(2, Ordering::SeqCst);
    setup.read(id, &[FAIR_RETRANSCRIBED]);
    {
        let library = setup.lib();
        assert!(stands(&library).is_empty(), "{:#?}", stands(&library));
        assert!(!assigned(&library));
        assert!(library.open_doubts().unwrap().is_empty());
    }

    // In other words too: it may be what the user refused, so it is left out.
    round.store(3, Ordering::SeqCst);
    setup.read(id, &[FAIR_RETRANSCRIBED]);
    setup.runner.stop();
    let library = setup.lib();
    assert!(stands(&library).is_empty(), "{:#?}", stands(&library));
    assert!(!assigned(&library));
    let doubts = library.open_doubts().unwrap();
    assert!(doubts.is_empty(), "{doubts:#?}");
    assert_eq!(actions_with_text(&library, FLYERS).len(), 1);
}

/// N1, S2: the user edits a note and takes out the words of what they refused; the note
/// says it anew, sure of it. The edit may be a fixed typo that says the same: it is
/// not made on its own. 0.2.2 asked once more; the curator now leaves it out (ADR 0010).
#[test]
fn a_refusal_whose_words_the_user_edited_in_a_note_is_asked_again() {
    let edited = Arc::new(AtomicBool::new(false));
    let server = MockServer::start_with({
        let edited = Arc::clone(&edited);
        move |request: &Recorded| {
            let (said, confidence) = if edited.load(Ordering::SeqCst) {
                ("lo stand alla fiera lo prenoto io domani", SURE)
            } else {
                ("prenoto io lo stand", UNSURE)
            };
            match step(request).as_str() {
                "assignment" => assignment(&[]),
                "extraction" => extraction(
                    json!([]),
                    json!([action(STAND, "Io", "open", said, confidence)]),
                ),
                "filter" => keep_all(request),
                "linking" => links(&[]),
                other => panic!("unexpected request {other}"),
            }
        }
    });
    let setup = Setup::new(&server);
    let note = setup
        .lib()
        .import_note(
            "Fiera",
            "Per la fiera prenoto io lo stand.",
            ManualClock::START,
        )
        .unwrap()
        .unwrap()
        .id;
    setup.read_note(note);
    {
        let doubts = asked_in_0_2_2(&setup, note);
        let mut library = setup.lib();
        let stand = item_doubt(&doubts, STAND).id;
        library
            .answer_doubt(stand, DoubtAnswer::choose("no"))
            .unwrap();
        library
            .save_note(
                note,
                "Per la fiera: lo stand alla fiera lo prenoto io domani.",
            )
            .unwrap();
    }
    edited.store(true, Ordering::SeqCst);
    setup.read_note(note);
    {
        let library = setup.lib();
        assert!(
            actions_with_text(&library, STAND).is_empty(),
            "applied on its own"
        );
        let doubts = library.open_doubts().unwrap();
        assert!(doubts.is_empty(), "{doubts:#?}");
    }
    // Read once more, the same.
    setup.read_note(note);
    setup.runner.stop();
    let library = setup.lib();
    assert!(actions_with_text(&library, STAND).is_empty());
    assert!(library.open_doubts().unwrap().is_empty());
}

const DEMO_SENTENCE: &str = "La demo la prepara Paolo, anzi no, la prepara Giulia.";
const DEMO: &str = "Preparare la demo";

/// S1: "no" to "Preparare la demo" for Paolo; a later read, sure of it, says the same
/// action from the same quote for Giulia. The question is the same, the owner is not: it
/// may be another action, or the one refused. 0.2.2 asked; the curator now leaves it
/// out rather than make what the user may have refused (ADR 0010).
#[test]
fn the_same_action_refused_for_another_owner_is_left_out() {
    let second_read = Arc::new(AtomicBool::new(false));
    let server = MockServer::start_with({
        let second_read = Arc::clone(&second_read);
        move |request: &Recorded| {
            let (owner, confidence) = if second_read.load(Ordering::SeqCst) {
                ("Giulia", SURE)
            } else {
                ("Paolo", UNSURE)
            };
            match step(request).as_str() {
                "meeting_summary" => summary(),
                "assignment" => assignment(&[]),
                "extraction" => extraction(
                    json!([]),
                    json!([action(
                        DEMO,
                        owner,
                        "open",
                        "La demo la prepara",
                        confidence
                    )]),
                ),
                "filter" => keep_all(request),
                "linking" => links(&[]),
                other => panic!("unexpected request {other}"),
            }
        }
    });
    let setup = Setup::new(&server);
    let id = meetings(&mut setup.lib(), 1)[0];
    setup.read(id, &[DEMO_SENTENCE]);
    {
        let doubts = asked_in_0_2_2(&setup, id);
        let mut library = setup.lib();
        let paolo = item_doubt(&doubts, DEMO).id;
        library
            .answer_doubt(paolo, DoubtAnswer::choose("no"))
            .unwrap();
    }
    second_read.store(true, Ordering::SeqCst);
    setup.read(id, &[DEMO_SENTENCE]);
    setup.runner.stop();
    assert_eq!(setup.last_report().refused, 1);
    let library = setup.lib();
    assert!(
        actions_with_text(&library, DEMO).is_empty(),
        "applied on its own"
    );
    assert!(library.open_doubts().unwrap().is_empty());
}

const REPORT_SENTENCE: &str = "Il report settimanale lo manda Anna, anzi no, lo manda Luca.";

/// N5: the same sentence read again gives an action close to the refused one but with
/// another owner: it may be another action, or the one refused. 0.2.2 asked; the curator
/// now leaves it out (ADR 0010).
#[test]
fn a_close_action_with_another_owner_is_left_out() {
    let second_read = Arc::new(AtomicBool::new(false));
    let server = MockServer::start_with({
        let second_read = Arc::clone(&second_read);
        move |request: &Recorded| {
            let (text, owner, confidence) = if second_read.load(Ordering::SeqCst) {
                ("Mandare il report settimanale a Luca", "Luca", SURE)
            } else {
                ("Mandare il report settimanale ad Anna", "Anna", UNSURE)
            };
            match step(request).as_str() {
                "meeting_summary" => summary(),
                "assignment" => assignment(&[]),
                "extraction" => extraction(
                    json!([]),
                    json!([action(
                        text,
                        owner,
                        "open",
                        "Il report settimanale lo manda",
                        confidence
                    )]),
                ),
                "filter" => keep_all(request),
                "linking" => links(&[]),
                other => panic!("unexpected request {other}"),
            }
        }
    });
    let setup = Setup::new(&server);
    let id = meetings(&mut setup.lib(), 1)[0];
    setup.read(id, &[REPORT_SENTENCE]);
    {
        let doubts = asked_in_0_2_2(&setup, id);
        assert_eq!(doubts.len(), 1, "{doubts:#?}");
        let mut library = setup.lib();
        let anna = item_doubt(&doubts, "Mandare il report settimanale ad Anna").id;
        library
            .answer_doubt(anna, DoubtAnswer::choose("no"))
            .unwrap();
    }
    second_read.store(true, Ordering::SeqCst);
    setup.read(id, &[REPORT_SENTENCE]);
    setup.runner.stop();
    let library = setup.lib();
    assert!(
        actions_with_text(&library, "Mandare il report settimanale a Luca").is_empty(),
        "applied on its own"
    );
    assert!(library.open_doubts().unwrap().is_empty());
}

const PLAN: &str = "Sono Paola Neri, preparo io il piano di comunicazione di Orsa entro venerdì.";
const PLAN_TEXT: &str = "Preparare il piano di comunicazione di Orsa";

/// The first meeting of the plan: Paola opens the action, sure of it.
fn plan_opened(request: &Recorded) -> Option<Reply> {
    if !user(request).contains("preparo io il piano") {
        return None;
    }
    Some(match step(request).as_str() {
        "meeting_summary" => summary(),
        "assignment" => assignment(&[(prompt_id(request, "Orsa"), SURE)]),
        "extraction" => extraction(
            json!([person("Paola Neri", "Sono Paola Neri")]),
            json!([action(
                PLAN_TEXT,
                "Paola Neri",
                "open",
                "preparo io il piano di comunicazione di Orsa entro venerdì",
                SURE
            )]),
        ),
        "filter" => keep_all(request),
        "linking" => links(&[]),
        other => panic!("unexpected request {other}"),
    })
}

const PLAN_DONE: &str = "Paola: il piano di comunicazione di Orsa è pronto, l'ho mandato ieri.";

/// X-02 for a closing: "no" to closing a known action (asked by 0.2.2; ADR 0010 makes no
/// link below the threshold), then a second read sure of it.
#[test]
fn a_closing_refused_on_a_doubt_is_not_applied_on_its_own_by_a_later_read() {
    let sure = Arc::new(AtomicBool::new(false));
    let server = MockServer::start_with({
        let sure = Arc::clone(&sure);
        move |request: &Recorded| {
            if let Some(reply) = plan_opened(request) {
                return reply;
            }
            let text = if sure.load(Ordering::SeqCst) {
                "Il piano di comunicazione di Orsa è stato spedito"
            } else {
                "Il piano di comunicazione di Orsa è stato inviato"
            };
            match step(request).as_str() {
                "meeting_summary" => summary(),
                "assignment" => assignment(&[(prompt_id(request, "Orsa"), SURE)]),
                "extraction" => extraction(
                    json!([person("Paola", "Paola")]),
                    json!([action(
                        text,
                        "Paola",
                        "closed",
                        "il piano di comunicazione di Orsa è pronto",
                        SURE
                    )]),
                ),
                "filter" => keep_all(request),
                "linking" => {
                    let known = linking_list(request, "KNOWN ITEMS");
                    let new = linking_list(request, "NEW ITEMS");
                    let plan = id_exact(&known, PLAN_TEXT);
                    let sent = id_exact(&new, text);
                    links(&[(&sent, &plan, "closes", confidence(&sure))])
                }
                other => panic!("unexpected request {other}"),
            }
        }
    });
    let setup = Setup::new(&server);
    let ids = {
        let mut library = setup.lib();
        project(&mut library, "Orsa");
        meetings(&mut library, 2)
    };
    setup.read(ids[0], &[PLAN]);
    setup.read(ids[1], &[PLAN_DONE]);
    let plan = {
        let plan = actions_with_text(&setup.lib(), PLAN_TEXT).pop().unwrap();
        assert_eq!(plan.state, ItemState::Open);
        assert!(setup.lib().open_doubts().unwrap().is_empty());
        let doubt = link_asked_in_0_2_2(
            &setup,
            ids[1],
            "Il piano di comunicazione di Orsa è stato inviato",
            DoubtKind::CloseAction,
            |quote, _| {
                NewChange::close(Actor::User, plan.id, ItemState::Done)
                    .with_evidence(vec![as_role(quote, EvidenceRole::Closed)])
            },
        );
        setup
            .lib()
            .answer_doubt(doubt.id, DoubtAnswer::choose("no"))
            .unwrap();
        plan.id
    };

    // Read again, now sure the plan was sent, in other words.
    sure.store(true, Ordering::SeqCst);
    setup.read(ids[1], &[PLAN_DONE]);
    setup.runner.stop();

    let library = setup.lib();
    assert_eq!(
        library.item(plan).unwrap().item.state,
        ItemState::Open,
        "the action the user said was not done was closed"
    );
    assert!(library.open_doubts().unwrap().is_empty());
}

const PLAN_WIDER: &str = "Paola: il piano di comunicazione di Orsa va esteso anche alla stampa.";
const PLAN_PRINT: &str = "Preparare il piano di comunicazione di Orsa anche per la stampa";
const PLAN_PRINT_REWORDED: &str = "Preparare il piano di comunicazione di Orsa con la stampa";

/// X-02 for an update of a known action: "no" to the update, then a second read sure
/// of it, in other words.
#[test]
fn an_update_refused_on_a_doubt_is_not_applied_on_its_own_by_a_later_read() {
    let sure = Arc::new(AtomicBool::new(false));
    let server = MockServer::start_with({
        let sure = Arc::clone(&sure);
        move |request: &Recorded| {
            if let Some(reply) = plan_opened(request) {
                return reply;
            }
            let text = if sure.load(Ordering::SeqCst) {
                PLAN_PRINT_REWORDED
            } else {
                PLAN_PRINT
            };
            match step(request).as_str() {
                "meeting_summary" => summary(),
                "assignment" => assignment(&[(prompt_id(request, "Orsa"), SURE)]),
                "extraction" => extraction(
                    json!([person("Paola", "Paola")]),
                    json!([action(
                        text,
                        "Paola",
                        "open",
                        "il piano di comunicazione di Orsa va esteso anche alla stampa",
                        SURE
                    )]),
                ),
                "filter" => keep_all(request),
                "linking" => {
                    let known = linking_list(request, "KNOWN ITEMS");
                    let new = linking_list(request, "NEW ITEMS");
                    let plan = id_exact(&known, PLAN_TEXT);
                    let wider = id_exact(&new, text);
                    links(&[(&wider, &plan, "updates", confidence(&sure))])
                }
                other => panic!("unexpected request {other}"),
            }
        }
    });
    let setup = Setup::new(&server);
    let ids = {
        let mut library = setup.lib();
        project(&mut library, "Orsa");
        meetings(&mut library, 2)
    };
    setup.read(ids[0], &[PLAN]);
    setup.read(ids[1], &[PLAN_WIDER]);
    let plan = {
        let plan = actions_with_text(&setup.lib(), PLAN_TEXT).pop().unwrap();
        assert!(setup.lib().open_doubts().unwrap().is_empty());
        let doubt = update_asked_in_0_2_2(&setup, ids[1], &plan, PLAN_PRINT);
        setup
            .lib()
            .answer_doubt(doubt.id, DoubtAnswer::choose("no"))
            .unwrap();
        plan.id
    };

    sure.store(true, Ordering::SeqCst);
    setup.read(ids[1], &[PLAN_WIDER]);
    setup.runner.stop();

    let library = setup.lib();
    assert_eq!(
        library.item(plan).unwrap().item.text,
        PLAN_TEXT,
        "the update the user refused was applied"
    );
    assert!(library.open_doubts().unwrap().is_empty());
}

const STAND_B: &str = "Per la fiera mi occupo io di prenotare lo stand nel padiglione B.";
const STAND_B_TEXT: &str = "Prenotare lo stand alla fiera nel padiglione B";
const STAND_B_REWORDED: &str = "Prenotare lo stand alla fiera, padiglione B";

const PLAN_FOR_MARIO: &str = "Mario Bianchi: il piano di comunicazione lo prepara Mario, per Orsa.";
const PLAN_REWORDED: &str = "Preparare il piano di comunicazione per Orsa";

/// The meeting that opens Paola's plan, `unsure` of it or not, read again transcribed as
/// [`PLAN_FOR_MARIO`]: the plan's quote is gone, and the model says it in other words, for
/// Mario, at the confidence `again`.
fn plan_reworded(unsure: bool, again: f64) -> impl Fn(&Recorded) -> Reply + Send + 'static {
    move |request: &Recorded| {
        let (people, action) = if user(request).contains("preparo io il piano") {
            let confidence = if unsure { UNSURE } else { SURE };
            (
                json!([person("Paola Neri", "Sono Paola Neri")]),
                action(
                    PLAN_TEXT,
                    "Paola Neri",
                    "open",
                    "preparo io il piano di comunicazione di Orsa entro venerdì",
                    confidence,
                ),
            )
        } else {
            (
                json!([person("Mario Bianchi", "Mario Bianchi")]),
                action(
                    PLAN_REWORDED,
                    "Mario Bianchi",
                    "open",
                    "il piano di comunicazione lo prepara Mario",
                    again,
                ),
            )
        };
        match step(request).as_str() {
            "meeting_summary" => summary(),
            "assignment" => assignment(&[(prompt_id(request, "Orsa"), SURE)]),
            "extraction" => extraction(people, json!([action])),
            "filter" => keep_all(request),
            "linking" => links(&[]),
            other => panic!("unexpected request {other}"),
        }
    }
}

/// ADR 0010, review of #214: a reword below the threshold never changes an item the user
/// accepted. Read again in other words, unsure, the meeting leaves Paola's plan as it is
/// (text and owner) and records what it says now next to it.
#[test]
fn a_reword_below_the_threshold_leaves_an_item_the_user_accepted_as_it_is() {
    let server = MockServer::start_with(plan_reworded(true, 0.35));
    let setup = Setup::new(&server);
    let id = {
        let mut library = setup.lib();
        project(&mut library, "Orsa");
        meetings(&mut library, 1)[0]
    };
    let plan = accept_the_plan(&setup, id);
    let before = setup.lib().item(plan).unwrap().item;

    setup.read(id, &[PLAN_FOR_MARIO]);
    setup.runner.stop();
    let library = setup.lib();
    let after = library.item(plan).unwrap().item;
    assert_eq!(
        (after.text.as_str(), after.owner_id, after.removed_at),
        (PLAN_TEXT, before.owner_id, None),
        "the item the user accepted was changed"
    );
    assert_eq!(actions_with_text(&library, PLAN_REWORDED).len(), 1);
    assert!(library.open_doubts().unwrap().is_empty());
}

/// Review of #214: an item the user accepted is never reworded, even sure. Read again in
/// other words at or above the threshold, the meeting leaves Paola's plan as it is and
/// records what it says now next to it.
#[test]
fn a_sure_reword_leaves_an_item_the_user_accepted_as_it_is() {
    let server = MockServer::start_with(plan_reworded(true, SURE));
    let setup = Setup::new(&server);
    let id = {
        let mut library = setup.lib();
        project(&mut library, "Orsa");
        meetings(&mut library, 1)[0]
    };
    let plan = accept_the_plan(&setup, id);
    let before = setup.lib().item(plan).unwrap().item;

    setup.read(id, &[PLAN_FOR_MARIO]);
    setup.runner.stop();
    let library = setup.lib();
    let after = library.item(plan).unwrap().item;
    assert_eq!(
        (after.text.as_str(), after.owner_id, after.removed_at),
        (PLAN_TEXT, before.owner_id, None),
        "the item the user accepted was reworded"
    );
    let reworded = actions_with_text(&library, PLAN_REWORDED);
    assert_eq!(reworded.len(), 1, "{reworded:#?}");
    assert_ne!(reworded[0].id, plan);
    assert!(library.open_doubts().unwrap().is_empty());
}

/// The same for the curator's own item: below the threshold it is not reworded, and not
/// taken back either (a close wording is still there). It stays as it is, and what the
/// meeting says now is recorded next to it.
#[test]
fn a_reword_below_the_threshold_keeps_the_curators_item_and_records_the_new_one() {
    let server = MockServer::start_with(plan_reworded(false, 0.35));
    let setup = Setup::new(&server);
    let id = {
        let mut library = setup.lib();
        project(&mut library, "Orsa");
        meetings(&mut library, 1)[0]
    };
    setup.read(id, &[PLAN]);
    let plan = actions_with_text(&setup.lib(), PLAN_TEXT).pop().unwrap().id;

    setup.read(id, &[PLAN_FOR_MARIO]);
    setup.runner.stop();
    let library = setup.lib();
    let after = library.item(plan).unwrap().item;
    assert_eq!(
        (after.text.as_str(), after.removed_at),
        (PLAN_TEXT, None),
        "{after:#?}"
    );
    let reworded = actions_with_text(&library, PLAN_REWORDED);
    assert_eq!(reworded.len(), 1);
    assert_ne!(reworded[0].id, plan);
    assert!(library.open_doubts().unwrap().is_empty());
}

const PLAN_SENT_TEXT: &str = "Il piano di comunicazione di Orsa è stato inviato";

/// Meeting B: Paola says the plan was sent, and the curator, sure, closes it.
fn plan_sent(request: &Recorded) -> Reply {
    match step(request).as_str() {
        "meeting_summary" => summary(),
        "assignment" => assignment(&[(prompt_id(request, "Orsa"), SURE)]),
        "extraction" => extraction(
            json!([person("Paola", "Paola")]),
            json!([action(
                PLAN_SENT_TEXT,
                "Paola",
                "closed",
                "il piano di comunicazione di Orsa è pronto",
                SURE
            )]),
        ),
        "filter" => keep_all(request),
        "linking" => {
            let known = linking_list(request, "KNOWN ITEMS");
            let new = linking_list(request, "NEW ITEMS");
            let plan = id_exact(&known, PLAN_TEXT);
            let sent = id_exact(&new, PLAN_SENT_TEXT);
            links(&[(&sent, &plan, "closes", SURE)])
        }
        other => panic!("unexpected request {other}"),
    }
}

const PLAN_FOR_MARIO_AGAIN: &str =
    "Mario Bianchi: del piano di comunicazione si occupa Mario, per Orsa.";
const PLAN_CARED_FOR: &str = "Curare il piano di comunicazione per Orsa";

/// Meeting A transcribed a third time: the plan in other words again, unsure. It shares
/// more words with [`PLAN_REWORDED`] than with [`PLAN_TEXT`].
fn plan_cared_for(request: &Recorded) -> Option<Reply> {
    if !user(request).contains("si occupa Mario") {
        return None;
    }
    Some(match step(request).as_str() {
        "meeting_summary" => summary(),
        "assignment" => assignment(&[(prompt_id(request, "Orsa"), SURE)]),
        "extraction" => extraction(
            json!([person("Mario Bianchi", "Mario Bianchi")]),
            json!([action(
                PLAN_CARED_FOR,
                "Mario Bianchi",
                "open",
                "del piano di comunicazione si occupa Mario",
                0.35
            )]),
        ),
        "filter" => keep_all(request),
        "linking" => links(&[]),
        other => panic!("unexpected request {other}"),
    })
}

/// Meeting A opens the plan, meeting B closes it, the reword of A unsure, and A's third
/// transcription.
fn opened_closed_reworded(request: &Recorded) -> Reply {
    if let Some(reply) = plan_opened(request).or_else(|| plan_cared_for(request)) {
        return reply;
    }
    if user(request).contains("lo prepara Mario") {
        return plan_reworded(false, 0.35)(request);
    }
    plan_sent(request)
}

/// Reads meeting A (the plan) then meeting B (closing it). Returns the plan and the
/// version of B that closed it.
fn plan_closed_by_b(setup: &Setup, ids: &[Id]) -> (Id, Id) {
    setup.read(ids[0], &[PLAN]);
    setup.read(ids[1], &[PLAN_DONE]);
    let library = setup.lib();
    let plan = actions_with_text(&library, PLAN_TEXT).pop().unwrap().id;
    assert_eq!(library.item(plan).unwrap().item.state, ItemState::Done);
    (plan, library.current_version(ids[1]).unwrap().unwrap().id)
}

/// The plan is still there as B left it: closed, visible, with B's quote.
#[track_caller]
fn assert_closed_by_b(library: &Library, plan: Id, closed_by_b: Id) {
    let after = library.item(plan).unwrap();
    assert_eq!(
        (
            after.item.text.as_str(),
            after.item.state,
            after.item.removed_at
        ),
        (PLAN_TEXT, ItemState::Done, None),
        "{after:#?}"
    );
    assert!(
        after
            .evidence
            .iter()
            .any(|e| e.role == EvidenceRole::Closed && e.version_id == closed_by_b),
        "B's quote is no longer on the plan: {after:#?}"
    );
}

/// Review of #214: meeting A opens the plan, meeting B closes it, both sure; A is
/// transcribed again and says the plan in other words, unsure. The closed plan stays as
/// it is, closed by B and quoted by it, and A's new wording is recorded next to it.
#[test]
fn a_reword_below_the_threshold_keeps_what_another_meeting_did_to_the_item() {
    let server = MockServer::start_with(opened_closed_reworded);
    let setup = Setup::new(&server);
    let ids = {
        let mut library = setup.lib();
        project(&mut library, "Orsa");
        meetings(&mut library, 2)
    };
    let (plan, closed_by_b) = plan_closed_by_b(&setup, &ids);

    setup.read(ids[0], &[PLAN_FOR_MARIO]);
    setup.runner.stop();
    let library = setup.lib();
    assert_closed_by_b(&library, plan, closed_by_b);
    let reworded = actions_with_text(&library, PLAN_REWORDED);
    assert_eq!(reworded.len(), 1, "{reworded:#?}");
    assert_eq!(reworded[0].state, ItemState::Open);
    assert!(library.open_doubts().unwrap().is_empty());
}

/// Third review of #214: the same, then A transcribed a third time, in other words
/// again. The new wording is closer to A's second one than to the plan, so both lose
/// their quotes and pair with one new item; the plan B closed is still kept.
#[test]
fn an_item_another_meeting_closed_is_kept_however_often_it_is_reworded() {
    let server = MockServer::start_with(opened_closed_reworded);
    let setup = Setup::new(&server);
    let ids = {
        let mut library = setup.lib();
        project(&mut library, "Orsa");
        meetings(&mut library, 2)
    };
    let (plan, closed_by_b) = plan_closed_by_b(&setup, &ids);
    setup.read(ids[0], &[PLAN_FOR_MARIO]);
    assert_eq!(actions_with_text(&setup.lib(), PLAN_REWORDED).len(), 1);

    setup.read(ids[0], &[PLAN_FOR_MARIO_AGAIN]);
    setup.runner.stop();
    let library = setup.lib();
    assert_closed_by_b(&library, plan, closed_by_b);
    assert_eq!(actions_with_text(&library, PLAN_CARED_FOR).len(), 1);
    assert!(library.open_doubts().unwrap().is_empty());
}

/// Third review of #214, the curator's own plan: meeting A transcribed twice more, in
/// other words each time, unsure. The third wording is closer to the second than to the
/// plan; both old wordings are close to it, so both are kept, not only the closest.
#[test]
fn every_old_item_close_to_a_new_wording_is_kept() {
    let server = MockServer::start_with(opened_closed_reworded);
    let setup = Setup::new(&server);
    let id = {
        let mut library = setup.lib();
        project(&mut library, "Orsa");
        meetings(&mut library, 1)[0]
    };
    setup.read(id, &[PLAN]);
    let plan = actions_with_text(&setup.lib(), PLAN_TEXT).pop().unwrap().id;
    setup.read(id, &[PLAN_FOR_MARIO]);
    let second = actions_with_text(&setup.lib(), PLAN_REWORDED)
        .pop()
        .unwrap()
        .id;

    setup.read(id, &[PLAN_FOR_MARIO_AGAIN]);
    setup.runner.stop();
    let library = setup.lib();
    for old in [plan, second] {
        let old = library.item(old).unwrap().item;
        assert_eq!(old.removed_at, None, "{old:#?}");
    }
    assert_eq!(actions_with_text(&library, PLAN_CARED_FOR).len(), 1);
    assert!(library.open_doubts().unwrap().is_empty());
}

const FLYERS_FOR_ORSA: &str = "Paola: stampo io i volantini di Orsa per la fiera.";
const FLYERS_TEXT: &str = "Stampare i volantini di Orsa per la fiera";

/// Third review of #214: meeting A says the plan and the flyers, meeting B closes the
/// plan; A transcribed again says neither. The plan B closed is kept as B left it; the
/// flyers, which only A ever said, are taken back.
#[test]
fn an_item_no_longer_said_is_kept_when_another_meeting_closed_it() {
    let server = MockServer::start_with(|request: &Recorded| {
        let user = user(request);
        if user.contains("Ciao a tutti") {
            return match step(request).as_str() {
                "meeting_summary" => summary(),
                "assignment" => assignment(&[(prompt_id(request, "Orsa"), SURE)]),
                "extraction" => extraction(json!([]), json!([])),
                "filter" => keep_all(request),
                "linking" => links(&[]),
                other => panic!("unexpected request {other}"),
            };
        }
        if user.contains("stampo io i volantini") && step(request) == "extraction" {
            return extraction(
                json!([person("Paola Neri", "Sono Paola Neri")]),
                json!([
                    action(
                        PLAN_TEXT,
                        "Paola Neri",
                        "open",
                        "preparo io il piano di comunicazione di Orsa entro venerdì",
                        SURE
                    ),
                    action(
                        FLYERS_TEXT,
                        "Paola Neri",
                        "open",
                        "stampo io i volantini di Orsa per la fiera",
                        SURE
                    )
                ]),
            );
        }
        plan_opened(request).unwrap_or_else(|| plan_sent(request))
    });
    let setup = Setup::new(&server);
    let ids = {
        let mut library = setup.lib();
        project(&mut library, "Orsa");
        meetings(&mut library, 2)
    };
    setup.read(ids[0], &[PLAN, FLYERS_FOR_ORSA]);
    setup.read(ids[1], &[PLAN_DONE]);
    let (plan, flyers, closed_by_b) = {
        let library = setup.lib();
        let plan = actions_with_text(&library, PLAN_TEXT).pop().unwrap().id;
        let flyers = actions_with_text(&library, FLYERS_TEXT).pop().unwrap().id;
        assert_eq!(library.item(plan).unwrap().item.state, ItemState::Done);
        let version = library.current_version(ids[1]).unwrap().unwrap().id;
        (plan, flyers, version)
    };

    setup.read(ids[0], &["Ciao a tutti."]);
    setup.runner.stop();
    let library = setup.lib();
    assert_closed_by_b(&library, plan, closed_by_b);
    let flyers = library.item(flyers).unwrap().item;
    assert!(
        flyers.removed_at.is_some(),
        "the item only A said was kept: {flyers:#?}"
    );
    assert!(library.open_doubts().unwrap().is_empty());
}

const LAUNCH_MOVED_AGAIN: &str = "Il lancio di Orsa passa al 26 maggio.";

/// Third review of #214, for a decision: meeting C sets the launch, meeting A moves it
/// (replacing C's decision), meeting E moves it again (replacing A's), all sure. A
/// transcribed again no longer says it. A's decision is kept, as E left it, and C's does
/// not come back in force.
#[test]
fn a_decision_another_meeting_replaced_is_kept_and_the_older_one_stays_replaced() {
    let server = MockServer::start_with(|request: &Recorded| {
        let user = user(request);
        let said = [
            (
                "è fissato al 12 maggio",
                "Il lancio di Orsa è il 12 maggio",
                "fissato al 12 maggio",
                None,
            ),
            (
                "slitta al 19 maggio",
                "Il lancio di Orsa slitta al 19 maggio",
                "slitta al 19 maggio",
                Some("12 maggio"),
            ),
            (
                "passa al 26 maggio",
                "Il lancio di Orsa passa al 26 maggio",
                "passa al 26 maggio",
                Some("19 maggio"),
            ),
        ]
        .into_iter()
        // The latest first: a linking request lists the earlier decisions as known.
        .rev()
        .find(|(line, ..)| user.contains(line));
        match step(request).as_str() {
            "meeting_summary" => summary(),
            "assignment" => assignment(&[(prompt_id(request, "Orsa"), SURE)]),
            "extraction" => match said {
                Some((_, text, quote, _)) => extraction_with_decisions(
                    json!([]),
                    json!([decision(text, quote, SURE)]),
                    json!([]),
                ),
                None => extraction(json!([]), json!([])),
            },
            "filter" => keep_all(request),
            "linking" => match said {
                Some((_, text, _, Some(old))) => {
                    let known = linking_list(request, "KNOWN ITEMS");
                    let new = linking_list(request, "NEW ITEMS");
                    let old = id_of(&known, old);
                    let moved = id_exact(&new, text);
                    links(&[(&moved, &old, "replaces", SURE)])
                }
                _ => links(&[]),
            },
            other => panic!("unexpected request {other}"),
        }
    });
    let setup = Setup::new(&server);
    let ids = {
        let mut library = setup.lib();
        project(&mut library, "Orsa");
        meetings(&mut library, 3)
    };
    setup.read(ids[0], &[DATE]);
    setup.read(ids[1], &[NEW_DATE]);
    setup.read(ids[2], &[LAUNCH_MOVED_AGAIN]);
    let decision = |library: &Library, text: &str| -> Item {
        library
            .items(&ItemFilter::default())
            .unwrap()
            .into_iter()
            .find(|i| i.item.text == text)
            .unwrap_or_else(|| panic!("{text} not found"))
            .item
    };
    let (first, moved) = {
        let library = setup.lib();
        let first = decision(&library, "Il lancio di Orsa è il 12 maggio");
        let moved = decision(&library, "Il lancio di Orsa slitta al 19 maggio");
        let later = decision(&library, "Il lancio di Orsa passa al 26 maggio");
        assert_eq!(
            (first.state, moved.state, later.state),
            (ItemState::Replaced, ItemState::Replaced, ItemState::Active)
        );
        (first.id, moved.id)
    };

    setup.read(ids[1], &["Ciao a tutti."]);
    setup.runner.stop();
    let library = setup.lib();
    let moved = library.item(moved).unwrap().item;
    assert_eq!(
        (moved.state, moved.removed_at),
        (ItemState::Replaced, None),
        "{moved:#?}"
    );
    let first = library.item(first).unwrap().item;
    assert_eq!(
        first.state,
        ItemState::Replaced,
        "the older decision came back in force: {first:#?}"
    );
    assert!(library.open_doubts().unwrap().is_empty());
}

/// X-02 for a rewording: the meeting transcribed again says the action differently;
/// "no" to rewording it, then a third read sure of it.
#[test]
fn a_rewording_refused_on_a_doubt_is_not_applied_on_its_own_by_a_later_read() {
    let round = Arc::new(AtomicU32::new(0));
    let server = MockServer::start_with({
        let round = Arc::clone(&round);
        move |request: &Recorded| {
            let (text, said, confidence) = match round.load(Ordering::SeqCst) {
                0 => (STAND, "prenoto io lo stand", SURE),
                1 => (STAND_B_TEXT, "mi occupo io di prenotare lo stand", UNSURE),
                _ => (STAND_B_REWORDED, "mi occupo io di prenotare lo stand", SURE),
            };
            match step(request).as_str() {
                "meeting_summary" => summary(),
                "assignment" => assignment(&[]),
                "extraction" => extraction(
                    json!([]),
                    json!([action(text, "Io", "open", said, confidence)]),
                ),
                "filter" => keep_all(request),
                "linking" => links(&[]),
                other => panic!("unexpected request {other}"),
            }
        }
    });
    let setup = Setup::new(&server);
    let id = meetings(&mut setup.lib(), 1)[0];
    setup.read(id, &["Per la fiera prenoto io lo stand."]);
    let stand = {
        let library = setup.lib();
        actions_with_text(&library, STAND).pop().unwrap().id
    };

    // Transcribed again: 0.2.2, unsure of the new wording, asked to reword the stand. The
    // curator no longer rewords below the threshold, so the doubt is made by hand: an
    // update of the stand quoting the new version, asked by the run that made it.
    {
        let mut library = setup.lib();
        transcribe(&mut library, id, &[STAND_B]);
        let curation = latest_curation(&library, id);
        let version = library.versions(id).unwrap().pop().unwrap().id;
        let owner = library.item(stand).unwrap().item.owner_id.unwrap();
        let reword = NewChange::update(
            Actor::Curator,
            TargetKind::Item,
            stand,
            fields(json!({"text": STAND_B_TEXT, "owner_id": owner.to_string()})),
        )
        .with_evidence(vec![NewEvidence {
            role: EvidenceRole::Updated,
            version_id: version,
            segment_id: None,
            recording_note_id: None,
            char_start: None,
            char_end: None,
            quote: "mi occupo io di prenotare lo stand".into(),
        }]);
        let doubt = library
            .add_doubt(NewDoubt {
                kind: DoubtKind::Item,
                curation_id: Some(curation),
                question: DoubtQuestion {
                    proposal: "yes".into(),
                    confidence: Some(UNSURE),
                    options: vec![
                        DoubtOption {
                            key: "yes".into(),
                            changes: vec![as_proposed(reword)],
                        },
                        DoubtOption {
                            key: "no".into(),
                            changes: vec![],
                        },
                    ],
                },
                evidence: vec![],
            })
            .unwrap();
        library
            .answer_doubt(doubt.id, DoubtAnswer::choose("no"))
            .unwrap();
    }

    round.store(2, Ordering::SeqCst);
    setup.read(id, &[STAND_B]);
    setup.runner.stop();

    let library = setup.lib();
    assert_eq!(
        library.item(stand).unwrap().item.text,
        STAND,
        "the rewording the user refused was applied"
    );
    assert!(library.open_doubts().unwrap().is_empty());
}

const DATE: &str = "Il lancio di Orsa è fissato al 12 maggio.";
const NEW_DATE: &str = "Il lancio di Orsa slitta al 19 maggio per il collaudo.";

/// X-02 for a replacement: the new decision is sure, replacing the old one is not; "no"
/// to the replacement (asked by 0.2.2; ADR 0010 makes no link below the threshold), then
/// a second read sure of it, in other words.
#[test]
fn a_replacement_refused_on_a_doubt_is_not_applied_on_its_own_by_a_later_read() {
    let sure = Arc::new(AtomicBool::new(false));
    let server = MockServer::start_with({
        let sure = Arc::clone(&sure);
        move |request: &Recorded| {
            let first = user(request).contains("è fissato al 12 maggio");
            let (text, said) = if first {
                ("Il lancio di Orsa è il 12 maggio", "fissato al 12 maggio")
            } else if sure.load(Ordering::SeqCst) {
                (
                    "Il lancio di Orsa passa al 19 maggio",
                    "slitta al 19 maggio",
                )
            } else {
                (
                    "Il lancio di Orsa slitta al 19 maggio",
                    "slitta al 19 maggio",
                )
            };
            match step(request).as_str() {
                "meeting_summary" => summary(),
                "assignment" => assignment(&[(prompt_id(request, "Orsa"), SURE)]),
                "extraction" => extraction_with_decisions(
                    json!([]),
                    json!([decision(text, said, SURE)]),
                    json!([]),
                ),
                "filter" => keep_all(request),
                "linking" if first => links(&[]),
                "linking" => {
                    let known = linking_list(request, "KNOWN ITEMS");
                    let new = linking_list(request, "NEW ITEMS");
                    let old = id_of(&known, "12 maggio");
                    let moved = id_exact(&new, text);
                    links(&[(&moved, &old, "replaces", confidence(&sure))])
                }
                other => panic!("unexpected request {other}"),
            }
        }
    });
    let setup = Setup::new(&server);
    let ids = {
        let mut library = setup.lib();
        project(&mut library, "Orsa");
        meetings(&mut library, 2)
    };
    setup.read(ids[0], &[DATE]);
    setup.read(ids[1], &[NEW_DATE]);
    let old = {
        let (old, doubts) = {
            let library = setup.lib();
            let old = library
                .items(&ItemFilter::default())
                .unwrap()
                .into_iter()
                .find(|i| i.item.text == "Il lancio di Orsa è il 12 maggio")
                .unwrap()
                .item;
            (old, library.open_doubts().unwrap())
        };
        assert!(doubts.is_empty(), "{doubts:#?}");
        assert_eq!(old.state, ItemState::Active);
        let doubt = replacement_asked_in_0_2_2(
            &setup,
            ids[1],
            old.id,
            "Il lancio di Orsa slitta al 19 maggio",
        );
        setup
            .lib()
            .answer_doubt(doubt.id, DoubtAnswer::choose("no"))
            .unwrap();
        old.id
    };

    sure.store(true, Ordering::SeqCst);
    setup.read(ids[1], &[NEW_DATE]);
    setup.runner.stop();

    let library = setup.lib();
    assert_eq!(
        library.item(old).unwrap().item.state,
        ItemState::Active,
        "the replacement the user refused was applied"
    );
    assert!(library.open_doubts().unwrap().is_empty());
}

fn others(library: &Library) -> Vec<Person> {
    library
        .people()
        .unwrap()
        .into_iter()
        .filter(|p| !p.is_me)
        .collect()
}

fn same_person(library: &Library) -> Vec<Doubt> {
    library
        .open_doubts()
        .unwrap()
        .into_iter()
        .filter(|d| d.kind == DoubtKind::SamePerson)
        .collect()
}

/// The fake model for people only: `first` until `second_read` is set, then `second`.
fn people_reads(
    second_read: &Arc<AtomicBool>,
    first: Value,
    second: Value,
) -> impl Fn(&Recorded) -> Reply + Send + 'static {
    let second_read = Arc::clone(second_read);
    move |request: &Recorded| match step(request).as_str() {
        "meeting_summary" => summary(),
        "assignment" => assignment(&[]),
        "extraction" if second_read.load(Ordering::SeqCst) => extraction(second.clone(), json!([])),
        "extraction" => extraction(first.clone(), json!([])),
        "filter" => keep_all(request),
        "linking" => links(&[]),
        other => panic!("unexpected request {other}"),
    }
}

const MARCO: &str = "Marco dice che il preventivo arriva domani.";

/// B7: "Marco" is the alias of two known people. The first read creates "Marco" and asks
/// who they are; reading the meeting again finds that person instead of making another
/// one, and keeps the question. Another meeting's first read is as before 0.2.1: a new
/// person and a doubt of its own.
#[test]
fn a_name_two_people_go_by_makes_one_new_person_however_often_it_is_read() {
    let never = Arc::new(AtomicBool::new(false));
    let marco = json!([person("Marco", "Marco dice")]);
    let server = MockServer::start_with(people_reads(&never, marco.clone(), marco));
    let setup = Setup::new(&server);
    let (rossi, ids) = {
        let mut library = setup.lib();
        let rossi = create(
            &mut library,
            TargetKind::Person,
            json!({"name": "Marco Rossi", "aliases": ["Marco"]}),
        );
        create(
            &mut library,
            TargetKind::Person,
            json!({"name": "Marco Bianchi", "aliases": ["Marco"]}),
        );
        (rossi, meetings(&mut library, 2))
    };

    setup.read(ids[0], &[MARCO]);
    let doubt = {
        let library = setup.lib();
        assert_eq!(others(&library).len(), 3);
        let doubts = same_person(&library);
        assert_eq!(doubts.len(), 1, "{doubts:#?}");
        doubts[0].id
    };

    // The same meeting read again: the same person, the same question.
    setup.read(ids[0], &[MARCO]);
    {
        let library = setup.lib();
        assert_eq!(others(&library).len(), 3, "{:#?}", others(&library));
        let doubts = same_person(&library);
        assert_eq!(doubts.len(), 1, "{doubts:#?}");
        assert_eq!(doubts[0].id, doubt);
    }

    // Another meeting's first read is unchanged: its own new person and question.
    setup.read(ids[1], &[MARCO]);
    {
        let library = setup.lib();
        assert_eq!(others(&library).len(), 4, "{:#?}", others(&library));
        assert_eq!(same_person(&library).len(), 2);
        assert_eq!(library.pending_source_doubts(ids[1]).unwrap().len(), 1);
    }
    // Read again, it finds its own.
    setup.read(ids[1], &[MARCO]);
    {
        let library = setup.lib();
        assert_eq!(others(&library).len(), 4, "{:#?}", others(&library));
        assert_eq!(same_person(&library).len(), 2);
    }

    // The first "Marco" is Marco Rossi; the first meeting read again finds Rossi.
    setup
        .lib()
        .answer_doubt(doubt, DoubtAnswer::choose(format!("person:{rossi}")))
        .unwrap();
    setup.read(ids[0], &[MARCO]);
    setup.runner.stop();
    let library = setup.lib();
    assert_eq!(others(&library).len(), 3, "{:#?}", others(&library));
    assert_eq!(same_person(&library).len(), 1);
}

/// A second read that names someone like a person the first read mentioned is not that
/// person: "Marco Bianchi" is not "Marco Rossi" (alias "Marco"), who is named too.
#[test]
fn a_second_read_does_not_give_a_longer_name_to_a_person_it_mentioned() {
    let second_read = Arc::new(AtomicBool::new(false));
    let server = MockServer::start_with(people_reads(
        &second_read,
        json!([person("Marco Rossi", "Marco Rossi apre")]),
        json!([
            person("Marco Rossi", "Marco Rossi apre"),
            person_with_role("Marco Bianchi", "Fornitore", "Marco Bianchi del fornitore"),
        ]),
    ));
    let setup = Setup::new(&server);
    let (rossi, id) = {
        let mut library = setup.lib();
        let rossi = create(
            &mut library,
            TargetKind::Person,
            json!({"name": "Marco Rossi", "aliases": ["Marco"]}),
        );
        (rossi, meetings(&mut library, 1)[0])
    };
    setup.read(id, &["Marco Rossi apre la riunione."]);
    second_read.store(true, Ordering::SeqCst);
    setup.read(
        id,
        &["Marco Rossi apre la riunione con Marco Bianchi del fornitore."],
    );
    setup.runner.stop();

    let library = setup.lib();
    let bianchi = others(&library)
        .into_iter()
        .find(|p| p.name == "Marco Bianchi");
    assert!(bianchi.is_some(), "{:#?}", others(&library));
    assert_eq!(library.person(rossi).unwrap().role, "");
    assert_eq!(same_person(&library).len(), 1);
}

/// A second read that names "Marco" besides "Marco Rossi" (alias "Marco", like Marco
/// Bianchi) does not take "Marco" for Rossi because the first read mentioned him.
#[test]
fn a_second_read_does_not_give_a_shared_name_to_someone_it_names_otherwise() {
    let second_read = Arc::new(AtomicBool::new(false));
    let server = MockServer::start_with(people_reads(
        &second_read,
        json!([person("Marco Rossi", "Marco Rossi apre")]),
        json!([
            person("Marco", "Marco dice"),
            person("Marco Rossi", "Marco Rossi apre"),
        ]),
    ));
    let setup = Setup::new(&server);
    let id = {
        let mut library = setup.lib();
        for name in ["Marco Rossi", "Marco Bianchi"] {
            create(
                &mut library,
                TargetKind::Person,
                json!({"name": name, "aliases": ["Marco"]}),
            );
        }
        meetings(&mut library, 1)[0]
    };
    setup.read(id, &["Marco Rossi apre la riunione."]);
    second_read.store(true, Ordering::SeqCst);
    setup.read(id, &["Marco Rossi apre la riunione.", MARCO]);
    setup.runner.stop();

    let library = setup.lib();
    assert!(
        others(&library).iter().any(|p| p.name == "Marco"),
        "{:#?}",
        others(&library)
    );
    assert_eq!(same_person(&library).len(), 1);
}

/// N2: "Marco" (alias of two people) is only the owner of an action the model is unsure
/// of, so the person made for it has no quote. Once the user answers who they are,
/// reading the meeting again makes nobody new and asks nothing new.
fn an_owner_named_like_two_people(answer_is_rossi: bool) {
    let server = MockServer::start_with(|request: &Recorded| match step(request).as_str() {
        "meeting_summary" => summary(),
        "assignment" => assignment(&[]),
        "extraction" => extraction(
            json!([]),
            json!([action(
                "Preparare il preventivo",
                "Marco",
                "open",
                "Marco prepara il preventivo",
                UNSURE
            )]),
        ),
        "filter" => keep_all(request),
        "linking" => links(&[]),
        other => panic!("unexpected request {other}"),
    });
    let setup = Setup::new(&server);
    let (rossi, id) = {
        let mut library = setup.lib();
        let rossi = create(
            &mut library,
            TargetKind::Person,
            json!({"name": "Marco Rossi", "aliases": ["Marco"]}),
        );
        create(
            &mut library,
            TargetKind::Person,
            json!({"name": "Marco Bianchi", "aliases": ["Marco"]}),
        );
        (rossi, meetings(&mut library, 1)[0])
    };
    let line = "Marco prepara il preventivo entro venerdì.";
    setup.read(id, &[line]);
    {
        let mut library = setup.lib();
        assert_eq!(others(&library).len(), 3);
        let doubts = same_person(&library);
        assert_eq!(doubts.len(), 1, "{doubts:#?}");
        let answer = if answer_is_rossi {
            format!("person:{rossi}")
        } else {
            "no".to_owned()
        };
        library
            .answer_doubt(doubts[0].id, DoubtAnswer::choose(answer))
            .unwrap();
    }
    let people = others(&setup.lib()).len();

    for _ in 0..2 {
        setup.read(id, &[line]);
        let library = setup.lib();
        assert_eq!(others(&library).len(), people, "{:#?}", others(&library));
        assert!(
            same_person(&library).is_empty(),
            "{:#?}",
            same_person(&library)
        );
    }
    setup.runner.stop();
}

#[test]
fn an_owner_named_like_two_people_is_not_made_again_once_merged() {
    an_owner_named_like_two_people(true);
}

#[test]
fn an_owner_named_like_two_people_is_not_made_again_once_told_apart() {
    an_owner_named_like_two_people(false);
}

/// N3: the meeting names "Marco Rossi" and "Marco" (alias of Rossi and of Bianchi); the
/// user answers that "Marco" is Rossi. Read again, "Marco" is Rossi: the user's answer
/// wins over "the run names Rossi otherwise".
#[test]
fn the_users_answer_about_a_name_holds_when_the_meeting_also_says_the_full_name() {
    let never = Arc::new(AtomicBool::new(false));
    let both = json!([
        person("Marco Rossi", "Marco Rossi apre"),
        person("Marco", "Marco dice"),
    ]);
    let server = MockServer::start_with(people_reads(&never, both.clone(), both));
    let setup = Setup::new(&server);
    let (rossi, id) = {
        let mut library = setup.lib();
        let rossi = create(
            &mut library,
            TargetKind::Person,
            json!({"name": "Marco Rossi", "aliases": ["Marco"]}),
        );
        create(
            &mut library,
            TargetKind::Person,
            json!({"name": "Marco Bianchi", "aliases": ["Marco"]}),
        );
        (rossi, meetings(&mut library, 1)[0])
    };
    let lines = ["Marco Rossi apre la riunione.", MARCO];
    setup.read(id, &lines);
    {
        let mut library = setup.lib();
        assert_eq!(others(&library).len(), 3);
        let doubts = same_person(&library);
        assert_eq!(doubts.len(), 1, "{doubts:#?}");
        library
            .answer_doubt(doubts[0].id, DoubtAnswer::choose(format!("person:{rossi}")))
            .unwrap();
    }
    setup.read(id, &lines);
    setup.runner.stop();
    let library = setup.lib();
    assert_eq!(others(&library).len(), 2, "{:#?}", others(&library));
    assert!(
        same_person(&library).is_empty(),
        "{:#?}",
        same_person(&library)
    );
}

const REPORT: &str = "Mandare il report settimanale";
const WEEKLY: &str = "Come ogni lunedì mando io il report settimanale.";

/// Item doubts were asked once per source (0.2.2): the "no" about one meeting holds for
/// that meeting, even when a later read is sure of it, and does not silence another
/// meeting, which records the action (ADR 0010).
#[test]
fn a_recurring_action_refused_for_one_source_is_recorded_by_another() {
    let sure = Arc::new(AtomicBool::new(false));
    let server = MockServer::start_with({
        let sure = Arc::clone(&sure);
        move |request: &Recorded| match step(request).as_str() {
            "meeting_summary" => summary(),
            "assignment" => assignment(&[]),
            "extraction" => extraction(
                json!([]),
                json!([action(
                    REPORT,
                    "Io",
                    "open",
                    "mando io il report settimanale",
                    confidence(&sure)
                )]),
            ),
            "filter" => keep_all(request),
            "linking" => links(&[]),
            other => panic!("unexpected request {other}"),
        }
    });
    let setup = Setup::new(&server);
    let ids = meetings(&mut setup.lib(), 2);

    setup.read(ids[0], &[WEEKLY]);
    {
        let doubts = asked_in_0_2_2(&setup, ids[0]);
        assert_eq!(doubts.len(), 1, "{doubts:#?}");
        setup
            .lib()
            .answer_doubt(doubts[0].id, DoubtAnswer::choose("no"))
            .unwrap();
    }

    // Another meeting says it again: answered for the first meeting, recorded for this
    // one.
    setup.read(ids[1], &[WEEKLY]);
    let recorded = {
        let library = setup.lib();
        assert!(library.open_doubts().unwrap().is_empty());
        let recorded = actions_with_text(&library, REPORT);
        assert_eq!(recorded.len(), 1);
        recorded[0].id
    };

    // The first meeting read again, now sure: its "no" still holds.
    sure.store(true, Ordering::SeqCst);
    setup.read(ids[0], &[WEEKLY]);
    setup.runner.stop();
    let library = setup.lib();
    assert!(library.open_doubts().unwrap().is_empty());
    let actions: Vec<Id> = actions_with_text(&library, REPORT)
        .iter()
        .map(|a| a.id)
        .collect();
    assert_eq!(actions, [recorded]);
}

const PLAN_HANDED_OVER: &str = "Il piano di comunicazione di Orsa ora lo prepara Marco Bianchi.";
const QUOTE_LINE: &str = "Marco manda il preventivo entro lunedì.";
const QUOTE: &str = "Mandare il preventivo";

/// S3: another meeting hands Paola's plan over to Marco Bianchi. Reading the first
/// meeting again, where "Marco" (alias of Marco Rossi and Marco Bianchi) now sends a
/// quote, does not take him for Bianchi: this meeting never named Bianchi, so "Marco" is
/// asked about as on a first read.
#[test]
fn an_owner_another_source_handed_over_to_is_not_named_by_this_one() {
    let again = Arc::new(AtomicBool::new(false));
    let server = MockServer::start_with({
        let again = Arc::clone(&again);
        move |request: &Recorded| {
            if again.load(Ordering::SeqCst) {
                return match step(request).as_str() {
                    "meeting_summary" => summary(),
                    "assignment" => assignment(&[(prompt_id(request, "Orsa"), SURE)]),
                    "extraction" => extraction(
                        json!([person("Paola Neri", "Sono Paola Neri")]),
                        json!([
                            action(
                                PLAN_TEXT,
                                "Paola Neri",
                                "open",
                                "preparo io il piano di comunicazione di Orsa entro venerdì",
                                SURE
                            ),
                            action(QUOTE, "Marco", "open", "Marco manda il preventivo", SURE),
                        ]),
                    ),
                    "filter" => keep_all(request),
                    "linking" => links(&[]),
                    other => panic!("unexpected request {other}"),
                };
            }
            if let Some(reply) = plan_opened(request) {
                return reply;
            }
            match step(request).as_str() {
                "meeting_summary" => summary(),
                "assignment" => assignment(&[(prompt_id(request, "Orsa"), SURE)]),
                "extraction" => extraction(
                    json!([]),
                    json!([action(
                        PLAN_TEXT,
                        "Marco Bianchi",
                        "open",
                        "ora lo prepara Marco Bianchi",
                        SURE
                    )]),
                ),
                "filter" => keep_all(request),
                "linking" => {
                    let known = linking_list(request, "KNOWN ITEMS");
                    let new = linking_list(request, "NEW ITEMS");
                    let plan = id_exact(&known, PLAN_TEXT);
                    let handed = id_exact(&new, PLAN_TEXT);
                    links(&[(&handed, &plan, "updates", SURE)])
                }
                other => panic!("unexpected request {other}"),
            }
        }
    });
    let setup = Setup::new(&server);
    let (bianchi, ids) = {
        let mut library = setup.lib();
        project(&mut library, "Orsa");
        create(
            &mut library,
            TargetKind::Person,
            json!({"name": "Marco Rossi", "aliases": ["Marco"]}),
        );
        let bianchi = create(
            &mut library,
            TargetKind::Person,
            json!({"name": "Marco Bianchi", "aliases": ["Marco"]}),
        );
        (bianchi, meetings(&mut library, 2))
    };
    setup.read(ids[0], &[PLAN]);
    setup.read(ids[1], &[PLAN_HANDED_OVER]);
    {
        let library = setup.lib();
        let plan = actions_with_text(&library, PLAN_TEXT).pop().unwrap();
        assert_eq!(plan.owner_id, Some(bianchi), "not handed over");
        assert!(same_person(&library).is_empty());
    }

    again.store(true, Ordering::SeqCst);
    setup.read(ids[0], &[PLAN, QUOTE_LINE]);
    setup.runner.stop();
    let library = setup.lib();
    let quote = actions_with_text(&library, QUOTE).pop();
    assert_ne!(
        quote.as_ref().and_then(|q| q.owner_id),
        Some(bianchi),
        "\"Marco\" taken for the person another meeting handed the plan to"
    );
    assert!(
        others(&library).iter().any(|p| p.name == "Marco"),
        "{:#?}",
        others(&library)
    );
    assert_eq!(
        same_person(&library).len(),
        1,
        "{:#?}",
        same_person(&library)
    );
}

const GIULIA: &str = "Giulia Ferri della grafica prepara le bozze del catalogo.";
const LUCA: &str = "Luca Moretti del fornitore porta i campioni giovedì.";

/// The fake model for people only, a different reply on each read (the last one from
/// then on).
fn people_by_read(replies: Vec<Value>) -> impl Fn(&Recorded) -> Reply + Send + 'static {
    let read = AtomicU32::new(0);
    move |request: &Recorded| match step(request).as_str() {
        "meeting_summary" => summary(),
        "assignment" => assignment(&[]),
        "extraction" => {
            let at = read.fetch_add(1, Ordering::SeqCst) as usize;
            extraction(replies[at.min(replies.len() - 1)].clone(), json!([]))
        }
        "filter" => keep_all(request),
        "linking" => links(&[]),
        other => panic!("unexpected request {other}"),
    }
}

fn named<'a>(people: &'a [Person], name: &str) -> Vec<&'a Person> {
    people.iter().filter(|p| p.name == name).collect()
}

/// B19: a person the curator created and the user removed is not created again when the
/// meeting is read again and the model gives them another role, or the name another
/// alias (here none: someone else now goes by "Giulia"). Nor one whose creation the user
/// undid.
#[test]
fn a_person_the_user_removed_stays_removed_when_the_model_changes_the_role() {
    let server = MockServer::start_with(people_by_read(vec![
        json!([person_with_role(
            "Giulia Ferri",
            "Grafica",
            "Giulia Ferri della grafica"
        )]),
        json!([person_with_role(
            "Giulia Ferri",
            "Designer",
            "Giulia Ferri della grafica"
        )]),
        json!([person_with_role(
            "Giulia Ferri",
            "Grafica",
            "Giulia Ferri della grafica"
        )]),
        json!([person_with_role(
            "Luca Moretti",
            "Fornitore",
            "Luca Moretti del fornitore"
        )]),
        json!([person_with_role(
            "Luca Moretti",
            "Consulente esterno",
            "Luca Moretti del fornitore"
        )]),
    ]));
    let setup = Setup::new(&server);
    let ids = meetings(&mut setup.lib(), 2);

    setup.read(ids[0], &[GIULIA]);
    {
        let mut library = setup.lib();
        let people = others(&library);
        let giulia = named(&people, "Giulia Ferri");
        assert_eq!(giulia.len(), 1, "{people:#?}");
        assert_eq!(giulia[0].aliases, vec!["Giulia".to_owned()]);
        library
            .apply_change(NewChange::remove(
                Actor::User,
                TargetKind::Person,
                giulia[0].id,
            ))
            .unwrap();
    }

    // Read again, with another role.
    setup.read(ids[0], &[GIULIA]);
    {
        let people = others(&setup.lib());
        assert!(
            named(&people, "Giulia Ferri").is_empty(),
            "the removed person came back with another role: {people:#?}"
        );
    }

    // Read again with the first role, once someone else goes by "Giulia": the name gets
    // no alias this time.
    create(
        &mut setup.lib(),
        TargetKind::Person,
        json!({"name": "Giulia Neri", "aliases": ["Giulia"]}),
    );
    setup.read(ids[0], &[GIULIA]);
    {
        let library = setup.lib();
        let people = others(&library);
        assert!(
            named(&people, "Giulia Ferri").is_empty(),
            "the removed person came back without the alias: {people:#?}"
        );
        assert!(
            same_person(&library).is_empty(),
            "{:#?}",
            same_person(&library)
        );
    }

    // A creation the user undid, read again with another role.
    setup.read(ids[1], &[LUCA]);
    {
        let mut library = setup.lib();
        let people = others(&library);
        let luca = named(&people, "Luca Moretti");
        assert_eq!(luca.len(), 1, "{people:#?}");
        let creation = library
            .creation(TargetKind::Person, luca[0].id)
            .unwrap()
            .unwrap();
        library.undo_change(creation.id).unwrap();
        assert!(named(&others(&library), "Luca Moretti").is_empty());
    }
    setup.read(ids[1], &[LUCA]);
    setup.runner.stop();
    let people = others(&setup.lib());
    assert!(
        named(&people, "Luca Moretti").is_empty(),
        "the undone person came back with another role: {people:#?}"
    );
}

/// The quotes of a person, as their page shows them.
fn quotes_of(library: &Library, person: Id) -> Vec<String> {
    library
        .person_evidence(person)
        .unwrap()
        .into_iter()
        .map(|e| e.quote)
        .collect()
}

const OPENS: &str = "Marco Rossi apre la riunione con Luca Bianchi del fornitore.";
const CLOSES: &str = "Marco Rossi chiude la riunione e Luca Bianchi conferma.";

/// Undoing the mention of a person in one meeting (a quote, and a role they had none)
/// refuses that mention from that meeting only: another meeting still quotes them, and
/// the role the user undid stays undone.
#[test]
fn undoing_a_mention_refuses_it_from_that_source_only() {
    let second_read = Arc::new(AtomicBool::new(false));
    let server = MockServer::start_with(people_reads(
        &second_read,
        json!([
            person("Marco Rossi", "Marco Rossi apre"),
            person_with_role("Luca Bianchi", "Fornitore", "Luca Bianchi del fornitore"),
        ]),
        json!([
            person("Marco Rossi", "Marco Rossi chiude"),
            person_with_role("Luca Bianchi", "Fornitore", "Luca Bianchi conferma"),
        ]),
    ));
    let setup = Setup::new(&server);
    let (rossi, bianchi, ids) = {
        let mut library = setup.lib();
        let rossi = create(
            &mut library,
            TargetKind::Person,
            json!({"name": "Marco Rossi"}),
        );
        let bianchi = library
            .apply_change(NewChange::create(
                Actor::Curator,
                TargetKind::Person,
                fields(json!({"name": "Luca Bianchi"})),
            ))
            .unwrap()
            .applied()
            .unwrap()
            .target_id;
        (rossi, bianchi, meetings(&mut library, 2))
    };

    // The first meeting quotes both, and gives Bianchi a role; the user undoes both.
    setup.read(ids[0], &[OPENS]);
    {
        let mut library = setup.lib();
        assert_eq!(quotes_of(&library, rossi), ["Marco Rossi apre"]);
        assert_eq!(library.person(bianchi).unwrap().role, "Fornitore");
        for person in [rossi, bianchi] {
            let mention = library
                .history(TargetKind::Person, person)
                .unwrap()
                .into_iter()
                .find(|c| c.operation == Operation::Update && c.curation_id.is_some())
                .expect("the mention");
            library.undo_change(mention.id).unwrap();
        }
        assert!(quotes_of(&library, rossi).is_empty());
        assert!(quotes_of(&library, bianchi).is_empty());
        assert_eq!(library.person(bianchi).unwrap().role, "");
    }

    // Another meeting quotes them again; the role stays as the user left it.
    second_read.store(true, Ordering::SeqCst);
    setup.read(ids[1], &[CLOSES]);
    {
        let library = setup.lib();
        assert_eq!(quotes_of(&library, rossi), ["Marco Rossi chiude"]);
        assert_eq!(quotes_of(&library, bianchi), ["Luca Bianchi conferma"]);
        assert_eq!(library.person(bianchi).unwrap().role, "");
    }

    // The first meeting read again: what the user undid from it stays undone.
    second_read.store(false, Ordering::SeqCst);
    setup.read(ids[0], &[OPENS]);
    setup.runner.stop();
    let library = setup.lib();
    assert_eq!(quotes_of(&library, rossi), ["Marco Rossi chiude"]);
    assert_eq!(quotes_of(&library, bianchi), ["Luca Bianchi conferma"]);
    assert_eq!(library.person(bianchi).unwrap().role, "");
}

// A "no" about an item, from any source or from the maintenance pass (#178).

/// The first change of the option a doubt proposes.
fn proposal(doubt: &Doubt) -> &ProposedChange {
    &doubt
        .question
        .options
        .iter()
        .find(|o| o.key == doubt.question.proposal)
        .unwrap()
        .changes[0]
}

/// The open doubts that propose changing `item` with `operation`.
fn doubts_about(library: &Library, item: Id, operation: Operation) -> Vec<Doubt> {
    library
        .open_doubts()
        .unwrap()
        .into_iter()
        .filter(|d| proposal(d).target_id == Some(item) && proposal(d).operation == operation)
        .collect()
}

/// What a meeting says of Paola's plan: its line, and the action the model finds in it
/// (its text, status and quote).
struct News {
    line: &'static str,
    text: &'static str,
    status: &'static str,
    said: &'static str,
}

const PLAN_SENT: News = News {
    line: PLAN_DONE,
    text: "Il piano di comunicazione di Orsa è stato inviato",
    status: "closed",
    said: "il piano di comunicazione di Orsa è pronto",
};
const PLAN_SHIPPED: News = News {
    line: "Paola conferma: il piano di comunicazione di Orsa è stato spedito al cliente.",
    text: "Il piano di comunicazione di Orsa è stato spedito",
    status: "closed",
    said: "il piano di comunicazione di Orsa è stato spedito",
};
const PLAN_FOR_PRINT: News = News {
    line: PLAN_WIDER,
    text: PLAN_PRINT,
    status: "open",
    said: "il piano di comunicazione di Orsa va esteso anche alla stampa",
};
const PLAN_FOR_LOCAL_PRINT: News = News {
    line: "Paola: il piano di comunicazione di Orsa copre anche la stampa locale.",
    text: "Preparare il piano di comunicazione di Orsa anche per la stampa locale",
    status: "open",
    said: "copre anche la stampa locale",
};
const PLAN_DELIVERED: News = News {
    line: "Paola: il piano di comunicazione di Orsa è stato consegnato.",
    text: "Il piano di comunicazione di Orsa è stato consegnato",
    status: "closed",
    said: "il piano di comunicazione di Orsa è stato consegnato",
};
/// [`PLAN_FOR_LOCAL_PRINT`] again, in other words: the same text once folded.
const PLAN_LOCAL_PRINT_AGAIN: News = News {
    line: "Paola ripete: il piano di comunicazione di Orsa vale anche per la stampa locale.",
    text: "Preparare il piano di comunicazione di Orsa, anche per la stampa locale.",
    status: "open",
    said: "vale anche per la stampa locale",
};
const PLAN_FOR_RADIO: News = News {
    line: "Paola: il piano di comunicazione di Orsa include anche la radio.",
    text: "Preparare il piano di comunicazione di Orsa anche per la radio",
    status: "open",
    said: "include anche la radio",
};

/// The fake model for Paola's plan. The meeting that opens it is unsure of it (a doubt
/// the user accepts); a meeting that says one of `sure` links it to the plan with
/// `relation`, sure; any other says `asked`, linked the same way, unsure.
fn plan_news(
    relation: &'static str,
    asked: &'static News,
    sure: &'static [&'static News],
) -> impl Fn(&Recorded) -> Reply + Send + 'static {
    move |request: &Recorded| {
        let text = user(request);
        if text.contains("preparo io il piano") {
            return match step(request).as_str() {
                "meeting_summary" => summary(),
                "assignment" => assignment(&[(prompt_id(request, "Orsa"), SURE)]),
                "extraction" => extraction(
                    json!([person("Paola Neri", "Sono Paola Neri")]),
                    json!([action(
                        PLAN_TEXT,
                        "Paola Neri",
                        "open",
                        "preparo io il piano di comunicazione di Orsa entro venerdì",
                        UNSURE
                    )]),
                ),
                "filter" => keep_all(request),
                "linking" => links(&[]),
                other => panic!("unexpected request {other}"),
            };
        }
        let (news, confidence) = match sure.iter().find(|news| text.contains(news.said)) {
            Some(news) => (*news, SURE),
            None => (asked, UNSURE),
        };
        match step(request).as_str() {
            "meeting_summary" => summary(),
            "assignment" => assignment(&[(prompt_id(request, "Orsa"), SURE)]),
            "extraction" => extraction(
                json!([person("Paola", "Paola")]),
                json!([action(news.text, "Paola", news.status, news.said, SURE)]),
            ),
            "filter" => keep_all(request),
            "linking" => {
                let known = linking_list(request, "KNOWN ITEMS");
                let new = linking_list(request, "NEW ITEMS");
                let plan = id_exact(&known, PLAN_TEXT);
                let found = id_exact(&new, news.text);
                links(&[(&found, &plan, relation, confidence)])
            }
            other => panic!("unexpected request {other}"),
        }
    }
}

/// Paola's plan, made by the user accepting the doubt of the meeting that opens it (as
/// 0.2.2 asked it).
fn accept_the_plan(setup: &Setup, meeting: Id) -> Id {
    setup.read(meeting, &[PLAN]);
    let doubts = asked_in_0_2_2(setup, meeting);
    let mut library = setup.lib();
    let doubt = item_doubt(&doubts, PLAN_TEXT).id;
    library
        .answer_doubt(doubt, DoubtAnswer::choose("yes"))
        .unwrap();
    actions_with_text(&library, PLAN_TEXT).pop().unwrap().id
}

/// Exactly one open doubt proposes changing `item` with `operation`; returns it.
#[track_caller]
fn one_doubt_about(library: &Library, item: Id, operation: Operation) -> Doubt {
    let mut asked = doubts_about(library, item, operation);
    assert_eq!(asked.len(), 1, "{:#?}", library.open_doubts().unwrap());
    asked.pop().unwrap()
}

/// Answers "no" to what 0.2.2 asked when the latest run on `source` linked its new action
/// `text` to the plan with `operation` (a close or an update), below the threshold.
fn decline(setup: &Setup, source: Id, plan: Id, text: &str, operation: Operation) {
    assert!(doubts_about(&setup.lib(), plan, operation).is_empty());
    let doubt = match operation {
        Operation::Close => {
            link_asked_in_0_2_2(setup, source, text, DoubtKind::CloseAction, |quote, _| {
                NewChange::close(Actor::User, plan, ItemState::Done)
                    .with_evidence(vec![as_role(quote, EvidenceRole::Closed)])
            })
        }
        Operation::Update => {
            let plan = setup.lib().item(plan).unwrap().item;
            update_asked_in_0_2_2(setup, source, &plan, text)
        }
        other => panic!("not a link: {other:?}"),
    };
    setup
        .lib()
        .answer_doubt(doubt.id, DoubtAnswer::choose("no"))
        .unwrap();
}

/// What a doubt proposes for `change`.
fn as_proposed(change: NewChange) -> ProposedChange {
    ProposedChange {
        operation: change.operation,
        target_kind: change.target_kind,
        target_id: change.target_id,
        after: change.after,
        evidence: change.evidence,
        depends_on: None,
        depends_on_id: change.depends_on_id,
    }
}

// The curator asks only about people and projects (ADR 0010): a run records its items
// whatever its confidence, and does not make a link below the threshold. 0.2.2 asked
// about both, and the curator still goes by the answers given then. These helpers turn
// what a run did into the doubts 0.2.2 left, so the tests can answer them.

/// The review threshold of [`MODEL`].
const THRESHOLD: f64 = 0.9;

/// The latest run of the curator on `source`, on whichever version.
fn latest_curation(library: &Library, source: Id) -> Id {
    library
        .versions(source)
        .unwrap()
        .iter()
        .rev()
        .find_map(|v| library.curations(v.id).unwrap().pop())
        .unwrap()
        .id
}

/// The changes to items that the latest run on `source` made and that are in place,
/// oldest first.
fn made_by_latest_run(library: &Library, source: Id) -> Vec<Change> {
    let curation = latest_curation(library, source);
    let mut made: Vec<Change> = library
        .recent_changes(Actor::Curator, 1000)
        .unwrap()
        .into_iter()
        .filter(|c| c.curation_id == Some(curation) && c.target_kind == TargetKind::Item)
        .collect();
    made.reverse();
    made
}

/// The quotes a change added to its item, as a doubt shows them.
fn quotes_added(library: &Library, change: &Change) -> Vec<NewEvidence> {
    library
        .item(change.target_id)
        .unwrap()
        .evidence
        .into_iter()
        .filter(|e| e.change_id == Some(change.id))
        .map(|e| NewEvidence {
            role: e.role,
            version_id: e.version_id,
            segment_id: e.segment_id,
            recording_note_id: e.recording_note_id,
            char_start: e.char_start,
            char_end: e.char_end,
            quote: e.quote,
        })
        .collect()
}

/// What a doubt of 0.2.2 proposed for a change a run makes now: the same change (an item
/// to create with an id of its own).
fn proposed_again(change: &Change, evidence: Vec<NewEvidence>) -> ProposedChange {
    ProposedChange {
        operation: change.operation,
        target_kind: change.target_kind,
        target_id: Some(if change.operation == Operation::Create {
            Id::now_v7()
        } else {
            change.target_id
        }),
        after: change.after.clone(),
        evidence,
        depends_on: None,
        depends_on_id: change.depends_on_id,
    }
}

/// Stores a doubt asked by the latest run on `source`, as 0.2.2 did.
fn ask_as_0_2_2(
    library: &mut Library,
    source: Id,
    kind: DoubtKind,
    yes: Vec<ProposedChange>,
    no: Vec<ProposedChange>,
) -> Doubt {
    let evidence = yes.iter().flat_map(|c| c.evidence.clone()).collect();
    library
        .add_doubt(NewDoubt {
            kind,
            curation_id: Some(latest_curation(library, source)),
            question: DoubtQuestion {
                proposal: "yes".into(),
                confidence: Some(UNSURE),
                options: vec![
                    DoubtOption {
                        key: "yes".into(),
                        changes: yes,
                    },
                    DoubtOption {
                        key: "no".into(),
                        changes: no,
                    },
                ],
            },
            evidence,
        })
        .unwrap()
}

/// What 0.2.2 asked after the latest run on `source`: each item that run made or
/// reworded below the threshold is taken back (by the curator, not a refusal), and asked
/// about, "yes" making it. Returns the open doubts.
fn asked_in_0_2_2(setup: &Setup, source: Id) -> Vec<Doubt> {
    let mut library = setup.lib();
    let unsure: Vec<Change> = made_by_latest_run(&library, source)
        .into_iter()
        .filter(|c| matches!(c.operation, Operation::Create | Operation::Update))
        .filter(|c| c.confidence.is_some_and(|c| c < THRESHOLD))
        .collect();
    for change in unsure {
        let quotes = quotes_added(&library, &change);
        library
            .retract_change(change.id, source, ChangeReason::SourceEdited)
            .unwrap();
        let yes = vec![proposed_again(&change, quotes)];
        ask_as_0_2_2(&mut library, source, DoubtKind::Item, yes, vec![]);
    }
    library.open_doubts().unwrap()
}

/// What 0.2.2 asked when the latest run on `source` linked its new item `text` to a
/// known one below the threshold, with `link` (given the new item's quote): ADR 0010
/// records that item on its own instead. The item is taken back and the link asked
/// about, "no" making the item.
fn link_asked_in_0_2_2(
    setup: &Setup,
    source: Id,
    text: &str,
    kind: DoubtKind,
    link: impl FnOnce(NewEvidence, &Fields) -> NewChange,
) -> Doubt {
    let mut library = setup.lib();
    let created = made_by_latest_run(&library, source)
        .into_iter()
        .find(|c| {
            c.operation == Operation::Create
                && c.after.get("text").and_then(Value::as_str) == Some(text)
        })
        .unwrap_or_else(|| panic!("{text} not recorded"));
    let quotes = quotes_added(&library, &created);
    library
        .retract_change(created.id, source, ChangeReason::SourceEdited)
        .unwrap();
    let yes = vec![as_proposed(link(quotes[0].clone(), &created.after))];
    let no = vec![proposed_again(&created, quotes)];
    ask_as_0_2_2(&mut library, source, kind, yes, no)
}

/// What 0.2.2 asked when the latest run on `source` made the decision `text`, sure, and
/// was unsure that it replaces the known decision `old`: ADR 0010 records the decision
/// without the link. Returns the doubt, whose "yes" marks `old` replaced.
fn replacement_asked_in_0_2_2(setup: &Setup, source: Id, old: Id, text: &str) -> Doubt {
    let mut library = setup.lib();
    let created = made_by_latest_run(&library, source)
        .into_iter()
        .find(|c| {
            c.operation == Operation::Create
                && c.after.get("text").and_then(Value::as_str) == Some(text)
        })
        .unwrap_or_else(|| panic!("{text} not recorded"));
    let mut quote = quotes_added(&library, &created).remove(0);
    quote.role = EvidenceRole::Closed;
    let mut replace = NewChange::update(
        Actor::Curator,
        TargetKind::Item,
        old,
        fields(json!({"state": "replaced", "replaced_by_id": created.target_id.to_string()})),
    )
    .with_evidence(vec![quote]);
    replace.depends_on_id = Some(created.id);
    ask_as_0_2_2(
        &mut library,
        source,
        DoubtKind::ReplaceDecision,
        vec![as_proposed(replace)],
        vec![],
    )
}

/// What 0.2.2 asked when the latest run on `source` said that its new action `text`
/// updates `plan`, below the threshold: the text (unless it is the plan's, once folded),
/// owner and deadline of the new action, with its quote unless the plan has one from the
/// source. See [`link_asked_in_0_2_2`].
fn update_asked_in_0_2_2(setup: &Setup, source: Id, plan: &Item, text: &str) -> Doubt {
    let fold = |text: &str| -> String {
        text.chars()
            .filter(|c| c.is_alphanumeric() || c.is_whitespace())
            .collect::<String>()
            .to_lowercase()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    let quoted = {
        let library = setup.lib();
        let versions: Vec<Id> = library
            .versions(source)
            .unwrap()
            .iter()
            .map(|v| v.id)
            .collect();
        library
            .item(plan.id)
            .unwrap()
            .evidence
            .iter()
            .any(|e| versions.contains(&e.version_id))
    };
    link_asked_in_0_2_2(setup, source, text, DoubtKind::Item, |quote, new| {
        let mut after = Fields::new();
        if fold(text) != fold(&plan.text) {
            after.insert("text".into(), text.into());
        }
        for field in ["owner_id", "due_on"] {
            if let Some(value) = new.get(field).filter(|v| !v.is_null()) {
                after.insert(field.into(), value.clone());
            }
        }
        let quotes = if quoted {
            vec![]
        } else {
            vec![as_role(quote, EvidenceRole::Updated)]
        };
        NewChange::update(Actor::Curator, TargetKind::Item, plan.id, after).with_evidence(quotes)
    })
}

/// The new evidence `quote`, with `role`.
fn as_role(mut quote: NewEvidence, role: EvidenceRole) -> NewEvidence {
    quote.role = role;
    quote
}

/// A doubt of the maintenance pass (no run), answered `answer`; its proposal is the
/// first option.
fn answered_maintenance_doubt(
    library: &mut Library,
    kind: DoubtKind,
    options: Vec<(&str, Option<NewChange>)>,
    answer: &str,
) {
    let options: Vec<DoubtOption> = options
        .into_iter()
        .map(|(key, change)| DoubtOption {
            key: key.into(),
            changes: change.map(as_proposed).into_iter().collect(),
        })
        .collect();
    let doubt = library
        .add_doubt(NewDoubt {
            kind,
            curation_id: None,
            question: DoubtQuestion {
                proposal: options[0].key.clone(),
                confidence: Some(0.5),
                options,
            },
            evidence: vec![],
        })
        .unwrap();
    library
        .answer_doubt(doubt.id, DoubtAnswer::choose(answer))
        .unwrap();
}

/// Whether an item with this text is in the library.
fn recorded(library: &Library, text: &str) -> bool {
    library
        .items(&ItemFilter::default())
        .unwrap()
        .iter()
        .any(|i| i.item.text == text)
}

/// B6 opened a gap: "no" to closing an item the user accepted writes nothing on it.
/// Another meeting sure that it is done does not close it: 0.2.2 asked again; the
/// curator now records what the meeting says next to the action (ADR 0010).
#[test]
fn an_accepted_action_the_user_said_is_not_done_is_not_closed() {
    let server = MockServer::start_with(plan_news(
        "closes",
        &PLAN_SENT,
        &[&PLAN_SHIPPED, &PLAN_DELIVERED],
    ));
    let setup = Setup::new(&server);
    let ids = {
        let mut library = setup.lib();
        project(&mut library, "Orsa");
        meetings(&mut library, 4)
    };
    let plan = accept_the_plan(&setup, ids[0]);
    setup.read(ids[1], &[PLAN_SENT.line]);
    decline(&setup, ids[1], plan, PLAN_SENT.text, Operation::Close);

    setup.read(ids[2], &[PLAN_SHIPPED.line]);
    {
        let library = setup.lib();
        assert_eq!(
            library.item(plan).unwrap().item.state,
            ItemState::Open,
            "closed on its own after the user said it was not done"
        );
        assert!(library.open_doubts().unwrap().is_empty());
        assert!(recorded(&library, PLAN_SHIPPED.text));
    }

    // Another meeting says it too: the same.
    setup.read(ids[3], &[PLAN_DELIVERED.line]);
    setup.runner.stop();
    let library = setup.lib();
    assert_eq!(library.item(plan).unwrap().item.state, ItemState::Open);
    assert!(library.open_doubts().unwrap().is_empty());
    assert!(recorded(&library, PLAN_DELIVERED.text));
}

/// The same for an update the user said no to: not applied, however many meetings say
/// something new about the plan or the same in other words. 0.2.2 asked about each; the
/// curator now records each meeting's action next to the plan (ADR 0010).
#[test]
fn an_accepted_action_whose_update_the_user_refused_is_not_updated() {
    let server = MockServer::start_with(plan_news(
        "updates",
        &PLAN_FOR_PRINT,
        &[
            &PLAN_FOR_LOCAL_PRINT,
            &PLAN_FOR_RADIO,
            &PLAN_LOCAL_PRINT_AGAIN,
        ],
    ));
    let setup = Setup::new(&server);
    let ids = {
        let mut library = setup.lib();
        project(&mut library, "Orsa");
        meetings(&mut library, 5)
    };
    let plan = accept_the_plan(&setup, ids[0]);
    setup.read(ids[1], &[PLAN_FOR_PRINT.line]);
    decline(&setup, ids[1], plan, PLAN_FOR_PRINT.text, Operation::Update);

    for (id, news) in ids[2..].iter().zip([
        &PLAN_FOR_LOCAL_PRINT,
        &PLAN_FOR_RADIO,
        &PLAN_LOCAL_PRINT_AGAIN,
    ]) {
        setup.read(*id, &[news.line]);
        let library = setup.lib();
        assert_eq!(
            library.item(plan).unwrap().item.text,
            PLAN_TEXT,
            "updated on its own after the user said no"
        );
        assert!(library.open_doubts().unwrap().is_empty());
        assert!(recorded(&library, news.text), "{}", news.text);
    }
    setup.runner.stop();
}

/// "Is it still open?" from the maintenance pass, answered "still open": a meeting sure
/// that the action is done does not close it (0.2.2 asked; ADR 0010 records what the
/// meeting says next to the action).
#[test]
fn an_action_the_maintenance_pass_was_told_is_open_is_not_closed() {
    let server = MockServer::start_with(plan_news(
        "closes",
        &PLAN_SENT,
        &[&PLAN_SHIPPED, &PLAN_DELIVERED],
    ));
    let setup = Setup::new(&server);
    let ids = {
        let mut library = setup.lib();
        project(&mut library, "Orsa");
        meetings(&mut library, 3)
    };
    let plan = accept_the_plan(&setup, ids[0]);
    {
        let close = |state| Some(NewChange::close(Actor::User, plan, state));
        answered_maintenance_doubt(
            &mut setup.lib(),
            DoubtKind::CloseAction,
            vec![
                ("done", close(ItemState::Done)),
                ("open", None),
                ("dropped", close(ItemState::Dropped)),
            ],
            "open",
        );
    }

    setup.read(ids[1], &[PLAN_SHIPPED.line]);
    {
        let library = setup.lib();
        assert_eq!(
            library.item(plan).unwrap().item.state,
            ItemState::Open,
            "closed on its own after the user said it was still open"
        );
        assert!(library.open_doubts().unwrap().is_empty());
        assert!(recorded(&library, PLAN_SHIPPED.text));
    }

    // Another meeting says it too: the same.
    setup.read(ids[2], &[PLAN_DELIVERED.line]);
    setup.runner.stop();
    let library = setup.lib();
    assert_eq!(library.item(plan).unwrap().item.state, ItemState::Open);
    assert!(library.open_doubts().unwrap().is_empty());
    assert!(recorded(&library, PLAN_DELIVERED.text));
}

/// "Does the newer decision replace this one?" from the maintenance pass, answered no,
/// about a decision the user accepted: a meeting sure that another decision replaces it
/// does not mark it replaced (0.2.2 asked; ADR 0010 records the other decision only).
#[test]
fn a_decision_the_maintenance_pass_was_told_stands_is_not_replaced() {
    let server = MockServer::start_with(|request: &Recorded| {
        let first = user(request).contains("è fissato al 12 maggio");
        let (text, said, confidence) = if first {
            (
                "Il lancio di Orsa è il 12 maggio",
                "fissato al 12 maggio",
                UNSURE,
            )
        } else if user(request).contains("26 maggio") {
            ("Il lancio di Orsa va al 26 maggio", "va al 26 maggio", SURE)
        } else {
            (
                "Il lancio di Orsa slitta al 19 maggio",
                "slitta al 19 maggio",
                SURE,
            )
        };
        match step(request).as_str() {
            "meeting_summary" => summary(),
            "assignment" => assignment(&[(prompt_id(request, "Orsa"), SURE)]),
            "extraction" => extraction_with_decisions(
                json!([]),
                json!([decision(text, said, confidence)]),
                json!([]),
            ),
            "filter" => keep_all(request),
            "linking" if first => links(&[]),
            "linking" => {
                let known = linking_list(request, "KNOWN ITEMS");
                let new = linking_list(request, "NEW ITEMS");
                let old = id_exact(&known, "Il lancio di Orsa è il 12 maggio");
                let moved = id_exact(&new, text);
                links(&[(&moved, &old, "replaces", SURE)])
            }
            other => panic!("unexpected request {other}"),
        }
    });
    let setup = Setup::new(&server);
    let (orsa, ids) = {
        let mut library = setup.lib();
        (project(&mut library, "Orsa"), meetings(&mut library, 3))
    };
    let old = decision_said_to_stand(&setup, orsa, ids[0]);

    setup.read(ids[1], &[NEW_DATE]);
    {
        let library = setup.lib();
        assert_eq!(
            library.item(old).unwrap().item.state,
            ItemState::Active,
            "replaced on its own after the user said it stands"
        );
        assert!(library.open_doubts().unwrap().is_empty());
        assert!(recorded(&library, "Il lancio di Orsa slitta al 19 maggio"));
    }

    // Another meeting replaces it with yet another decision: the newer decision is
    // recorded, the old one stands.
    setup.read(ids[2], &[LATER_DATE]);
    setup.runner.stop();
    let library = setup.lib();
    assert_eq!(library.item(old).unwrap().item.state, ItemState::Active);
    assert!(library.open_doubts().unwrap().is_empty());
    let decisions: Vec<String> = library
        .items(&ItemFilter {
            kind: Some(ItemKind::Decision),
            ..ItemFilter::default()
        })
        .unwrap()
        .into_iter()
        .map(|i| i.item.text)
        .collect();
    assert!(
        decisions.contains(&"Il lancio di Orsa va al 26 maggio".to_owned()),
        "{decisions:?}"
    );
}

const LATER_DATE: &str = "Il lancio di Orsa va al 26 maggio, dopo il collaudo.";

/// The launch date the user accepted from `meeting` ([`DATE`], unsure), then told the
/// maintenance pass it stands against a newer decision.
fn decision_said_to_stand(setup: &Setup, orsa: Id, meeting: Id) -> Id {
    setup.read(meeting, &[DATE]);
    let doubts = asked_in_0_2_2(setup, meeting);
    let mut library = setup.lib();
    assert_eq!(doubts.len(), 1, "{doubts:#?}");
    assert_eq!(doubts[0].kind, DoubtKind::Item);
    library
        .answer_doubt(doubts[0].id, DoubtAnswer::choose("yes"))
        .unwrap();
    let old = library
        .items(&ItemFilter {
            kind: Some(ItemKind::Decision),
            ..ItemFilter::default()
        })
        .unwrap()
        .pop()
        .unwrap()
        .item
        .id;
    let newer = create(
        &mut library,
        TargetKind::Item,
        json!({"kind": "decision", "text": "Il lancio di Orsa è a giugno",
               "project_id": orsa.to_string()}),
    );
    let replace = NewChange::update(
        Actor::User,
        TargetKind::Item,
        old,
        fields(json!({"state": "replaced", "replaced_by_id": newer.to_string()})),
    );
    answered_maintenance_doubt(
        &mut library,
        DoubtKind::ReplaceDecision,
        vec![("yes", Some(replace)), ("no", None)],
        "no",
    );
    old
}

/// A meeting with two decisions the model links to one the user said stands: both are
/// recorded, the old one stands, nothing is asked, and reading the meeting again records
/// nothing twice. (0.2.2 asked once, and left the queue as it was on a second read.)
#[test]
fn two_replacements_of_a_decision_said_to_stand_are_recorded_once_however_often_read() {
    const MOVED: &str = "Il lancio di Orsa slitta al 19 maggio";
    const TESTED: &str = "Il collaudo di Orsa decide la data del lancio";
    let server = MockServer::start_with(|request: &Recorded| {
        let first = user(request).contains("è fissato al 12 maggio");
        match step(request).as_str() {
            "meeting_summary" => summary(),
            "assignment" => assignment(&[(prompt_id(request, "Orsa"), SURE)]),
            "extraction" if first => extraction_with_decisions(
                json!([]),
                json!([decision(
                    "Il lancio di Orsa è il 12 maggio",
                    "fissato al 12 maggio",
                    UNSURE
                )]),
                json!([]),
            ),
            "extraction" => extraction_with_decisions(
                json!([]),
                json!([
                    decision(MOVED, "slitta al 19 maggio", SURE),
                    decision(TESTED, "per il collaudo", SURE)
                ]),
                json!([]),
            ),
            "filter" => keep_all(request),
            "linking" if first => links(&[]),
            "linking" => {
                let known = linking_list(request, "KNOWN ITEMS");
                let new = linking_list(request, "NEW ITEMS");
                let old = id_exact(&known, "Il lancio di Orsa è il 12 maggio");
                let moved = id_exact(&new, MOVED);
                let tested = id_exact(&new, TESTED);
                links(&[
                    (&moved, &old, "replaces", SURE),
                    (&tested, &old, "replaces", SURE),
                ])
            }
            other => panic!("unexpected request {other}"),
        }
    });
    let setup = Setup::new(&server);
    let (orsa, ids) = {
        let mut library = setup.lib();
        (project(&mut library, "Orsa"), meetings(&mut library, 2))
    };
    let old = decision_said_to_stand(&setup, orsa, ids[0]);
    let decisions = |library: &Library| -> Vec<(String, ItemState)> {
        let mut decisions: Vec<(String, ItemState)> = library
            .items(&ItemFilter {
                kind: Some(ItemKind::Decision),
                ..ItemFilter::default()
            })
            .unwrap()
            .into_iter()
            .map(|i| (i.item.text, i.item.state))
            .collect();
        decisions.sort_by(|a, b| a.0.cmp(&b.0));
        decisions
    };

    setup.read(ids[1], &[NEW_DATE]);
    let before = {
        let library = setup.lib();
        assert!(library.open_doubts().unwrap().is_empty());
        let before = decisions(&library);
        assert_eq!(before.len(), 4, "{before:#?}");
        assert!(before.contains(&(MOVED.to_owned(), ItemState::Active)));
        assert!(before.contains(&(TESTED.to_owned(), ItemState::Active)));
        before
    };

    setup.read(ids[1], &[NEW_DATE]);
    setup.runner.stop();
    let library = setup.lib();
    assert_eq!(library.item(old).unwrap().item.state, ItemState::Active);
    assert!(library.open_doubts().unwrap().is_empty());
    assert_eq!(decisions(&library), before);
}

// What 0.2.1 left open on a second read of a source (#171).

/// Another fair, said in a later transcription of [`FAIR`]: an action close to the stand
/// the user refused, from another sentence.
const BOLOGNA: &str = "A marzo serve anche lo stand per la fiera di Bologna, lo prenoto io.";
const STAND_BOLOGNA: &str = "Prenotare lo stand alla fiera di Bologna";

/// Answers "no" to the one doubt 0.2.2 asked after the latest run on `source`, about
/// creating an item with this text.
#[track_caller]
fn answer_no(setup: &Setup, source: Id, text: &str) {
    let doubts = asked_in_0_2_2(setup, source);
    assert_eq!(doubts.len(), 1, "{doubts:#?}");
    let doubt = item_doubt(&doubts, text).id;
    setup
        .lib()
        .answer_doubt(doubt, DoubtAnswer::choose("no"))
        .unwrap();
}

/// Answers "no" to the doubt 0.2.2 asked when the latest run on `source` said an action
/// that may be one the user refused: `text`, quoted `quote`, owned by `owner` (or by the
/// owner of the first action refused). The curator now leaves it out (ADR 0010), so the
/// doubt is made from that first refused one.
#[track_caller]
fn answer_no_to_left_out(
    setup: &Setup,
    source: Id,
    (text, quote): (&str, &str),
    owner: Option<&str>,
) {
    let mut library = setup.lib();
    assert!(
        actions_with_text(&library, text).is_empty(),
        "{text} was made"
    );
    assert!(library.open_doubts().unwrap().is_empty());
    let first = library.doubts_of_kind(DoubtKind::Item).unwrap();
    let mut change = proposal(&first[0]).clone();
    change.target_id = Some(Id::now_v7());
    change.after.insert("text".into(), text.into());
    if let Some(owner) = owner {
        let owner = library
            .people()
            .unwrap()
            .into_iter()
            .find(|p| p.name == owner)
            .unwrap_or_else(|| panic!("no {owner}"));
        change
            .after
            .insert("owner_id".into(), owner.id.to_string().into());
    }
    change.evidence = vec![NewEvidence {
        role: EvidenceRole::Opened,
        version_id: library.versions(source).unwrap().pop().unwrap().id,
        segment_id: None,
        recording_note_id: None,
        char_start: None,
        char_end: None,
        quote: quote.into(),
    }];
    let doubt = ask_as_0_2_2(&mut library, source, DoubtKind::Item, vec![change], vec![]);
    library
        .answer_doubt(doubt.id, DoubtAnswer::choose("no"))
        .unwrap();
}

/// #171 (1): "no" to the stand; the meeting transcribed again loses that quote, so the
/// stand said in other words was asked once more (0.2.2; it is now left out), and the
/// user said "no" again. A third read that also says another fair is judged by that last
/// answer, whose quote is still there: the old refusal, whose quote is gone, no longer
/// holds back everything close to it. The stand is not made, the other fair is.
#[test]
fn a_refusal_answered_again_in_other_words_no_longer_holds_back_the_rest() {
    let round = Arc::new(AtomicU32::new(0));
    let server = MockServer::start_with({
        let round = Arc::clone(&round);
        move |request: &Recorded| {
            let actions = match round.load(Ordering::SeqCst) {
                0 => json!([action(STAND, "Io", "open", "prenoto io lo stand", UNSURE)]),
                1 => json!([action(
                    STAND_REWORDED,
                    "Io",
                    "open",
                    "prenoto lo stand",
                    SURE
                )]),
                _ => json!([
                    action(STAND_REWORDED, "Io", "open", "prenoto lo stand", SURE),
                    action(
                        STAND_BOLOGNA,
                        "Io",
                        "open",
                        "lo stand per la fiera di Bologna, lo prenoto io",
                        SURE
                    ),
                ]),
            };
            match step(request).as_str() {
                "meeting_summary" => summary(),
                "assignment" => assignment(&[]),
                "extraction" => extraction(json!([]), actions),
                "filter" => keep_all(request),
                "linking" => links(&[]),
                other => panic!("unexpected request {other}"),
            }
        }
    });
    let setup = Setup::new(&server);
    let id = meetings(&mut setup.lib(), 1)[0];
    setup.read(id, &[FAIR]);
    answer_no(&setup, id, STAND);

    // Transcribed again: the refused quote is gone, so the stand in other words may be it.
    round.store(1, Ordering::SeqCst);
    setup.read(id, &[FAIR_RETRANSCRIBED]);
    answer_no_to_left_out(&setup, id, (STAND_REWORDED, "prenoto lo stand"), None);

    // Transcribed once more, with another fair: the stand stays refused, and the other
    // fair is not taken for it.
    round.store(2, Ordering::SeqCst);
    setup.read(id, &[FAIR_RETRANSCRIBED, BOLOGNA]);
    setup.runner.stop();
    let library = setup.lib();
    let doubts = library.open_doubts().unwrap();
    assert!(doubts.is_empty(), "asked a third time: {doubts:#?}");
    assert!(actions_with_text(&library, STAND_REWORDED).is_empty());
    assert_eq!(actions_with_text(&library, STAND_BOLOGNA).len(), 1);
}

/// #171 (2): a person the curator created and the user removed is not created again when
/// a later read of the meeting shortens the name ("Giulia", "Ferri" for "Giulia Ferri")
/// and nobody else goes by it. Another meeting that says "Giulia" still makes her: the
/// refusal is the source's.
#[test]
fn a_person_the_user_removed_stays_removed_when_the_model_shortens_the_name() {
    let server = MockServer::start_with(people_by_read(vec![
        json!([person_with_role(
            "Giulia Ferri",
            "Grafica",
            "Giulia Ferri della grafica"
        )]),
        json!([person_with_role(
            "Giulia",
            "Grafica",
            "Giulia Ferri della grafica"
        )]),
        json!([person("Ferri", "Giulia Ferri della grafica")]),
        json!([person_with_role(
            "Giulia",
            "Grafica",
            "Giulia della grafica"
        )]),
    ]));
    let setup = Setup::new(&server);
    let ids = meetings(&mut setup.lib(), 2);

    setup.read(ids[0], &[GIULIA]);
    {
        let mut library = setup.lib();
        let people = others(&library);
        let giulia = named(&people, "Giulia Ferri");
        assert_eq!(giulia.len(), 1, "{people:#?}");
        library
            .apply_change(NewChange::remove(
                Actor::User,
                TargetKind::Person,
                giulia[0].id,
            ))
            .unwrap();
    }

    // Read again, the name shortened to the first name, then to the surname.
    for short in ["Giulia", "Ferri"] {
        setup.read(ids[0], &[GIULIA]);
        let library = setup.lib();
        let people = others(&library);
        assert!(
            people.is_empty(),
            "the removed person came back as {short}: {people:#?}"
        );
        assert!(same_person(&library).is_empty());
    }

    // Another meeting is another source: its "Giulia" is made, as before.
    setup.read(ids[1], &["Giulia della grafica prepara le bozze."]);
    setup.runner.stop();
    let people = others(&setup.lib());
    assert_eq!(named(&people, "Giulia").len(), 1, "{people:#?}");
}

const GIULIA_INVOICES: &str = "Giulia dell'amministrazione manda le fatture.";

/// Removes the person called `name`, as the user does.
fn remove_person(setup: &Setup, name: &str) {
    let mut library = setup.lib();
    let people = others(&library);
    let found = named(&people, name);
    assert_eq!(found.len(), 1, "{people:#?}");
    library
        .apply_change(NewChange::remove(
            Actor::User,
            TargetKind::Person,
            found[0].id,
        ))
        .unwrap();
}

/// #171 (2), review S3: "Giulia Ferri" removed. A later read of the meeting that says a
/// "Giulia" somewhere else, about someone else, does not refuse her: only a shorter name
/// quoted where the removed person was is refused. Elsewhere it is a new name as any.
#[test]
fn a_short_name_said_elsewhere_is_not_the_removed_person() {
    let server = MockServer::start_with(people_by_read(vec![
        json!([person_with_role(
            "Giulia Ferri",
            "Grafica",
            "Giulia Ferri della grafica"
        )]),
        json!([person_with_role(
            "Giulia",
            "Amministrazione",
            "Giulia dell'amministrazione"
        )]),
    ]));
    let setup = Setup::new(&server);
    let id = meetings(&mut setup.lib(), 1)[0];
    setup.read(id, &[GIULIA]);
    remove_person(&setup, "Giulia Ferri");

    setup.read(id, &[GIULIA, GIULIA_INVOICES]);
    setup.runner.stop();
    let people = others(&setup.lib());
    assert_eq!(
        named(&people, "Giulia").len(),
        1,
        "a Giulia said elsewhere was refused: {people:#?}"
    );
}

/// The fake model for people and actions, a different reply on each read (the last one
/// from then on).
fn people_and_actions_by_read(
    replies: Vec<(Value, Value)>,
) -> impl Fn(&Recorded) -> Reply + Send + 'static {
    let read = AtomicU32::new(0);
    move |request: &Recorded| match step(request).as_str() {
        "meeting_summary" => summary(),
        "assignment" => assignment(&[]),
        "extraction" => {
            let at = read.fetch_add(1, Ordering::SeqCst) as usize;
            let (people, actions) = replies[at.min(replies.len() - 1)].clone();
            extraction(people, actions)
        }
        "filter" => keep_all(request),
        "linking" => links(&[]),
        other => panic!("unexpected request {other}"),
    }
}

const CATALOGUE: &str = "Preparare le bozze del catalogo";

/// #171 (2), second review A: "Giulia Ferri" removed. A later read gives "Giulia" only as
/// the owner of a new action, quoted where she was: she is not made again to own it.
#[test]
fn a_removed_person_does_not_come_back_as_a_short_owner_name() {
    let server = MockServer::start_with(people_and_actions_by_read(vec![
        (
            json!([person_with_role(
                "Giulia Ferri",
                "Grafica",
                "Giulia Ferri della grafica"
            )]),
            json!([]),
        ),
        (
            json!([]),
            json!([action(
                CATALOGUE,
                "Giulia",
                "open",
                "Giulia Ferri della grafica prepara le bozze del catalogo",
                SURE
            )]),
        ),
    ]));
    let setup = Setup::new(&server);
    let id = meetings(&mut setup.lib(), 1)[0];
    setup.read(id, &[GIULIA]);
    remove_person(&setup, "Giulia Ferri");

    setup.read(id, &[GIULIA]);
    setup.runner.stop();
    let library = setup.lib();
    let people = others(&library);
    assert!(
        people.is_empty(),
        "the removed person came back: {people:#?}"
    );
    let catalogue = actions_with_text(&library, CATALOGUE);
    assert_eq!(catalogue.len(), 1, "{catalogue:#?}");
    assert_eq!(catalogue[0].owner_id, None);
}

/// #171 (2), second review B: "Giulia Ferri" removed; the meeting transcribed again says
/// "Giulia della grafica", and the quote her creation added is no longer in the text. The
/// "Giulia" the model gives there may be her: refused, as nobody else goes by it.
#[test]
fn a_short_name_of_a_removed_person_stays_refused_when_transcribed_again() {
    let server = MockServer::start_with(people_by_read(vec![
        json!([person_with_role(
            "Giulia Ferri",
            "Grafica",
            "Giulia Ferri della grafica"
        )]),
        json!([person_with_role(
            "Giulia",
            "Grafica",
            "Giulia della grafica"
        )]),
    ]));
    let setup = Setup::new(&server);
    let id = meetings(&mut setup.lib(), 1)[0];
    setup.read(id, &[GIULIA]);
    remove_person(&setup, "Giulia Ferri");

    setup.read(id, &["Giulia della grafica prepara le bozze del catalogo."]);
    setup.runner.stop();
    let people = others(&setup.lib());
    assert!(
        people.is_empty(),
        "the removed person came back: {people:#?}"
    );
}

/// #171 (2), second review B: "Giulia Ferri" removed, her quote still in the text. A
/// "Giulia" quoted in another sentence (one the text has once) is placed by where it is,
/// not by its words: it is not where she was, so it is a new name as any.
#[test]
fn a_short_name_quoted_in_another_sentence_is_not_the_removed_person() {
    let server = MockServer::start_with(people_by_read(vec![
        json!([person_with_role(
            "Giulia Ferri",
            "Grafica",
            "Giulia Ferri della grafica"
        )]),
        json!([person("Giulia", "Giulia porta il caffè")]),
    ]));
    let setup = Setup::new(&server);
    let id = meetings(&mut setup.lib(), 1)[0];
    setup.read(id, &[GIULIA]);
    remove_person(&setup, "Giulia Ferri");

    setup.read(id, &["Giulia porta il caffè.", GIULIA]);
    setup.runner.stop();
    let people = others(&setup.lib());
    assert_eq!(
        named(&people, "Giulia").len(),
        1,
        "a Giulia said elsewhere was refused: {people:#?}"
    );
}

/// #171 (2), third review S2: "Giulia Ferri" removed, her quote still in the text. The
/// model quotes a later "Giulia" with the bare name, which the text has more than once
/// (in her quote too): where it is said is not known, so it may be her and is refused,
/// whichever sentence comes first.
fn a_bare_short_name(greeting_first: bool) {
    let server = MockServer::start_with(people_by_read(vec![
        json!([person_with_role(
            "Giulia Ferri",
            "Grafica",
            "Giulia Ferri della grafica"
        )]),
        json!([person("Giulia", "Giulia")]),
    ]));
    let setup = Setup::new(&server);
    let id = meetings(&mut setup.lib(), 1)[0];
    setup.read(id, &[GIULIA]);
    remove_person(&setup, "Giulia Ferri");

    let mut lines = vec!["Giulia: ciao a tutti.", GIULIA];
    if !greeting_first {
        lines.reverse();
    }
    setup.read(id, &lines);
    setup.runner.stop();
    let people = others(&setup.lib());
    assert!(
        people.is_empty(),
        "the removed person came back: {people:#?}"
    );
}

#[test]
fn a_bare_short_name_of_a_removed_person_is_refused_said_first() {
    a_bare_short_name(true);
}

#[test]
fn a_bare_short_name_of_a_removed_person_is_refused_said_last() {
    a_bare_short_name(false);
}

/// #171 (2), second review B: "Giulia Ferri" was made only as an action's owner, with no
/// quote of her own, and removed. A later read's "Giulia" cannot be placed against her:
/// refused, as nobody else goes by it.
#[test]
fn a_short_name_of_a_removed_person_made_without_a_quote_is_refused() {
    let server = MockServer::start_with(people_and_actions_by_read(vec![
        (
            json!([]),
            json!([action(
                CATALOGUE,
                "Giulia Ferri",
                "open",
                "Giulia Ferri della grafica prepara le bozze del catalogo",
                SURE
            )]),
        ),
        (
            json!([person_with_role(
                "Giulia",
                "Grafica",
                "Giulia Ferri della grafica"
            )]),
            json!([action(
                CATALOGUE,
                "Giulia Ferri",
                "open",
                "Giulia Ferri della grafica prepara le bozze del catalogo",
                SURE
            )]),
        ),
    ]));
    let setup = Setup::new(&server);
    let id = meetings(&mut setup.lib(), 1)[0];
    setup.read(id, &[GIULIA]);
    {
        let library = setup.lib();
        let people = others(&library);
        let giulia = named(&people, "Giulia Ferri");
        assert_eq!(giulia.len(), 1, "{people:#?}");
        assert!(
            quotes_of(&library, giulia[0].id).is_empty(),
            "made with a quote"
        );
    }
    remove_person(&setup, "Giulia Ferri");

    setup.read(id, &[GIULIA]);
    setup.runner.stop();
    let people = others(&setup.lib());
    assert!(
        people.is_empty(),
        "the removed person came back: {people:#?}"
    );
}

/// #171 (2), review N1: "Giulia Ferri" removed. A later read says "Giulia" where she was
/// quoted, and a new "Giulia Neri" elsewhere. "Giulia" stays refused whatever the order
/// of the two names; it is not taken for Giulia Neri, made in the same run.
fn a_short_name_beside_a_new_namesake(namesake_first: bool) {
    let mut second = vec![
        person_with_role("Giulia", "Grafica", "Giulia Ferri della grafica"),
        person("Giulia Neri", "Giulia Neri del marketing"),
    ];
    if namesake_first {
        second.reverse();
    }
    let server = MockServer::start_with(people_by_read(vec![
        json!([person_with_role(
            "Giulia Ferri",
            "Grafica",
            "Giulia Ferri della grafica"
        )]),
        Value::from(second),
    ]));
    let setup = Setup::new(&server);
    let id = meetings(&mut setup.lib(), 1)[0];
    setup.read(id, &[GIULIA]);
    remove_person(&setup, "Giulia Ferri");

    setup.read(id, &[GIULIA, "Giulia Neri del marketing porta le foto."]);
    setup.runner.stop();
    let library = setup.lib();
    let people = others(&library);
    assert!(named(&people, "Giulia").is_empty(), "{people:#?}");
    let neri = named(&people, "Giulia Neri");
    assert_eq!(neri.len(), 1, "{people:#?}");
    assert_eq!(
        quotes_of(&library, neri[0].id),
        ["Giulia Neri del marketing"]
    );
    assert!(
        same_person(&library).is_empty(),
        "{:#?}",
        same_person(&library)
    );
    // Refused, not taken for Giulia Neri.
    assert_eq!(setup.last_report().refused, 1, "{:#?}", setup.last_report());
}

#[test]
fn a_short_name_of_a_removed_person_stays_refused_before_a_new_namesake() {
    a_short_name_beside_a_new_namesake(false);
}

#[test]
fn a_short_name_of_a_removed_person_stays_refused_after_a_new_namesake() {
    a_short_name_beside_a_new_namesake(true);
}

const RADIO: &str = "Paola: per il piano di Orsa vanno sentite anche le radio locali.";
const PLAN_RADIO: &str = "Preparare il piano di comunicazione di Orsa anche per le radio";
const PLAN_RADIO_REWORDED: &str = "Preparare il piano di comunicazione di Orsa con le radio";

/// #171 (4): a meeting updates Paola's plan, so the plan has a quote from it. Read again,
/// it proposes another update: the doubt shows no quote, and the user says no. A third
/// read sure of that update, in other words, may be what they refused: not applied, and
/// recorded next to the plan (0.2.2 asked; ADR 0010). (0.2.1 applied it: the refusal had
/// no quote to compare and matched only the same question. The "no" to an update of the
/// plan holds it back, #178.)
#[test]
fn an_update_refused_in_a_doubt_without_a_quote_is_not_applied_when_reworded() {
    let round = Arc::new(AtomicU32::new(0));
    let server = MockServer::start_with({
        let round = Arc::clone(&round);
        move |request: &Recorded| {
            if let Some(reply) = plan_opened(request) {
                return reply;
            }
            let round = round.load(Ordering::SeqCst);
            let (text, said, known, confidence) = match round {
                0 => (
                    PLAN_PRINT,
                    "il piano di comunicazione di Orsa va esteso anche alla stampa",
                    PLAN_TEXT,
                    SURE,
                ),
                1 => (
                    PLAN_RADIO,
                    "vanno sentite anche le radio locali",
                    PLAN_PRINT,
                    UNSURE,
                ),
                _ => (
                    PLAN_RADIO_REWORDED,
                    "anche le radio locali",
                    PLAN_PRINT,
                    SURE,
                ),
            };
            match step(request).as_str() {
                "meeting_summary" => summary(),
                "assignment" => assignment(&[(prompt_id(request, "Orsa"), SURE)]),
                "extraction" => extraction(
                    json!([person("Paola Neri", "Paola")]),
                    json!([action(text, "Paola Neri", "open", said, SURE)]),
                ),
                "filter" => keep_all(request),
                "linking" => {
                    let known = id_exact(&linking_list(request, "KNOWN ITEMS"), known);
                    let new = id_exact(&linking_list(request, "NEW ITEMS"), text);
                    links(&[(&new, &known, "updates", confidence)])
                }
                other => panic!("unexpected request {other}"),
            }
        }
    });
    let setup = Setup::new(&server);
    let ids = {
        let mut library = setup.lib();
        project(&mut library, "Orsa");
        meetings(&mut library, 2)
    };
    setup.read(ids[0], &[PLAN]);
    setup.read(ids[1], &[PLAN_WIDER]);
    let plan = {
        let library = setup.lib();
        let plan = actions_with_text(&library, PLAN_PRINT).pop().unwrap().id;
        assert!(library.open_doubts().unwrap().is_empty());
        plan
    };

    // Transcribed again with one more line: another update, unsure, asked by 0.2.2
    // without a quote.
    round.store(1, Ordering::SeqCst);
    setup.read(ids[1], &[PLAN_WIDER, RADIO]);
    {
        assert!(setup.lib().open_doubts().unwrap().is_empty());
        let item = setup.lib().item(plan).unwrap().item;
        let doubt = update_asked_in_0_2_2(&setup, ids[1], &item, PLAN_RADIO);
        assert!(doubt.evidence.is_empty(), "{doubt:#?}");
        setup
            .lib()
            .answer_doubt(doubt.id, DoubtAnswer::choose("no"))
            .unwrap();
    }

    // Read again, sure of the same update in other words.
    round.store(2, Ordering::SeqCst);
    setup.read(ids[1], &[PLAN_WIDER, RADIO]);
    setup.runner.stop();
    let library = setup.lib();
    assert_eq!(
        library.item(plan).unwrap().item.text,
        PLAN_PRINT,
        "the update the user refused, reworded, was applied"
    );
    assert!(library.open_doubts().unwrap().is_empty());
    // The meeting's own item, which the "no" made, is found again: nothing twice.
    let radio: Vec<String> = library
        .items(&ItemFilter::default())
        .unwrap()
        .into_iter()
        .map(|i| i.item.text)
        .filter(|t| t.contains("radio"))
        .collect();
    assert_eq!(radio, [PLAN_RADIO]);
}

const BOOKING: &str = "Occuparsi della prenotazione per Orsa";

/// #171 (5): "no" to the stand, quoted "prenoto io lo stand alla fiera". A later read of
/// the same text, sure of it, quotes "lo stand alla fiera e stampo": the two quotes
/// overlap without one holding the other, and fall at the same place, so the stand in
/// other words stays refused. Another read finds there an action in words that share
/// little with the stand's: it may be the stand, so it is not made on its own (0.2.2
/// asked; the curator now leaves it out, ADR 0010).
#[test]
fn a_refusal_said_again_at_the_same_place_is_recognised() {
    let round = Arc::new(AtomicU32::new(0));
    let server = MockServer::start_with({
        let round = Arc::clone(&round);
        move |request: &Recorded| {
            let (text, said, confidence) = match round.load(Ordering::SeqCst) {
                0 => (STAND, "prenoto io lo stand alla fiera", UNSURE),
                1 => (STAND_REWORDED, "lo stand alla fiera e stampo", SURE),
                _ => (BOOKING, "Per Orsa prenoto io", SURE),
            };
            match step(request).as_str() {
                "meeting_summary" => summary(),
                "assignment" => assignment(&[]),
                "extraction" => extraction(
                    json!([]),
                    json!([action(text, "Io", "open", said, confidence)]),
                ),
                "filter" => keep_all(request),
                "linking" => links(&[]),
                other => panic!("unexpected request {other}"),
            }
        }
    });
    let setup = Setup::new(&server);
    let id = meetings(&mut setup.lib(), 1)[0];
    setup.read(id, &[FAIR]);
    answer_no(&setup, id, STAND);

    round.store(1, Ordering::SeqCst);
    setup.read(id, &[FAIR]);
    {
        let library = setup.lib();
        assert!(
            actions_with_text(&library, STAND_REWORDED).is_empty(),
            "the refused stand, quoted in an overlapping stretch, was made"
        );
        assert!(library.open_doubts().unwrap().is_empty());
    }

    round.store(2, Ordering::SeqCst);
    setup.read(id, &[FAIR]);
    setup.runner.stop();
    let library = setup.lib();
    assert!(
        actions_with_text(&library, BOOKING).is_empty(),
        "an action said where the refused stand is was made on its own"
    );
    let doubts = library.open_doubts().unwrap();
    assert!(doubts.is_empty(), "{doubts:#?}");
}

const STAND_ORSA: &str = "Prenotare lo stand alla fiera di Orsa";

/// #171 (1), review B1: the stand refused twice, the second time in other words. A fourth
/// transcription says neither refused quote; the stand in words close to the first ones
/// may be it: not made on its own (0.2.2 asked; now left out, ADR 0010). The later answer
/// retires the first only while its own quote still says where the refused change is.
#[test]
fn a_refusal_whose_later_answer_is_gone_too_still_holds() {
    let round = Arc::new(AtomicU32::new(0));
    let server = MockServer::start_with({
        let round = Arc::clone(&round);
        move |request: &Recorded| {
            let (text, said, confidence) = match round.load(Ordering::SeqCst) {
                0 => (STAND, "prenoto io lo stand", UNSURE),
                1 => (STAND_REWORDED, "prenoto lo stand", SURE),
                _ => (STAND_ORSA, "lo stand alla fiera lo prenoto io", SURE),
            };
            match step(request).as_str() {
                "meeting_summary" => summary(),
                "assignment" => assignment(&[]),
                "extraction" => extraction(
                    json!([]),
                    json!([action(text, "Io", "open", said, confidence)]),
                ),
                "filter" => keep_all(request),
                "linking" => links(&[]),
                other => panic!("unexpected request {other}"),
            }
        }
    });
    let setup = Setup::new(&server);
    let id = meetings(&mut setup.lib(), 1)[0];
    setup.read(id, &[FAIR]);
    answer_no(&setup, id, STAND);
    round.store(1, Ordering::SeqCst);
    setup.read(id, &[FAIR_RETRANSCRIBED]);
    answer_no_to_left_out(&setup, id, (STAND_REWORDED, "prenoto lo stand"), None);

    round.store(2, Ordering::SeqCst);
    setup.read(id, &["Per Orsa, lo stand alla fiera lo prenoto io."]);
    setup.runner.stop();
    let library = setup.lib();
    assert!(
        actions_with_text(&library, STAND_ORSA).is_empty(),
        "the stand, refused twice, was made on its own"
    );
    let doubts = library.open_doubts().unwrap();
    assert!(doubts.is_empty(), "{doubts:#?}");
}

/// #171 (1), review S1: "no" to Anna's report; transcribed again, the report to the client
/// for Luca was asked (it may be it; 0.2.2) and refused too. That later "no" is about
/// another owner, so it does not retire the first: Anna's report in other words may be
/// it, and is not made (0.2.2 asked; now left out, ADR 0010).
#[test]
fn a_refusal_is_not_retired_by_a_later_one_for_another_owner() {
    let round = Arc::new(AtomicU32::new(0));
    let server = MockServer::start_with({
        let round = Arc::clone(&round);
        move |request: &Recorded| {
            let (text, owner, said, confidence) = match round.load(Ordering::SeqCst) {
                0 => ("Mandare il report", "Anna", "Anna manda il report", UNSURE),
                1 => (
                    "Mandare il report al cliente",
                    "Luca",
                    "Luca manda il report al cliente",
                    SURE,
                ),
                _ => (
                    "Inviare il report",
                    "Anna",
                    "Anna, il report lo manda venerdì",
                    SURE,
                ),
            };
            match step(request).as_str() {
                "meeting_summary" => summary(),
                "assignment" => assignment(&[]),
                "extraction" => extraction(
                    json!([]),
                    json!([action(text, owner, "open", said, confidence)]),
                ),
                "filter" => keep_all(request),
                "linking" => links(&[]),
                other => panic!("unexpected request {other}"),
            }
        }
    });
    let setup = Setup::new(&server);
    let id = meetings(&mut setup.lib(), 1)[0];
    let lines = [
        "Anna, il report lo manda venerdì.",
        "Luca manda il report al cliente.",
    ];
    setup.read(id, &["Anna manda il report venerdì."]);
    answer_no(&setup, id, "Mandare il report");
    round.store(1, Ordering::SeqCst);
    setup.read(id, &lines);
    answer_no_to_left_out(
        &setup,
        id,
        (
            "Mandare il report al cliente",
            "Luca manda il report al cliente",
        ),
        Some("Luca"),
    );

    round.store(2, Ordering::SeqCst);
    setup.read(id, &lines);
    setup.runner.stop();
    let library = setup.lib();
    assert!(
        actions_with_text(&library, "Inviare il report").is_empty(),
        "Anna's report, refused, was made on its own"
    );
    let doubts = library.open_doubts().unwrap();
    assert!(doubts.is_empty(), "{doubts:#?}");
}

const PLAN_WITH_LUCA: &str = "Preparare il piano di comunicazione di Orsa con Luca";
const LUCA_TAKES_PLAN: &str = "Luca Bianchi prende il piano di comunicazione di Orsa.";
const LUCA_TAKES_PLAN_DUE: &str =
    "Luca Bianchi prende il piano di comunicazione di Orsa, da consegnare il 12 dicembre.";

/// #171 (5), review S2: in a note, "no" to an update of Paola's plan quoted "Luca Bianchi
/// prende il piano" (a new owner). The user adds a deadline to that sentence; the re-read
/// proposes only the deadline, quoted in a stretch that overlaps the refused one without
/// holding it. It may be news, not the refused change: neither dropped nor applied, but
/// recorded next to the plan (0.2.2 asked; ADR 0010), once however often it is read.
#[test]
fn an_update_quoted_across_a_refused_one_is_recorded_not_dropped() {
    let server = MockServer::start_with(|request: &Recorded| {
        if let Some(reply) = plan_opened(request) {
            return reply;
        }
        let due = user(request).contains("12 dicembre");
        let (action, confidence) = if due {
            let mut due = action(
                PLAN_TEXT,
                "Luca Bianchi",
                "open",
                "il piano di comunicazione di Orsa, da consegnare il 12 dicembre",
                SURE,
            );
            due["owner"] = Value::Null;
            due["due_on"] = json!("2026-12-12");
            (due, SURE)
        } else {
            let luca = action(
                PLAN_WITH_LUCA,
                "Luca Bianchi",
                "open",
                "Luca Bianchi prende il piano",
                SURE,
            );
            (luca, UNSURE)
        };
        let new_text = action["text"].as_str().unwrap().to_owned();
        match step(request).as_str() {
            "assignment" => assignment(&[(prompt_id(request, "Orsa"), SURE)]),
            "extraction" => extraction(
                json!([person("Luca Bianchi", "Luca Bianchi")]),
                json!([action]),
            ),
            "filter" => keep_all(request),
            "linking" => {
                let known = linking_list(request, "KNOWN ITEMS");
                let new = linking_list(request, "NEW ITEMS");
                let plan = id_exact(&known, PLAN_TEXT);
                let found = id_exact(&new, &new_text);
                links(&[(&found, &plan, "updates", confidence)])
            }
            other => panic!("unexpected request {other}"),
        }
    });
    let setup = Setup::new(&server);
    let meeting = {
        let mut library = setup.lib();
        project(&mut library, "Orsa");
        create(
            &mut library,
            TargetKind::Person,
            json!({"name": "Luca Bianchi"}),
        );
        meetings(&mut library, 1)[0]
    };
    setup.read(meeting, &[PLAN]);
    let plan = actions_with_text(&setup.lib(), PLAN_TEXT).pop().unwrap().id;
    let note = setup
        .lib()
        .import_note("Piano", LUCA_TAKES_PLAN, ManualClock::START)
        .unwrap()
        .unwrap()
        .id;
    setup.read_note(note);
    decline(&setup, note, plan, PLAN_WITH_LUCA, Operation::Update);
    setup.lib().save_note(note, LUCA_TAKES_PLAN_DUE).unwrap();

    setup.read_note(note);
    let deadlines = |library: &Library| -> Vec<Option<String>> {
        let mut deadlines: Vec<Option<String>> = actions_with_text(library, PLAN_TEXT)
            .into_iter()
            .map(|a| a.due_on)
            .collect();
        deadlines.sort();
        deadlines
    };
    let recorded = {
        let library = setup.lib();
        assert_eq!(library.item(plan).unwrap().item.due_on, None);
        assert!(library.open_doubts().unwrap().is_empty());
        let recorded = deadlines(&library);
        assert_eq!(
            recorded,
            [None, Some("2026-12-12".to_owned())],
            "the deadline was dropped"
        );
        recorded
    };

    // Queued again as it is: nothing is recorded twice, nothing is asked.
    setup.read_note(note);
    setup.runner.stop();
    let library = setup.lib();
    assert_eq!(library.item(plan).unwrap().item.due_on, None);
    assert!(library.open_doubts().unwrap().is_empty());
    assert_eq!(deadlines(&library), recorded);
}

const OPENS_ROSSI: &str = "Marco Rossi apre la riunione.";
const ROSSI_AGREES: &str = "Rossi conferma il budget.";

/// #171 (6): the meeting named Marco Rossi (alias "Marco", like Marco Bianchi). Read
/// again, it says "Rossi", his alone, and "Marco", which either may be. "Rossi" is Rossi,
/// so "Marco" is someone the run names otherwise: a new person with a question, as on a
/// first read, whatever the order of the names in the extraction.
fn a_short_name_beside_a_surname(surname_first: bool) {
    let mut second = vec![
        person("Marco", "Marco dice"),
        person("Rossi", "Rossi conferma"),
    ];
    if surname_first {
        second.reverse();
    }
    let second_read = Arc::new(AtomicBool::new(false));
    let server = MockServer::start_with(people_reads(
        &second_read,
        json!([person("Marco Rossi", "Marco Rossi apre")]),
        Value::from(second),
    ));
    let setup = Setup::new(&server);
    let (rossi, id) = {
        let mut library = setup.lib();
        let rossi = create(
            &mut library,
            TargetKind::Person,
            json!({"name": "Marco Rossi", "aliases": ["Marco"]}),
        );
        create(
            &mut library,
            TargetKind::Person,
            json!({"name": "Marco Bianchi", "aliases": ["Marco"]}),
        );
        (rossi, meetings(&mut library, 1)[0])
    };
    setup.read(id, &[OPENS_ROSSI]);
    second_read.store(true, Ordering::SeqCst);
    setup.read(id, &[OPENS_ROSSI, MARCO, ROSSI_AGREES]);
    setup.runner.stop();

    let library = setup.lib();
    let people = others(&library);
    assert!(
        named(&people, "Rossi").is_empty(),
        "\"Rossi\" not taken for Marco Rossi: {people:#?}"
    );
    let marco = named(&people, "Marco");
    assert_eq!(marco.len(), 1, "{people:#?}");
    let doubts = same_person(&library);
    assert_eq!(doubts.len(), 1, "{doubts:#?}");
    assert_eq!(proposal(&doubts[0]).target_id, Some(marco[0].id));
    assert_eq!(quotes_of(&library, rossi), ["Marco Rossi apre"]);
}

#[test]
fn a_short_name_beside_a_surname_is_someone_else_when_said_first() {
    a_short_name_beside_a_surname(false);
}

#[test]
fn a_short_name_beside_a_surname_is_someone_else_when_said_last() {
    a_short_name_beside_a_surname(true);
}

const PLAN_DUE: &str =
    "Paola Neri: il piano di comunicazione di Orsa va consegnato entro il 12 dicembre.";

/// The plan's own words, as a model may write them again: the same text once folded.
const PLAN_TEXT_AGAIN: &str = "preparare il piano di comunicazione di Orsa.";

/// The fake model for news about Paola's plan, by the line a meeting says: its opening
/// (unsure, a doubt the user accepts), a wider plan (an update of its text, unsure), Luca
/// following it in its own words (a new owner, sure; before any deadline in the text), a
/// deadline in the plan's own words (unsure for the 5th, sure otherwise), the plan said
/// again in its own words with no owner or deadline (sure) or the radio (an update of its
/// text, sure).
fn plan_deadlines(request: &Recorded) -> Reply {
    {
        let text = user(request);
        let deadline = ["5", "12", "19"]
            .into_iter()
            .find(|day| text.contains(&format!("entro il {day} dicembre")));
        let (action, relation_confidence) = if text.contains("preparo io il piano") {
            let opens = action(
                PLAN_TEXT,
                "Paola Neri",
                "open",
                "preparo io il piano di comunicazione di Orsa entro venerdì",
                UNSURE,
            );
            (opens, None)
        } else if text.contains("va esteso anche alla stampa") {
            let wider = action(
                PLAN_PRINT,
                "Paola Neri",
                "open",
                "il piano di comunicazione di Orsa va esteso anche alla stampa",
                SURE,
            );
            (wider, Some(UNSURE))
        } else if text.contains("lo segue Luca") {
            let luca = action(
                PLAN_TEXT_AGAIN,
                "Luca Bianchi",
                "open",
                "il piano di comunicazione di Orsa lo segue Luca Bianchi",
                SURE,
            );
            (luca, Some(SURE))
        } else if let Some(day) = deadline {
            let mut due = action(
                PLAN_TEXT_AGAIN,
                "Paola Neri",
                "open",
                &format!("il piano di comunicazione di Orsa va consegnato entro il {day} dicembre"),
                SURE,
            );
            due["due_on"] = json!(format!("2026-12-{day:0>2}"));
            (due, Some(if day == "5" { UNSURE } else { SURE }))
        } else if text.contains("se ne riparla") {
            let mut again = action(
                PLAN_TEXT_AGAIN,
                "Paola Neri",
                "open",
                PLAN_SAID_AGAIN_QUOTE,
                SURE,
            );
            again["owner"] = Value::Null;
            (again, Some(SURE))
        } else {
            let radio = action(
                PLAN_FOR_RADIO.text,
                "Paola Neri",
                "open",
                PLAN_FOR_RADIO.said,
                SURE,
            );
            (radio, Some(SURE))
        };
        let new_text = action["text"].as_str().unwrap().to_owned();
        match step(request).as_str() {
            "meeting_summary" => summary(),
            "assignment" => assignment(&[(prompt_id(request, "Orsa"), SURE)]),
            "extraction" => {
                extraction(json!([person("Paola Neri", "Paola Neri")]), json!([action]))
            }
            "filter" => keep_all(request),
            "linking" => match relation_confidence {
                None => links(&[]),
                Some(confidence) => {
                    let known = linking_list(request, "KNOWN ITEMS");
                    let new = linking_list(request, "NEW ITEMS");
                    let plan = id_exact(&known, PLAN_TEXT);
                    let found = id_exact(&new, &new_text);
                    links(&[(&found, &plan, "updates", confidence)])
                }
            },
            other => panic!("unexpected request {other}"),
        }
    }
}

/// S2 of the review of #191: "no" to an update of Paola's plan that changed its text means
/// "this is a separate item". A later meeting sure of a deadline for the plan, in the
/// plan's own words, changes no field the user declined: it is applied, and the text the
/// model wrote with other case and punctuation does not replace the plan's. One that
/// changes the text again is not applied.
#[test]
fn a_declined_update_holds_only_for_the_fields_it_changed() {
    let server = MockServer::start_with(plan_deadlines);
    let setup = Setup::new(&server);
    let ids = {
        let mut library = setup.lib();
        project(&mut library, "Orsa");
        meetings(&mut library, 4)
    };
    let plan = accept_the_plan(&setup, ids[0]);
    setup.read(
        ids[1],
        &["Paola Neri: il piano di comunicazione di Orsa va esteso anche alla stampa."],
    );
    decline(&setup, ids[1], plan, PLAN_PRINT, Operation::Update);

    setup.read(ids[2], &[PLAN_DUE]);
    {
        let library = setup.lib();
        let item = library.item(plan).unwrap().item;
        assert_eq!(
            item.due_on.as_deref(),
            Some("2026-12-12"),
            "a deadline was asked about after a \"no\" to another text: {:#?}",
            library.open_doubts().unwrap()
        );
        assert_eq!(item.text, PLAN_TEXT);
        assert!(doubts_about(&library, plan, Operation::Update).is_empty());
    }

    // A new text is what the user declined: not applied, and the meeting's action is
    // recorded next to the plan (0.2.2 asked; ADR 0010).
    setup.read(
        ids[3],
        &["Paola Neri: il piano di comunicazione di Orsa include anche la radio."],
    );
    setup.runner.stop();
    let library = setup.lib();
    assert_eq!(library.item(plan).unwrap().item.text, PLAN_TEXT);
    assert!(library.open_doubts().unwrap().is_empty());
    assert!(recorded(&library, PLAN_FOR_RADIO.text));
}

/// S2, the other way: "no" to a deadline for Paola's plan. A later meeting sure of another
/// deadline changes the field the user declined: not applied, and recorded next to the
/// plan (0.2.2 asked; ADR 0010).
#[test]
fn a_declined_deadline_keeps_a_later_deadline_off_the_plan() {
    let server = MockServer::start_with(plan_deadlines);
    let setup = Setup::new(&server);
    let ids = {
        let mut library = setup.lib();
        project(&mut library, "Orsa");
        meetings(&mut library, 3)
    };
    let plan = accept_the_plan(&setup, ids[0]);
    setup.read(
        ids[1],
        &["Paola Neri: il piano di comunicazione di Orsa va consegnato entro il 5 dicembre."],
    );
    decline(&setup, ids[1], plan, PLAN_TEXT_AGAIN, Operation::Update);

    setup.read(
        ids[2],
        &["Paola Neri: il piano di comunicazione di Orsa va consegnato entro il 19 dicembre."],
    );
    setup.runner.stop();
    let library = setup.lib();
    assert_eq!(library.item(plan).unwrap().item.due_on, None);
    assert!(library.open_doubts().unwrap().is_empty());
    let due: Vec<Option<String>> = actions_with_text(&library, PLAN_TEXT_AGAIN)
        .into_iter()
        .map(|a| a.due_on)
        .collect();
    assert!(due.contains(&Some("2026-12-19".to_owned())), "{due:?}");
}

const PLAN_SAID_AGAIN_QUOTE: &str = "il piano di comunicazione di Orsa se ne riparla";

/// #171, review D (third review S1): another meeting, sure, says Paola's plan again in
/// its own words with other case and punctuation, no owner and no deadline. The update
/// changes nothing: nothing is written on the plan, not even the quote, and nothing is
/// asked, however often the meeting is read.
#[test]
fn an_update_that_changes_nothing_writes_nothing() {
    let server = MockServer::start_with(plan_deadlines);
    let setup = Setup::new(&server);
    let ids = {
        let mut library = setup.lib();
        project(&mut library, "Orsa");
        meetings(&mut library, 2)
    };
    let plan = accept_the_plan(&setup, ids[0]);
    let (quotes, history) = {
        let library = setup.lib();
        (
            library.item(plan).unwrap().evidence.len(),
            library.history(TargetKind::Item, plan).unwrap().len(),
        )
    };

    for _ in 0..2 {
        setup.read(
            ids[1],
            &["Paola Neri: il piano di comunicazione di Orsa se ne riparla."],
        );
        let library = setup.lib();
        let now = library.item(plan).unwrap();
        assert_eq!(now.item.text, PLAN_TEXT);
        assert_eq!(now.item.due_on, None);
        assert_eq!(now.evidence.len(), quotes, "{:#?}", now.evidence);
        assert_eq!(
            library.history(TargetKind::Item, plan).unwrap().len(),
            history
        );
        assert!(
            library.open_doubts().unwrap().is_empty(),
            "{:#?}",
            library.open_doubts().unwrap()
        );
    }
    setup.runner.stop();
}

const LUCA_TAKES_RADIO: &str =
    "Luca Bianchi: il piano di comunicazione di Orsa lo prendo io, anche per le radio.";
const LUCA_FOLLOWS_PLAN: &str = "Luca Bianchi: il piano di comunicazione di Orsa lo seguo io.";

/// The fake model for Paola's plan handed to Luca: its opening (unsure, a doubt the user
/// accepts), Luca taking it for the radio too (a new text and owner, sure), or Luca
/// following it in the plan's own words (a new owner only, sure).
fn plan_to_luca(request: &Recorded) -> Reply {
    let text = user(request);
    let (people, action, link) = if text.contains("preparo io il piano") {
        let opens = action(
            PLAN_TEXT,
            "Paola Neri",
            "open",
            "preparo io il piano di comunicazione di Orsa entro venerdì",
            UNSURE,
        );
        (json!([person("Paola Neri", "Paola Neri")]), opens, false)
    } else if text.contains("anche per le radio") {
        let radio = action(
            PLAN_RADIO,
            "Luca Bianchi",
            "open",
            "il piano di comunicazione di Orsa lo prendo io, anche per le radio",
            SURE,
        );
        (json!([person("Luca Bianchi", "Luca Bianchi")]), radio, true)
    } else {
        let follows = action(
            PLAN_TEXT_AGAIN,
            "Luca Bianchi",
            "open",
            "il piano di comunicazione di Orsa lo seguo io",
            SURE,
        );
        (
            json!([person("Luca Bianchi", "Luca Bianchi")]),
            follows,
            true,
        )
    };
    let new_text = action["text"].as_str().unwrap().to_owned();
    match step(request).as_str() {
        "meeting_summary" => summary(),
        "assignment" => assignment(&[(prompt_id(request, "Orsa"), SURE)]),
        "extraction" => extraction(people, json!([action])),
        "filter" => keep_all(request),
        "linking" if link => {
            let known = linking_list(request, "KNOWN ITEMS");
            let new = linking_list(request, "NEW ITEMS");
            let plan = id_exact(&known, PLAN_TEXT);
            let found = id_exact(&new, &new_text);
            links(&[(&found, &plan, "updates", SURE)])
        }
        "linking" => links(&[]),
        other => panic!("unexpected request {other}"),
    }
}

/// #171, third review S1: a meeting, sure, gave Paola's plan a new text and Luca as
/// owner; the user undid that update. Transcribed again, the meeting gives Luca as owner
/// in the plan's own words: the field guard keeps the owner the user put back, and the
/// update, left with no field, writes nothing, not even the meeting's quote.
#[test]
fn an_update_the_field_guard_empties_writes_nothing() {
    let server = MockServer::start_with(plan_to_luca);
    let setup = Setup::new(&server);
    let ids = {
        let mut library = setup.lib();
        project(&mut library, "Orsa");
        meetings(&mut library, 2)
    };
    let plan = accept_the_plan(&setup, ids[0]);
    let paola = setup.lib().item(plan).unwrap().item.owner_id;
    setup.read(ids[1], &[LUCA_TAKES_RADIO]);
    let (quotes, history) = {
        let mut library = setup.lib();
        assert_eq!(library.item(plan).unwrap().item.text, PLAN_RADIO);
        let update = library
            .history(TargetKind::Item, plan)
            .unwrap()
            .into_iter()
            .rev()
            .find(|c| c.source_id == Some(ids[1]) && c.state == ChangeState::Applied)
            .unwrap();
        library.undo_change(update.id).unwrap();
        let now = library.item(plan).unwrap();
        assert_eq!(now.item.text, PLAN_TEXT);
        assert_eq!(now.item.owner_id, paola);
        (
            now.evidence.len(),
            library.history(TargetKind::Item, plan).unwrap().len(),
        )
    };

    setup.read(ids[1], &[LUCA_FOLLOWS_PLAN]);
    setup.runner.stop();
    let library = setup.lib();
    let now = library.item(plan).unwrap();
    assert_eq!(now.item.owner_id, paola);
    assert_eq!(now.evidence.len(), quotes, "{:#?}", now.evidence);
    assert_eq!(
        library.history(TargetKind::Item, plan).unwrap().len(),
        history,
        "{:#?}",
        library.history(TargetKind::Item, plan).unwrap()
    );
    assert!(library.open_doubts().unwrap().is_empty());
}

/// Sets the plan's deadline by hand, as the user does; returns its quotes and changes.
fn deadline_by_hand(setup: &Setup, plan: Id) -> (usize, usize) {
    let mut library = setup.lib();
    library
        .apply_change(NewChange::update(
            Actor::User,
            TargetKind::Item,
            plan,
            fields(json!({"due_on": "2026-12-20"})),
        ))
        .unwrap();
    (
        library.item(plan).unwrap().evidence.len(),
        library.history(TargetKind::Item, plan).unwrap().len(),
    )
}

/// After a meeting sure of a deadline the user set otherwise by hand: the deadline is
/// the user's, the meeting's quote is attached to the plan (one change, no field), and
/// nothing is asked.
#[track_caller]
fn only_the_quote_attached(setup: &Setup, plan: Id, (quotes, history): (usize, usize)) {
    let library = setup.lib();
    let now = library.item(plan).unwrap();
    assert_eq!(now.item.due_on.as_deref(), Some("2026-12-20"));
    assert_eq!(now.evidence.len(), quotes + 1, "{:#?}", now.evidence);
    let changes = library.history(TargetKind::Item, plan).unwrap();
    assert_eq!(changes.len(), history + 1, "{changes:#?}");
    assert!(changes.last().unwrap().after.is_empty(), "{changes:#?}");
    assert!(
        library.open_doubts().unwrap().is_empty(),
        "{:#?}",
        library.open_doubts().unwrap()
    );
}

/// #171, fourth review (2): the user set the plan's deadline by hand; another meeting,
/// sure, gives another deadline. The field guard keeps the user's, and the meeting's
/// quote is still attached: it shows the meeting under the plan, and counts as news of
/// it for the maintenance pass.
#[test]
fn an_update_from_another_source_the_guard_empties_still_adds_its_quote() {
    let server = MockServer::start_with(plan_deadlines);
    let setup = Setup::new(&server);
    let ids = {
        let mut library = setup.lib();
        project(&mut library, "Orsa");
        meetings(&mut library, 2)
    };
    let plan = accept_the_plan(&setup, ids[0]);
    let before = deadline_by_hand(&setup, plan);

    setup.read(ids[1], &[PLAN_DUE]);
    setup.runner.stop();
    only_the_quote_attached(&setup, plan, before);
}

/// #171, fourth review (3): the meeting, read once, said nothing of the plan; the user
/// set the plan's deadline by hand. Transcribed again, the meeting gives another deadline:
/// the user undid nothing of this meeting on the plan, so its quote is attached, as for
/// any source.
#[test]
fn an_update_from_the_same_source_the_guard_empties_adds_its_quote_without_an_undo() {
    let server = MockServer::start_with(plan_deadlines);
    let setup = Setup::new(&server);
    let ids = {
        let mut library = setup.lib();
        project(&mut library, "Orsa");
        meetings(&mut library, 2)
    };
    let plan = accept_the_plan(&setup, ids[0]);
    setup.read(ids[1], &[PLAN_SAID_AGAIN]);
    let before = deadline_by_hand(&setup, plan);

    setup.read(ids[1], &[PLAN_DUE]);
    setup.runner.stop();
    only_the_quote_attached(&setup, plan, before);
}

/// #171, second review C: an update asked before this release always carried the text,
/// here the plan's own. A meeting unsure of the same deadline in the plan's own words
/// proposes it without the text: the same question, not asked a second time while the
/// first is open.
#[test]
fn an_update_asked_with_the_items_own_text_is_the_same_question_without_it() {
    let server = MockServer::start_with(plan_deadlines);
    let setup = Setup::new(&server);
    let ids = {
        let mut library = setup.lib();
        project(&mut library, "Orsa");
        meetings(&mut library, 2)
    };
    let plan = accept_the_plan(&setup, ids[0]);
    {
        let mut library = setup.lib();
        let paola = library.item(plan).unwrap().item.owner_id.unwrap();
        let update = NewChange::update(
            Actor::Curator,
            TargetKind::Item,
            plan,
            fields(json!({
                "text": PLAN_TEXT,
                "owner_id": paola.to_string(),
                "due_on": "2026-12-05",
            })),
        );
        library
            .add_doubt(NewDoubt {
                kind: DoubtKind::Item,
                curation_id: None,
                question: DoubtQuestion {
                    proposal: "yes".into(),
                    confidence: Some(0.5),
                    options: vec![
                        DoubtOption {
                            key: "yes".into(),
                            changes: vec![as_proposed(update)],
                        },
                        DoubtOption {
                            key: "no".into(),
                            changes: vec![],
                        },
                    ],
                },
                evidence: vec![],
            })
            .unwrap();
    }

    setup.read(
        ids[1],
        &["Paola Neri: il piano di comunicazione di Orsa va consegnato entro il 5 dicembre."],
    );
    setup.runner.stop();
    let library = setup.lib();
    assert_eq!(library.item(plan).unwrap().item.due_on, None);
    one_doubt_about(&library, plan, Operation::Update);
}

const PLAN_SAID_AGAIN: &str = "Paola Neri: il piano di comunicazione di Orsa se ne riparla.";
const PLAN_DUE_5: &str =
    "Paola Neri: il piano di comunicazione di Orsa va consegnato entro il 5 dicembre.";

/// A doubt about `source`, asked by its latest run, proposing to update `item` with
/// `after` (as a doubt before this release, with the text) and quoting `quote`; answered
/// `answer` if any. Returns its id.
fn source_update_doubt(
    setup: &Setup,
    source: Id,
    item: Id,
    after: Value,
    quote: &str,
    answer: Option<&str>,
) -> Id {
    let mut library = setup.lib();
    let version = library.versions(source).unwrap().pop().unwrap().id;
    let curation = library.curations(version).unwrap().pop().unwrap().id;
    let update = NewChange::update(Actor::Curator, TargetKind::Item, item, fields(after));
    let doubt = library
        .add_doubt(NewDoubt {
            kind: DoubtKind::Item,
            curation_id: Some(curation),
            question: DoubtQuestion {
                proposal: "yes".into(),
                confidence: Some(0.5),
                options: vec![
                    DoubtOption {
                        key: "yes".into(),
                        changes: vec![as_proposed(update)],
                    },
                    DoubtOption {
                        key: "no".into(),
                        changes: vec![],
                    },
                ],
            },
            evidence: vec![NewEvidence {
                role: EvidenceRole::Updated,
                version_id: version,
                segment_id: None,
                recording_note_id: None,
                char_start: None,
                char_end: None,
                quote: quote.into(),
            }],
        })
        .unwrap();
    if let Some(answer) = answer {
        library
            .answer_doubt(doubt.id, DoubtAnswer::choose(answer))
            .unwrap();
    }
    doubt.id
}

/// The plan accepted from the first meeting, the second read once (it says the plan
/// again and writes nothing, so it has a run); Paola's id.
fn plan_and_a_run(setup: &Setup, ids: &[Id]) -> (Id, Id) {
    let plan = accept_the_plan(setup, ids[0]);
    setup.read(ids[1], &[PLAN_SAID_AGAIN]);
    let paola = setup.lib().item(plan).unwrap().item.owner_id.unwrap();
    (plan, paola)
}

/// #171, third review N4 (a): a "no" given before this release about the meeting, to a
/// deadline for the plan in its own text, with Paola as owner. Transcribed again, the
/// quote gone, the meeting proposes the same deadline without the text: the same
/// question, refused, neither asked nor applied.
#[test]
fn a_refusal_asked_with_the_items_own_text_still_refuses() {
    let server = MockServer::start_with(plan_deadlines);
    let setup = Setup::new(&server);
    let ids = {
        let mut library = setup.lib();
        project(&mut library, "Orsa");
        meetings(&mut library, 2)
    };
    let (plan, paola) = plan_and_a_run(&setup, &ids);
    source_update_doubt(
        &setup,
        ids[1],
        plan,
        json!({"text": PLAN_TEXT, "owner_id": paola.to_string(), "due_on": "2026-12-05"}),
        PLAN_SAID_AGAIN_QUOTE,
        Some("no"),
    );

    setup.read(ids[1], &[PLAN_DUE_5]);
    setup.runner.stop();
    let library = setup.lib();
    assert_eq!(library.item(plan).unwrap().item.due_on, None);
    assert!(
        library.open_doubts().unwrap().is_empty(),
        "{:#?}",
        library.open_doubts().unwrap()
    );
    assert!(
        setup.last_report().refused >= 1,
        "{:#?}",
        setup.last_report()
    );
}

/// #171, third review N4 (b): an earlier run of the meeting asked, in 0.2.1, about a
/// deadline for the plan in its own text, and the doubt is still open (migration 0012
/// closes such doubts; one may be left by a library opened in between). Transcribed
/// again, the meeting proposes the same deadline, unsure: the curator no longer asks
/// about it (ADR 0010), so that doubt no longer applies, the plan keeps no deadline, and
/// the deadline is recorded next to it.
#[test]
fn a_doubt_of_an_earlier_run_about_an_item_is_closed_by_a_later_read() {
    let server = MockServer::start_with(plan_deadlines);
    let setup = Setup::new(&server);
    let ids = {
        let mut library = setup.lib();
        project(&mut library, "Orsa");
        meetings(&mut library, 2)
    };
    let (plan, paola) = plan_and_a_run(&setup, &ids);
    let earlier = source_update_doubt(
        &setup,
        ids[1],
        plan,
        json!({"text": PLAN_TEXT, "owner_id": paola.to_string(), "due_on": "2026-12-05"}),
        PLAN_SAID_AGAIN_QUOTE,
        None,
    );

    setup.read(ids[1], &[PLAN_DUE_5]);
    setup.runner.stop();
    let library = setup.lib();
    assert_eq!(library.item(plan).unwrap().item.due_on, None);
    assert!(library.open_doubts().unwrap().is_empty());
    let earlier = library
        .doubts_of_kind(DoubtKind::Item)
        .unwrap()
        .into_iter()
        .find(|d| d.id == earlier)
        .unwrap();
    assert_eq!(earlier.state, DoubtState::Obsolete);
    let due: Vec<Option<String>> = actions_with_text(&library, PLAN_TEXT_AGAIN)
        .into_iter()
        .map(|a| a.due_on)
        .collect();
    assert_eq!(due, [Some("2026-12-05".to_owned())]);
}

/// #171, third review N2: two "no" about the meeting to deadlines for the plan, the first
/// given before this release (with the plan's own text), its quote now gone; the second
/// without the text, its quote still there. The second retires the first, as for two
/// answers in the same form, so Luca taking the plan, said elsewhere and sure, changes no
/// field either declined and is applied, not asked because the first quote is gone.
#[test]
fn a_refusal_asked_with_the_items_own_text_is_retired_by_a_later_one() {
    let server = MockServer::start_with(plan_deadlines);
    let setup = Setup::new(&server);
    let ids = {
        let mut library = setup.lib();
        project(&mut library, "Orsa");
        meetings(&mut library, 2)
    };
    let (plan, paola) = plan_and_a_run(&setup, &ids);
    source_update_doubt(
        &setup,
        ids[1],
        plan,
        json!({"text": PLAN_TEXT, "owner_id": paola.to_string(), "due_on": "2026-12-05"}),
        PLAN_SAID_AGAIN_QUOTE,
        Some("no"),
    );
    source_update_doubt(
        &setup,
        ids[1],
        plan,
        json!({"owner_id": paola.to_string(), "due_on": "2026-12-12"}),
        "il piano di comunicazione di Orsa va consegnato entro il 12 dicembre",
        Some("no"),
    );

    setup.read(
        ids[1],
        &[
            PLAN_DUE,
            "Paola Neri: il piano di comunicazione di Orsa lo segue Luca Bianchi.",
        ],
    );
    setup.runner.stop();
    let library = setup.lib();
    let now = library.item(plan).unwrap().item;
    assert_eq!(now.due_on, None);
    let people = others(&library);
    let luca = named(&people, "Luca Bianchi");
    assert_eq!(luca.len(), 1, "{people:#?}");
    assert_eq!(now.owner_id, Some(luca[0].id));
    assert!(
        library.open_doubts().unwrap().is_empty(),
        "{:#?}",
        library.open_doubts().unwrap()
    );
}

#[test]
fn another_source_can_create_a_person_with_a_name_previously_removed() {
    let server = MockServer::start_with(people_by_read(vec![
        json!([person_with_role(
            "Giulia Ferri",
            "Grafica",
            "Giulia Ferri della grafica"
        )]),
        json!([person_with_role(
            "Giulia Ferri",
            "Contabile",
            "Giulia Ferri presenta le fatture"
        )]),
    ]));
    let setup = Setup::new(&server);
    let ids = meetings(&mut setup.lib(), 2);
    setup.read(ids[0], &[GIULIA]);
    remove_person(&setup, "Giulia Ferri");
    setup.read(ids[1], &["Giulia Ferri presenta le fatture."]);
    setup.runner.stop();
    let library = setup.lib();
    let people = others(&library);
    assert_eq!(named(&people, "Giulia Ferri").len(), 1);
    assert_eq!(named(&people, "Giulia Ferri")[0].role, "Contabile");
    assert!(library.open_doubts().unwrap().is_empty());
}

const ANNA: &str = "Anna manda il preventivo venerdì.";

/// #148: "Anna" looks like Anna Bianchi, but the user says she is someone else, Marco
/// Rossi. The name stays his: the meeting read again, and another meeting saying it, find
/// him rather than make a new person or ask again.
#[test]
fn a_person_answered_as_someone_else_is_found_by_that_name_afterwards() {
    let never = Arc::new(AtomicBool::new(false));
    let anna = json!([person("Anna", "Anna manda")]);
    let server = MockServer::start_with(people_reads(&never, anna.clone(), anna));
    let setup = Setup::new(&server);
    let (rossi, ids) = {
        let mut library = setup.lib();
        create(
            &mut library,
            TargetKind::Person,
            json!({"name": "Anna Bianchi"}),
        );
        let rossi = create(
            &mut library,
            TargetKind::Person,
            json!({"name": "Marco Rossi"}),
        );
        (rossi, meetings(&mut library, 2))
    };

    setup.read(ids[0], &[ANNA]);
    let doubt = {
        let library = setup.lib();
        assert_eq!(others(&library).len(), 3);
        let doubts = same_person(&library);
        assert_eq!(doubts.len(), 1, "{doubts:#?}");
        doubts[0].id
    };
    setup
        .lib()
        .answer_doubt(doubt, DoubtAnswer::other(vec![rossi], None))
        .unwrap();
    {
        let library = setup.lib();
        assert_eq!(others(&library).len(), 2);
        assert_eq!(library.person(rossi).unwrap().aliases, ["Anna"]);
    }

    setup.read(ids[0], &[ANNA]);
    setup.read(ids[1], &[ANNA]);
    setup.runner.stop();
    let library = setup.lib();
    assert_eq!(others(&library).len(), 2, "{:#?}", others(&library));
    assert!(same_person(&library).is_empty());
    assert!(library.source_people(ids[1]).unwrap().contains(&rossi));
}
