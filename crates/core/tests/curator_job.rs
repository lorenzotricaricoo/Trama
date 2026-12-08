//! The `curate` job end to end: the runner, the summary, the curator's five steps and
//! the change API, against a fake provider on localhost. Synthetic meetings and notes
//! only; no real provider is called.

mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};

use common::events::observe_knowledge;
use common::events::{Events, PATIENCE};
use common::http::{MockServer, Recorded, Reply};
use common::knowledge::{
    DATE, NEW_DATE, PLAN, PLAN_DONE, PLAN_PRINT, PLAN_WIDER, fields, user_project,
};
use common::llm::{
    chat, config, context_window, keep_all, linking_list, links, mock_provider, person, prompt_id,
    step, summary, system, user,
};
use common::{MINUTE, ManualClock, library};
use serde_json::{Value, json};
use tempfile::TempDir;
use trama_core::curator::Curate;
use trama_core::jobs::{JobEvent, JobHandler, Runner, SharedLibrary, lock};
use trama_core::knowledge::edits::{self, ItemPatch};
use trama_core::providers::{MemorySecrets, RetryPolicy};
use trama_core::storage::*;
use trama_core::summary::Summarize;

const KEY: &str = "sk-test-curator-job-0123";
/// Not calibrated: the review threshold is 0.9.
const UNCALIBRATED: &str = "cheap-model";
/// Calibrated: the review threshold is 0.8.
const CALIBRATED: &str = "claude-haiku-5-5";

/// A library whose summary and extraction tasks use `model` on the mock server.
struct Setup {
    _dir: TempDir,
    clock: ManualClock,
    library: SharedLibrary,
    provider: Id,
    secrets: Arc<MemorySecrets>,
}

impl Setup {
    fn new(server: &MockServer, model: &str) -> Self {
        let (dir, clock, mut library) = library();
        let secrets = Arc::new(MemorySecrets::new());
        let provider = mock_provider(
            &mut library,
            &secrets,
            server,
            KEY,
            &[model],
            context_window(100_000),
        );
        for task in [ModelTask::Summary, ModelTask::Extraction] {
            library.set_task_model(task, provider.id, model).unwrap();
        }
        Self {
            _dir: dir,
            clock,
            library: Arc::new(Mutex::new(library)),
            provider: provider.id,
            secrets,
        }
    }

    fn handlers(&self) -> Vec<Arc<dyn JobHandler>> {
        vec![
            Arc::new(Summarize::new(self.secrets.clone(), config())),
            Arc::new(self.curate()),
        ]
    }

    fn curate(&self) -> Curate {
        Curate::new(self.secrets.clone(), config()).with_utc_offset(|_| 60)
    }

    fn start(&self) -> (Runner, Events) {
        let (sink, events) = Events::sink();
        let runner = Runner::start(Arc::clone(&self.library), self.handlers(), sink);
        (runner, events)
    }

    fn lib(&self) -> std::sync::MutexGuard<'_, Library> {
        lock(&self.library)
    }
}

/// A transcribed meeting with these lines from the other side.
fn meeting(library: &mut Library, at: Timestamp, lines: &[&str]) -> Id {
    let id = library.create_meeting("it", at).unwrap().id;
    transcribe(library, id, lines);
    // Done recording, so it can go to the trash.
    library
        .set_meeting_status(id, MeetingStatus::Ready, Some(60_000))
        .unwrap();
    id
}

fn transcribe(library: &mut Library, id: Id, lines: &[&str]) -> Version {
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
        .unwrap()
}

fn assignment(projects: &[(String, f64)], new_project: Value) -> Reply {
    let rows: Vec<Value> = projects
        .iter()
        .map(|(id, confidence)| json!({"project_id": id, "confidence": confidence, "reason": "Il progetto è citato in modo esplicito."}))
        .collect();
    chat(&json!({"assignments": rows, "decision_confidence": 0.9, "new_project": new_project}))
}

fn extraction(people: Value, decisions: Value, actions: Value) -> Reply {
    chat(&json!({
        "people": people,
        "decisions": decisions,
        "actions": actions,
        "requirements": [],
        "open_questions": []
    }))
}

fn action(
    text: &str,
    owner: &str,
    status: &str,
    evidence: &str,
    confidence: f64,
    project: Value,
) -> Value {
    json!({"text": text, "owner": owner, "status": status, "due_on": null, "evidence": evidence,
           "confidence": confidence, "project": project})
}

fn decision(text: &str, evidence: &str, confidence: f64, project: Value) -> Value {
    json!({"text": text, "date": null, "reason": null, "supersedes": null, "evidence": evidence,
           "confidence": confidence, "project": project})
}

const FARO: &str = "Per il portale Faro decidiamo di usare Postgres.";

/// The fake model for two meetings on Orsa: the first opens an action and takes a
/// decision; the second closes the action and replaces the decision.
fn two_meetings(request: &Recorded) -> Reply {
    two_meetings_linked_at(request, 0.93, 0.91)
}

/// [`two_meetings`], with the confidence of the links of the second meeting: closing the
/// action and replacing the decision.
fn two_meetings_linked_at(request: &Recorded, closes: f64, replaces: f64) -> Reply {
    two_meetings_at(request, 0.93, closes, replaces)
}

