//! A source read a second time (an edited note, a meeting transcribed again, the pass
//! after the backlog) against what the user answered after the first read: a refused
//! change stays refused, an ambiguous name does not make a new person on every read, and
//! a question answered about one source does not silence it for another. Synthetic
//! meetings against a fake provider on localhost; no real provider is called.

mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::http::{MockServer, Recorded, Reply};
use common::{DAY, ManualClock, library};
use serde_json::{Value, json};
use tempfile::TempDir;
use trama_core::curator::Curate;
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
    library: SharedLibrary,
    runner: Runner,
    events: Events,
}

impl Setup {
    fn new(server: &MockServer) -> Self {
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
        let library = Arc::new(Mutex::new(library));
        let handlers: Vec<Arc<dyn JobHandler>> = vec![
            Arc::new(Summarize::new(secrets.clone(), config())),
            Arc::new(Curate::new(secrets, config()).with_utc_offset(|_| 60)),
        ];
        let (sink, events) = Events::sink();
        let runner = Runner::start(Arc::clone(&library), handlers, sink);
        Self {
            _dir: dir,
            library,
            runner,
            events,
        }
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
    chat(&json!({
        "people": people,
        "decisions": [],
        "actions": actions,
        "requirements": [],
        "open_questions": []
    }))
}

fn person(name: &str, evidence: &str) -> Value {
    json!({"name": name, "role": null, "evidence": evidence, "confidence": 0.95})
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

const FAIR: &str = "Per Orsa prenoto io lo stand alla fiera e stampo io i volantini.";
const STAND: &str = "Prenotare lo stand alla fiera";
const FLYERS: &str = "Stampare i volantini per la fiera";

/// X-02: the doubts of the first read are answered; the second read is sure of the same
/// changes. What the user refused stays refused; what they accepted is found again.
#[test]
fn a_change_refused_on_a_doubt_is_not_applied_on_its_own_by_a_later_read() {
    let sure = Arc::new(AtomicBool::new(false));
    let server = MockServer::start_with({
        let sure = Arc::clone(&sure);
        move |request: &Recorded| {
            let confidence = confidence(&sure);
            match step(request).as_str() {
                "meeting_summary" => summary(),
                "assignment" => assignment(&[(prompt_id(request, "Orsa"), confidence)]),
                "extraction" => extraction(
                    json!([]),
                    json!([
                        action(STAND, "Io", "open", "prenoto io lo stand", confidence),
                        action(FLYERS, "Io", "open", "stampo io i volantini", confidence),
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
        let orsa = create(
            &mut library,
            TargetKind::Project,
            json!({"name": "Orsa", "description": "Lancio del nuovo prodotto Orsa."}),
        );
        let id = library.create_meeting("it", ManualClock::START).unwrap().id;
        (orsa, id)
    };
    setup.read(id, &[FAIR]);
    {
        let mut library = setup.lib();
        let doubts = library.open_doubts().unwrap();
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

    // Read again, now sure of everything.
    sure.store(true, Ordering::SeqCst);
    setup.read(id, &[FAIR]);
    setup.runner.stop();

    let library = setup.lib();
    assert!(
        library
            .assignments(id)
            .unwrap()
            .iter()
            .all(|a| a.project_id != orsa),
        "the meeting was assigned to the project the user refused"
    );
    assert!(
        actions_with_text(&library, STAND).is_empty(),
        "the action the user refused was created"
    );
    // The accepted one is the same item, found again.
    assert_eq!(actions_with_text(&library, FLYERS).len(), 1);
    assert!(library.open_doubts().unwrap().is_empty());
}

const PLAN: &str = "Sono Paola Neri, preparo io il piano di comunicazione di Orsa entro venerdì.";
const PLAN_DONE: &str = "Paola: il piano di comunicazione di Orsa è pronto, l'ho mandato ieri.";
const PLAN_TEXT: &str = "Preparare il piano di comunicazione di Orsa";

/// X-02 for a closing: "no" to closing a known action, then a second read sure of it.
#[test]
fn a_closing_refused_on_a_doubt_is_not_applied_on_its_own_by_a_later_read() {
    let sure = Arc::new(AtomicBool::new(false));
    let server = MockServer::start_with({
        let sure = Arc::clone(&sure);
        move |request: &Recorded| {
            let first = user(request).contains("preparo io il piano");
            match step(request).as_str() {
                "meeting_summary" => summary(),
                "assignment" => assignment(&[(prompt_id(request, "Orsa"), SURE)]),
                "extraction" if first => extraction(
                    json!([person("Paola Neri", "Sono Paola Neri")]),
                    json!([action(
                        PLAN_TEXT,
                        "Paola Neri",
                        "open",
                        "preparo io il piano di comunicazione di Orsa entro venerdì",
                        SURE
                    )]),
                ),
                "extraction" => extraction(
                    json!([person("Paola", "Paola")]),
                    json!([action(
                        "Il piano di comunicazione di Orsa è stato inviato",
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
                    if known.as_array().unwrap().is_empty() {
                        return links(&[]);
                    }
                    let plan = id_of(&known, "piano di comunicazione");
                    let sent = id_of(&new, "inviato");
                    links(&[(&sent, &plan, "closes", confidence(&sure))])
                }
                other => panic!("unexpected request {other}"),
            }
        }
    });
    let setup = Setup::new(&server);
    let (first, second) = {
        let mut library = setup.lib();
        create(
            &mut library,
            TargetKind::Project,
            json!({"name": "Orsa", "description": "Lancio del nuovo prodotto Orsa."}),
        );
        let first = library.create_meeting("it", ManualClock::START).unwrap().id;
        let second = library
            .create_meeting("it", ManualClock::START + 7 * DAY)
            .unwrap()
            .id;
        (first, second)
    };
    setup.read(first, &[PLAN]);
    setup.read(second, &[PLAN_DONE]);
    let plan = {
        let mut library = setup.lib();
        let plan = actions_with_text(&library, PLAN_TEXT).pop().unwrap();
        assert_eq!(plan.state, ItemState::Open);
        let doubts = library.open_doubts().unwrap();
        assert_eq!(doubts.len(), 1, "{doubts:#?}");
        assert_eq!(doubts[0].kind, DoubtKind::CloseAction);
        library
            .answer_doubt(doubts[0].id, DoubtAnswer::choose("no"))
            .unwrap();
        plan.id
    };

    // Read again, now sure the plan was sent.
    sure.store(true, Ordering::SeqCst);
    setup.read(second, &[PLAN_DONE]);
    setup.runner.stop();

    let library = setup.lib();
    assert_eq!(
        library.item(plan).unwrap().item.state,
        ItemState::Open,
        "the action the user said was not done was closed"
    );
    assert!(library.open_doubts().unwrap().is_empty());
}

const MARCO: &str = "Marco dice che il preventivo arriva domani.";

/// B7: "Marco" is the alias of two known people. The first read creates "Marco" and asks
/// who they are; reading the meeting again, or another meeting that says "Marco", finds
/// that person instead of making another one, and asks nothing new.
#[test]
fn a_name_two_people_go_by_makes_one_new_person_however_often_it_is_read() {
    let server = MockServer::start_with(|request: &Recorded| match step(request).as_str() {
        "meeting_summary" => summary(),
        "assignment" => assignment(&[]),
        "extraction" => extraction(json!([person("Marco", "Marco dice")]), json!([])),
        "filter" => keep_all(request),
        "linking" => links(&[]),
        other => panic!("unexpected request {other}"),
    });
    let setup = Setup::new(&server);
    let (rossi, first, second) = {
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
        let first = library.create_meeting("it", ManualClock::START).unwrap().id;
        let second = library
            .create_meeting("it", ManualClock::START + DAY)
            .unwrap()
            .id;
        (rossi, first, second)
    };
    let others = |library: &Library| -> Vec<Person> {
        library
            .people()
            .unwrap()
            .into_iter()
            .filter(|p| !p.is_me)
            .collect()
    };
    let same_person = |library: &Library| -> Vec<Doubt> {
        library
            .open_doubts()
            .unwrap()
            .into_iter()
            .filter(|d| d.kind == DoubtKind::SamePerson)
            .collect()
    };

    setup.read(first, &[MARCO]);
    let (marco, doubt) = {
        let library = setup.lib();
        assert_eq!(others(&library).len(), 3);
        let marco = others(&library)
            .into_iter()
            .find(|p| p.name == "Marco")
            .unwrap()
            .id;
        let doubts = same_person(&library);
        assert_eq!(doubts.len(), 1, "{doubts:#?}");
        (marco, doubts[0].id)
    };

    // The same meeting read again: the same person, the same question.
    setup.read(first, &[MARCO]);
    {
        let library = setup.lib();
        assert_eq!(others(&library).len(), 3, "{:#?}", others(&library));
        let doubts = same_person(&library);
        assert_eq!(doubts.len(), 1, "{doubts:#?}");
        assert_eq!(doubts[0].id, doubt);
    }

    // Another meeting with the same name, while the question is open: that person.
    setup.read(second, &[MARCO]);
    {
        let library = setup.lib();
        assert_eq!(others(&library).len(), 3, "{:#?}", others(&library));
        assert_eq!(same_person(&library).len(), 1);
        assert!(library.source_people(second).unwrap().contains(&marco));
    }

    // "Marco" is Marco Rossi; the first meeting read again does not make them again.
    setup
        .lib()
        .answer_doubt(doubt, DoubtAnswer::choose(format!("person:{rossi}")))
        .unwrap();
    setup.read(first, &[MARCO]);
    setup.runner.stop();
    let library = setup.lib();
    assert_eq!(others(&library).len(), 2, "{:#?}", others(&library));
    assert!(same_person(&library).is_empty());
}

const REPORT: &str = "Mandare il report settimanale";
const WEEKLY: &str = "Come ogni lunedì mando io il report settimanale.";

/// Item doubts are asked once per source: another meeting asks again once the first
/// one's doubt is answered, while the meeting the user answered stays answered.
#[test]
fn a_recurring_action_is_asked_again_by_another_source_once_answered() {
    let server = MockServer::start_with(|request: &Recorded| match step(request).as_str() {
        "meeting_summary" => summary(),
        "assignment" => assignment(&[]),
        "extraction" => extraction(
            json!([]),
            json!([action(
                REPORT,
                "Io",
                "open",
                "mando io il report settimanale",
                UNSURE
            )]),
        ),
        "filter" => keep_all(request),
        "linking" => links(&[]),
        other => panic!("unexpected request {other}"),
    });
    let setup = Setup::new(&server);
    let meetings: Vec<Id> = {
        let mut library = setup.lib();
        (0..3)
            .map(|week| {
                library
                    .create_meeting("it", ManualClock::START + week * 7 * DAY)
                    .unwrap()
                    .id
            })
            .collect()
    };
    let item_doubts = |library: &Library| -> Vec<Doubt> {
        library
            .open_doubts()
            .unwrap()
            .into_iter()
            .filter(|d| d.kind == DoubtKind::Item)
            .collect()
    };

    setup.read(meetings[0], &[WEEKLY]);
    // While the first meeting's doubt is open, the second does not ask the same.
    setup.read(meetings[1], &[WEEKLY]);
    let first = {
        let mut library = setup.lib();
        let doubts = item_doubts(&library);
        assert_eq!(doubts.len(), 1, "{doubts:#?}");
        assert_eq!(library.pending_source_doubts(meetings[0]).unwrap().len(), 1);
        library
            .answer_doubt(doubts[0].id, DoubtAnswer::choose("no"))
            .unwrap();
        doubts[0].id
    };

    // A third meeting says it again: answered for the first meeting, asked for this one.
    setup.read(meetings[2], &[WEEKLY]);
    {
        let library = setup.lib();
        let doubts = item_doubts(&library);
        assert_eq!(doubts.len(), 1, "{doubts:#?}");
        assert_ne!(doubts[0].id, first);
        assert_eq!(library.pending_source_doubts(meetings[2]).unwrap().len(), 1);
    }

    // The first meeting read again: its "no" still holds.
    setup.read(meetings[0], &[WEEKLY]);
    setup.runner.stop();
    let library = setup.lib();
    assert!(
        library
            .pending_source_doubts(meetings[0])
            .unwrap()
            .is_empty()
    );
    assert_eq!(item_doubts(&library).len(), 1);
    assert!(actions_with_text(&library, REPORT).is_empty());
}
