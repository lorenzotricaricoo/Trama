//! A curator run that did not finish is resumed (#174): its retry reuses the replies the
//! run was paid for, and pays only for what changed. Synthetic meetings against a fake
//! provider on localhost; no real provider is called.

mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use common::events::Events;
use common::http::{MockServer, Recorded, Reply};
use common::knowledge::fields;
use common::llm::{
    MODEL, chat, config, context_window, linking_list, message, mock_provider, prompt_id, step,
};
use common::{DAY, ManualClock, library};
use serde_json::{Value, json};
use tempfile::TempDir;
use trama_core::curator::Curate;
use trama_core::jobs::{JobHandler, Runner, SharedLibrary, lock};
use trama_core::providers::{self, MemorySecrets, Secret};
use trama_core::storage::*;

const KEY: &str = "sk-test-curator-resume-0123";
const OTHER_MODEL: &str = "other-model";

/// A library whose extraction task uses `MODEL` on the mock server, where `OTHER_MODEL`
/// is listed too.
struct Setup {
    dir: TempDir,
    clock: ManualClock,
    library: SharedLibrary,
    provider: Id,
    secrets: Arc<MemorySecrets>,
}

impl Setup {
    fn new(server: &MockServer) -> Self {
        let (dir, clock, mut library) = library();
        let secrets = Arc::new(MemorySecrets::new());
        let provider = mock_provider(
            &mut library,
            &secrets,
            server,
            KEY,
            &[MODEL, OTHER_MODEL],
            context_window(100_000),
        );
        library
            .set_task_model(ModelTask::Extraction, provider.id, MODEL)
            .unwrap();
        Self {
            dir,
            clock,
            library: Arc::new(Mutex::new(library)),
            provider: provider.id,
            secrets,
        }
    }

    fn start(&self) -> (Runner, Events) {
        let handlers: Vec<Arc<dyn JobHandler>> = vec![Arc::new(
            Curate::new(self.secrets.clone(), config()).with_utc_offset(|_| 60),
        )];
        let (sink, events) = Events::sink();
        let runner = Runner::start(Arc::clone(&self.library), handlers, sink);
        (runner, events)
    }

    fn lib(&self) -> std::sync::MutexGuard<'_, Library> {
        lock(&self.library)
    }

    /// A second connection to the library's database, for what the API cannot do.
    fn database(&self) -> rusqlite::Connection {
        rusqlite::Connection::open(self.dir.path().join(DATABASE_FILE)).unwrap()
    }

    /// The project Orsa with its open action of booking the stand, and a meeting on it
    /// said in `lines`. Returns the meeting and the action.
    fn seed(&self, lines: &[&str]) -> (Id, Id) {
        let mut library = self.lib();
        let orsa = library
            .apply_change(NewChange::create(
                Actor::User,
                TargetKind::Project,
                fields(json!({"name": "Orsa", "description": "Lancio del nuovo prodotto Orsa."})),
            ))
            .unwrap()
            .applied()
            .unwrap()
            .target_id;
        let known = library
            .apply_change(NewChange::create(
                Actor::Curator,
                TargetKind::Item,
                fields(json!({"kind": "action", "text": BOOK, "project_id": orsa.to_string()})),
            ))
            .unwrap()
            .applied()
            .unwrap()
            .target_id;
        let meeting = library
            .create_meeting("it", ManualClock::START + DAY)
            .unwrap()
            .id;
        library
            .add_transcription(meeting, "fake-engine", &segments(lines))
            .unwrap();
        library
            .set_meeting_status(meeting, MeetingStatus::Ready, Some(60_000))
            .unwrap();
        (meeting, known)
    }

    /// What the curator wrote, without ids or times, which differ between libraries: the
    /// people, items, evidence, assignments, changes and doubts.
    fn knowledge(&self) -> Vec<String> {
        let database = self.database();
        [
            "SELECT name FROM person ORDER BY 1",
            "SELECT i.kind || '|' || i.text || '|' || i.state || '|' || COALESCE(p.name, '-')
                 || '|' || COALESCE(o.name, '-') || '|' || COALESCE(i.due_on, '-')
                 || '|' || COALESCE(i.closed_by, '-') || '|' || COALESCE(r.text, '-')
                 || '|' || (i.removed_at IS NULL)
             FROM item i LEFT JOIN project p ON p.id = i.project_id
             LEFT JOIN person o ON o.id = i.owner_id LEFT JOIN item r ON r.id = i.replaced_by_id
             ORDER BY 1",
            "SELECT COALESCE(i.text, pe.name) || '|' || e.role || '|' || e.quote
             FROM evidence e LEFT JOIN item i ON i.id = e.item_id
             LEFT JOIN person pe ON pe.id = e.person_id ORDER BY 1",
            "SELECT p.name || '|' || COALESCE(a.confidence, '-') || '|' || (a.removed_at IS NULL)
             FROM assignment a JOIN project p ON p.id = a.project_id ORDER BY 1",
            "SELECT actor || '|' || operation || '|' || target_kind || '|' || state
                 || '|' || COALESCE(confidence, '-') || '|' || (doubt_id IS NULL)
                 || '|' || (SELECT group_concat(key) FROM json_each(after))
             FROM change ORDER BY 1",
            "SELECT kind || '|' || state FROM doubt ORDER BY 1",
        ]
        .iter()
        .flat_map(|query| {
            let mut stmt = database.prepare(query).unwrap();
            stmt.query_map([], |row| row.get::<_, String>(0))
                .unwrap()
                .map(Result::unwrap)
                .collect::<Vec<_>>()
        })
        .collect()
    }
}