/// [`two_meetings_linked_at`], with the second meeting's two items (the closed action and
/// the new date) at confidence `item`.
fn two_meetings_at(request: &Recorded, item: f64, closes: f64, replaces: f64) -> Reply {
    let user = user(request);
    let first = user.contains("preparo io il piano");
    match step(request).as_str() {
        "meeting_summary" => summary(),
        "assignment" => {
            let orsa = prompt_id(request, "Orsa");
            let mut projects = vec![(orsa, 0.95)];
            if first {
                projects.push((prompt_id(request, "Faro"), 0.93));
            }
            assignment(&projects, Value::Null)
        }
        "extraction" if first => {
            let orsa = prompt_id(request, "Orsa");
            let faro = prompt_id(request, "Faro");
            extraction(
                json!([person("Paola Neri", "Sono Paola Neri")]),
                json!([
                    decision(
                        "Il lancio di Orsa è il 12 maggio",
                        "fissato al 12 maggio",
                        0.95,
                        json!(orsa)
                    ),
                    decision(
                        "Il portale Faro usa Postgres",
                        "decidiamo di usare Postgres",
                        0.92,
                        json!(faro)
                    ),
                ]),
                json!([action(
                    "Preparare il piano di comunicazione di Orsa",
                    "Paola Neri",
                    "open",
                    "preparo io il piano di comunicazione di Orsa entro venerdì",
                    0.92,
                    json!(orsa),
                )]),
            )
        }
        "extraction" => extraction(
            json!([person("Paola", "Paola")]),
            json!([decision(
                "Il lancio di Orsa slitta al 19 maggio",
                "slitta al 19 maggio",
                item,
                Value::Null
            )]),
            json!([action(
                "Il piano di comunicazione di Orsa è stato inviato",
                "Paola",
                "closed",
                "il piano di comunicazione di Orsa è pronto",
                item,
                Value::Null,
            )]),
        ),
        "filter" => keep_all(request),
        "linking" => {
            let known = linking_list(request, "KNOWN ITEMS");
            let new = linking_list(request, "NEW ITEMS");
            let id_of = |list: &Value, text: &str| -> String {
                list.as_array()
                    .unwrap()
                    .iter()
                    .find(|i| i["text"].as_str().unwrap().contains(text))
                    .unwrap_or_else(|| panic!("{text} not in {list}"))["id"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            };
            let plan = id_of(&known, "piano di comunicazione");
            let date = id_of(&known, "12 maggio");
            let sent = id_of(&new, "inviato");
            let moved = id_of(&new, "19 maggio");
            links(&[
                (&sent, &plan, "closes", closes),
                (&moved, &date, "replaces", replaces),
            ])
        }
        other => panic!("unexpected request {other}"),
    }
}

/// The two meetings of [`two_meetings`] curated in order, with links of `confidence`;
/// returns the library's Orsa and the setup.
fn closing_at(confidence: f64) -> (Setup, Id, MockServer) {
    let (setup, orsa, _, server) = second_meeting_says(&[PLAN_DONE, NEW_DATE], move |request| {
        two_meetings_linked_at(request, confidence, confidence)
    });
    (setup, orsa, server)
}

/// The first meeting of [`two_meetings`], then a second one with `lines`, curated in
/// order with the fake model `reply`; returns the setup, Orsa and the second meeting.
fn second_meeting_says(
    lines: &[&str],
    reply: impl Fn(&Recorded) -> Reply + Send + Sync + 'static,
) -> (Setup, Id, Id, MockServer) {
    second_meeting_with(UNCALIBRATED, lines, reply)
}

/// [`second_meeting_says`], with `model` for the curator.
fn second_meeting_with(
    model: &str,
    lines: &[&str],
    reply: impl Fn(&Recorded) -> Reply + Send + Sync + 'static,
) -> (Setup, Id, Id, MockServer) {
    let server = MockServer::start_with(reply);
    let setup = Setup::new(&server, model);
    let (orsa, first, second) = {
        let mut library = setup.lib();
        let orsa = user_project(&mut library, "Orsa", "Lancio del nuovo prodotto Orsa.");
        user_project(&mut library, "Faro", "Portale web self-service.");
        let first = meeting(&mut library, ManualClock::START, &[PLAN, DATE, FARO]);
        let second = meeting(&mut library, ManualClock::START + 7 * common::DAY, lines);
        (orsa, first, second)
    };
    let (runner, events) = setup.start();
    for id in [first, second] {
        runner.enqueue(JobKind::Summarize, id).unwrap();
        assert_eq!(events.curation_settles().state, JobState::Done);
    }
    runner.stop();
    (setup, orsa, second, server)
}

/// Transcribes the meeting `source` again with `lines` and waits for its new run.
fn read_again(setup: &Setup, source: Id, lines: &[&str]) {
    transcribe(&mut setup.lib(), source, lines);
    let (runner, events) = setup.start();
    runner.enqueue(JobKind::Summarize, source).unwrap();
    assert_eq!(events.curation_settles().state, JobState::Done);
    runner.stop();
}

/// The finished runs of the curator on any version of `source`.
fn runs_on(library: &Library, source: Id) -> usize {
    library
        .versions(source)
        .unwrap()
        .iter()
        .map(|v| library.curations(v.id).unwrap().len())
        .sum()
}

/// The fake model for [`two_meetings`]' first meeting, then [`PLAN_WIDER`], which updates
/// the plan with a link of `confidence`.
fn plan_widened_at(request: &Recorded, confidence: f64) -> Reply {
    plan_widened(request, 0.95, confidence)
}

/// [`plan_widened_at`], with [`PLAN_PRINT`] at confidence `item`.
fn plan_widened(request: &Recorded, item: f64, confidence: f64) -> Reply {
    if user(request).contains("preparo io il piano") {
        return two_meetings(request);
    }
    match step(request).as_str() {
        "meeting_summary" => summary(),
        "assignment" => assignment(&[(prompt_id(request, "Orsa"), 0.95)], Value::Null),
        "extraction" => extraction(
            json!([person("Paola", "Paola")]),
            json!([]),
            json!([action(
                PLAN_PRINT,
                "Paola",
                "open",
                "va esteso anche alla stampa",
                item,
                Value::Null,
            )]),
        ),
        "filter" => keep_all(request),
        "linking" => {
            let id_of = |heading: &str, text: &str| -> String {
                linking_list(request, heading)
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|i| i["text"].as_str() == Some(text))
                    .unwrap_or_else(|| panic!("{text} not under {heading}"))["id"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            };
            let plan = id_of("KNOWN ITEMS", "Preparare il piano di comunicazione di Orsa");
            let wider = id_of("NEW ITEMS", PLAN_PRINT);
            links(&[(&wider, &plan, "updates", confidence)])
        }
        other => panic!("unexpected request {other}"),
    }
}

/// ADR 0010: an update of a known action below the threshold is not made and not asked
/// about: the action keeps its text, and what the meeting said is recorded next to it.
/// At the threshold the same update is made.
#[test]
fn an_update_below_the_threshold_changes_nothing_and_records_the_new_item() {
    for (confidence, expected) in [
        (
            0.6,
            vec![
                (
                    "Preparare il piano di comunicazione di Orsa",
                    ItemState::Open,
                ),
                (PLAN_PRINT, ItemState::Open),
            ],
        ),
        (0.9, vec![(PLAN_PRINT, ItemState::Open)]),
    ] {
        let (setup, orsa, _, _server) = second_meeting_says(&[PLAN_WIDER], move |request| {
            plan_widened_at(request, confidence)
        });
        let library = setup.lib();
        assert!(library.open_doubts().unwrap().is_empty());
        let expected: Vec<(String, ItemState)> = expected
            .into_iter()
            .map(|(text, state)| (text.to_owned(), state))
            .collect();
        assert_eq!(
            orsa_items(&library, orsa, ItemKind::Action),
            expected,
            "at {confidence}"
        );
    }
}

/// A closing below the threshold, read again: the new item it recorded is found again,
/// not recorded twice, and the action stays open.
#[test]
fn a_closing_below_the_threshold_read_twice_records_the_new_item_once() {
    let (setup, orsa, second, _server) = second_meeting_says(&[PLAN_DONE, NEW_DATE], |request| {
        two_meetings_linked_at(request, 0.6, 0.6)
    });
    let before = orsa_items(&setup.lib(), orsa, ItemKind::Action);
    assert_eq!(before.len(), 2, "{before:#?}");
    assert_eq!(runs_on(&setup.lib(), second), 1);
    // Transcribed again, the same words: a new version, read by a run of its own.
    read_again(&setup, second, &[PLAN_DONE, NEW_DATE]);
    let library = setup.lib();
    assert_eq!(runs_on(&library, second), 2);
    assert!(library.open_doubts().unwrap().is_empty());
    assert_eq!(orsa_items(&library, orsa, ItemKind::Action), before);
    assert_eq!(orsa_items(&library, orsa, ItemKind::Decision).len(), 2);
}

/// Orsa's items of `kind`, as (text, state).
fn orsa_items(library: &Library, orsa: Id, kind: ItemKind) -> Vec<(String, ItemState)> {
    let mut items: Vec<(String, ItemState)> = library
        .items(&ItemFilter {
            project_id: Some(orsa),
            kind: Some(kind),
            ..ItemFilter::default()
        })
        .unwrap()
        .into_iter()
        .map(|i| (i.item.text, i.item.state))
        .collect();
    items.sort_by(|a, b| a.0.cmp(&b.0));
    items
}

/// ADR 0010: a closing and a replacement below the threshold are not made and not asked
/// about. The action stays open and the decision in force; what the meeting said is
/// recorded next to them.
#[test]
fn a_closing_below_the_threshold_leaves_the_action_open_and_records_the_new_item() {
    let (setup, orsa, _server) = closing_at(0.6);
    let library = setup.lib();
    assert!(library.open_doubts().unwrap().is_empty());
    assert_eq!(
        orsa_items(&library, orsa, ItemKind::Action),
        [
            (
                "Il piano di comunicazione di Orsa è stato inviato".to_owned(),
                ItemState::Done
            ),
            (
                "Preparare il piano di comunicazione di Orsa".to_owned(),
                ItemState::Open
            ),
        ]
    );
    assert_eq!(
        orsa_items(&library, orsa, ItemKind::Decision),
        [
            (
                "Il lancio di Orsa slitta al 19 maggio".to_owned(),
                ItemState::Active
            ),
            (
                "Il lancio di Orsa è il 12 maggio".to_owned(),
                ItemState::Active
            ),
        ]
    );
}

/// The same closing and replacement at the threshold are made on their own.
#[test]
fn a_closing_at_the_threshold_closes_the_action() {
    let (setup, orsa, _server) = closing_at(0.9);
    let library = setup.lib();
    assert!(library.open_doubts().unwrap().is_empty());
    assert_eq!(
        orsa_items(&library, orsa, ItemKind::Action),
        [(
            "Preparare il piano di comunicazione di Orsa".to_owned(),
            ItemState::Done
        )]
    );
    assert_eq!(
        orsa_items(&library, orsa, ItemKind::Decision),
        [
            (
                "Il lancio di Orsa slitta al 19 maggio".to_owned(),
                ItemState::Active
            ),
            (
                "Il lancio di Orsa è il 12 maggio".to_owned(),
                ItemState::Replaced
            ),
        ]
    );
}

/// The action of the first meeting of [`two_meetings`].
const PLAN_ACTION: &str = "Preparare il piano di comunicazione di Orsa";
/// The second meeting's action that closes it.
const SENT: &str = "Il piano di comunicazione di Orsa è stato inviato";

/// The curator's changes to Orsa's items of `kind` that the run on `source` made, other
/// than creating them: the closings, updates and replacements of its links.
fn link_changes(library: &Library, orsa: Id, kind: ItemKind, source: Id) -> Vec<Change> {
    library
        .items(&ItemFilter {
            project_id: Some(orsa),
            kind: Some(kind),
            ..ItemFilter::default()
        })
        .unwrap()
        .into_iter()
        .flat_map(|i| library.history(TargetKind::Item, i.item.id).unwrap())
        .filter(|c| {
            c.actor == Actor::Curator
                && c.source_id == Some(source)
                && c.operation != Operation::Create
                && c.undoes_id.is_none()
        })
        .collect()
}

/// The confidence the curator recorded on Orsa's item of `kind` with `text`.
fn recorded_confidence(library: &Library, orsa: Id, kind: ItemKind, text: &str) -> f64 {
    let item = library
        .items(&ItemFilter {
            project_id: Some(orsa),
            kind: Some(kind),
            ..ItemFilter::default()
        })
        .unwrap()
        .into_iter()
        .find(|i| i.item.text == text)
        .unwrap_or_else(|| panic!("{text} is not recorded"));
    library
        .item_origin(item.item.id)
        .unwrap()
        .curator
        .unwrap()
        .0
}

/// #373: a closing and a replacement are made on the link's own confidence, with a floor
/// on the item's, not on the lower of the two. With a calibrated model (threshold 0.8),
/// links at 0.9 and 0.85 on items at 0.5 close the action and replace the decision, and
/// each change records the link's confidence and the source. Links at 0.9 on items at 0.3
/// (below the floor), or at 0.7 (below the threshold) on any item, change nothing that
/// exists: the new items are recorded next to the old ones, with their own confidence.
/// Nothing is asked either way.
#[test]
fn a_closing_and_a_replacement_decide_on_the_links_confidence_with_a_floor_on_the_items() {
    for (item, link, made) in [
        (0.5, 0.9, true),
        (0.5, 0.85, true),
        (0.3, 0.9, false),
        (0.95, 0.7, false),
        (0.5, 0.7, false),
    ] {
        let (setup, orsa, second, _server) =
            second_meeting_with(CALIBRATED, &[PLAN_DONE, NEW_DATE], move |request| {
                two_meetings_at(request, item, link, link)
            });
        let library = setup.lib();
        let at = format!("item at {item}, link at {link}");
        assert!(library.open_doubts().unwrap().is_empty(), "{at}");
        let actions = orsa_items(&library, orsa, ItemKind::Action);
        let decisions = orsa_items(&library, orsa, ItemKind::Decision);
        let moved = "Il lancio di Orsa slitta al 19 maggio".to_owned();
        let date = "Il lancio di Orsa è il 12 maggio".to_owned();
        if made {
            assert_eq!(actions, [(PLAN_ACTION.to_owned(), ItemState::Done)], "{at}");
            assert_eq!(
                decisions,
                [(moved, ItemState::Active), (date, ItemState::Replaced)],
                "{at}"
            );
            for kind in [ItemKind::Action, ItemKind::Decision] {
                let changes = link_changes(&library, orsa, kind, second);
                assert_eq!(changes.len(), 1, "{at}: {changes:#?}");
                assert_eq!(changes[0].confidence, Some(link), "{at}");
                assert!(changes[0].curation_id.is_some(), "{at}");
                assert_eq!(changes[0].state, ChangeState::Applied, "{at}");
            }
            // The replacing decision keeps its own confidence.
            assert_eq!(
                recorded_confidence(
                    &library,
                    orsa,
                    ItemKind::Decision,
                    "Il lancio di Orsa slitta al 19 maggio"
                ),
                item
            );
        } else {
            assert_eq!(
                actions,
                [
                    (SENT.to_owned(), ItemState::Done),
                    (PLAN_ACTION.to_owned(), ItemState::Open)
                ],
                "{at}"
            );
            assert_eq!(
                decisions,
                [(moved, ItemState::Active), (date, ItemState::Active)],
                "{at}"
            );
            for kind in [ItemKind::Action, ItemKind::Decision] {
                assert!(
                    link_changes(&library, orsa, kind, second).is_empty(),
                    "{at}"
                );
            }
            assert_eq!(
                recorded_confidence(&library, orsa, ItemKind::Action, SENT),
                item,
                "{at}"
            );
        }
    }
}

/// #373: an update of a known action decides the same way: at 0.9 on an item at 0.5 the
/// action takes the new wording, and the update records the link's confidence; at 0.9 on
/// an item at 0.3, or at 0.7, the action keeps its text and the new one is recorded next
/// to it.
#[test]
fn an_update_decides_on_the_links_confidence_with_a_floor_on_the_items() {
    for (item, link, made) in [(0.5, 0.9, true), (0.3, 0.9, false), (0.95, 0.7, false)] {
        let (setup, orsa, second, _server) =
            second_meeting_with(CALIBRATED, &[PLAN_WIDER], move |request| {
                plan_widened(request, item, link)
            });
        let library = setup.lib();
        let at = format!("item at {item}, link at {link}");
        assert!(library.open_doubts().unwrap().is_empty(), "{at}");
        let changes = link_changes(&library, orsa, ItemKind::Action, second);
        if made {
            assert_eq!(
                orsa_items(&library, orsa, ItemKind::Action),
                [(PLAN_PRINT.to_owned(), ItemState::Open)],
                "{at}"
            );
            assert_eq!(changes.len(), 1, "{at}: {changes:#?}");
            assert_eq!(changes[0].operation, Operation::Update, "{at}");
            assert_eq!(changes[0].confidence, Some(link), "{at}");
        } else {
            assert_eq!(
                orsa_items(&library, orsa, ItemKind::Action),
                [
                    (PLAN_ACTION.to_owned(), ItemState::Open),
                    (PLAN_PRINT.to_owned(), ItemState::Open)
                ],
                "{at}"
            );
            assert!(changes.is_empty(), "{at}: {changes:#?}");
            assert_eq!(
                recorded_confidence(&library, orsa, ItemKind::Action, PLAN_PRINT),
                item,
                "{at}"
            );
        }
    }
}

/// A line of the second meeting: a task nobody takes on.
const INTRANET: &str = "La pagina dell'intranet di Orsa va aggiornata prima del lancio.";

/// The fake model for [`two_meetings`]' first meeting, then a meeting that says the plan
/// is ready without saying who made it ([`PLAN_DONE`] read as a closed action with no
/// owner, at `item`) and a task nobody takes on ([`INTRANET`]). The filter drops every
/// action with no owner, as its prompt says; the linking step closes the plan with `link`,
/// and must never be given the open action with no owner.
fn ownerless_closing(request: &Recorded, item: f64, link: f64) -> Reply {
    if user(request).contains("preparo io il piano") {
        return two_meetings(request);
    }
    match step(request).as_str() {
        "meeting_summary" => summary(),
        "assignment" => assignment(&[(prompt_id(request, "Orsa"), 0.95)], Value::Null),
        "extraction" => extraction(
            json!([]),
            json!([]),
            json!([
                {"text": SENT, "owner": null, "status": "closed", "due_on": null,
                 "evidence": "il piano di comunicazione di Orsa è pronto", "confidence": item,
                 "project": null},
                {"text": "Aggiornare la pagina dell'intranet di Orsa", "owner": null,
                 "status": "open", "due_on": null,
                 "evidence": "La pagina dell'intranet di Orsa va aggiornata", "confidence": 0.9,
                 "project": null},
            ]),
        ),
        "filter" => {
            let user = user(request);
            let (_, list) = user.split_once("\nCANDIDATES\n").unwrap();
            let candidates: Value = serde_json::from_str(list).unwrap();
            let verdicts: Vec<Value> = candidates["actions"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| {
                    let owned = !c["owner"].is_null();
                    json!({"index": c["index"], "keep": owned, "confidence": 0.9,
                           "reason": if owned { "Impegno con un responsabile." } else { "Nessun responsabile." }})
                })
                .collect();
            chat(&json!({"actions": verdicts, "requirements": []}))
        }
        "linking" => {
            let new = linking_list(request, "NEW ITEMS");
            let new = new.as_array().unwrap();
            assert!(
                new.iter()
                    .all(|i| !i["text"].as_str().unwrap().contains("intranet")),
                "an open action with no owner the filter dropped is linked: {new:?}"
            );
            let sent = new
                .iter()
                .find(|i| i["text"] == SENT)
                .expect("the closed action");
            assert!(sent["owner"].is_null());
            let known = linking_list(request, "KNOWN ITEMS");
            let plan = known
                .as_array()
                .unwrap()
                .iter()
                .find(|i| i["text"] == PLAN_ACTION)
                .expect("the plan, open");
            links(&[(
                sent["id"].as_str().unwrap(),
                plan["id"].as_str().unwrap(),
                "closes",
                link,
            )])
        }
        other => panic!("unexpected request {other}"),
    }
}

/// [`ownerless_closing`] curated after the first meeting with a calibrated model
/// (threshold 0.8); returns the setup, Orsa, the second meeting and the server.
fn ownerless_closing_at(item: f64, link: f64) -> (Setup, Id, Id, MockServer) {
    second_meeting_with(CALIBRATED, &[PLAN_DONE, INTRANET], move |request| {
        ownerless_closing(request, item, link)
    })
}

/// Orsa's action of the first meeting, as read now.
fn plan_of(library: &Library, orsa: Id) -> ItemWithEvidence {
    library
        .items(&ItemFilter {
            project_id: Some(orsa),
            kind: Some(ItemKind::Action),
            ..ItemFilter::default()
        })
        .unwrap()
        .into_iter()
        .find(|i| i.item.text == PLAN_ACTION)
        .expect("the plan")
}

/// #373 (#273): a meeting says an action is done without naming who did it. The filter
/// drops the closed action for having no owner, but the linking step still gets it, and
/// a link at 0.9 on it (an item at 0.5) closes the known action, which keeps its owner and
/// gets the quote where it was said done. The closing is a change of the history that
/// names the source and records the link's confidence. Neither the closed action nor the
/// open one with no owner is recorded as an item, and nothing is asked.
#[test]
fn a_closed_action_with_no_owner_closes_the_known_action() {
    let (setup, orsa, second, server) = ownerless_closing_at(0.5, 0.9);
    let library = setup.lib();
    assert!(library.open_doubts().unwrap().is_empty());
    assert_eq!(
        orsa_items(&library, orsa, ItemKind::Action),
        [(PLAN_ACTION.to_owned(), ItemState::Done)]
    );
    let plan = plan_of(&library, orsa);
    assert_eq!(plan.item.closed_by, Some(Actor::Curator));
    let paola = library
        .people()
        .unwrap()
        .into_iter()
        .find(|p| p.name == "Paola Neri")
        .unwrap();
    assert_eq!(plan.item.owner_id, Some(paola.id));
    let second_version = library.current_version(second).unwrap().unwrap().id;
    let closed: Vec<(&str, Id)> = plan
        .evidence
        .iter()
        .filter(|e| e.role == EvidenceRole::Closed)
        .map(|e| (e.quote.as_str(), e.version_id))
        .collect();
    assert_eq!(
        closed,
        [("il piano di comunicazione di Orsa è pronto", second_version)]
    );
    let changes = link_changes(&library, orsa, ItemKind::Action, second);
    assert_eq!(changes.len(), 1, "{changes:#?}");
    assert_eq!(changes[0].operation, Operation::Close);
    assert_eq!(changes[0].confidence, Some(0.9));
    assert_eq!(changes[0].source_id, Some(second));
    // Nothing else from the second meeting: no item of its own, in Orsa or anywhere.
    assert!(library.items_from_source(second).unwrap().is_empty());
    assert!(
        server
            .requests()
            .iter()
            .any(|r| step(r) == "linking" && user(r).contains(SENT))
    );
}

/// #373 (#273): the same closed action with no owner, linked below the threshold (0.6),
/// or at 0.9 on an item below the floor (0.3): the link is not made and, unlike a kept
/// item, it is not recorded either, since it was there only to close. The known action
/// stays open, nothing is asked, and the open action with no owner is still dropped.
#[test]
fn a_closed_action_with_no_owner_whose_link_is_not_made_is_dropped() {
    for (item, link) in [(0.5, 0.6), (0.3, 0.9)] {
        let (setup, orsa, second, server) = ownerless_closing_at(item, link);
        let library = setup.lib();
        let at = format!("item at {item}, link at {link}");
        assert!(library.open_doubts().unwrap().is_empty(), "{at}");
        assert_eq!(
            orsa_items(&library, orsa, ItemKind::Action),
            [(PLAN_ACTION.to_owned(), ItemState::Open)],
            "{at}"
        );
        assert!(
            library.items_from_source(second).unwrap().is_empty(),
            "{at}"
        );
        assert!(
            link_changes(&library, orsa, ItemKind::Action, second).is_empty(),
            "{at}"
        );
        // The linking step was given it all the same.
        assert!(
            server
                .requests()
                .iter()
                .any(|r| step(r) == "linking" && user(r).contains(SENT)),
            "{at}"
        );
    }
}

/// #373: a closing made this way can be undone like any change of the curator, and the
/// user's undo wins: the action is open again, and the same meeting read again does not
/// close it a second time, nor records the closed action with no owner.
#[test]
fn a_closing_the_user_undid_is_not_made_again_by_the_same_source() {
    let (setup, orsa, second, _server) = ownerless_closing_at(0.5, 0.9);
    {
        let mut library = setup.lib();
        let changes = link_changes(&library, orsa, ItemKind::Action, second);
        assert_eq!(changes.len(), 1);
        library.undo_change(changes[0].id).unwrap();
        let plan = plan_of(&library, orsa);
        assert_eq!(plan.item.state, ItemState::Open);
        assert!(plan.evidence.iter().all(|e| e.role != EvidenceRole::Closed));
    }
    read_again(&setup, second, &[PLAN_DONE, INTRANET]);
    let library = setup.lib();
    assert_eq!(runs_on(&library, second), 2);
    assert!(library.open_doubts().unwrap().is_empty());
    assert_eq!(
        orsa_items(&library, orsa, ItemKind::Action),
        [(PLAN_ACTION.to_owned(), ItemState::Open)]
    );
    assert!(library.items_from_source(second).unwrap().is_empty());
    assert!(
        plan_of(&library, orsa)
            .evidence
            .iter()
            .all(|e| e.role != EvidenceRole::Closed)
    );
}

/// #373: an action the user reopened (an edit of its state, not an undo) is not closed
/// again by the source that closed it when that source is read again: the user's edit
/// wins, as for any field the user changed last, and the closing's quote is not added
/// again to an action that stays open.
#[test]
fn an_action_the_user_reopened_is_not_closed_again_by_the_same_source() {
    let (setup, orsa, second, _server) = ownerless_closing_at(0.5, 0.9);
    let quotes_before = {
        let mut library = setup.lib();
        let plan = plan_of(&library, orsa);
        assert_eq!(plan.item.state, ItemState::Done);
        // As the action's checkbox does it.
        trama_core::knowledge::edits::close_action(&mut library, plan.item.id, false)
            .unwrap()
            .expect("reopened");
        let plan = plan_of(&library, orsa);
        assert_eq!(plan.item.state, ItemState::Open);
        plan.evidence.len()
    };
    read_again(&setup, second, &[PLAN_DONE, INTRANET]);
    let library = setup.lib();
    assert_eq!(runs_on(&library, second), 2);
    assert!(library.open_doubts().unwrap().is_empty());
    let plan = plan_of(&library, orsa);
    assert_eq!(plan.item.state, ItemState::Open);
    assert_eq!(plan.evidence.len(), quotes_before, "{:#?}", plan.evidence);
    assert!(library.items_from_source(second).unwrap().is_empty());
}

/// ADR 0010, "Done when": a meeting whose items are all at 0.4, far below the threshold
/// of a calibrated model, records every one of them with its confidence and its quote,
/// and asks nothing.
#[test]
fn items_of_any_confidence_are_recorded_without_asking() {
    const LINES: [&str; 4] = [
        "Per Orsa forse decidiamo di stampare i volantini in bianco e nero.",
        "Marco dovrebbe chiamare la tipografia.",
        "Il cliente vuole i volantini in formato A5.",
        "Non sappiamo ancora quante copie servono.",
    ];
    let server = MockServer::start_with(|request: &Recorded| {
        let low = |text: &str, evidence: &str| json!({"text": text, "evidence": evidence, "confidence": 0.4, "project": null});
        match step(request).as_str() {
            "meeting_summary" => summary(),
            "assignment" => assignment(&[(prompt_id(request, "Orsa"), 0.95)], Value::Null),
            "extraction" => chat(&json!({
                "people": [person("Marco", "Marco")],
                "decisions": [decision(
                    "I volantini di Orsa sono in bianco e nero",
                    "stampare i volantini in bianco e nero",
                    0.4,
                    Value::Null
                )],
                "actions": [action(
                    "Chiamare la tipografia",
                    "Marco",
                    "open",
                    "Marco dovrebbe chiamare la tipografia",
                    0.4,
                    Value::Null
                )],
                "requirements": [low(
                    "I volantini sono in formato A5",
                    "vuole i volantini in formato A5"
                )],
                "open_questions": [low(
                    "Quante copie dei volantini servono?",
                    "quante copie servono"
                )]
            })),
            "filter" => keep_all(request),
            other => panic!("unexpected request {other}"),
        }
    });
    let setup = Setup::new(&server, CALIBRATED);
    let (orsa, id) = {
        let mut library = setup.lib();
        let orsa = user_project(&mut library, "Orsa", "Lancio del nuovo prodotto Orsa.");
        (orsa, meeting(&mut library, ManualClock::START, &LINES))
    };
    let (runner, events) = setup.start();
    runner.enqueue(JobKind::Summarize, id).unwrap();
    assert_eq!(events.curation_settles().state, JobState::Done);
    runner.stop();

    let library = setup.lib();
    let doubts = library.open_doubts().unwrap();
    assert!(doubts.is_empty(), "{doubts:#?}");
    let items = library
        .items(&ItemFilter {
            project_id: Some(orsa),
            ..ItemFilter::default()
        })
        .unwrap();
    let mut kinds: Vec<ItemKind> = items.iter().map(|i| i.item.kind).collect();
    kinds.sort_by_key(|k| k.as_str());
    assert_eq!(
        kinds,
        [
            ItemKind::Action,
            ItemKind::Decision,
            ItemKind::OpenQuestion,
            ItemKind::Requirement
        ],
        "{items:#?}"
    );
    for item in &items {
        let created = library.history(TargetKind::Item, item.item.id).unwrap();
        assert_eq!(created.len(), 1);
        assert_eq!(created[0].actor, Actor::Curator);
        assert_eq!(created[0].confidence, Some(0.4), "{:?}", item.item.text);
        assert_eq!(item.evidence.len(), 1);
        assert_eq!(item.evidence[0].role, EvidenceRole::Opened);
        assert!(
            LINES.iter().any(|l| l.contains(&item.evidence[0].quote)),
            "{:?}",
            item.evidence[0].quote
        );
    }
}

#[test]
fn an_action_opened_in_one_meeting_is_closed_by_the_next_with_both_citations() {
    let server = MockServer::start_with(two_meetings);
    let setup = Setup::new(&server, UNCALIBRATED);
    let (orsa, faro, first, second) = {
        let mut library = setup.lib();
        let orsa = user_project(&mut library, "Orsa", "Lancio del nuovo prodotto Orsa.");
        let faro = user_project(&mut library, "Faro", "Portale web self-service.");
        let first = meeting(&mut library, ManualClock::START, &[PLAN, DATE, FARO]);
        let second = meeting(
            &mut library,
            ManualClock::START + 7 * common::DAY,
            &[PLAN_DONE, NEW_DATE],
        );
        (orsa, faro, first, second)
    };
    let (runner, events) = setup.start();

    // The summary queues the curator; nobody asks for it.
    runner.enqueue(JobKind::Summarize, first).unwrap();
    assert_eq!(events.curation_settles().state, JobState::Done);
    runner.enqueue(JobKind::Summarize, second).unwrap();
    assert_eq!(events.curation_settles().state, JobState::Done);
    runner.stop();

    let library = setup.lib();
    let actions = library
        .items(&ItemFilter {
            project_id: Some(orsa),
            kind: Some(ItemKind::Action),
            ..ItemFilter::default()
        })
        .unwrap();
    assert_eq!(actions.len(), 1, "{actions:#?}");
    let plan = &actions[0];
    assert_eq!(plan.item.state, ItemState::Done);
    assert_eq!(plan.item.closed_by, Some(Actor::Curator));
    assert_eq!(
        plan.item.text,
        "Preparare il piano di comunicazione di Orsa"
    );
    // Both citations: where it was opened, and where it was closed.
    let first_version = library.current_version(first).unwrap().unwrap().id;
    let second_version = library.current_version(second).unwrap().unwrap().id;
    let quotes: Vec<(EvidenceRole, Id)> = plan
        .evidence
        .iter()
        .map(|e| (e.role, e.version_id))
        .collect();
    assert_eq!(
        quotes,
        vec![
            (EvidenceRole::Opened, first_version),
            (EvidenceRole::Closed, second_version)
        ]
    );
    // One Paola, found by her first name the second time, owning the action.
    let people = library.people().unwrap();
    let paola: Vec<&Person> = people.iter().filter(|p| p.name.contains("Paola")).collect();
    assert_eq!(paola.len(), 1, "{people:#?}");
    assert_eq!(paola[0].aliases, vec!["Paola".to_owned()]);
    assert_eq!(plan.item.owner_id, Some(paola[0].id));
    assert_eq!(library.person_evidence(paola[0].id).unwrap().len(), 2);

    // The decision of the first meeting is replaced by the second one's.
    let decisions = library
        .items(&ItemFilter {
            project_id: Some(orsa),
            kind: Some(ItemKind::Decision),
            ..ItemFilter::default()
        })
        .unwrap();
    let old = decisions
        .iter()
        .find(|d| d.item.text.contains("12 maggio"))
        .unwrap();
    let new = decisions
        .iter()
        .find(|d| d.item.text.contains("19 maggio"))
        .unwrap();
    assert_eq!(old.item.state, ItemState::Replaced);
    assert_eq!(old.item.replaced_by_id, Some(new.item.id));
    assert_eq!(new.item.state, ItemState::Active);
    // In a meeting with two projects, each item goes to the one it is about.
    let faro_items = library
        .items(&ItemFilter {
            project_id: Some(faro),
            ..ItemFilter::default()
        })
        .unwrap();
    assert_eq!(faro_items.len(), 1);
    assert!(faro_items[0].item.text.contains("Postgres"));

    // Nothing to review, one finished run per meeting, with this prompt version.
    assert!(library.open_doubts().unwrap().is_empty());
    for version in [first_version, second_version] {
        let runs = library.curations(version).unwrap();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].state, CurationState::Done);
        assert_eq!(runs[0].prompt_version, trama_core::curator::PROMPT_VERSION);
        assert_eq!(runs[0].model, UNCALIBRATED);
    }
    // The second linking request saw the open action and the decisions in force, with
    // the date of the meeting they come from.
    let linking: Vec<Recorded> = server
        .requests()
        .into_iter()
        .filter(|r| step(r) == "linking")
        .collect();
    assert_eq!(linking.len(), 1, "the first meeting has nothing to link to");
    let known = linking_list(&linking[0], "KNOWN ITEMS");
    assert!(
        known
            .as_array()
            .unwrap()
            .iter()
            .all(|k| k["from_source_of"] == "2027-01-15")
    );
    assert!(
        !known.to_string().contains("Postgres"),
        "Faro is not a project of the second meeting"
    );
    // Every call counted towards the month's spend.
    let usage = library.usage_since(0).unwrap();
    assert_eq!(usage.requests as usize, server.requests().len());
}

