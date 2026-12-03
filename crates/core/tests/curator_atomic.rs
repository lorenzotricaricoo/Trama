//! A curator run is atomic (#174): a failure while it writes leaves no partial knowledge,
//! and its `curation` row never stays `running`. Synthetic meetings against a fake
//! provider on localhost; no real provider is called.

mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::http::{MockServer, Recorded, Reply};
use common::{ManualClock, library};
use serde_json::{Value, json};
use tempfile::TempDir;
use trama_core::curator::Curate;
use trama_core::jobs::{EventSink, JobEvent, JobHandler, Runner, SharedLibrary, lock};
use trama_core::providers::{self, ClientConfig, MemorySecrets, RetryPolicy, Secret};
use trama_core::storage::*;

const KEY: &str = "sk-test-curator-atomic-0123";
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

/// Events from a runner, and a way to wait for a curation to settle.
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

    /// Waits until a curate job finishes or waits in the queue after an attempt.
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

/// A library whose extraction task uses `MODEL` on the mock server.
struct Setup {
    dir: TempDir,
    library: SharedLibrary,
    secrets: Arc<MemorySecrets>,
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
        library
            .set_task_model(ModelTask::Extraction, provider.id, MODEL)
            .unwrap();
        Self {
            dir,
            library: Arc::new(Mutex::new(library)),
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
}

fn fields(value: Value) -> Fields {
    value.as_object().unwrap().clone()
}

fn user_project(library: &mut Library, name: &str, description: &str) -> Id {
    library
        .apply_change(NewChange::create(
            Actor::User,
            TargetKind::Project,
            fields(json!({"name": name, "description": description})),
        ))
        .unwrap()
        .applied()
        .unwrap()
        .target_id
}

/// A transcribed meeting with these lines from the other side.
fn meeting(library: &mut Library, at: Timestamp, lines: &[&str]) -> Id {
    let id = library.create_meeting("it", at).unwrap().id;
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
    library
        .set_meeting_status(id, MeetingStatus::Ready, Some(60_000))
        .unwrap();
    id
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

const STAND: &str = "Sono Marco Bianchi, per Orsa prenoto io lo stand alla fiera di primavera.";

/// The fake model for a meeting on Orsa: the source is assigned, a person and an action
/// are created on their own, and a new project is proposed, which is always a doubt and
/// is asked last.
fn stand(request: &Recorded) -> Reply {
    match step(request).as_str() {
        "assignment" => chat(&json!({
            "assignments": [{"project_id": prompt_id(request, "Orsa"), "confidence": 0.95,
                             "reason": "Il progetto è citato in modo esplicito."}],
            "decision_confidence": 0.95,
            "new_project": {"name": "Fiera di primavera", "description": "Lo stand alla fiera di primavera.",
                            "evidence": "lo stand alla fiera di primavera", "confidence": 0.97}
        })),
        "extraction" => chat(&json!({
            "people": [{"name": "Marco Bianchi", "role": null, "evidence": "Sono Marco Bianchi",
                        "confidence": 0.95}],
            "decisions": [],
            "actions": [{"text": "Prenotare lo stand per la fiera", "owner": "Marco Bianchi",
                         "status": "open", "due_on": null, "evidence": "prenoto io lo stand",
                         "confidence": 0.95, "project": null}],
            "requirements": [],
            "open_questions": []
        })),
        "filter" => keep_all(request),
        other => panic!("unexpected request {other}"),
    }
}

/// What a run of the curator can write, as one row per query: the knowledge, its
/// history, the doubts, the pages and their jobs, and the knowledge search index.
fn knowledge_snapshot(database: &rusqlite::Connection) -> Vec<(String, String)> {
    let mut queries: Vec<String> = [
        "assignment",
        "person",
        "person_alias",
        "project",
        "project_alias",
        "item",
        "evidence",
        "change",
        "doubt",
        "curator_note",
        "page",
        "page_version",
        "page_citation",
        "knowledge_search",
    ]
    .iter()
    .map(|table| format!("SELECT COUNT(*) FROM {table}"))
    .collect();
    queries.extend([
        "SELECT COALESCE(group_concat(id || ':' || COALESCE(stale_since, '-'), ','), '')
         FROM (SELECT id, stale_since FROM page ORDER BY id)"
            .to_owned(),
        "SELECT COUNT(*) FROM job WHERE kind = 'write_page'".to_owned(),
    ]);
    queries
        .into_iter()
        .map(|query| {
            let value: rusqlite::types::Value =
                database.query_row(&query, [], |row| row.get(0)).unwrap();
            (query, format!("{value:?}"))
        })
        .collect()
}

/// Runs the curator on a meeting on Orsa whose write of the doubt about the new project
/// fails with `trigger_body`: by then the run has assigned the source and created a
/// person and an action. Returns the job as it settled, and checks that nothing of the
/// run is left, that its curation is failed and that the usage of its calls stays.
#[track_caller]
fn fail_writing_the_doubt(trigger_body: &str) -> (Job, usize) {
    let server = MockServer::start_with(stand);
    let setup = Setup::new(&server);
    let meeting = {
        let mut library = setup.lib();
        user_project(&mut library, "Orsa", "Lancio del nuovo prodotto Orsa.");
        let meeting = meeting(&mut library, ManualClock::START, &[STAND]);
        // With a model for page writing, a page touched by the run queues its job.
        let provider = library.providers().unwrap()[0].id;
        library
            .set_task_model(ModelTask::PageWriting, provider, MODEL)
            .unwrap();
        meeting
    };
    let database = setup.database();
    database
        .execute_batch(&format!(
            "CREATE TRIGGER fail_on_doubt BEFORE INSERT ON doubt BEGIN {trigger_body}; END;"
        ))
        .unwrap();
    let before = knowledge_snapshot(&database);

    let (runner, events) = setup.start();
    runner.enqueue(JobKind::Curate, meeting).unwrap();
    let job = events.curation_settles();
    runner.stop();
    assert_eq!(job.error_code.as_deref(), Some("storage"), "{job:?}");

    // Nothing of the run is left: no assignment, person, item, evidence, change or
    // doubt, no page marked stale or job queued for it, nothing in the search index.
    assert_eq!(knowledge_snapshot(&database), before);
    let library = setup.lib();
    assert!(library.assignments(meeting).unwrap().is_empty());
    assert!(library.items(&ItemFilter::default()).unwrap().is_empty());
    // The run is recorded as failed, not running.
    let version = library.current_version(meeting).unwrap().unwrap().id;
    let states: Vec<CurationState> = library
        .curations(version)
        .unwrap()
        .iter()
        .map(|c| c.state)
        .collect();
    assert_eq!(states, [CurationState::Failed]);
    // The calls were paid for: their usage stays.
    let paid = library.usage_since(0).unwrap().requests as usize;
    assert_eq!(paid, server.requests().len());
    (job, paid)
}

#[test]
fn a_failure_in_the_middle_of_apply_leaves_no_knowledge() {
    // A constraint broken while writing would break again: the job fails for good after
    // one paid run, instead of paying every call again on each retry.
    let (job, paid) = fail_writing_the_doubt("SELECT RAISE(ABORT, 'injected failure')");
    assert_eq!(job.state, JobState::Failed, "{job:?}");
    assert_eq!(job.attempts, 1);
    assert_eq!(paid, 3);
}

#[test]
fn a_storage_error_of_another_kind_while_applying_is_retried() {
    // An error that is not a broken invariant or constraint (here an unknown function,
    // `SQLITE_ERROR`) puts the job back in the queue, as a busy database does.
    let (job, paid) = fail_writing_the_doubt("SELECT no_such_function()");
    assert_eq!(job.state, JobState::Queued, "{job:?}");
    assert_eq!(job.attempts, 1);
    assert_eq!(paid, 3);
}

/// #200: a run the user cancels while the model answers its last question writes
/// nothing (#174): no knowledge, history, doubt or page; its curation is failed, its
/// job stays cancelled.
#[test]
fn a_cancelled_curation_applies_nothing() {
    let gate = Arc::new(AtomicBool::new(false));
    let asked = Arc::new(AtomicBool::new(false));
    let (open, last) = (Arc::clone(&gate), Arc::clone(&asked));
    let server = MockServer::start_with(move |request| {
        if step(request) == "filter" {
            last.store(true, Ordering::SeqCst);
            let deadline = Instant::now() + PATIENCE;
            while !open.load(Ordering::SeqCst) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        stand(request)
    });
    let setup = Setup::new(&server);
    let meeting = {
        let mut library = setup.lib();
        user_project(&mut library, "Orsa", "Lancio del nuovo prodotto Orsa.");
        meeting(&mut library, ManualClock::START, &[STAND])
    };
    let database = setup.database();
    let before = knowledge_snapshot(&database);

    let (runner, _events) = setup.start();
    let job = runner.enqueue(JobKind::Curate, meeting).unwrap();
    let deadline = Instant::now() + PATIENCE;
    while !asked.load(Ordering::SeqCst) {
        assert!(Instant::now() < deadline, "the last question was not asked");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(runner.cancel(job.id).unwrap().state, JobState::Cancelled);
    gate.store(true, Ordering::SeqCst);

    let version = setup.lib().current_version(meeting).unwrap().unwrap().id;
    let states = loop {
        let states: Vec<CurationState> = setup
            .lib()
            .curations(version)
            .unwrap()
            .iter()
            .map(|c| c.state)
            .collect();
        if !states.contains(&CurationState::Running) {
            break states;
        }
        assert!(Instant::now() < deadline, "the run did not end");
        std::thread::sleep(Duration::from_millis(5));
    };
    runner.stop();
    assert_eq!(states, [CurationState::Failed]);
    assert_eq!(knowledge_snapshot(&database), before);
    let library = setup.lib();
    assert!(library.assignments(meeting).unwrap().is_empty());
    assert!(library.items(&ItemFilter::default()).unwrap().is_empty());
    assert_eq!(library.job(job.id).unwrap().state, JobState::Cancelled);
}

#[test]
fn a_crash_leaves_no_curation_running() {
    let (dir, clock, mut library) = library();
    let meeting = meeting(&mut library, ManualClock::START, &[STAND]);
    let version = library.current_version(meeting).unwrap().unwrap().id;
    let done = library
        .start_curation(version, None, MODEL, "curator-v4")
        .unwrap();
    let done = library
        .finish_curation(done.id, CurationState::Done)
        .unwrap();
    // The app stops in the middle of a run: its job and its curation are `running`.
    let job = library.enqueue_job(JobKind::Curate, meeting).unwrap();
    assert_eq!(
        library.claim_job(&[JobKind::Curate]).unwrap().unwrap().id,
        job.id
    );
    let cut = library
        .start_curation(version, Some(job.id), MODEL, "curator-v4")
        .unwrap();
    clock.advance(1_000);
    drop(library);

    let library = Library::open_with_clock(dir.path(), Box::new(clock.clone())).unwrap();
    assert_eq!(library.recovery().requeued_jobs, [job.id]);
    let cut = library.curation(cut.id).unwrap();
    assert_eq!(cut.state, CurationState::Failed);
    assert_eq!(cut.finished_at, Some(clock.now()));
    // A finished run is left as it was.
    assert_eq!(library.curation(done.id).unwrap(), done);
}