/// What the curator writes from the meeting said in `lines` in a run that is never
/// interrupted, against `responder`, in a library of its own.
fn uninterrupted(
    lines: &[&str],
    responder: impl Fn(&Recorded) -> Reply + Send + 'static,
) -> Vec<String> {
    let server = MockServer::start_with(responder);
    let setup = Setup::new(&server);
    let (meeting, _) = setup.seed(lines);
    let (runner, events) = setup.start();
    runner.enqueue(JobKind::Curate, meeting).unwrap();
    let job = events.curation_settles();
    runner.stop();
    assert_eq!(job.state, JobState::Done, "{job:?}");
    setup.knowledge()
}

fn segments(lines: &[&str]) -> Vec<NewSegment> {
    lines
        .iter()
        .enumerate()
        .map(|(i, text)| NewSegment {
            role: Role::Others,
            start_ms: i as i64 * 10_000,
            end_ms: i as i64 * 10_000 + 8_000,
            text: (*text).into(),
        })
        .collect()
}

const BOOKED: &str = "Lo stand per la fiera di Orsa l'ho prenotato ieri, è fatto.";
const BOOK: &str = "Prenotare lo stand per la fiera di Orsa";

const MONDAY: &str = "Ci vediamo lunedì per il resto.";

fn truncated() -> Reply {
    Reply::json(
        200,
        json!({
            "model": "m",
            "choices": [{"message": {"content": "{\"people\": ["}, "finish_reason": "length"}],
            "usage": {"prompt_tokens": 400, "completion_tokens": 80}
        })
        .to_string(),
    )
}

fn nothing_extracted() -> Reply {
    chat(
        &json!({"people": [], "decisions": [], "actions": [], "requirements": [],
                 "open_questions": []}),
    )
}