#[test]
fn undoing_the_assignment_takes_its_items_away_and_a_new_run_respects_it() {
    let server = MockServer::start_with(two_meetings);
    let setup = Setup::new(&server, UNCALIBRATED);
    let (orsa, first) = {
        let mut library = setup.lib();
        let orsa = user_project(&mut library, "Orsa", "Lancio del nuovo prodotto Orsa.");
        user_project(&mut library, "Faro", "Portale web self-service.");
        let first = meeting(&mut library, ManualClock::START, &[PLAN, DATE, FARO]);
        (orsa, first)
    };
    let (runner, events) = setup.start();
    runner.enqueue(JobKind::Summarize, first).unwrap();
    assert_eq!(events.curation_settles().state, JobState::Done);

    let orsa_items = |library: &Library| {
        library
            .items(&ItemFilter {
                project_id: Some(orsa),
                ..ItemFilter::default()
            })
            .unwrap()
            .len()
    };
    let assign = {
        let mut library = setup.lib();
        assert_eq!(orsa_items(&library), 2);
        let change = library.assignment_change(first, orsa).unwrap().unwrap();
        library.undo_change(change).unwrap();
        assert_eq!(
            orsa_items(&library),
            0,
            "the items went with the assignment"
        );
        assert!(
            library
                .assignments(first)
                .unwrap()
                .iter()
                .all(|a| a.project_id != orsa)
        );
        change
    };

    // Transcribed again: a new version, processed again and compared with the first run.
    transcribe(&mut setup.lib(), first, &[PLAN, DATE, FARO]);
    runner.enqueue(JobKind::Summarize, first).unwrap();
    assert_eq!(events.curation_settles().state, JobState::Done);
    runner.stop();

    let library = setup.lib();
    assert_eq!(library.change(assign).unwrap().state, ChangeState::Undone);
    assert!(
        library
            .assignments(first)
            .unwrap()
            .iter()
            .all(|a| a.project_id != orsa)
    );
    assert_eq!(orsa_items(&library), 0);
    let all = library.items(&ItemFilter::default()).unwrap();
    assert_eq!(
        all.len(),
        1,
        "only the Faro decision, found again: {all:#?}"
    );
    let versions = library.versions(first).unwrap();
    assert_eq!(versions.len(), 2);
    assert_eq!(
        library.curations(versions[1].id).unwrap()[0].state,
        CurationState::Done
    );
}

/// The fake model for a meeting with a new project, a person like a known one and an
/// item it is unsure of.
fn unsure(request: &Recorded) -> Reply {
    match step(request).as_str() {
        "meeting_summary" => summary(),
        "assignment" => assignment(
            &[(prompt_id(request, "Orsa"), 0.95)],
            json!({"name": "Fiera di primavera", "description": "Lo stand alla fiera di primavera.",
                   "evidence": "lo stand alla fiera di primavera", "confidence": 0.97}),
        ),
        "extraction" => extraction(
            json!([person("Marco", "Marco")]),
            json!([decision(
                "Lo stand sarà nel padiglione B",
                "padiglione B",
                0.6,
                Value::Null
            )]),
            json!([action(
                "Prenotare lo stand per la fiera",
                "Marco",
                "open",
                "prenoto io lo stand",
                0.95,
                Value::Null,
            )]),
        ),
        "filter" => keep_all(request),
        other => panic!("unexpected request {other}"),
    }
}

/// ADR 0010: the curator asks about the new project and the person who may be a known
/// one; the item it is unsure of is recorded, with its confidence and its quote.
#[test]
fn new_projects_and_people_alike_become_doubts_and_unsure_items_are_recorded() {
    let server = MockServer::start_with(unsure);
    let setup = Setup::new(&server, UNCALIBRATED);
    let (orsa, marco_rossi, id) = {
        let mut library = setup.lib();
        let orsa = user_project(&mut library, "Orsa", "Lancio del nuovo prodotto Orsa.");
        let marco = library
            .apply_change(NewChange::create(
                Actor::User,
                TargetKind::Person,
                fields(json!({"name": "Marco Rossi"})),
            ))
            .unwrap()
            .applied()
            .unwrap()
            .target_id;
        let id = meeting(
            &mut library,
            ManualClock::START,
            &[
                "Sono Marco Bianchi, per Orsa prenoto io lo stand alla fiera di primavera.",
                "Forse lo mettiamo nel padiglione B.",
            ],
        );
        (orsa, marco, id)
    };
    let (runner, events) = setup.start();
    runner.enqueue(JobKind::Summarize, id).unwrap();
    assert_eq!(events.curation_settles().state, JobState::Done);
    runner.stop();

    let mut library = setup.lib();
    let doubts = library.open_doubts().unwrap();
    let kinds: Vec<DoubtKind> = doubts.iter().map(|d| d.kind).collect();
    assert_eq!(
        kinds,
        vec![DoubtKind::SamePerson, DoubtKind::NewProject],
        "{doubts:#?}"
    );
    // A new project is never created on its own, however sure the model is.
    assert_eq!(library.projects().unwrap().len(), 1);
    // "Marco" is created, and the doubt asks whether they are Marco Rossi.
    let marco = library
        .people()
        .unwrap()
        .into_iter()
        .find(|p| p.name == "Marco")
        .unwrap();
    let same = &doubts[0];
    assert_eq!(same.question.proposal, format!("person:{marco_rossi}"));
    assert_eq!(same.question.options.len(), 2);
    // The sure action is applied, owned by the new person, and depends on the assignment.
    let actions = library
        .items(&ItemFilter {
            project_id: Some(orsa),
            kind: Some(ItemKind::Action),
            ..ItemFilter::default()
        })
        .unwrap();
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].item.owner_id, Some(marco.id));
    let created = library
        .history(TargetKind::Item, actions[0].item.id)
        .unwrap();
    let assign = library.assignment_change(id, orsa).unwrap();
    assert_eq!(created[0].depends_on_id, assign);
    // The unsure decision is recorded in the meeting's project, with its confidence and
    // its quote, and depends on the assignment too.
    let decisions = library
        .items(&ItemFilter {
            kind: Some(ItemKind::Decision),
            ..ItemFilter::default()
        })
        .unwrap();
    assert_eq!(decisions.len(), 1, "{decisions:#?}");
    assert_eq!(decisions[0].item.project_id, Some(orsa));
    assert_eq!(decisions[0].evidence[0].role, EvidenceRole::Opened);
    assert_eq!(decisions[0].evidence[0].quote, "padiglione B");
    let created = library
        .history(TargetKind::Item, decisions[0].item.id)
        .unwrap();
    assert_eq!(created[0].actor, Actor::Curator);
    assert_eq!(created[0].confidence, Some(0.6));
    assert_eq!(created[0].depends_on_id, assign);

    // Saying yes to the new project creates it, assigns the meeting and (since it has
    // another project already) leaves the items where they are.
    let new_project = doubts[1].id;
    library
        .answer_doubt(new_project, DoubtAnswer::choose("yes"))
        .unwrap();
    let projects = library.projects().unwrap();
    assert_eq!(projects.len(), 2);
    let fiera = projects
        .iter()
        .find(|p| p.name == "Fiera di primavera")
        .unwrap();
    assert!(
        library
            .assignments(id)
            .unwrap()
            .iter()
            .any(|a| a.project_id == fiera.id)
    );
    let decision = library.item(decisions[0].item.id).unwrap().item;
    assert_eq!(decision.project_id, Some(orsa));
}

#[test]
fn a_calibrated_model_applies_more_on_its_own() {
    let server = MockServer::start_with(unsure);
    let setup = Setup::new(&server, CALIBRATED);
    let id = {
        let mut library = setup.lib();
        user_project(&mut library, "Orsa", "Lancio del nuovo prodotto Orsa.");
        meeting(
            &mut library,
            ManualClock::START,
            &[
                "Sono Marco Bianchi, per Orsa prenoto io lo stand alla fiera di primavera.",
                "Forse lo mettiamo nel padiglione B.",
            ],
        )
    };
    let (runner, events) = setup.start();
    runner.enqueue(JobKind::Summarize, id).unwrap();
    assert_eq!(events.curation_settles().state, JobState::Done);
    runner.stop();

    let library = setup.lib();
    // The new project is a doubt, as always; the decision, at 0.6, below 0.8, is recorded
    // without asking (ADR 0010).
    let kinds: Vec<DoubtKind> = library
        .open_doubts()
        .unwrap()
        .iter()
        .map(|d| d.kind)
        .collect();
    assert_eq!(kinds, vec![DoubtKind::NewProject]);
    assert_eq!(library.items(&ItemFilter::default()).unwrap().len(), 2);
    assert_eq!(
        library
            .curations(library.current_version(id).unwrap().unwrap().id)
            .unwrap()[0]
            .model,
        CALIBRATED
    );
}

#[test]
fn a_budget_reached_pauses_the_curation_until_it_changes() {
    let server = MockServer::start_with(unsure);
    let setup = Setup::new(&server, UNCALIBRATED);
    let id = {
        let mut library = setup.lib();
        user_project(&mut library, "Orsa", "Lancio del nuovo prodotto Orsa.");
        library
            .set_model_prices(
                setup.provider,
                UNCALIBRATED,
                ModelPrices {
                    input_micros: Some(1_000_000),
                    output_micros: Some(1_000_000),
                },
            )
            .unwrap();
        // A million tokens cost 1, over a budget of 0.5.
        library
            .record_usage(&UsageRecord {
                provider_id: setup.provider,
                model_id: UNCALIBRATED.into(),
                task: Some(ModelTask::Summary),
                input_tokens: 1_000_000,
                output_tokens: 0,
            })
            .unwrap();
        let mut settings = library.library_settings().unwrap();
        settings.usage.monthly_budget_micros = Some(500_000);
        settings.usage.enforce_budget = true;
        library.set_library_settings(&settings).unwrap();
        meeting(
            &mut library,
            ManualClock::START,
            &[
                "Sono Marco Bianchi, per Orsa prenoto io lo stand alla fiera di primavera.",
                "Forse lo mettiamo nel padiglione B.",
            ],
        )
    };
    let (runner, events) = setup.start();
    runner.enqueue(JobKind::Curate, id).unwrap();
    let paused = events.curation_settles();
    assert_eq!(paused.state, JobState::Queued);
    assert_eq!(
        paused.error_code.as_deref(),
        Some(JOB_ERROR_BUDGET_EXCEEDED)
    );
    assert_eq!(paused.attempts, 0, "a pause does not use an attempt");
    assert_eq!(
        paused.run_after,
        trama_core::jobs::next_month(setup.clock.now())
    );
    assert!(server.requests().is_empty(), "no call over the budget");

    // Raising the budget lets it run again.
    {
        let mut library = setup.lib();
        let mut settings = library.library_settings().unwrap();
        settings.usage.monthly_budget_micros = Some(50_000_000);
        library.set_library_settings(&settings).unwrap();
    }
    runner.notify();
    assert_eq!(events.curation_settles().state, JobState::Done);
    runner.stop();
    // The new project.
    assert_eq!(setup.lib().open_doubts().unwrap().len(), 1);
}