/// The fake model for a meeting that closes the known action of booking the stand; its
/// linking requests fail with a server error while `broken` is set. The extraction of a
/// part holding both [`BOOKED`] and [`MONDAY`] is cut at any limit.
fn responder(broken: Arc<AtomicBool>) -> impl Fn(&Recorded) -> Reply + Send + 'static {
    move |request| match step(request).as_str() {
        "extraction" if message(request, 1).contains(MONDAY) => {
            if message(request, 1).contains(BOOKED) {
                truncated()
            } else {
                nothing_extracted()
            }
        }
        "assignment" => chat(&json!({
            "assignments": [{"project_id": prompt_id(request, "Orsa"), "confidence": 0.95,
                             "reason": "Il progetto è citato in modo esplicito."}],
            "decision_confidence": 0.95,
            "new_project": null
        })),
        "extraction" => chat(&json!({
            "people": [],
            "decisions": [],
            "actions": [{"text": "Lo stand per la fiera di Orsa è prenotato", "owner": "Io",
                         "status": "closed", "due_on": null,
                         "evidence": "Lo stand per la fiera di Orsa l'ho prenotato ieri",
                         "confidence": 0.95, "project": null}],
            "requirements": [],
            "open_questions": []
        })),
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
        "linking" if broken.load(Ordering::SeqCst) => Reply::json(500, r#"{"error":"overloaded"}"#),
        "linking" => {
            let known = linking_list(request, "KNOWN ITEMS");
            let new = linking_list(request, "NEW ITEMS");
            chat(
                &json!({"links": [{"new_id": new[0]["id"], "known_id": known[0]["id"],
                                    "relation": "closes", "confidence": 0.95,
                                    "reason": "È la stessa attività."}]}),
            )
        }
        other => panic!("unexpected request {other}"),
    }
}

/// How many requests the server got for each step.
fn count(server: &MockServer, name: &str) -> usize {
    server.requests().iter().filter(|r| step(r) == name).count()
}

/// The requests for assignment, extraction and filter so far.
fn paid(server: &MockServer) -> (usize, usize, usize) {
    (
        count(server, "assignment"),
        count(server, "extraction"),
        count(server, "filter"),
    )
}

/// A meeting on Orsa that closes its known action, whose first run fails at linking.
/// `between` runs before the retry. Returns the server, the setup, and the requests for
/// assignment, extraction and filter of the first run, once the retry is done.
fn fail_at_linking_then_retry(
    between: impl FnOnce(&Setup, Id),
) -> (MockServer, Setup, (usize, usize, usize)) {
    fail_at_linking_then_retry_with(&[BOOKED], between)
}

fn fail_at_linking_then_retry_with(
    lines: &[&str],
    between: impl FnOnce(&Setup, Id),
) -> (MockServer, Setup, (usize, usize, usize)) {
    let broken = Arc::new(AtomicBool::new(true));
    let server = MockServer::start_with(responder(broken.clone()));
    let setup = Setup::new(&server);
    let (meeting, known) = setup.seed(lines);

    let (runner, events) = setup.start();
    runner.enqueue(JobKind::Curate, meeting).unwrap();
    let first = events.curation_settles();
    assert_eq!(first.state, JobState::Queued, "{first:?}");
    assert_eq!(first.error_code.as_deref(), Some("server_error"));
    let first_run = paid(&server);
    assert!(setup.lib().kept_curation_replies(meeting).unwrap() >= 3);

    // The provider is back; the retry is due.
    broken.store(false, Ordering::SeqCst);
    between(&setup, meeting);
    setup.clock.advance(DAY);
    runner.notify();
    let retry = events.curation_settles();
    runner.stop();
    assert_eq!(retry.state, JobState::Done, "{retry:?}");
    assert_eq!(setup.lib().item(known).unwrap().item.state, ItemState::Done);
    // Done: nothing is kept any longer.
    assert_eq!(setup.lib().kept_curation_replies(meeting).unwrap(), 0);
    (server, setup, first_run)
}

/// The fake model of [`responder`], never broken.
fn working() -> impl Fn(&Recorded) -> Reply + Send + 'static {
    responder(Arc::new(AtomicBool::new(false)))
}

#[test]
fn a_retry_after_a_failed_linking_pays_only_for_the_linking() {
    let (server, setup, first_run) = fail_at_linking_then_retry(|_, _| {});
    assert_eq!(first_run, (1, 1, 1));
    assert_eq!(paid(&server), (1, 1, 1), "no extraction asked again");
    // Paid for: the three replies of the first run and the linking of the retry (the
    // failed linking requests have no usage).
    assert_eq!(setup.lib().usage_since(0).unwrap().requests, 4);
    // The same knowledge as a run never interrupted.
    assert_eq!(setup.knowledge(), uninterrupted(&[BOOKED], working()));
}

#[test]
fn a_retry_goes_straight_to_the_halves_of_a_request_whose_reply_was_cut() {
    let lines = [BOOKED, MONDAY];
    let (server, setup, first_run) = fail_at_linking_then_retry_with(&lines, |_, _| {});
    // The whole part was cut at its limit and at the model's largest, then its two halves
    // were read.
    assert_eq!(first_run, (1, 4, 1));
    assert_eq!(
        paid(&server),
        first_run,
        "neither the part nor its halves asked again"
    );
    assert_eq!(setup.knowledge(), uninterrupted(&lines, working()));
}

const QUOTE: &str = "Il preventivo a Sara lo mando io entro venerdì.";

/// The fake model for a meeting that closes the known action and gives a new one: the
/// linking of both new items is cut at any limit; that of the new action alone fails
/// with a server error while `broken` is set.
fn two_new_items(broken: Arc<AtomicBool>) -> impl Fn(&Recorded) -> Reply + Send + 'static {
    let base = working();
    move |request| match step(request).as_str() {
        "extraction" => chat(&json!({
            "people": [],
            "decisions": [],
            "actions": [
                {"text": "Lo stand per la fiera di Orsa è prenotato", "owner": "Io",
                 "status": "closed", "due_on": null,
                 "evidence": "Lo stand per la fiera di Orsa l'ho prenotato ieri",
                 "confidence": 0.95, "project": null},
                {"text": "Mandare il preventivo a Sara", "owner": "Io", "status": "open",
                 "due_on": null, "evidence": "Il preventivo a Sara lo mando io",
                 "confidence": 0.95, "project": null}
            ],
            "requirements": [],
            "open_questions": []
        })),
        "linking" => {
            let new = linking_list(request, "NEW ITEMS");
            let new = new.as_array().unwrap();
            if new.len() > 1 {
                return truncated();
            }
            if new[0].to_string().contains("preventivo") {
                if broken.load(Ordering::SeqCst) {
                    Reply::json(500, r#"{"error":"overloaded"}"#)
                } else {
                    chat(&json!({"links": []}))
                }
            } else {
                base(request)
            }
        }
        _ => base(request),
    }
}

/// How many linking requests listed both new items, the stand alone, and the quote alone.
fn linking_requests(server: &MockServer) -> (usize, usize, usize) {
    let linking: Vec<Value> = server
        .requests()
        .iter()
        .filter(|r| step(r) == "linking")
        .map(|r| linking_list(r, "NEW ITEMS"))
        .collect();
    let alone = |text: &str| {
        linking
            .iter()
            .filter(|new| new.as_array().unwrap().len() == 1 && new.to_string().contains(text))
            .count()
    };
    (
        linking
            .iter()
            .filter(|new| new.as_array().unwrap().len() > 1)
            .count(),
        alone("stand"),
        alone("preventivo"),
    )
}