#[test]
fn a_note_is_curated_once_nobody_edits_it_for_ten_minutes() {
    let server = MockServer::start_with(|request: &Recorded| match step(request).as_str() {
        "assignment" => assignment(&[(prompt_id(request, "Orsa"), 0.95)], Value::Null),
        "extraction" => extraction(
            json!([]),
            json!([]),
            json!([action(
                "Scrivere a Paola",
                "Io",
                "open",
                "scrivere a Paola",
                0.95,
                Value::Null
            )]),
        ),
        "filter" => keep_all(request),
        other => panic!("unexpected request {other}"),
    });
    let setup = Setup::new(&server, UNCALIBRATED);
    let curate = setup.curate();
    let (orsa, note) = {
        let mut library = setup.lib();
        let orsa = user_project(&mut library, "Orsa", "Lancio del nuovo prodotto Orsa.");
        let note = library
            .create_note("Orsa", "Per Orsa: scrivere a Paola.")
            .unwrap()
            .id;
        (orsa, note)
    };
    // Still being written: not due.
    setup.clock.advance(5 * MINUTE);
    assert!(curate.due(&setup.lib()).unwrap().is_empty());
    setup.clock.advance(5 * MINUTE);
    assert_eq!(curate.due(&setup.lib()).unwrap(), vec![note]);

    let (runner, events) = setup.start();
    assert_eq!(events.curation_settles().state, JobState::Done);
    runner.stop();

    let library = setup.lib();
    let version = library.current_version(note).unwrap().unwrap();
    assert!(
        version.is_sealed(),
        "the curator reads a version that never changes"
    );
    assert_eq!(library.curations(version.id).unwrap().len(), 1);
    let actions = library
        .items(&ItemFilter {
            project_id: Some(orsa),
            ..ItemFilter::default()
        })
        .unwrap();
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].item.owner_id, Some(library.me().unwrap().id));
    assert!(actions[0].evidence[0].char_start.is_some());
    // Done: not due again.
    assert!(curate.due(&library).unwrap().is_empty());
}

#[test]
fn an_imported_note_is_curated_right_away() {
    let server = MockServer::start_with(|request: &Recorded| match step(request).as_str() {
        "assignment" => assignment(&[], Value::Null),
        "extraction" => extraction(
            json!([person("Paola Neri", "Paola Neri")]),
            json!([]),
            json!([]),
        ),
        "filter" => keep_all(request),
        other => panic!("unexpected request {other}"),
    });
    let setup = Setup::new(&server, UNCALIBRATED);
    let note = setup
        .lib()
        .import_note("Appunti", "Chiamata con Paola Neri.", ManualClock::START)
        .unwrap()
        .unwrap()
        .id;
    let (runner, events) = setup.start();
    trama_core::curator::job::enqueue(&runner, note).unwrap();
    assert_eq!(events.curation_settles().state, JobState::Done);
    runner.stop();
    let library = setup.lib();
    assert!(
        library
            .people()
            .unwrap()
            .iter()
            .any(|p| p.name == "Paola Neri")
    );
    // A source with no project and no new one: nothing else to ask.
    assert!(library.open_doubts().unwrap().is_empty());
}

#[test]
fn a_degenerate_reply_fails_the_curation_without_running_it_again() {
    let server = MockServer::start_with(|request: &Recorded| match step(request).as_str() {
        "assignment" => assignment(&[], Value::Null),
        // A confidence of 0 is degenerate, on every attempt.
        "extraction" => extraction(
            json!([{"name": "Paola Neri", "role": null, "evidence": "Paola Neri", "confidence": 0.0}]),
            json!([]),
            json!([]),
        ),
        other => panic!("unexpected request {other}"),
    });
    let setup = Setup::new(&server, UNCALIBRATED);
    let note = setup
        .lib()
        .import_note("Appunti", "Chiamata con Paola Neri.", ManualClock::START)
        .unwrap()
        .unwrap()
        .id;
    let (runner, events) = setup.start();
    trama_core::curator::job::enqueue(&runner, note).unwrap();
    let job = events.curation_settles();
    runner.stop();
    // The client asked again already: the job fails at once, with the code, instead of
    // paying for the whole pipeline again on each of its attempts.
    assert_eq!(job.state, JobState::Failed, "{job:#?}");
    assert_eq!(job.attempts, 1);
    assert_eq!(job.error_code.as_deref(), Some("degenerate_output"));
    let extractions = server
        .requests()
        .iter()
        .filter(|r| step(r) == "extraction")
        .count();
    assert_eq!(
        extractions,
        RetryPolicy::default().content_attempts as usize
    );
}

#[test]
fn a_new_run_never_redoes_what_the_user_undid_nor_rewrites_what_they_edited() {
    let server = MockServer::start_with(two_meetings);
    let setup = Setup::new(&server, UNCALIBRATED);
    let (orsa, first) = {
        let mut library = setup.lib();
        let orsa = user_project(&mut library, "Orsa", "Lancio del nuovo prodotto Orsa.");
        user_project(&mut library, "Faro", "Portale web self-service.");
        let first = meeting(&mut library, ManualClock::START, &[PLAN, DATE, FARO]);
        (orsa, first)
    };
    let (runner, events) = setup.start();
    runner.enqueue(JobKind::Summarize, first).unwrap();
    assert_eq!(events.curation_settles().state, JobState::Done);

    let of_kind = |library: &Library, kind: ItemKind| {
        library
            .items(&ItemFilter {
                project_id: Some(orsa),
                kind: Some(kind),
                ..ItemFilter::default()
            })
            .unwrap()
    };
    let plan = {
        let mut library = setup.lib();
        // The user rewrites the action and undoes the decision.
        let plan = of_kind(&library, ItemKind::Action)[0].item.id;
        library
            .apply_change(NewChange::update(
                Actor::User,
                TargetKind::Item,
                plan,
                fields(json!({"text": "Piano di comunicazione: bozza a Paola"})),
            ))
            .unwrap();
        let decision = of_kind(&library, ItemKind::Decision)[0].item.id;
        let created = library.history(TargetKind::Item, decision).unwrap()[0].id;
        library.undo_change(created).unwrap();
        plan
    };

    transcribe(&mut setup.lib(), first, &[PLAN, DATE, FARO]);
    runner.enqueue(JobKind::Summarize, first).unwrap();
    assert_eq!(events.curation_settles().state, JobState::Done);
    runner.stop();

    let library = setup.lib();
    let actions = of_kind(&library, ItemKind::Action);
    assert_eq!(
        actions.len(),
        1,
        "found again, not created twice: {actions:#?}"
    );
    assert_eq!(actions[0].item.id, plan);
    assert_eq!(
        actions[0].item.text,
        "Piano di comunicazione: bozza a Paola"
    );
    assert!(of_kind(&library, ItemKind::Decision).is_empty());
}

const RECAP: &str = "Ricapitolando: Paola Neri prepara il piano di comunicazione.";

/// A meeting on Orsa long enough to be read in parts, that ends with a recap.
fn recapped_meeting() -> Vec<String> {
    let mut lines = vec![PLAN.to_owned(), DATE.to_owned()];
    lines.extend((0..300).map(|i| {
        format!("Altro punto {i}: si parla del traffico, del meteo e delle ferie di dicembre, senza decidere.")
    }));
    lines.push(RECAP.to_owned());
    lines
}

/// The fake model for [`recapped_meeting`]: each part gets the items quoted in it, the
/// action in the first and its recap in the last; once `recap_only` is set, only the
/// recap.
fn recapped(request: &Recorded, recap_only: &AtomicBool) -> Reply {
    let in_part = |items: Vec<Value>| -> Value {
        let user = user(request);
        Value::Array(
            items
                .into_iter()
                .filter(|i| user.contains(i["evidence"].as_str().unwrap()))
                .collect(),
        )
    };
    let recap = action(
        "Preparare il piano di comunicazione",
        "Paola Neri",
        "open",
        "Paola Neri prepara il piano di comunicazione",
        0.85,
        Value::Null,
    );
    match step(request).as_str() {
        "meeting_summary" => summary(),
        "assignment" => assignment(&[(prompt_id(request, "Orsa"), 0.95)], Value::Null),
        "extraction" if recap_only.load(Ordering::SeqCst) => {
            extraction(json!([]), json!([]), in_part(vec![recap]))
        }
        "extraction" => extraction(
            in_part(vec![person("Paola Neri", "Sono Paola Neri")]),
            json!([]),
            in_part(vec![
                action(
                    "Preparare il piano di comunicazione di Orsa",
                    "Paola Neri",
                    "open",
                    "preparo io il piano di comunicazione di Orsa entro venerdì",
                    0.92,
                    json!(prompt_id(request, "Orsa")),
                ),
                recap,
            ]),
        ),
        "filter" => keep_all(request),
        // A source read in parts: the copies step finds no copy (#235).
        "copies" => chat(&json!({"groups": []})),
        "linking" => chat(&json!({"links": []})),
        other => panic!("unexpected request {other}"),
    }
}