#[test]
fn a_retry_resumes_the_halves_of_a_linking_reply_that_was_cut() {
    let broken = Arc::new(AtomicBool::new(true));
    let server = MockServer::start_with(two_new_items(broken.clone()));
    let setup = Setup::new(&server);
    let lines = [BOOKED, QUOTE];
    let (meeting, _) = setup.seed(&lines);
    let (runner, events) = setup.start();
    runner.enqueue(JobKind::Curate, meeting).unwrap();
    let first = events.curation_settles();
    assert_eq!(first.state, JobState::Queued, "{first:?}");
    assert_eq!(first.error_code.as_deref(), Some("server_error"));
    let (whole, stand, _) = linking_requests(&server);
    assert!(whole >= 2, "cut, then raised");
    assert_eq!(stand, 1);

    broken.store(false, Ordering::SeqCst);
    let before = linking_requests(&server);
    setup.clock.advance(DAY);
    runner.notify();
    let retry = events.curation_settles();
    runner.stop();
    assert_eq!(retry.state, JobState::Done, "{retry:?}");
    // Only the half that failed is asked: the whole chunk was kept as cut, and the other
    // half's reply was kept.
    assert_eq!(
        linking_requests(&server),
        (before.0, before.1, before.2 + 1)
    );
    assert_eq!(paid(&server), (1, 1, 1));
    assert_eq!(
        setup.knowledge(),
        uninterrupted(&lines, two_new_items(Arc::new(AtomicBool::new(false))))
    );
}

#[test]
fn a_retry_after_a_failure_while_applying_reuses_the_linking_reply() {
    let server = MockServer::start_with(working());
    let setup = Setup::new(&server);
    let (meeting, known) = setup.seed(&[BOOKED]);
    // Writing the history fails with an error that is retried.
    let database = setup.database();
    database
        .execute_batch(
            "CREATE TRIGGER fail_on_change BEFORE INSERT ON change
             BEGIN SELECT no_such_function(); END;",
        )
        .unwrap();
    let (runner, events) = setup.start();
    runner.enqueue(JobKind::Curate, meeting).unwrap();
    let first = events.curation_settles();
    assert_eq!(first.state, JobState::Queued, "{first:?}");
    assert_eq!(first.error_code.as_deref(), Some("storage"));
    assert_eq!(count(&server, "linking"), 1);

    database
        .execute_batch("DROP TRIGGER fail_on_change")
        .unwrap();
    setup.clock.advance(DAY);
    runner.notify();
    let retry = events.curation_settles();
    runner.stop();
    assert_eq!(retry.state, JobState::Done, "{retry:?}");
    assert_eq!(paid(&server), (1, 1, 1));
    assert_eq!(count(&server, "linking"), 1, "the linking reply reused");
    assert_eq!(setup.lib().item(known).unwrap().item.state, ItemState::Done);
    assert_eq!(setup.knowledge(), uninterrupted(&[BOOKED], working()));
}

#[test]
fn a_retry_with_another_model_pays_again() {
    let (server, _, first_run) = fail_at_linking_then_retry(|setup, _| {
        setup
            .lib()
            .set_task_model(ModelTask::Extraction, setup.provider, OTHER_MODEL)
            .unwrap();
    });
    assert_eq!(first_run, (1, 1, 1));
    assert_eq!(paid(&server), (2, 2, 2));
}

#[test]
fn a_retry_with_the_same_model_on_another_provider_pays_again() {
    let (server, _, first_run) = fail_at_linking_then_retry(|setup, _| {
        let mut library = setup.lib();
        let base_url = server_url(&library, setup.provider);
        let other = providers::add_provider(
            &mut library,
            setup.secrets.as_ref(),
            &NewProvider {
                name: "Mirror".into(),
                base_url,
                needs_key: true,
            },
            Some(&Secret::new(KEY)),
        )
        .unwrap();
        library
            .replace_catalog(
                other.id,
                &[CatalogEntry {
                    model_id: MODEL.into(),
                    limits: ModelLimits {
                        context_tokens: Some(100_000),
                        max_output_tokens: None,
                    },
                }],
            )
            .unwrap();
        library
            .set_task_model(ModelTask::Extraction, other.id, MODEL)
            .unwrap();
    });
    assert_eq!(first_run, (1, 1, 1));
    assert_eq!(paid(&server), (2, 2, 2));
}

/// The address of the provider `id`.
fn server_url(library: &Library, id: Id) -> String {
    library
        .providers()
        .unwrap()
        .into_iter()
        .find(|p| p.id == id)
        .unwrap()
        .base_url
}

#[test]
fn a_retry_with_another_list_of_projects_pays_again() {
    let (server, _, _) = fail_at_linking_then_retry(|setup, _| {
        setup
            .lib()
            .apply_change(NewChange::create(
                Actor::User,
                TargetKind::Project,
                fields(json!({"name": "Faro", "description": "Portale web self-service."})),
            ))
            .unwrap();
    });
    assert_eq!(count(&server, "assignment"), 2);
    assert_eq!(count(&server, "extraction"), 2);
}

// --- A failure for good on a reply off the schema (#342) ---

const TASK: &str = "Marco si occupa del compito numero ";

/// The lines of a meeting long enough to be read in several parts: a numbered task each.
fn task_lines(count: usize) -> Vec<String> {
    (0..count)
        .map(|i| format!("{TASK}{i} del progetto Orsa e lo chiude entro la settimana prossima."))
        .collect()
}

/// The quote of task `n`.
fn task_quote(n: usize) -> String {
    format!("{TASK}{n} del progetto Orsa")
}

/// The tasks a request reads (in its source, or in its list of candidates).
fn tasks_read(request: &Recorded) -> Vec<usize> {
    message(request, 1)
        .split(TASK)
        .skip(1)
        .map(|rest| rest.split(' ').next().unwrap().parse().unwrap())
        .collect()
}

/// The task the broken model answers off the schema for: a request that reads it gets
/// only its actions (or its verdicts on actions) back while the model is broken, whatever
/// its size.
const BAD_TASK: usize = 150;

/// Which step the broken model answers off the schema.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Broken {
    Extraction,
    Filter,
}

fn off_schema(
    which: Broken,
    broken: Arc<AtomicBool>,
) -> impl Fn(&Recorded) -> Reply + Send + 'static {
    move |request| {
        let off = broken.load(Ordering::SeqCst) && tasks_read(request).contains(&BAD_TASK);
        match step(request).as_str() {
            "assignment" => chat(&json!({"assignments": [], "decision_confidence": 0.9,
                                         "new_project": null})),
            "extraction" => {
                let actions: Vec<Value> = tasks_read(request)
                    .into_iter()
                    .map(|n| {
                        json!({"text": task_quote(n), "owner": "Marco", "status": "open",
                               "due_on": null, "evidence": task_quote(n), "confidence": 0.9,
                               "project": null})
                    })
                    .collect();
                if off && which == Broken::Extraction {
                    return chat(&json!({"actions": actions}));
                }
                chat(&json!({"people": [], "decisions": [], "actions": actions,
                             "requirements": [], "open_questions": []}))
            }
            "filter" => {
                let user = message(request, 1);
                let (_, list) = user.split_once("\nCANDIDATES\n").unwrap();
                let candidates: Value = serde_json::from_str(list).unwrap();
                let verdicts: Vec<Value> = candidates["actions"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|c| {
                        json!({"index": c["index"], "keep": true,
                               "reason": "Impegno chiaro.", "confidence": 0.9})
                    })
                    .collect();
                if off && which == Broken::Filter {
                    return chat(&json!({"actions": verdicts}));
                }
                chat(&json!({"actions": verdicts, "requirements": []}))
            }
            "copies" => chat(&json!({"groups": []})),
            "linking" => chat(&json!({"links": []})),
            other => panic!("unexpected request {other:?}"),
        }
    }
}

/// The user messages of the requests for `name`, from the `from`th request on.
fn asked(server: &MockServer, name: &str, from: usize) -> Vec<String> {
    server.requests()[from..]
        .iter()
        .filter(|r| step(r) == name)
        .map(|r| message(r, 1))
        .collect()
}