#[test]
fn a_recap_is_folded_and_a_later_read_of_it_alone_does_not_bring_it_back() {
    let recap_only = Arc::new(AtomicBool::new(false));
    let server = MockServer::start_with({
        let recap_only = recap_only.clone();
        move |request| recapped(request, &recap_only)
    });
    let setup = Setup::new(&server, UNCALIBRATED);
    let (orsa, source) = {
        let mut library = setup.lib();
        let orsa = user_project(&mut library, "Orsa", "Lancio del nuovo prodotto Orsa.");
        let lines = recapped_meeting();
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        let source = meeting(&mut library, ManualClock::START, &lines);
        (orsa, source)
    };
    let (runner, events) = setup.start();
    runner.enqueue(JobKind::Summarize, source).unwrap();
    assert_eq!(events.curation_settles().state, JobState::Done);
    runner.stop();

    let actions = |library: &Library| {
        library
            .items(&ItemFilter {
                project_id: Some(orsa),
                kind: Some(ItemKind::Action),
                ..ItemFilter::default()
            })
            .unwrap()
    };
    let plan = {
        let mut library = setup.lib();
        let found = actions(&library);
        assert_eq!(found.len(), 1, "the recap is folded: {found:#?}");
        assert_eq!(
            found[0].item.text,
            "Preparare il piano di comunicazione di Orsa"
        );
        // The user rewrites it.
        let plan = found[0].item.id;
        library
            .apply_change(NewChange::update(
                Actor::User,
                TargetKind::Item,
                plan,
                fields(json!({"text": "Piano di comunicazione: bozza a Paola"})),
            ))
            .unwrap();
        plan
    };

    // A later read finds only the recap: it is the same action, found again.
    recap_only.store(true, Ordering::SeqCst);
    let lines = recapped_meeting();
    read_again(
        &setup,
        source,
        &lines.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    let library = setup.lib();
    let found = actions(&library);
    assert_eq!(found.len(), 1, "not brought back: {found:#?}");
    assert_eq!(found[0].item.id, plan);
    assert_eq!(found[0].item.text, "Piano di comunicazione: bozza a Paola");
    let all = library
        .items(&ItemFilter {
            kind: Some(ItemKind::Action),
            ..ItemFilter::default()
        })
        .unwrap();
    assert_eq!(all.len(), 1, "no item outside the project either: {all:#?}");
}

#[test]
fn a_later_read_of_the_recap_alone_does_not_bring_back_an_item_the_user_undid() {
    let recap_only = Arc::new(AtomicBool::new(false));
    let server = MockServer::start_with({
        let recap_only = recap_only.clone();
        move |request| recapped(request, &recap_only)
    });
    let setup = Setup::new(&server, UNCALIBRATED);
    let source = {
        let mut library = setup.lib();
        user_project(&mut library, "Orsa", "Lancio del nuovo prodotto Orsa.");
        let lines = recapped_meeting();
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        meeting(&mut library, ManualClock::START, &lines)
    };
    let (runner, events) = setup.start();
    runner.enqueue(JobKind::Summarize, source).unwrap();
    assert_eq!(events.curation_settles().state, JobState::Done);
    runner.stop();

    let actions = |library: &Library| {
        library
            .items(&ItemFilter {
                kind: Some(ItemKind::Action),
                ..ItemFilter::default()
            })
            .unwrap()
    };
    {
        let mut library = setup.lib();
        let found = actions(&library);
        assert_eq!(found.len(), 1, "the recap is folded: {found:#?}");
        // The user undoes it.
        let created = library.history(TargetKind::Item, found[0].item.id).unwrap()[0].id;
        library.undo_change(created).unwrap();
        assert!(actions(&library).is_empty());
    }

    // A later read finds only the recap: a copy of what the user undid, not made again.
    recap_only.store(true, Ordering::SeqCst);
    let lines = recapped_meeting();
    read_again(
        &setup,
        source,
        &lines.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    let found = actions(&setup.lib());
    assert!(found.is_empty(), "not brought back: {found:#?}");
}

const POSTGRES_TO_MYSQL: &str = "Per Orsa migriamo i dati da Postgres a MySQL entro gennaio.";
const MYSQL_TO_POSTGRES: &str = "Poi, a febbraio, migriamo i dati da MySQL a Postgres.";

/// A meeting on Orsa long enough to be read in parts, with two migrations in the same
/// words, the other way round.
fn migrations_meeting() -> Vec<String> {
    let mut lines = vec![POSTGRES_TO_MYSQL.to_owned()];
    lines.extend((0..300).map(|i| {
        format!("Altro punto {i}: si parla del traffico, del meteo e delle ferie di dicembre, senza decidere.")
    }));
    lines.push(MYSQL_TO_POSTGRES.to_owned());
    lines
}

/// The fake model for [`migrations_meeting`]: the first read finds the first migration,
/// a later one (once `later` is set) only the second.
fn migrations(request: &Recorded, later: &AtomicBool) -> Reply {
    let in_part = |items: Vec<Value>| -> Value {
        let user = user(request);
        Value::Array(
            items
                .into_iter()
                .filter(|i| user.contains(i["evidence"].as_str().unwrap()))
                .collect(),
        )
    };
    match step(request).as_str() {
        "meeting_summary" => summary(),
        "assignment" => assignment(&[(prompt_id(request, "Orsa"), 0.95)], Value::Null),
        "extraction" if later.load(Ordering::SeqCst) => extraction(
            json!([]),
            in_part(vec![decision(
                "Migriamo i dati da MySQL a Postgres",
                "migriamo i dati da MySQL a Postgres",
                0.9,
                Value::Null,
            )]),
            json!([]),
        ),
        "extraction" => extraction(
            json!([]),
            in_part(vec![decision(
                "Migriamo i dati da Postgres a MySQL entro gennaio",
                "migriamo i dati da Postgres a MySQL entro gennaio",
                0.9,
                Value::Null,
            )]),
            json!([]),
        ),
        "filter" => keep_all(request),
        // A source read in parts: the copies step finds no copy (#235).
        "copies" => chat(&json!({"groups": []})),
        "linking" => chat(&json!({"links": []})),
        other => panic!("unexpected request {other}"),
    }
}

#[test]
fn a_later_item_with_the_same_words_in_another_order_is_a_new_item() {
    let later = Arc::new(AtomicBool::new(false));
    let server = MockServer::start_with({
        let later = later.clone();
        move |request| migrations(request, &later)
    });
    let setup = Setup::new(&server, UNCALIBRATED);
    let source = {
        let mut library = setup.lib();
        user_project(&mut library, "Orsa", "Lancio del nuovo prodotto Orsa.");
        let lines = migrations_meeting();
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        meeting(&mut library, ManualClock::START, &lines)
    };
    let (runner, events) = setup.start();
    runner.enqueue(JobKind::Summarize, source).unwrap();
    assert_eq!(events.curation_settles().state, JobState::Done);
    runner.stop();

    later.store(true, Ordering::SeqCst);
    let lines = migrations_meeting();
    read_again(
        &setup,
        source,
        &lines.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    let mut texts: Vec<String> = setup
        .lib()
        .items(&ItemFilter {
            kind: Some(ItemKind::Decision),
            ..ItemFilter::default()
        })
        .unwrap()
        .into_iter()
        .map(|i| i.item.text)
        .collect();
    texts.sort();
    assert_eq!(
        texts,
        [
            "Migriamo i dati da MySQL a Postgres",
            "Migriamo i dati da Postgres a MySQL entro gennaio"
        ]
    );
}

#[test]
fn a_meeting_read_in_one_part_keeps_its_copies() {
    let server =
        MockServer::start_with(|request: &Recorded| recapped(request, &AtomicBool::new(false)));
    let setup = Setup::new(&server, UNCALIBRATED);
    let (orsa, source) = {
        let mut library = setup.lib();
        let orsa = user_project(&mut library, "Orsa", "Lancio del nuovo prodotto Orsa.");
        let source = meeting(&mut library, ManualClock::START, &[PLAN, DATE, RECAP]);
        (orsa, source)
    };
    let (runner, events) = setup.start();
    runner.enqueue(JobKind::Summarize, source).unwrap();
    assert_eq!(events.curation_settles().state, JobState::Done);
    runner.stop();
    let actions = setup
        .lib()
        .items(&ItemFilter {
            project_id: Some(orsa),
            kind: Some(ItemKind::Action),
            ..ItemFilter::default()
        })
        .unwrap();
    // The fold runs only on a source read in parts (#235): both stay, as before.
    assert_eq!(actions.len(), 2, "{actions:#?}");
}

const IOS: &str = "Per Orsa: rilasciamo la app iOS al cliente Acme venerdì.";
const ANDROID: &str = "Per Orsa: rilasciamo la app iOS al cliente Acme venerdì.\n\
    E rilasciamo anche la app Android al cliente Acme venerdì.";

/// The fake model for a note on Orsa: the first version takes the iOS release; once the
/// user adds the Android one, the extraction returns only that.
fn releases(request: &Recorded) -> Reply {
    let edited = user(request).contains("Android");
    match step(request).as_str() {
        "assignment" => assignment(&[(prompt_id(request, "Orsa"), 0.95)], Value::Null),
        "extraction" if edited => extraction(
            json!([]),
            json!([decision(
                "Rilasciamo la app Android al cliente Acme venerdì",
                "rilasciamo anche la app Android al cliente Acme venerdì",
                0.95,
                Value::Null
            )]),
            json!([]),
        ),
        "extraction" => extraction(
            json!([]),
            json!([decision(
                "Rilasciamo la app iOS al cliente Acme venerdì",
                "rilasciamo la app iOS al cliente Acme venerdì",
                0.95,
                Value::Null
            )]),
            json!([]),
        ),
        "filter" => keep_all(request),
        "linking" => chat(&json!({"links": []})),
        other => panic!("unexpected request {other}"),
    }
}

#[test]
fn a_new_item_of_a_short_note_is_never_taken_for_an_earlier_one() {
    let server = MockServer::start_with(releases);
    let setup = Setup::new(&server, UNCALIBRATED);
    let (orsa, note) = {
        let mut library = setup.lib();
        let orsa = user_project(&mut library, "Orsa", "Lancio del nuovo prodotto Orsa.");
        let note = library
            .import_note("Orsa", IOS, ManualClock::START)
            .unwrap()
            .unwrap()
            .id;
        (orsa, note)
    };
    let (runner, events) = setup.start();
    trama_core::curator::job::enqueue(&runner, note).unwrap();
    assert_eq!(events.curation_settles().state, JobState::Done);
    setup.lib().save_note(note, ANDROID).unwrap();
    setup.clock.advance(10 * MINUTE);
    trama_core::curator::job::enqueue(&runner, note).unwrap();
    assert_eq!(events.curation_settles().state, JobState::Done);
    runner.stop();

    let library = setup.lib();
    let mut texts: Vec<String> = library
        .items(&ItemFilter {
            project_id: Some(orsa),
            kind: Some(ItemKind::Decision),
            ..ItemFilter::default()
        })
        .unwrap()
        .into_iter()
        .map(|i| i.item.text)
        .collect();
    texts.sort();
    assert_eq!(
        texts,
        [
            "Rilasciamo la app Android al cliente Acme venerdì",
            "Rilasciamo la app iOS al cliente Acme venerdì"
        ]
    );
}

const NOTE_V1: &str = "Per Orsa: Paola Neri prepara il piano entro venerdì.\n\
    Decidiamo di usare Postgres.\n\
    Luca scrive al fornitore.";
const NOTE_V2: &str = "Per Orsa: Paola Neri prepara il piano entro lunedì.\n\
    Serve ordinare le magliette per lo stand, le ordina Paola Neri.";

/// The fake model for a note on Orsa, before and after the user edits it.
fn edited_note(request: &Recorded) -> Reply {
    let first = user(request).contains("venerdì");
    match step(request).as_str() {
        "assignment" => assignment(&[(prompt_id(request, "Orsa"), 0.95)], Value::Null),
        "extraction" if first => extraction(
            json!([person("Paola Neri", "Paola Neri")]),
            json!([decision(
                "Usare Postgres per Orsa",
                "Decidiamo di usare Postgres",
                0.95,
                Value::Null
            )]),
            json!([
                action(
                    "Preparare il piano entro venerdì",
                    "Paola Neri",
                    "open",
                    "Paola Neri prepara il piano entro venerdì",
                    0.95,
                    Value::Null
                ),
                action(
                    "Scrivere al fornitore",
                    "Luca",
                    "open",
                    "Luca scrive al fornitore",
                    0.95,
                    Value::Null
                ),
            ]),
        ),
        "extraction" => extraction(
            json!([person("Paola Neri", "Paola Neri")]),
            json!([]),
            json!([
                action(
                    "Preparare il piano entro lunedì",
                    "Paola Neri",
                    "open",
                    "Paola Neri prepara il piano entro lunedì",
                    0.95,
                    Value::Null
                ),
                action(
                    "Ordinare le magliette per lo stand",
                    "Paola Neri",
                    "open",
                    "Serve ordinare le magliette per lo stand",
                    0.95,
                    Value::Null
                ),
            ]),
        ),
        "filter" => keep_all(request),
        other => panic!("unexpected request {other}"),
    }
}

#[test]
fn an_edited_note_is_compared_with_what_the_curator_read_before() {
    let server = MockServer::start_with(edited_note);
    let setup = Setup::new(&server, UNCALIBRATED);
    let (orsa, note) = {
        let mut library = setup.lib();
        let orsa = user_project(&mut library, "Orsa", "Lancio del nuovo prodotto Orsa.");
        let note = library
            .import_note("Orsa", NOTE_V1, ManualClock::START)
            .unwrap()
            .unwrap()
            .id;
        (orsa, note)
    };
    let (runner, events) = setup.start();
    trama_core::curator::job::enqueue(&runner, note).unwrap();
    assert_eq!(events.curation_settles().state, JobState::Done);

    let item = |library: &Library, text: &str| -> Option<ItemWithEvidence> {
        library
            .items(&ItemFilter {
                project_id: Some(orsa),
                ..ItemFilter::default()
            })
            .unwrap()
            .into_iter()
            .find(|i| i.item.text.contains(text))
    };
    let (plan, postgres, supplier) = {
        let mut library = setup.lib();
        let plan = item(&library, "piano").unwrap().item.id;
        let postgres = item(&library, "Postgres").unwrap().item.id;
        let supplier = item(&library, "fornitore").unwrap().item.id;
        // The user tells the curator something about the supplier's action.
        trama_core::knowledge::edits::add_note(
            &mut library,
            TargetKind::Item,
            supplier,
            "Luca lo fa a voce, teniamolo.",
        )
        .unwrap();
        // The user edits the note: a new version, curated once it is idle.
        library.save_note(note, NOTE_V2).unwrap();
        (plan, postgres, supplier)
    };
    setup.clock.advance(10 * MINUTE);
    trama_core::curator::job::enqueue(&runner, note).unwrap();
    assert_eq!(events.curation_settles().state, JobState::Done);
    runner.stop();

    let library = setup.lib();
    let versions = library.versions(note).unwrap();
    assert_eq!(versions.len(), 2);
    assert!(versions[1].is_sealed());
    let run = library.curations(versions[1].id).unwrap()[0].id;

    // The plan is the same action, reworded, with a quote from each version.
    let reworded = item(&library, "piano").unwrap();
    assert_eq!(reworded.item.id, plan);
    assert_eq!(reworded.item.text, "Preparare il piano entro lunedì");
    let quotes: Vec<(EvidenceRole, Id)> = reworded
        .evidence
        .iter()
        .map(|e| (e.role, e.version_id))
        .collect();
    assert_eq!(
        quotes,
        vec![
            (EvidenceRole::Opened, versions[0].id),
            (EvidenceRole::Updated, versions[1].id)
        ]
    );
    let update = library
        .history(TargetKind::Item, plan)
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(
        (
            update.actor,
            update.reason,
            update.source_id,
            update.curation_id
        ),
        (
            Actor::Curator,
            Some(ChangeReason::SourceEdited),
            Some(note),
            Some(run)
        )
    );
    // The decision the note no longer says is taken back by the curator.
    assert!(item(&library, "Postgres").is_none());
    let taken_back = library
        .history(TargetKind::Item, postgres)
        .unwrap()
        .pop()
        .unwrap();
    assert!(taken_back.undoes_id.is_some());
    assert_eq!(
        (taken_back.actor, taken_back.reason, taken_back.source_id),
        (Actor::Curator, Some(ChangeReason::SourceEdited), Some(note))
    );
    // The action the user wrote a note about stays.
    assert_eq!(item(&library, "fornitore").unwrap().item.id, supplier);
    // What the new version says for the first time is added.
    let shirts = item(&library, "magliette").unwrap();
    assert_eq!(shirts.evidence[0].role, EvidenceRole::Opened);
    assert_eq!(shirts.evidence[0].version_id, versions[1].id);
    assert!(library.open_doubts().unwrap().is_empty());
}

/// [`two_meetings`], with the second meeting transcribed again with fewer lines.
fn retold(request: &Recorded) -> Reply {
    let user = user(request);
    let second = !user.contains("preparo io il piano");
    match step(request).as_str() {
        "extraction" if second && !user.contains("è pronto") => {
            let decisions = if user.contains("slitta") {
                json!([decision(
                    "Il lancio di Orsa slitta al 19 maggio",
                    "slitta al 19 maggio",
                    0.93,
                    Value::Null
                )])
            } else {
                json!([])
            };
            extraction(json!([person("Paola", "Paola")]), decisions, json!([]))
        }
        _ => two_meetings(request),
    }
}

#[test]
fn a_meeting_transcribed_again_takes_back_what_it_no_longer_says() {
    let server = MockServer::start_with(retold);
    let setup = Setup::new(&server, UNCALIBRATED);
    let (orsa, first, second) = {
        let mut library = setup.lib();
        let orsa = user_project(&mut library, "Orsa", "Lancio del nuovo prodotto Orsa.");
        user_project(&mut library, "Faro", "Portale web self-service.");
        let first = meeting(&mut library, ManualClock::START, &[PLAN, DATE, FARO]);
        let second = meeting(
            &mut library,
            ManualClock::START + 7 * common::DAY,
            &[PLAN_DONE, NEW_DATE],
        );
        (orsa, first, second)
    };
    let (runner, events) = setup.start();
    for id in [first, second] {
        runner.enqueue(JobKind::Summarize, id).unwrap();
        assert_eq!(events.curation_settles().state, JobState::Done);
    }
    let of_kind = |library: &Library, kind: ItemKind, text: &str| -> Item {
        library
            .items(&ItemFilter {
                project_id: Some(orsa),
                kind: Some(kind),
                ..ItemFilter::default()
            })
            .unwrap()
            .into_iter()
            .map(|i| i.item)
            .find(|i| i.text.contains(text))
            .unwrap_or_else(|| panic!("no {text}"))
    };
    let (plan, old_date) = {
        let library = setup.lib();
        let plan = of_kind(&library, ItemKind::Action, "piano");
        assert_eq!(plan.state, ItemState::Done);
        let old_date = of_kind(&library, ItemKind::Decision, "12 maggio");
        assert_eq!(old_date.state, ItemState::Replaced);
        (plan.id, old_date.id)
    };

    // Transcribed again without the line that said the plan was sent.
    transcribe(&mut setup.lib(), second, &["Ciao a tutti.", NEW_DATE]);
    runner.enqueue(JobKind::Summarize, second).unwrap();
    assert_eq!(events.curation_settles().state, JobState::Done);
    {
        let library = setup.lib();
        let reopened = of_kind(&library, ItemKind::Action, "piano");
        assert_eq!(reopened.id, plan);
        assert_eq!(
            (reopened.state, reopened.closed_by),
            (ItemState::Open, None)
        );
        let undo = library
            .history(TargetKind::Item, plan)
            .unwrap()
            .pop()
            .unwrap();
        assert!(undo.undoes_id.is_some());
        assert_eq!(
            (undo.actor, undo.reason, undo.source_id),
            (
                Actor::Curator,
                Some(ChangeReason::SourceEdited),
                Some(second)
            )
        );
        // The new date is still said: the old decision stays replaced.
        assert_eq!(
            library.item(old_date).unwrap().item.state,
            ItemState::Replaced
        );
    }

    // Transcribed again with neither line: the new date goes, and the old one is back.
    transcribe(
        &mut setup.lib(),
        second,
        &["Paola: ci sentiamo la prossima settimana."],
    );
    runner.enqueue(JobKind::Summarize, second).unwrap();
    assert_eq!(events.curation_settles().state, JobState::Done);
    runner.stop();

    let library = setup.lib();
    let decisions: Vec<Item> = library
        .items(&ItemFilter {
            project_id: Some(orsa),
            kind: Some(ItemKind::Decision),
            ..ItemFilter::default()
        })
        .unwrap()
        .into_iter()
        .map(|i| i.item)
        .collect();
    assert_eq!(decisions.len(), 1, "{decisions:#?}");
    assert_eq!(decisions[0].id, old_date);
    assert_eq!(decisions[0].state, ItemState::Active);
    assert_eq!(decisions[0].replaced_by_id, None);
    assert_eq!(library.versions(second).unwrap().len(), 3);
}

#[test]
fn the_curator_reads_the_notes_of_a_project_merged_into_another() {
    let server = MockServer::start_with(two_meetings);
    let setup = Setup::new(&server, UNCALIBRATED);
    let first = {
        let mut library = setup.lib();
        let orsa = user_project(&mut library, "Orsa", "Lancio del nuovo prodotto Orsa.");
        user_project(&mut library, "Faro", "Portale web self-service.");
        let old = user_project(&mut library, "Lancio Orsa", "Il lancio di Orsa.");
        trama_core::knowledge::edits::add_note(
            &mut library,
            TargetKind::Project,
            old,
            "Il collaudo di Orsa lo segue Paola.",
        )
        .unwrap();
        library
            .apply_change(NewChange::merge(
                Actor::User,
                TargetKind::Project,
                old,
                orsa,
            ))
            .unwrap()
            .applied()
            .unwrap();
        meeting(&mut library, ManualClock::START, &[PLAN, DATE, FARO])
    };
    let (runner, events) = setup.start();
    runner.enqueue(JobKind::Summarize, first).unwrap();
    assert_eq!(events.curation_settles().state, JobState::Done);
    runner.stop();

    let assignment = server
        .requests()
        .into_iter()
        .find(|r| step(r) == "assignment")
        .unwrap();
    assert!(
        system(&assignment).contains("Il collaudo di Orsa lo segue Paola."),
        "{}",
        system(&assignment)
    );
}

#[test]
fn a_meeting_trashed_while_it_is_curated_gets_no_knowledge_until_it_is_restored() {
    // The meeting goes to the trash while the model reads it, the first time only.
    let shared: Arc<std::sync::OnceLock<(SharedLibrary, Id)>> = Arc::default();
    let trash = Arc::clone(&shared);
    let trashed = AtomicBool::new(false);
    let server = MockServer::start_with(move |request| {
        if step(request) == "extraction"
            && let Some((library, id)) = trash.get()
            && !trashed.swap(true, Ordering::SeqCst)
        {
            lock(library).trash(*id).unwrap();
        }
        two_meetings(request)
    });
    let setup = Setup::new(&server, UNCALIBRATED);
    let (orsa, first) = {
        let mut library = setup.lib();
        let orsa = user_project(&mut library, "Orsa", "Lancio del nuovo prodotto Orsa.");
        user_project(&mut library, "Faro", "Portale web self-service.");
        let first = meeting(&mut library, ManualClock::START, &[PLAN, DATE, FARO]);
        (orsa, first)
    };
    shared
        .set((Arc::clone(&setup.library), first))
        .unwrap_or_else(|_| unreachable!());
    let people_before = setup.lib().people().unwrap().len();
    let (runner, events) = setup.start();
    runner.enqueue(JobKind::Summarize, first).unwrap();
    // It stops cleanly: nothing to retry, nothing written.
    let job = events.curation_settles();
    runner.stop();
    assert_eq!(job.state, JobState::Done, "{job:?}");

    let mut library = setup.lib();
    assert!(library.source(first).unwrap().deleted_at.is_some());
    let check = |library: &Library| {
        assert!(library.items_from_source(first).unwrap().is_empty());
        assert!(library.assignments(first).unwrap().is_empty());
        assert!(library.source_people(first).unwrap().is_empty());
        assert_eq!(library.people().unwrap().len(), people_before);
        assert!(library.open_doubts().unwrap().is_empty());
        assert!(
            library
                .items(&ItemFilter {
                    project_id: Some(orsa),
                    ..ItemFilter::default()
                })
                .unwrap()
                .is_empty()
        );
    };
    check(&library);
    // The run is not counted as done, so the version can be read again later.
    let version = library.current_version(first).unwrap().unwrap().id;
    let runs = library.curations(version).unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].state, CurationState::Failed);
    // Restoring it brings nothing back either: nothing was hidden.
    library.restore(first).unwrap();
    check(&library);

    // But the curator reads it again (X-01), once: restoring it again, or trashing and
    // restoring it before the run, queues nothing more.
    let queued = |library: &Library| -> Vec<Id> {
        library
            .jobs_for(first)
            .unwrap()
            .into_iter()
            .filter(|j| j.kind == JobKind::Curate && j.state == JobState::Queued)
            .map(|j| j.id)
            .collect()
    };
    let again = queued(&library);
    assert_eq!(again.len(), 1, "{:#?}", library.jobs_for(first).unwrap());
    library.restore(first).unwrap();
    library.trash(first).unwrap();
    library.restore(first).unwrap();
    assert_eq!(queued(&library), again);
    drop(library);

    let (runner, events) = setup.start();
    let job = events.curation_settles();
    runner.stop();
    assert_eq!(job.id, again[0]);
    assert_eq!(job.state, JobState::Done, "{job:?}");
    let library = setup.lib();
    assert_eq!(library.items_from_source(first).unwrap().len(), 3);
    let orsa_items = library
        .items(&ItemFilter {
            project_id: Some(orsa),
            ..ItemFilter::default()
        })
        .unwrap();
    assert_eq!(orsa_items.len(), 2, "{orsa_items:#?}");
    let runs = library.curations(version).unwrap();
    let states: Vec<CurationState> = runs.iter().map(|r| r.state).collect();
    assert_eq!(states, vec![CurationState::Failed, CurationState::Done]);
    assert!(library.active_jobs().unwrap().is_empty());
}

#[test]
fn a_meeting_deleted_for_good_while_it_is_curated_ends_the_job_cleanly() {
    // The meeting goes to the trash and is deleted for good while the model reads it.
    let shared: Arc<std::sync::OnceLock<(SharedLibrary, Id)>> = Arc::default();
    let purge = Arc::clone(&shared);
    let server = MockServer::start_with(move |request| {
        if step(request) == "extraction"
            && let Some((library, id)) = purge.get()
        {
            let mut library = lock(library);
            if library.source(*id).is_ok() {
                library.trash(*id).unwrap();
                library.delete_for_good(*id).unwrap();
            }
        }
        two_meetings(request)
    });
    let setup = Setup::new(&server, UNCALIBRATED);
    let (orsa, first, second) = {
        let mut library = setup.lib();
        let orsa = user_project(&mut library, "Orsa", "Lancio del nuovo prodotto Orsa.");
        user_project(&mut library, "Faro", "Portale web self-service.");
        let first = meeting(&mut library, ManualClock::START, &[PLAN, DATE, FARO]);
        let second = meeting(
            &mut library,
            ManualClock::START + common::DAY,
            &["Ciao a tutti."],
        );
        (orsa, first, second)
    };
    shared
        .set((Arc::clone(&setup.library), first))
        .unwrap_or_else(|_| unreachable!());
    let people_before = setup.lib().people().unwrap().len();
    let (runner, events) = setup.start();
    runner.enqueue(JobKind::Summarize, first).unwrap();
    // Deleting the source deletes its job too, so its end sends no event. One worker
    // runs the jobs in turn: once a job queued after it is done, it has ended.
    events.wait_for(|e| e.job.kind == JobKind::Curate && e.job.state == JobState::Running);
    let after = runner.enqueue(JobKind::Summarize, second).unwrap();
    events.wait_for(|e| e.job.id == after.id && e.job.state == JobState::Done);
    runner.stop();

    let library = setup.lib();
    assert!(library.source(first).is_err());
    // The job neither wrote anything nor stayed behind to retry.
    assert!(
        library
            .active_jobs()
            .unwrap()
            .iter()
            .all(|j| j.target_id != Some(first))
    );
    assert_eq!(library.people().unwrap().len(), people_before);
    assert!(library.open_doubts().unwrap().is_empty());
    assert!(
        library
            .items(&ItemFilter {
                project_id: Some(orsa),
                ..ItemFilter::default()
            })
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_meeting_curated_again_does_not_duplicate_the_action_it_closed() {
    let server = MockServer::start_with(two_meetings);
    let setup = Setup::new(&server, UNCALIBRATED);
    let (orsa, first, second) = {
        let mut library = setup.lib();
        let orsa = user_project(&mut library, "Orsa", "Lancio del nuovo prodotto Orsa.");
        user_project(&mut library, "Faro", "Portale web self-service.");
        let first = meeting(&mut library, ManualClock::START, &[PLAN, DATE, FARO]);
        let second = meeting(
            &mut library,
            ManualClock::START + 7 * common::DAY,
            &[PLAN_DONE, NEW_DATE],
        );
        (orsa, first, second)
    };
    let (runner, events) = setup.start();
    for id in [first, second] {
        runner.enqueue(JobKind::Summarize, id).unwrap();
        assert_eq!(events.curation_settles().state, JobState::Done);
    }
    let items = |library: &Library| -> Vec<Item> {
        library
            .items(&ItemFilter {
                project_id: Some(orsa),
                ..ItemFilter::default()
            })
            .unwrap()
            .into_iter()
            .map(|i| i.item)
            .collect()
    };
    let before = items(&setup.lib());
    let plan = before
        .iter()
        .find(|i| i.kind == ItemKind::Action)
        .unwrap()
        .clone();
    assert_eq!(plan.state, ItemState::Done);

    // Transcribed again, saying the same: the run that closed the plan is read again.
    transcribe(&mut setup.lib(), second, &[PLAN_DONE, NEW_DATE]);
    runner.enqueue(JobKind::Summarize, second).unwrap();
    assert_eq!(events.curation_settles().state, JobState::Done);
    runner.stop();

    let library = setup.lib();
    let after = items(&library);
    let actions: Vec<&Item> = after
        .iter()
        .filter(|i| i.kind == ItemKind::Action)
        .collect();
    assert_eq!(actions.len(), 1, "{actions:#?}");
    assert_eq!(actions[0].id, plan.id);
    assert_eq!(actions[0].state, ItemState::Done);
    assert_eq!(after.len(), before.len(), "{after:#?}");
    assert!(library.open_doubts().unwrap().is_empty());
}

/// The fake model for two meetings that both talk about a fair that is not a project.
fn fair(request: &Recorded) -> Reply {
    let user = user(request);
    let first = user.contains("prenoto io lo stand");
    let (quote, text, said) = if first {
        (
            "lo stand alla fiera di primavera",
            "Prenotare lo stand alla fiera",
            "prenoto io lo stand",
        )
    } else {
        (
            "i volantini per la fiera di primavera",
            "Ordinare i volantini per la fiera",
            "ordino io i volantini",
        )
    };
    match step(request).as_str() {
        "meeting_summary" => summary(),
        "assignment" => assignment(
            &[],
            json!({"name": "Fiera di primavera", "description": "Lo stand alla fiera di primavera.",
                   "evidence": quote, "confidence": 0.9}),
        ),
        "extraction" => extraction(
            json!([]),
            json!([]),
            json!([action(text, "Io", "open", said, 0.95, Value::Null)]),
        ),
        "filter" => keep_all(request),
        other => panic!("unexpected request {other}"),
    }
}

#[test]
fn two_meetings_proposing_the_same_new_project_ask_once_and_both_join_it() {
    let server = MockServer::start_with(fair);
    let setup = Setup::new(&server, UNCALIBRATED);
    let (first, second) = {
        let mut library = setup.lib();
        let first = meeting(
            &mut library,
            ManualClock::START,
            &["Per la fiera di primavera prenoto io lo stand alla fiera di primavera."],
        );
        let second = meeting(
            &mut library,
            ManualClock::START + common::DAY,
            &["Sì, ordino io i volantini per la fiera di primavera."],
        );
        (first, second)
    };
    let (runner, events) = setup.start();
    for id in [first, second] {
        runner.enqueue(JobKind::Summarize, id).unwrap();
        assert_eq!(events.curation_settles().state, JobState::Done);
    }
    runner.stop();

    let mut library = setup.lib();
    // Each meeting keeps its proposal; the queue asks once.
    assert_eq!(library.pending_source_doubts(first).unwrap().len(), 1);
    assert_eq!(library.pending_source_doubts(second).unwrap().len(), 1);
    let open = library.open_doubts().unwrap();
    assert_eq!(open.len(), 1, "{open:#?}");
    assert_eq!(open[0].kind, DoubtKind::NewProject);

    library
        .answer_doubt(open[0].id, DoubtAnswer::choose("yes"))
        .unwrap();
    let projects = library.projects().unwrap();
    assert_eq!(projects.len(), 1);
    let fiera = projects[0].id;
    for (id, confidence) in [(first, None), (second, Some(0.9))] {
        let assignments = library.assignments(id).unwrap();
        assert_eq!(assignments.len(), 1, "{id}");
        assert_eq!(
            (assignments[0].project_id, assignments[0].confidence),
            (fiera, confidence)
        );
    }
    // The action of each meeting went with it.
    let actions = library
        .items(&ItemFilter {
            project_id: Some(fiera),
            ..ItemFilter::default()
        })
        .unwrap();
    assert_eq!(actions.len(), 2, "{actions:#?}");
    assert!(library.open_doubts().unwrap().is_empty());
}

/// Gives the user a name and other names, as Settings › Profile does.
fn name_the_user(library: &mut Library, name: &str, aliases: &[&str]) {
    let me = library.me().unwrap().id;
    library
        .apply_change(NewChange::update(
            Actor::User,
            TargetKind::Person,
            me,
            fields(json!({"name": name, "aliases": aliases})),
        ))
        .unwrap();
}

const USER_LINE: &str = "THE USER (\"Io\"): Giulia Conti (also called: Giuli)";
const ASKED: &str = "Giulia, il preventivo per Orsa lo mandi tu?";
const TAKEN: &str = "Sì, lo faccio io entro giovedì.";

#[test]
fn an_action_taken_on_the_microphone_track_is_owned_by_the_user() {
    // The fake model gives the action to "Io" only when the request says who "Io" is;
    // otherwise to "Giulia", as a model that doesn't know the user would.
    let server = MockServer::start_with(|request: &Recorded| {
        let knows = user(request).contains(&format!("\n{USER_LINE}\n"));
        match step(request).as_str() {
            "assignment" => assignment(&[(prompt_id(request, "Orsa"), 0.95)], Value::Null),
            "extraction" => extraction(
                if knows {
                    json!([])
                } else {
                    json!([person("Giulia", "Giulia")])
                },
                json!([]),
                json!([action(
                    "Mandare il preventivo per Orsa",
                    if knows { "Io" } else { "Giulia" },
                    "open",
                    "lo faccio io entro giovedì",
                    0.95,
                    Value::Null
                )]),
            ),
            "filter" => keep_all(request),
            other => panic!("unexpected request {other}"),
        }
    });
    let setup = Setup::new(&server, UNCALIBRATED);
    let (orsa, id) = {
        let mut library = setup.lib();
        name_the_user(&mut library, "Giulia Conti", &["Giuli"]);
        let orsa = user_project(&mut library, "Orsa", "Lancio del nuovo prodotto Orsa.");
        let id = library.create_meeting("it", ManualClock::START).unwrap().id;
        library
            .add_transcription(
                id,
                "fake-engine",
                &[
                    NewSegment {
                        role: Role::Others,
                        start_ms: 0,
                        end_ms: 4_000,
                        text: ASKED.into(),
                    },
                    NewSegment {
                        role: Role::Me,
                        start_ms: 5_000,
                        end_ms: 8_000,
                        text: TAKEN.into(),
                    },
                ],
            )
            .unwrap();
        (orsa, id)
    };
    let (runner, events) = setup.start();
    runner.enqueue(JobKind::Curate, id).unwrap();
    assert_eq!(events.curation_settles().state, JobState::Done);
    runner.stop();

    // Every request said who "Io" is.
    let requests = server.requests();
    assert!(!requests.is_empty());
    for request in requests {
        assert!(user(&request).contains(USER_LINE), "{}", user(&request));
    }
    let library = setup.lib();
    let me = library.me().unwrap();
    let actions = library
        .items(&ItemFilter {
            project_id: Some(orsa),
            kind: Some(ItemKind::Action),
            ..ItemFilter::default()
        })
        .unwrap();
    assert_eq!(actions.len(), 1, "{actions:#?}");
    assert_eq!(actions[0].item.owner_id, Some(me.id));
    // Nobody else called Giulia.
    let people = library.people().unwrap();
    assert_eq!(people.len(), 1, "{people:#?}");
    assert!(people[0].is_me);
    let version = library.current_version(id).unwrap().unwrap().id;
    let runs = library.curations(version).unwrap();
    assert_eq!(runs[0].prompt_version, trama_core::curator::PROMPT_VERSION);
}

#[test]
fn without_a_curator_model_a_source_waits_instead_of_failing() {
    let server = MockServer::start_with(|request: &Recorded| match step(request).as_str() {
        "assignment" => assignment(&[(prompt_id(request, "Orsa"), 0.95)], Value::Null),
        "extraction" => extraction(json!([]), json!([]), json!([])),
        "filter" => keep_all(request),
        other => panic!("unexpected request {other}"),
    });
    let setup = Setup::new(&server, UNCALIBRATED);
    let id = {
        let mut library = setup.lib();
        library.clear_task_model(ModelTask::Extraction).unwrap();
        user_project(&mut library, "Orsa", "Lancio del nuovo prodotto Orsa.");
        meeting(&mut library, ManualClock::START, &[DATE])
    };
    let (runner, events) = setup.start();
    runner.enqueue(JobKind::Curate, id).unwrap();
    let waiting = events.curation_settles();
    assert_eq!(waiting.state, JobState::Queued);
    assert_eq!(waiting.error_code.as_deref(), Some(JOB_ERROR_NO_MODEL));
    assert_eq!(waiting.attempts, 0, "waiting does not use an attempt");
    assert_eq!(waiting.run_after, JOB_WAITS_FOR_USER);
    assert!(server.requests().is_empty());
    {
        let library = setup.lib();
        let version = library.current_version(id).unwrap().unwrap().id;
        assert!(
            library.curations(version).unwrap().is_empty(),
            "no failed run"
        );
    }

    // Choosing the model lets it run.
    setup
        .lib()
        .set_task_model(ModelTask::Extraction, setup.provider, UNCALIBRATED)
        .unwrap();
    runner.notify();
    assert_eq!(events.curation_settles().state, JobState::Done);
    runner.stop();
}

const ORIONE: [&str; 4] = [
    "Partiamo con il Portale Orione per il nuovo cliente.",
    "Forse preparo io la demo del portale per la settimana prossima.",
    "Probabilmente usiamo React per il frontend del portale.",
    "Scrivo io il documento dei requisiti entro domani.",
];

/// The fake model for a meeting about a project that is not in the library yet: it
/// proposes the project, is sure of one action and unsure of an action and a decision.
fn orione(request: &Recorded) -> Reply {
    match step(request).as_str() {
        "meeting_summary" => summary(),
        "assignment" => assignment(
            &[],
            json!({"name": "Portale Orione", "description": "Il portale web per il nuovo cliente.",
                   "evidence": "Partiamo con il Portale Orione", "confidence": 0.9}),
        ),
        "extraction" => extraction(
            json!([]),
            json!([decision(
                "Il frontend del portale usa React",
                "usiamo React per il frontend del portale",
                0.6,
                Value::Null
            )]),
            json!([
                action(
                    "Preparare la demo del portale",
                    "Io",
                    "open",
                    "preparo io la demo del portale",
                    0.6,
                    Value::Null
                ),
                action(
                    "Scrivere il documento dei requisiti",
                    "Io",
                    "open",
                    "Scrivo io il documento dei requisiti entro domani",
                    0.95,
                    Value::Null
                ),
            ]),
        ),
        "filter" => keep_all(request),
        other => panic!("unexpected request {other}"),
    }
}

/// The meeting about Portale Orione: its items, sure or not, are recorded without a
/// project (ADR 0010); the new project is the only doubt, and saying yes moves them all
/// into it.
#[test]
fn the_items_of_a_new_project_join_it_when_the_project_is_accepted() {
    let server = MockServer::start_with(orione);
    let setup = Setup::new(&server, UNCALIBRATED);
    let id = meeting(&mut setup.lib(), ManualClock::START, &ORIONE);
    let (runner, events) = setup.start();
    runner.enqueue(JobKind::Summarize, id).unwrap();
    assert_eq!(events.curation_settles().state, JobState::Done);
    runner.stop();

    let mut library = setup.lib();
    let doubts = library.open_doubts().unwrap();
    assert_eq!(doubts.len(), 1, "{doubts:#?}");
    assert_eq!(doubts[0].kind, DoubtKind::NewProject);
    let all = library.items(&ItemFilter::default()).unwrap();
    assert_eq!(all.len(), 3, "{all:#?}");
    assert!(all.iter().all(|i| i.item.project_id.is_none()), "{all:#?}");

    library
        .answer_doubt(doubts[0].id, DoubtAnswer::choose("yes"))
        .unwrap();

    let orione = library.projects().unwrap()[0].id;
    let all = library.items(&ItemFilter::default()).unwrap();
    assert_eq!(all.len(), 3, "{all:#?}");
    for item in &all {
        assert_eq!(item.item.project_id, Some(orione), "{:?}", item.item.text);
    }
    // Each item went to the project with the assignment: undoing it takes them out.
    let assign = library.assignment_change(id, orione).unwrap().unwrap();
    for item in &all {
        let moved = library
            .history(TargetKind::Item, item.item.id)
            .unwrap()
            .into_iter()
            .rfind(|c| c.after.contains_key("project_id"))
            .unwrap();
        assert_eq!(moved.depends_on_id, Some(assign), "{:?}", item.item.text);
    }
    library.undo_change(assign).unwrap();
    for item in &all {
        let item = library.item(item.item.id).unwrap().item;
        assert_eq!(item.project_id, None, "{:?}", item.text);
    }
}

const DUE_PROTOTYPE: &str = "Preparo io il prototipo di Orsa entro venerdì 22 gennaio.";
const DUE_DEMO: &str = "Paola Neri qui: la demo di Orsa per il cliente la preparo entro lunedì.";
const DUE_SUPPLIER: &str = "Luca Gatti scrive al fornitore di Orsa entro fine febbraio.";
const DUE_PRICES: &str = "Io aggiorno il listino di Orsa, quando capita.";
const PROTOTYPE_LATER: &str = "Il prototipo di Orsa lo finisco entro venerdì 29 gennaio.";
const DEMO_LATER: &str = "Paola: la demo di Orsa slitta a lunedì 1 febbraio.";

/// An action as the extraction gives it, with a deadline.
fn due(action: Value, due_on: Value) -> Value {
    let mut action = action;
    action["due_on"] = due_on;
    action
}

/// The fake model for two meetings on Orsa with deadlines: the first opens four actions
/// (a date said, a relative one the model resolves against the source date, a date that
/// does not exist and words instead of a date); the second gives two of them a new
/// deadline.
fn deadlines(request: &Recorded) -> Reply {
    let user = user(request);
    let first = user.contains("entro venerdì 22 gennaio");
    match step(request).as_str() {
        "meeting_summary" => summary(),
        "assignment" => assignment(&[(prompt_id(request, "Orsa"), 0.95)], Value::Null),
        "extraction" if first => {
            // "Entro lunedì" is resolved against the date the request carries.
            assert!(user.contains("date: 2027-01-15"), "{user}");
            extraction(
                json!([
                    person("Paola Neri", "Paola Neri qui"),
                    person("Luca Gatti", "Luca Gatti scrive al fornitore")
                ]),
                json!([]),
                json!([
                    due(
                        action(
                            "Preparare il prototipo di Orsa entro venerdì 22 gennaio",
                            "Io",
                            "open",
                            "Preparo io il prototipo di Orsa entro venerdì 22 gennaio",
                            0.95,
                            Value::Null
                        ),
                        json!("2027-01-22")
                    ),
                    due(
                        action(
                            "Preparare la demo di Orsa per il cliente entro lunedì",
                            "Paola Neri",
                            "open",
                            "la demo di Orsa per il cliente la preparo entro lunedì",
                            0.95,
                            Value::Null
                        ),
                        json!(" 2027-01-18 ")
                    ),
                    due(
                        action(
                            "Scrivere al fornitore di Orsa entro fine febbraio",
                            "Luca Gatti",
                            "open",
                            "Luca Gatti scrive al fornitore di Orsa entro fine febbraio",
                            0.95,
                            Value::Null
                        ),
                        json!("2027-02-30")
                    ),
                    due(
                        action(
                            "Aggiornare il listino di Orsa",
                            "Io",
                            "open",
                            "Io aggiorno il listino di Orsa",
                            0.95,
                            Value::Null
                        ),
                        json!("quando capita")
                    ),
                ]),
            )
        }
        "extraction" => extraction(
            json!([person("Paola", "Paola")]),
            json!([]),
            json!([
                due(
                    action(
                        "Finire il prototipo di Orsa entro venerdì 29 gennaio",
                        "Io",
                        "open",
                        "Il prototipo di Orsa lo finisco entro venerdì 29 gennaio",
                        0.95,
                        Value::Null
                    ),
                    json!("2027-01-29")
                ),
                due(
                    action(
                        "Preparare la demo di Orsa entro lunedì 1 febbraio",
                        "Paola",
                        "open",
                        "la demo di Orsa slitta a lunedì 1 febbraio",
                        0.95,
                        Value::Null
                    ),
                    json!("2027-02-01")
                ),
            ]),
        ),
        "filter" => keep_all(request),
        "linking" => {
            let known = linking_list(request, "KNOWN ITEMS");
            let new = linking_list(request, "NEW ITEMS");
            let find = |list: &Value, text: &str| -> Value {
                list.as_array()
                    .unwrap()
                    .iter()
                    .find(|i| i["text"].as_str().unwrap().contains(text))
                    .unwrap_or_else(|| panic!("{text} not in {list}"))
                    .clone()
            };
            // The deadlines the knowledge base holds, and the new ones.
            let prototype = find(&known, "prototipo");
            let demo = find(&known, "demo");
            assert_eq!(prototype["due_on"], "2027-01-22");
            assert_eq!(demo["due_on"], "2027-01-20", "the user's");
            assert_eq!(find(&known, "fornitore")["due_on"], Value::Null);
            let later = find(&new, "prototipo");
            let moved = find(&new, "demo");
            assert_eq!(later["due_on"], "2027-01-29");
            links(&[
                (
                    later["id"].as_str().unwrap(),
                    prototype["id"].as_str().unwrap(),
                    "updates",
                    0.93,
                ),
                (
                    moved["id"].as_str().unwrap(),
                    demo["id"].as_str().unwrap(),
                    "updates",
                    0.93,
                ),
            ])
        }
        other => panic!("unexpected request {other}"),
    }
}

#[test]
fn deadlines_are_extracted_checked_and_moved_by_a_later_source() {
    let server = MockServer::start_with(deadlines);
    let setup = Setup::new(&server, UNCALIBRATED);
    let (orsa, first, second) = {
        let mut library = setup.lib();
        let orsa = user_project(&mut library, "Orsa", "Lancio del nuovo prodotto Orsa.");
        let first = meeting(
            &mut library,
            ManualClock::START,
            &[DUE_PROTOTYPE, DUE_DEMO, DUE_SUPPLIER, DUE_PRICES],
        );
        let second = meeting(
            &mut library,
            ManualClock::START + 7 * common::DAY,
            &[PROTOTYPE_LATER, DEMO_LATER],
        );
        (orsa, first, second)
    };
    let (runner, events) = setup.start();
    runner.enqueue(JobKind::Summarize, first).unwrap();
    assert_eq!(events.curation_settles().state, JobState::Done);

    let actions = |library: &Library| {
        library
            .items(&ItemFilter {
                project_id: Some(orsa),
                kind: Some(ItemKind::Action),
                ..ItemFilter::default()
            })
            .unwrap()
    };
    let find = |all: &[ItemWithEvidence], text: &str| -> ItemWithEvidence {
        all.iter()
            .find(|a| a.item.text.contains(text))
            .unwrap_or_else(|| panic!("{text} not in {all:#?}"))
            .clone()
    };
    let demo = {
        let mut library = setup.lib();
        let all = actions(&library);
        assert_eq!(all.len(), 4, "{all:#?}");
        // A date said, and a relative one resolved, are kept.
        assert_eq!(
            find(&all, "prototipo").item.due_on.as_deref(),
            Some("2027-01-22")
        );
        let demo = find(&all, "demo");
        assert_eq!(demo.item.due_on.as_deref(), Some("2027-01-18"));
        // A date that does not exist, or words instead of a date, are left out; the
        // action stays.
        assert_eq!(find(&all, "fornitore").item.due_on, None);
        assert_eq!(find(&all, "listino").item.due_on, None);
        // The user moves the demo themselves.
        library
            .apply_change(NewChange::update(
                Actor::User,
                TargetKind::Item,
                demo.item.id,
                fields(json!({"due_on": "2027-01-20"})),
            ))
            .unwrap();
        demo.item.id
    };

    runner.enqueue(JobKind::Summarize, second).unwrap();
    assert_eq!(events.curation_settles().state, JobState::Done);
    runner.stop();

    let library = setup.lib();
    let all = actions(&library);
    assert_eq!(all.len(), 4, "updated, not created: {all:#?}");
    // The new deadline moves the open action, which stays open, with a quote of both.
    let prototype = find(&all, "prototipo");
    assert_eq!(prototype.item.state, ItemState::Open);
    assert_eq!(prototype.item.due_on.as_deref(), Some("2027-01-29"));
    let second_version = library.current_version(second).unwrap().unwrap().id;
    assert!(
        prototype
            .evidence
            .iter()
            .any(|e| e.role == EvidenceRole::Updated && e.version_id == second_version),
        "{prototype:#?}"
    );
    // The deadline the user set last stays theirs; the rest of the update applies.
    let demo = library.item(demo).unwrap();
    assert_eq!(demo.item.due_on.as_deref(), Some("2027-01-20"));
    assert!(demo.item.text.contains("1 febbraio"), "{demo:#?}");
    assert!(library.open_doubts().unwrap().is_empty());

    // The extraction prompt asks for deadlines, never invented.
    let extraction = server
        .requests()
        .into_iter()
        .find(|r| step(r) == "extraction")
        .unwrap();
    assert!(system(&extraction).contains("Never invent a date."));
}

/// Open actions of Orsa known before the meeting, the oldest first.
const BACKLOG: usize = 5;
const THIRD_DONE: &str = "Ho finito ieri la terza attività di Orsa, è chiusa.";

/// The text of the `n`th known action (from 1): about 11,000 tokens, so half the room of
/// a linking request in a 100,000-token context holds three of them and not four.
fn long_action(n: usize) -> String {
    format!("Attività {n} di Orsa: {}", "dettaglio ".repeat(3_300))
}

/// The fake model for a meeting that closes the third of the five known actions: it links
/// to the id the linking request shows for that action.
fn third_done(request: &Recorded) -> Reply {
    match step(request).as_str() {
        "meeting_summary" => summary(),
        "assignment" => assignment(&[(prompt_id(request, "Orsa"), 0.95)], Value::Null),
        "extraction" => extraction(
            json!([]),
            json!([]),
            json!([action(
                "La terza attività di Orsa è finita",
                "Io",
                "closed",
                "Ho finito ieri la terza attività di Orsa",
                0.95,
                Value::Null,
            )]),
        ),
        "filter" => keep_all(request),
        "linking" => {
            let known = linking_list(request, "KNOWN ITEMS");
            let new = linking_list(request, "NEW ITEMS");
            let third = known
                .as_array()
                .unwrap()
                .iter()
                .find(|k| k["text"].as_str().unwrap().starts_with("Attività 3 "))
                .expect("the third action is sent")["id"]
                .as_str()
                .unwrap()
                .to_owned();
            links(&[(new[0]["id"].as_str().unwrap(), &third, "closes", 0.95)])
        }
        other => panic!("unexpected request {other}"),
    }
}

#[test]
fn a_link_closes_the_action_it_names_when_older_known_items_are_left_out() {
    let server = MockServer::start_with(third_done);
    let setup = Setup::new(&server, UNCALIBRATED);
    let (orsa, actions, source) = {
        let mut library = setup.lib();
        let orsa = user_project(&mut library, "Orsa", "Lancio del nuovo prodotto Orsa.");
        let mut actions = Vec::new();
        for n in 1..=BACKLOG {
            let created = library
                .apply_change(NewChange::create(
                    Actor::Curator,
                    TargetKind::Item,
                    fields(json!({
                        "kind": "action",
                        "text": long_action(n),
                        "project_id": orsa.to_string(),
                    })),
                ))
                .unwrap()
                .applied()
                .unwrap();
            actions.push(created.target_id);
            setup.clock.advance(MINUTE);
        }
        let source = meeting(
            &mut library,
            ManualClock::START + common::DAY,
            &[THIRD_DONE],
        );
        (orsa, actions, source)
    };
    let (runner, events) = setup.start();
    runner.enqueue(JobKind::Summarize, source).unwrap();
    assert_eq!(events.curation_settles().state, JobState::Done);
    runner.stop();

    // The two oldest were left out; the three sent keep the ids of their place.
    let linking: Vec<Recorded> = server
        .requests()
        .into_iter()
        .filter(|r| step(r) == "linking")
        .collect();
    assert_eq!(linking.len(), 1);
    let sent: Vec<(String, String)> = linking_list(&linking[0], "KNOWN ITEMS")
        .as_array()
        .unwrap()
        .iter()
        .map(|k| {
            let text = k["text"].as_str().unwrap();
            (
                k["id"].as_str().unwrap().to_owned(),
                text[..text.find(':').unwrap()].to_owned(),
            )
        })
        .collect();
    let want: Vec<(String, String)> = (3..=BACKLOG)
        .map(|n| (format!("k{n}"), format!("Attività {n} di Orsa")))
        .collect();
    assert_eq!(sent, want);

    // The third action is closed, and only that one.
    let library = setup.lib();
    let states: Vec<(usize, ItemState, Option<Actor>)> = actions
        .iter()
        .enumerate()
        .map(|(i, &id)| {
            let item = library.item(id).unwrap().item;
            assert_eq!(item.project_id, Some(orsa));
            (i + 1, item.state, item.closed_by)
        })
        .collect();
    assert_eq!(
        states,
        vec![
            (1, ItemState::Open, None),
            (2, ItemState::Open, None),
            (3, ItemState::Done, Some(Actor::Curator)),
            (4, ItemState::Open, None),
            (5, ItemState::Open, None),
        ]
    );
    assert!(library.open_doubts().unwrap().is_empty());
}

const FIRST_DONE: &str = "Ho finito ieri la prima attività di Orsa, è chiusa.";
const SECOND_DONE: &str = "Anche la seconda attività di Orsa è chiusa da lunedì.";

fn truncated() -> Reply {
    Reply::json(
        200,
        json!({
            "model": "m",
            "choices": [{"message": {"content": "{\"links\": ["}, "finish_reason": "length"}],
            "usage": {"prompt_tokens": 400, "completion_tokens": 80}
        })
        .to_string(),
    )
}

/// The fake model for a meeting that closes two known actions, whose linking reply is
/// cut at any limit while it has more than one new item to link.
fn two_done_cut(request: &Recorded) -> Reply {
    match step(request).as_str() {
        "meeting_summary" => summary(),
        "assignment" => assignment(&[(prompt_id(request, "Orsa"), 0.95)], Value::Null),
        "extraction" => extraction(
            json!([]),
            json!([]),
            json!([
                action(
                    "La prima attività di Orsa è finita",
                    "Io",
                    "closed",
                    "Ho finito ieri la prima attività di Orsa",
                    0.95,
                    Value::Null,
                ),
                action(
                    "La seconda attività di Orsa è finita",
                    "Io",
                    "closed",
                    "Anche la seconda attività di Orsa è chiusa",
                    0.95,
                    Value::Null,
                ),
            ]),
        ),
        "filter" => keep_all(request),
        "linking" => {
            let known = linking_list(request, "KNOWN ITEMS");
            let new = linking_list(request, "NEW ITEMS");
            let new = new.as_array().unwrap();
            if new.len() > 1 {
                return truncated();
            }
            let which = if new[0]["text"].as_str().unwrap().contains("prima") {
                "Attività 1 "
            } else {
                "Attività 2 "
            };
            let target = known
                .as_array()
                .unwrap()
                .iter()
                .find(|k| k["text"].as_str().unwrap().starts_with(which))
                .unwrap()["id"]
                .as_str()
                .unwrap()
                .to_owned();
            links(&[(new[0]["id"].as_str().unwrap(), &target, "closes", 0.95)])
        }
        other => panic!("unexpected request {other}"),
    }
}

#[test]
fn a_linking_reply_still_cut_is_asked_again_in_halves() {
    let server = MockServer::start_with(two_done_cut);
    let setup = Setup::new(&server, UNCALIBRATED);
    let (actions, source) = {
        let mut library = setup.lib();
        let orsa = user_project(&mut library, "Orsa", "Lancio del nuovo prodotto Orsa.");
        let mut actions = Vec::new();
        for n in 1..=2 {
            let created = library
                .apply_change(NewChange::create(
                    Actor::Curator,
                    TargetKind::Item,
                    fields(json!({
                        "kind": "action",
                        "text": format!("Attività {n} di Orsa da finire"),
                        "project_id": orsa.to_string(),
                    })),
                ))
                .unwrap()
                .applied()
                .unwrap();
            actions.push(created.target_id);
            setup.clock.advance(MINUTE);
        }
        let source = meeting(
            &mut library,
            ManualClock::START + common::DAY,
            &[FIRST_DONE, SECOND_DONE],
        );
        (actions, source)
    };
    let (runner, events) = setup.start();
    runner.enqueue(JobKind::Summarize, source).unwrap();
    assert_eq!(events.curation_settles().state, JobState::Done);
    runner.stop();

    // Cut at every raise, then the two halves at the limit it was cut at, with the new
    // item numbered by its place in the half and the known ones as before.
    let linking: Vec<Recorded> = server
        .requests()
        .into_iter()
        .filter(|r| step(r) == "linking")
        .collect();
    let limits: Vec<u64> = linking
        .iter()
        .map(|r| r.json()["max_tokens"].as_u64().unwrap())
        .collect();
    assert_eq!(limits, [2048, 4096, 8192, 8192, 8192]);
    for half in &linking[3..] {
        let new = linking_list(half, "NEW ITEMS");
        assert_eq!(new.as_array().unwrap().len(), 1);
        assert_eq!(new[0]["id"], "n1");
        let known: Vec<String> = linking_list(half, "KNOWN ITEMS")
            .as_array()
            .unwrap()
            .iter()
            .map(|k| k["id"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(known, ["k1", "k2"]);
    }

    // Both actions are closed.
    let library = setup.lib();
    for &id in &actions {
        assert_eq!(library.item(id).unwrap().item.state, ItemState::Done);
    }
}

/// A curation the library dropped (it started over, #153) between being claimed and
/// starting is not run: no call reaches the provider, and nothing is stored for it.
/// This guards the end-to-end result for a curation; the runner's own check is pinned by
/// `a_job_interrupted_before_it_starts_is_not_run` in `jobs.rs`.
#[test]
fn an_interrupted_curation_that_has_not_started_calls_no_provider() {
    let server = MockServer::start();
    let setup = Setup::new(&server, UNCALIBRATED);
    let id = meeting(
        &mut setup.lib(),
        setup.clock.now(),
        &["We ship the release on Friday."],
    );
    let database = setup.lib().root().join(DATABASE_FILE);

    // The runner tells that the job started, then waits here until the test lets it go.
    let gate = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
    let (started_tx, started) = channel();
    let sink = {
        let gate = Arc::clone(&gate);
        let started_tx = Mutex::new(started_tx);
        move |event: JobEvent| {
            if event.job.kind == JobKind::Curate && event.progress == Some(0.0) {
                let _ = started_tx.lock().unwrap().send(event.job.id);
                let (open, opened) = &*gate;
                let mut open = open.lock().unwrap();
                while !*open {
                    open = opened.wait(open).unwrap();
                }
            }
        }
    };
    let runner = Runner::start(
        Arc::clone(&setup.library),
        vec![Arc::new(setup.curate())],
        Arc::new(sink),
    );
    let job = runner.enqueue(JobKind::Curate, id).unwrap();
    assert_eq!(started.recv_timeout(PATIENCE).unwrap(), job.id);

    // As starting over does: the row goes and the job is interrupted, under the lock.
    {
        let _library = setup.lib();
        rusqlite::Connection::open(&database)
            .unwrap()
            .execute("DELETE FROM job WHERE id = ?1", [job.id.to_string()])
            .unwrap();
        runner.interrupt(job.id);
    }
    let (open, opened) = &*gate;
    *open.lock().unwrap() = true;
    opened.notify_all();

    assert!(runner.wait_idle(PATIENCE));
    drop(runner);
    assert_eq!(server.requests().len(), 0, "a provider was called");
    assert!(setup.lib().job(job.id).is_err());
}

/// A run of the curator through the runner, read and failed, writes its diagnostic log
/// (`TRAMA_LOGS`, in a child process: the folder is resolved once per process) without
/// any text of the sources, quote, key or provider reply (#195).
#[test]
fn the_diagnostic_log_of_a_run_holds_no_source_text() {
    const TEST: &str = "the_diagnostic_log_of_a_run_holds_no_source_text";
    const CHILD: &str = "TRAMA_TEST_CURATOR_LOG_CHILD";
    const NOTE: &str = "Appunto riservato: Giulia Ferri lascia il progetto Vela a giugno.";
    const REPLY: &str = "private-provider-reply-body-for-the-log";

    if std::env::var_os(CHILD).is_some() {
        // Two meetings read through the runner: summaries, curations, items and links.
        let (setup, _, _, _server) = second_meeting_says(&[PLAN_DONE, NEW_DATE], two_meetings);
        drop(setup);
        // A provider that refuses, echoing what it was sent.
        let server = MockServer::start_with(|request: &Recorded| {
            let echoed = format!("{REPLY}: {}", user(request));
            Reply::json(400, json!({"error": {"message": echoed}}).to_string())
        });
        let setup = Setup::new(&server, UNCALIBRATED);
        let note = setup
            .lib()
            .import_note("Appunti", NOTE, ManualClock::START)
            .unwrap()
            .unwrap()
            .id;
        let (runner, events) = setup.start();
        trama_core::curator::job::enqueue(&runner, note).unwrap();
        let job = events.curation_settles();
        runner.stop();
        assert!(job.error_code.is_some(), "{job:#?}");
        assert!(!server.requests().is_empty());
        return;
    }

    let logs = tempfile::tempdir().unwrap();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", TEST])
        .env("TRAMA_LOGS", logs.path())
        .env(CHILD, "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{stdout}");
    assert!(stdout.contains("1 passed"), "{stdout}");
    // One file a day: two only if the run crossed midnight (UTC).
    let log: String = std::fs::read_dir(logs.path())
        .unwrap()
        .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap())
        .collect();
    // What happened is there…
    assert!(log.contains("curated source"), "{log}");
    assert!(log.contains("(curate) "), "{log}");
    // …and no word of what the user or the provider wrote: the sources, titles, project
    // and person names, quotes, item texts and reasons, the key and the reply.
    common::assert_no_fixture_words(
        &log,
        &[
            PLAN,
            DATE,
            FARO,
            PLAN_DONE,
            NEW_DATE,
            NOTE,
            "Appunti",
            "Orsa",
            "Faro",
            "Lancio del nuovo prodotto Orsa.",
            "Portale web self-service.",
            "Riunione",
            "Il team fa il punto sul lavoro della settimana e sulle prossime scadenze.",
            "Punto della situazione.",
            "Paola Neri",
            "Sono Paola Neri",
            "Il lancio di Orsa è il 12 maggio",
            "fissato al 12 maggio",
            "Il portale Faro usa Postgres",
            "decidiamo di usare Postgres",
            "Preparare il piano di comunicazione di Orsa",
            "preparo io il piano di comunicazione di Orsa entro venerdì",
            "Il lancio di Orsa slitta al 19 maggio",
            "slitta al 19 maggio",
            "Il piano di comunicazione di Orsa è stato inviato",
            "il piano di comunicazione di Orsa è pronto",
            "Impegno chiaro con un responsabile.",
            "Il progetto è citato in modo esplicito.",
            "È la stessa attività.",
            KEY,
            REPLY,
        ],
        // The key's words that the log uses on its own: its module paths.
        &["curator"],
    );
}

/// A curator run tells the screens what it changed (#197): the `knowledge` event of the
/// app follows each commit of the run, with growing revisions.
#[test]
fn a_curator_run_tells_the_screens_what_it_changed() {
    let server = MockServer::start_with(two_meetings);
    let setup = Setup::new(&server, UNCALIBRATED);
    let first = {
        let mut library = setup.lib();
        user_project(&mut library, "Orsa", "Lancio del nuovo prodotto Orsa.");
        user_project(&mut library, "Faro", "Portale web self-service.");
        meeting(&mut library, ManualClock::START, &[PLAN, DATE, FARO])
    };
    let seen = observe_knowledge(&mut setup.lib());

    let (runner, events) = setup.start();
    runner.enqueue(JobKind::Summarize, first).unwrap();
    assert_eq!(events.curation_settles().state, JobState::Done);
    runner.stop();

    let seen = seen.lock().unwrap();
    for kind in [
        KnowledgeKind::Items,
        KnowledgeKind::Projects,
        KnowledgeKind::People,
    ] {
        assert!(
            seen.iter().any(|(_, kinds)| kinds.contains(&kind)),
            "no {kind:?} in {seen:#?}"
        );
    }
    assert!(seen.windows(2).all(|pair| pair[0].0 < pair[1].0));
}

/// The item of `kind` whose text holds `words`, in any project or none.
fn item_with(library: &Library, kind: ItemKind, words: &str) -> Item {
    library
        .items(&ItemFilter {
            kind: Some(kind),
            ..ItemFilter::default()
        })
        .unwrap()
        .into_iter()
        .map(|entry| entry.item)
        .find(|item| item.text.contains(words))
        .unwrap_or_else(|| panic!("no {kind:?} says {words}"))
}

/// A person the user adds.
fn user_person(library: &mut Library, name: &str) -> Id {
    library
        .apply_change(NewChange::create(
            Actor::User,
            TargetKind::Person,
            fields(json!({ "name": name })),
        ))
        .unwrap()
        .applied()
        .unwrap()
        .target_id
}

/// The user corrects an item by hand (#386).
fn correct(library: &mut Library, id: Id, patch: ItemPatch) {
    edits::update_item(library, id, &patch).unwrap();
}

/// #386: what the user corrected of an item (its text, owner, due date, date of decision,
/// project) is theirs. The same meeting read again finds the item by its quote and
/// leaves it as the user made it, its project too, even with none.
#[test]
fn a_second_read_of_the_source_keeps_every_field_the_user_corrected() {
    let server = MockServer::start_with(two_meetings);
    let setup = Setup::new(&server, UNCALIBRATED);
    let (faro, first) = {
        let mut library = setup.lib();
        user_project(&mut library, "Orsa", "Lancio del nuovo prodotto Orsa.");
        let faro = user_project(&mut library, "Faro", "Portale web self-service.");
        let first = meeting(&mut library, ManualClock::START, &[PLAN, DATE, FARO]);
        (faro, first)
    };
    let (runner, events) = setup.start();
    runner.enqueue(JobKind::Summarize, first).unwrap();
    assert_eq!(events.curation_settles().state, JobState::Done);
    runner.stop();

    let (plan, launch, marco) = {
        let mut library = setup.lib();
        let marco = user_person(&mut library, "Marco Bianchi");
        let plan = item_with(&library, ItemKind::Action, "piano di comunicazione").id;
        let launch = item_with(&library, ItemKind::Decision, "12 maggio").id;
        correct(
            &mut library,
            plan,
            ItemPatch {
                text: Some("Bozza del piano stampa".into()),
                owner_id: Some(Some(marco)),
                due_on: Some(Some("2026-05-20".into())),
                project_id: Some(None),
                ..ItemPatch::default()
            },
        );
        correct(
            &mut library,
            launch,
            ItemPatch {
                text: Some("Orsa esce il 12 maggio".into()),
                decided_on: Some(Some("2026-04-28".into())),
                project_id: Some(Some(faro)),
                ..ItemPatch::default()
            },
        );
        (plan, launch, marco)
    };

    read_again(&setup, first, &[PLAN, DATE, FARO]);

    let library = setup.lib();
    assert_eq!(runs_on(&library, first), 2);
    let plan = library.item(plan).unwrap().item;
    assert_eq!(
        (
            plan.text.as_str(),
            plan.owner_id,
            plan.due_on.as_deref(),
            plan.project_id
        ),
        (
            "Bozza del piano stampa",
            Some(marco),
            Some("2026-05-20"),
            None
        )
    );
    let launch = library.item(launch).unwrap().item;
    assert_eq!(
        (
            launch.text.as_str(),
            launch.decided_on.as_deref(),
            launch.project_id
        ),
        ("Orsa esce il 12 maggio", Some("2026-04-28"), Some(faro))
    );
    // Found again, not recorded a second time.
    let actions = library
        .items(&ItemFilter {
            kind: Some(ItemKind::Action),
            ..ItemFilter::default()
        })
        .unwrap();
    assert_eq!(actions.len(), 1, "{actions:#?}");
}

/// The fake model of [`two_meetings`], with a meeting on [`PLAN_WIDER`] between the two
/// that updates the plan (text, owner) at 0.95: the plan is found by its words, whatever
/// the user made of its text.
fn corrected_then_linked(request: &Recorded) -> Reply {
    if !user(request).contains("va esteso anche alla stampa") {
        return two_meetings(request);
    }
    if step(request) != "linking" {
        return plan_widened_at(request, 0.95);
    }
    let id_of = |heading: &str, text: &str| -> String {
        linking_list(request, heading)
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["text"].as_str().unwrap().contains(text))
            .unwrap_or_else(|| panic!("{text} not under {heading}"))["id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let plan = id_of("KNOWN ITEMS", "piano di comunicazione");
    let wider = id_of("NEW ITEMS", PLAN_PRINT);
    links(&[(&wider, &plan, "updates", 0.95)])
}

/// #386: another source that updates, closes or replaces an item the user corrected,
/// sure enough to do it on its own, never changes back a field the user set: an update
/// leaves their text and owner, a closing closes the action and leaves the rest, a
/// replacement marks the decision replaced and leaves its text and date.
#[test]
fn later_sources_that_update_close_or_replace_keep_what_the_user_corrected() {
    let server = MockServer::start_with(corrected_then_linked);
    let setup = Setup::new(&server, UNCALIBRATED);
    let (first, wider, done) = {
        let mut library = setup.lib();
        user_project(&mut library, "Orsa", "Lancio del nuovo prodotto Orsa.");
        user_project(&mut library, "Faro", "Portale web self-service.");
        let first = meeting(&mut library, ManualClock::START, &[PLAN, DATE, FARO]);
        let wider = meeting(
            &mut library,
            ManualClock::START + 3 * common::DAY,
            &[PLAN_WIDER],
        );
        let done = meeting(
            &mut library,
            ManualClock::START + 7 * common::DAY,
            &[PLAN_DONE, NEW_DATE],
        );
        (first, wider, done)
    };
    let (runner, events) = setup.start();
    runner.enqueue(JobKind::Summarize, first).unwrap();
    assert_eq!(events.curation_settles().state, JobState::Done);
    runner.stop();

    let (plan, launch, marco) = {
        let mut library = setup.lib();
        let marco = user_person(&mut library, "Marco Bianchi");
        let plan = item_with(&library, ItemKind::Action, "piano di comunicazione").id;
        let launch = item_with(&library, ItemKind::Decision, "12 maggio").id;
        correct(
            &mut library,
            plan,
            ItemPatch {
                text: Some("Scrivere il piano di comunicazione per il lancio".into()),
                owner_id: Some(Some(marco)),
                due_on: Some(Some("2026-05-20".into())),
                ..ItemPatch::default()
            },
        );
        correct(
            &mut library,
            launch,
            ItemPatch {
                text: Some("Orsa esce il 12 maggio".into()),
                decided_on: Some(Some("2026-04-28".into())),
                ..ItemPatch::default()
            },
        );
        (plan, launch, marco)
    };
    let corrected = |library: &Library| {
        let item = library.item(plan).unwrap().item;
        assert_eq!(
            (item.text.as_str(), item.owner_id, item.due_on.as_deref()),
            (
                "Scrivere il piano di comunicazione per il lancio",
                Some(marco),
                Some("2026-05-20")
            )
        );
        item
    };

    // An update, made on its own: the user's fields stay, the source is news of the item.
    let (runner, events) = setup.start();
    runner.enqueue(JobKind::Summarize, wider).unwrap();
    assert_eq!(events.curation_settles().state, JobState::Done);
    runner.stop();
    {
        let library = setup.lib();
        assert_eq!(corrected(&library).state, ItemState::Open);
        // The update was made: its quote is under the plan.
        let quotes = library.item(plan).unwrap().evidence;
        assert!(
            quotes
                .iter()
                .any(|q| q.quote.contains("va esteso anche alla stampa")),
            "{quotes:#?}"
        );
        let actions = library
            .items(&ItemFilter {
                kind: Some(ItemKind::Action),
                ..ItemFilter::default()
            })
            .unwrap();
        assert_eq!(actions.len(), 1, "linked, not recorded apart: {actions:#?}");
    }

    // A closing and a replacement, made on their own: the state is the source's to say.
    let (runner, events) = setup.start();
    runner.enqueue(JobKind::Summarize, done).unwrap();
    assert_eq!(events.curation_settles().state, JobState::Done);
    runner.stop();
    let library = setup.lib();
    assert_eq!(corrected(&library).state, ItemState::Done);
    let launch = library.item(launch).unwrap().item;
    assert_eq!(launch.state, ItemState::Replaced);
    assert_eq!(
        (launch.text.as_str(), launch.decided_on.as_deref()),
        ("Orsa esce il 12 maggio", Some("2026-04-28"))
    );
}