/// A long meeting whose `which` step is answered off the schema, at any size, for what
/// holds [`BAD_TASK`]: the job fails for good, and keeps the replies it paid for. Asked
/// again by the user once the model answers properly, it pays only for what it did not
/// get. Returns the server and the number of requests of the first job.
fn fail_off_the_schema_then_retry(which: Broken) -> (MockServer, usize) {
    let broken = Arc::new(AtomicBool::new(true));
    let server = MockServer::start_with(off_schema(which, broken.clone()));
    let setup = Setup::new(&server);
    let lines = task_lines(300);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let (meeting, _) = setup.seed(&lines);

    let (runner, events) = setup.start();
    runner.enqueue(JobKind::Curate, meeting).unwrap();
    let failed = events.curation_settles();
    assert_eq!(failed.state, JobState::Failed, "{failed:?}");
    assert_eq!(failed.attempts, 1);
    assert_eq!(failed.error_code.as_deref(), Some("schema_mismatch"));
    // What each attempt got, without what the model wrote.
    let detail = failed.error_detail.clone().unwrap_or_default();
    for expected in [
        "after halving the request 3 times",
        "attempt 1 (json_schema, finish_reason stop, 400 tokens in, 80 out): schema_mismatch: ",
        "attempt 3 (json_object, finish_reason stop, 400 tokens in, 80 out): schema_mismatch: ",
    ] {
        assert!(detail.contains(expected), "{expected}\nin\n{detail}");
    }
    assert!(!detail.contains(TASK), "{detail}");
    // The replies paid for are kept for a retry by the user.
    assert!(setup.lib().kept_curation_replies(meeting).unwrap() > 0);
    let first = server.requests().len();
    let answered: Vec<String> = server
        .requests()
        .iter()
        .filter(|r| !tasks_read(r).contains(&BAD_TASK))
        .map(|r| format!("{}\n{}", step(r), message(r, 1)))
        .collect();
    assert!(!answered.is_empty());

    broken.store(false, Ordering::SeqCst);
    setup.lib().retry_job(failed.id).unwrap();
    runner.notify();
    let retry = events.curation_settles();
    runner.stop();
    assert_eq!(retry.state, JobState::Done, "{retry:?}");
    assert_eq!(setup.lib().kept_curation_replies(meeting).unwrap(), 0);
    // No request answered properly by the first job is asked again.
    for request in &server.requests()[first..] {
        let key = format!("{}\n{}", step(request), message(request, 1));
        assert!(!answered.contains(&key), "asked again: {key}");
    }
    assert!(asked(&server, "assignment", first).is_empty());
    (server, first)
}

#[test]
fn a_retry_after_an_extraction_off_the_schema_pays_only_for_the_parts_it_lacks() {
    let (server, first) = fail_off_the_schema_then_retry(Broken::Extraction);
    // The part with the bad task, read whole this time, and the parts never read: not the
    // part read before it.
    let retried = asked(&server, "extraction", first);
    let bad = format!("{TASK}{BAD_TASK} ");
    assert_eq!(retried.iter().filter(|user| user.contains(&bad)).count(), 1);
    let first_part = &asked(&server, "extraction", 0)[0];
    assert!(!first_part.contains(&bad));
    assert!(!retried.contains(first_part));
}

#[test]
fn a_retry_after_a_filter_off_the_schema_pays_only_for_the_verdicts_it_lacks() {
    let (server, first) = fail_off_the_schema_then_retry(Broken::Filter);
    // Every extraction was kept, and the verdicts on the part judged before the one that
    // failed: only that part and those after it are judged.
    assert!(asked(&server, "extraction", first).is_empty());
    let retried = asked(&server, "filter", first);
    assert!(!retried.is_empty());
    assert!(
        retried.iter().all(|user| !user.contains("part 1 of")),
        "{retried:?}"
    );
    assert!(!asked(&server, "filter", 0)[0].contains(&format!("{TASK}{BAD_TASK} ")));
}

#[test]
fn a_job_failed_for_good_forgets_the_replies_of_every_run_of_its_source() {
    // The meeting goes to the trash while the model filters it, the first time only; the
    // linking requests are refused until `answer` is set.
    let shared: Arc<std::sync::OnceLock<(SharedLibrary, Id)>> = Arc::default();
    let trash = Arc::clone(&shared);
    let trashed = AtomicBool::new(false);
    let answer = Arc::new(AtomicBool::new(false));
    let answers = Arc::clone(&answer);
    let base = responder(Arc::new(AtomicBool::new(false)));
    let server = MockServer::start_with(move |request| match step(request).as_str() {
        "filter" => {
            if let Some((library, id)) = trash.get()
                && !trashed.swap(true, Ordering::SeqCst)
            {
                lock(library).trash(*id).unwrap();
            }
            base(request)
        }
        // The client asks a refused request again without a schema: refused too.
        "linking" | "" if !answers.load(Ordering::SeqCst) => {
            Reply::json(400, r#"{"error":"bad request"}"#)
        }
        _ => base(request),
    });
    let setup = Setup::new(&server);
    let (orsa, meeting) = {
        let mut library = setup.lib();
        let orsa = library
            .apply_change(NewChange::create(
                Actor::User,
                TargetKind::Project,
                fields(json!({"name": "Orsa", "description": "Lancio del nuovo prodotto Orsa."})),
            ))
            .unwrap()
            .applied()
            .unwrap()
            .target_id;
        let meeting = library
            .create_meeting("it", ManualClock::START + DAY)
            .unwrap()
            .id;
        library
            .add_transcription(meeting, "fake-engine", &segments(&[BOOKED]))
            .unwrap();
        library
            .set_meeting_status(meeting, MeetingStatus::Ready, Some(60_000))
            .unwrap();
        (orsa, meeting)
    };
    shared
        .set((Arc::clone(&setup.library), meeting))
        .unwrap_or_else(|_| unreachable!());

    // The first job: the source went to the trash meanwhile, so it ends writing nothing,
    // keeping the replies of its run (nothing to link yet).
    let (runner, events) = setup.start();
    let first = runner.enqueue(JobKind::Curate, meeting).unwrap();
    let first = {
        let done = events.curation_settles();
        assert_eq!(done.id, first.id);
        assert_eq!(done.state, JobState::Done, "{done:?}");
        done
    };
    assert_eq!(setup.lib().kept_curation_replies(meeting).unwrap(), 3);
    assert_eq!(paid(&server), (1, 1, 1));

    // Restored once there is an action to link: a second job reuses those replies, then
    // fails for good at linking.
    setup
        .lib()
        .apply_change(NewChange::create(
            Actor::Curator,
            TargetKind::Item,
            fields(json!({"kind": "action", "text": BOOK, "project_id": orsa.to_string()})),
        ))
        .unwrap();
    setup.lib().restore(meeting).unwrap();
    runner.notify();
    let second = events.curation_settles();
    assert_ne!(second.id, first.id);
    assert_eq!(second.state, JobState::Failed, "{second:?}");
    assert_eq!(paid(&server), (1, 1, 1));
    assert_eq!(
        setup.lib().kept_curation_replies(meeting).unwrap(),
        0,
        "the replies of the first job's run are forgotten too"
    );

    // Asked again by the user, it pays for everything.
    answer.store(true, Ordering::SeqCst);
    setup.lib().retry_job(second.id).unwrap();
    runner.notify();
    let retry = events.curation_settles();
    runner.stop();
    assert_eq!(retry.state, JobState::Done, "{retry:?}");
    assert_eq!(paid(&server), (2, 2, 2));
}

#[test]
fn a_retry_of_a_source_transcribed_again_pays_again() {
    let (server, _, _) = fail_at_linking_then_retry(|setup, meeting| {
        setup
            .lib()
            .add_transcription(
                meeting,
                "fake-engine",
                &segments(&[BOOKED, "Ci vediamo lunedì."]),
            )
            .unwrap();
    });
    assert_eq!(count(&server, "assignment"), 2);
    assert_eq!(count(&server, "extraction"), 2);
}
