//! The curator's backlog (#87): the sources a library upgraded from 0.1.0 already had are
//! curated in the background, oldest first, after the phase 2 welcome, while new sources
//! go first. Once it is over, the sources read before it was over are read again, once
//! (#117). Synthetic meetings and notes only, against a fake provider on localhost.

mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::http::{MockServer, Recorded, Reply};
use common::{DAY, MINUTE, ManualClock};
use serde_json::{Value, json};
use tempfile::TempDir;
use trama_core::curator::Curate;
use trama_core::jobs::{EventSink, JobEvent, JobHandler, Runner, SharedLibrary, lock, next_month};
use trama_core::providers::{self, ClientConfig, MemorySecrets, RetryPolicy, Secret};
use trama_core::storage::*;
use trama_core::summary::Summarize;

const KEY: &str = "sk-test-curator-backlog-0123";
const MODEL: &str = "cheap-model";
const PATIENCE: Duration = Duration::from_secs(30);
/// When the meetings of the phase 1 library took place: before the clock's start.
const LONG_AGO: Timestamp = ManualClock::START - 60 * DAY;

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

/// Events from a runner, and a way to wait for them.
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
    fn wait_for(&self, want: impl Fn(&JobEvent) -> bool) -> JobEvent {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let Ok(event) = self.0.recv_timeout(left) else {
                panic!("event not received");
            };
            if want(&event) {
                return event;
            }
        }
    }

    /// Waits until `count` curate jobs are done; returns their targets in order.
    #[track_caller]
    fn curations_done(&self, count: usize) -> Vec<Id> {
        let mut done = Vec::new();
        while done.len() < count {
            let event = self.wait_for(|e| {
                e.job.kind == JobKind::Curate && e.progress.is_none() && e.job.state.is_finished()
            });
            assert_eq!(event.job.state, JobState::Done, "{:?}", event.job);
            done.push(event.job.target_id.expect("a source"));
        }
        done
    }

    /// Waits until a curate job goes back to the queue with an error (paused).
    #[track_caller]
    fn curation_waits(&self) -> Job {
        self.wait_for(|e| {
            e.job.kind == JobKind::Curate
                && e.progress.is_none()
                && e.job.state == JobState::Queued
                && e.job.error_code.is_some()
        })
        .job
    }
}

trait Finished {
    fn is_finished(&self) -> bool;
}

impl Finished for JobState {
    fn is_finished(&self) -> bool {
        matches!(
            self,
            JobState::Done | JobState::Failed | JobState::Cancelled
        )
    }
}

/// A library as a 0.1.0 build left it, opened by the build with the curator.
struct Setup {
    _dir: TempDir,
    clock: ManualClock,
    library: SharedLibrary,
    provider: Id,
    secrets: Arc<MemorySecrets>,
}

impl Setup {
    /// `record` fills the library before the curator: the 0.1.0 build never stored when
    /// the curator first opened it, so its sources are the backlog.
    fn phase_1(
        server: &MockServer,
        record: impl FnOnce(&mut Library) -> Vec<Id>,
    ) -> (Self, Vec<Id>) {
        let dir = TempDir::new().unwrap();
        let clock = ManualClock::new();
        let sources = {
            let mut library =
                Library::open_with_clock(dir.path(), Box::new(clock.clone())).unwrap();
            record(&mut library)
        };
        let conn = rusqlite::Connection::open(dir.path().join(DATABASE_FILE)).unwrap();
        conn.execute(
            "DELETE FROM setting WHERE key = ?1",
            [setting_key::CURATOR_SINCE],
        )
        .unwrap();
        drop(conn);
        // The upgrade, a while later.
        clock.advance(DAY);
        let mut library = Library::open_with_clock(dir.path(), Box::new(clock.clone())).unwrap();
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
        add_orsa(&mut library);
        let setup = Self {
            _dir: dir,
            clock,
            library: Arc::new(Mutex::new(library)),
            provider: provider.id,
            secrets,
        };
        (setup, sources)
    }

    fn handlers(&self) -> Vec<Arc<dyn JobHandler>> {
        vec![
            Arc::new(Summarize::new(self.secrets.clone(), config())),
            Arc::new(Curate::new(self.secrets.clone(), config()).with_utc_offset(|_| 60)),
        ]
    }

    fn start(&self) -> (Runner, Events) {
        let (sink, events) = Events::sink();
        let runner = Runner::start(Arc::clone(&self.library), self.handlers(), sink);
        (runner, events)
    }

    /// [`Setup::start`], with `source` moved to the trash once the runner claimed its
    /// first `curate` job, before the job reads anything: the runner announces a job it
    /// claimed (progress 0) without the library lock, before it calls the handler.
    fn start_trashing_when_claimed(&self, source: Id) -> (Runner, Events) {
        let (sink, events) = Events::sink();
        let library = Arc::clone(&self.library);
        let once = AtomicBool::new(false);
        let trashing = move |event: JobEvent| {
            if event.job.kind == JobKind::Curate
                && event.job.target_id == Some(source)
                && event.job.state == JobState::Running
                && event.progress == Some(0.0)
                && !once.swap(true, Ordering::SeqCst)
            {
                lock(&library).trash(source).unwrap();
            }
            sink.send(event);
        };
        let runner = Runner::start(
            Arc::clone(&self.library),
            self.handlers(),
            Arc::new(trashing),
        );
        (runner, events)
    }

    fn lib(&self) -> std::sync::MutexGuard<'_, Library> {
        lock(&self.library)
    }

    /// The welcome was answered or skipped.
    fn finish_welcome(&self, runner: &Runner) {
        self.lib().set_curator_backlog_ready().unwrap();
        runner.request_sweep();
    }
}

/// A project the user accepted, which the series meetings belong to.
fn add_orsa(library: &mut Library) {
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
}

/// A line some meetings add, which the fake model reads as an unsure decision.
const DEMO: &str = "forse spostiamo la demo a giugno";

/// The decisions the fake model reads in [`DEMO`].
fn demo_decisions(library: &Library) -> Vec<Id> {
    library
        .items(&ItemFilter {
            kind: Some(ItemKind::Decision),
            ..ItemFilter::default()
        })
        .unwrap()
        .into_iter()
        .filter(|i| i.item.text == "Spostare la demo a giugno")
        .map(|i| i.item.id)
        .collect()
}

/// The report numbered `n`, as the meetings name it.
fn report(n: usize) -> String {
    format!("R{n:02}")
}

/// Meeting `n` of a series: Paola opens report `n`, and says report `n - 1` is done.
fn series_meeting(library: &mut Library, n: usize, at: Timestamp) -> Id {
    series_meeting_saying(library, n, at, &[])
}

/// [`series_meeting`], with more lines at the end.
fn series_meeting_saying(library: &mut Library, n: usize, at: Timestamp, more: &[&str]) -> Id {
    let mut lines = vec![format!(
        "Sono Paola Neri, per Orsa preparo io il rapporto {} entro venerdì.",
        report(n)
    )];
    if n > 1 {
        lines.push(format!(
            "Paola: il rapporto {} è pronto, l'ho mandato ieri.",
            report(n - 1)
        ));
    }
    lines.extend(more.iter().map(|line| (*line).to_owned()));
    let id = library.create_meeting("it", at).unwrap().id;
    let segments: Vec<NewSegment> = lines
        .iter()
        .enumerate()
        .map(|(i, text)| NewSegment {
            role: Role::Others,
            start_ms: i as i64 * 10_000,
            end_ms: i as i64 * 10_000 + 8_000,
            text: text.clone(),
        })
        .collect();
    library
        .add_transcription(id, "fake-engine", &segments)
        .unwrap();
    // Done recording, so it can go to the trash.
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

/// The number of the series meeting a request reads.
fn meeting_number(request: &Recorded) -> Option<usize> {
    let user = user(request);
    let (_, rest) = user.split_once("preparo io il rapporto R")?;
    rest.get(..2)?.parse().ok()
}

fn prompt_id(request: &Recorded, name: &str) -> String {
    let system = request.json()["messages"][0]["content"]
        .as_str()
        .unwrap()
        .to_owned();
    let line = system
        .lines()
        .find(|l| l.starts_with("- p") && l.contains(&format!(": {name}")))
        .unwrap_or_else(|| panic!("{name} is not listed:\n{system}"));
    line[2..].split(':').next().unwrap().to_owned()
}

fn linking_list(request: &Recorded, heading: &str) -> Value {
    let user = user(request);
    let start = user.find(heading).unwrap() + heading.len();
    let rest = user[start..].split_once('\n').unwrap().1;
    let end = rest.find("\n\n").unwrap_or(rest.len());
    serde_json::from_str(&rest[..end]).unwrap()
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
            .map(|c| json!({"index": c["index"], "keep": true, "reason": "Impegno chiaro con un responsabile.", "confidence": 0.95}))
            .collect()
    };
    chat(&json!({"actions": verdicts("actions"), "requirements": verdicts("requirements")}))
}

/// The fake model for the series: each meeting opens its report and closes the previous
/// one, when the previous one is known.
fn series(request: &Recorded) -> Reply {
    let action = |text: String, status: &str, evidence: String| {
        json!({"text": text, "owner": "Paola Neri", "status": status, "due_on": null, "evidence": evidence,
               "confidence": 0.95, "project": null})
    };
    match step(request).as_str() {
        "meeting_summary" => chat(&json!({
            "title": "Riunione",
            "summary": "Il team fa il punto sui rapporti di Orsa della settimana.",
            "key_points": [{"text": "Punto sui rapporti.", "time": "00:00:01"}]
        })),
        "assignment" => chat(&json!({
            "assignments": [{"project_id": prompt_id(request, "Orsa"), "confidence": 0.95,
                             "reason": "Il progetto è citato in modo esplicito."}],
            "decision_confidence": 0.95,
            "new_project": null
        })),
        "extraction" => {
            let n = meeting_number(request).expect("a series meeting");
            let mut actions = vec![action(
                format!("Preparare il rapporto {}", report(n)),
                "open",
                format!("preparo io il rapporto {} entro venerdì", report(n)),
            )];
            if n > 1 {
                actions.push(action(
                    format!("Il rapporto {} è stato inviato", report(n - 1)),
                    "closed",
                    format!("il rapporto {} è pronto", report(n - 1)),
                ));
            }
            // An unsure decision, recorded without asking (ADR 0010).
            let decisions = if user(request).contains(DEMO) {
                vec![
                    json!({"text": "Spostare la demo a giugno", "date": null, "reason": null,
                            "supersedes": null, "evidence": DEMO, "confidence": 0.5,
                            "project": null}),
                ]
            } else {
                Vec::new()
            };
            chat(&json!({
                "people": [{"name": "Paola Neri", "role": null, "evidence": "Sono Paola Neri",
                            "confidence": 0.95}],
                "decisions": decisions,
                "actions": actions,
                "requirements": [],
                "open_questions": []
            }))
        }
        "filter" => keep_all(request),
        "linking" => {
            let n = meeting_number(request).expect("a series meeting");
            let known = linking_list(request, "KNOWN ITEMS");
            let new = linking_list(request, "NEW ITEMS");
            let find = |list: &Value, text: &str| {
                list.as_array()
                    .unwrap()
                    .iter()
                    .find(|i| i["text"].as_str().unwrap().contains(text))
                    .map(|i| i["id"].as_str().unwrap().to_owned())
            };
            let links: Vec<Value> = match (
                find(&known, &format!("rapporto {}", report(n - 1))),
                find(&new, "inviato"),
            ) {
                (Some(known), Some(new)) => vec![json!({
                    "new_id": new, "known_id": known, "relation": "closes",
                    "confidence": 0.95, "reason": "È lo stesso rapporto."
                })],
                _ => Vec::new(),
            };
            chat(&json!({"links": links}))
        }
        other => panic!("unexpected request {other}"),
    }
}

/// The series meetings, one a day, the oldest first.
fn record_series(library: &mut Library, count: usize) -> Vec<Id> {
    (1..=count)
        .map(|n| series_meeting(library, n, LONG_AGO + n as i64 * DAY))
        .collect()
}

/// The meeting number of each extraction request, in the order they were sent.
fn extraction_order(server: &MockServer) -> Vec<usize> {
    server
        .requests()
        .iter()
        .filter(|r| step(r) == "extraction")
        .filter_map(meeting_number)
        .collect()
}

#[test]
fn a_phase_1_library_is_processed_in_the_background_oldest_first() {
    const MEETINGS: usize = 20;
    let server = MockServer::start_with(series);
    // Recorded in a shuffled order: the backlog follows when they took place.
    let (setup, meetings) = Setup::phase_1(&server, |library| {
        let mut ids = vec![None; MEETINGS];
        for n in (1..=MEETINGS)
            .rev()
            .step_by(2)
            .chain((1..=MEETINGS).step_by(2))
        {
            ids[n - 1] = Some(series_meeting(library, n, LONG_AGO + n as i64 * DAY));
        }
        ids.into_iter().map(Option::unwrap).collect()
    });
    let (runner, events) = setup.start();

    // Before the welcome is answered nothing is queued.
    std::thread::sleep(Duration::from_millis(200));
    assert!(server.requests().is_empty());
    {
        let library = setup.lib();
        let backlog = library.curator_backlog().unwrap();
        assert!(!backlog.started);
        assert_eq!(backlog.total, MEETINGS as u32);
        assert_eq!(backlog.remaining(), MEETINGS as u32);
        assert!(library.active_jobs().unwrap().is_empty());
    }

    setup.finish_welcome(&runner);
    let done = events.curations_done(MEETINGS);
    assert_eq!(done, meetings, "the oldest first");
    runner.stop();
    assert_eq!(
        extraction_order(&server),
        (1..=MEETINGS).collect::<Vec<_>>()
    );

    let library = setup.lib();
    let backlog = library.curator_backlog().unwrap();
    assert_eq!(
        (backlog.total, backlog.done, backlog.failed),
        (MEETINGS as u32, MEETINGS as u32, 0)
    );
    assert!(backlog.is_finished());
    assert_eq!(backlog.current, None);
    assert_eq!(backlog.paused, None);
    assert_eq!(library.next_backlog_source().unwrap(), None);

    // Each report was opened by its meeting and closed by the next one; the last is open.
    let actions = library
        .items(&ItemFilter {
            kind: Some(ItemKind::Action),
            ..ItemFilter::default()
        })
        .unwrap();
    assert_eq!(actions.len(), MEETINGS, "{actions:#?}");
    for n in 1..=MEETINGS {
        let action = actions
            .iter()
            .find(|a| a.item.text == format!("Preparare il rapporto {}", report(n)))
            .unwrap_or_else(|| panic!("report {n}"));
        let opened = library
            .current_version(meetings[n - 1])
            .unwrap()
            .unwrap()
            .id;
        if n < MEETINGS {
            let closed = library.current_version(meetings[n]).unwrap().unwrap().id;
            assert_eq!(action.item.state, ItemState::Done, "report {n}");
            let quotes: Vec<(EvidenceRole, Id)> = action
                .evidence
                .iter()
                .map(|e| (e.role, e.version_id))
                .collect();
            assert_eq!(
                quotes,
                vec![
                    (EvidenceRole::Opened, opened),
                    (EvidenceRole::Closed, closed)
                ]
            );
        } else {
            assert_eq!(action.item.state, ItemState::Open);
        }
    }
    assert!(library.open_doubts().unwrap().is_empty());
    drop(library);

    // Done once: a restart queues nothing again.
    let (runner, _events) = setup.start();
    runner.request_sweep();
    std::thread::sleep(Duration::from_millis(200));
    runner.stop();
    assert!(setup.lib().active_jobs().unwrap().is_empty());
    assert_eq!(
        extraction_order(&server).len(),
        MEETINGS,
        "nothing is read twice"
    );
}

#[test]
fn a_new_library_has_no_backlog_and_its_sources_follow_the_usual_way() {
    let (_dir, clock, mut library) = common::library();
    // A new library, set up by the onboarding: its sources are not the backlog.
    let note = library
        .create_note("Idee", "Per Orsa: scrivere a Paola.")
        .unwrap()
        .id;
    series_meeting(&mut library, 1, ManualClock::START);
    library.set_curator_backlog_ready().unwrap();
    let backlog = library.curator_backlog().unwrap();
    assert_eq!((backlog.total, backlog.remaining()), (0, 0));
    assert!(backlog.is_finished());
    assert_eq!(library.next_backlog_source().unwrap(), None);
    // The note is curated once nobody edits it, as always.
    clock.advance(10 * MINUTE);
    assert_eq!(
        library.idle_open_notes(clock.now() - 10 * MINUTE).unwrap(),
        vec![note]
    );
}

#[test]
fn a_reading_cancelled_while_queued_is_not_queued_again() {
    let (_dir, clock, mut library) = common::library();
    library.set_curator_backlog_ready().unwrap();
    let note = library
        .create_note("Idee", "Per Orsa: scrivere a Paola.")
        .unwrap()
        .id;
    let meeting = series_meeting(&mut library, 1, clock.now());
    clock.advance(10 * MINUTE);
    assert_eq!(
        library.idle_open_notes(clock.now() - 10 * MINUTE).unwrap(),
        vec![note]
    );
    // The user cancels both readings before they start (#200).
    for source in [note, meeting] {
        let job = library.enqueue_job(JobKind::Curate, source).unwrap();
        library.cancel_job(job.id).unwrap();
    }

    // Neither the sweep, run at each start, nor the idle queue picks them up again.
    clock.advance(DAY);
    assert!(
        library
            .idle_open_notes(clock.now() - 10 * MINUTE)
            .unwrap()
            .is_empty(),
        "the note's version is still open, but its reading was cancelled"
    );
    assert_eq!(library.next_backlog_source().unwrap(), None);
    assert_eq!(library.next_cut_short_source().unwrap(), None);
    assert_eq!(library.next_backlog_reread().unwrap(), None);
    for source in [note, meeting] {
        assert!(
            library
                .jobs_for(source)
                .unwrap()
                .iter()
                .all(|j| j.state == JobState::Cancelled)
        );
    }

    // Edited again, the note is read the usual way.
    library
        .save_note(note, "Per Orsa: scrivere a Paola e a Marco.")
        .unwrap();
    clock.advance(10 * MINUTE);
    assert_eq!(
        library.idle_open_notes(clock.now() - 10 * MINUTE).unwrap(),
        vec![note]
    );
}

#[test]
fn backlog_sources_wait_for_the_welcome_and_go_one_at_a_time() {
    let server = MockServer::start();
    let mut note = None;
    let (setup, meetings) = Setup::phase_1(&server, |library| {
        let meetings = record_series(library, 2);
        // A note written in phase 1, after both meetings took place.
        note = Some(
            library
                .create_note("Appunti", "Per Orsa: scrivere a Paola.")
                .unwrap()
                .id,
        );
        meetings
    });
    let note = note.unwrap();
    let mut library = setup.lib();
    let idle_since = library.now() - 10 * MINUTE;
    // The idle-note sweep leaves the phase 1 note to the backlog.
    assert!(library.idle_open_notes(idle_since).unwrap().is_empty());
    assert_eq!(
        library.next_backlog_source().unwrap(),
        None,
        "not before the welcome"
    );

    library.set_curator_backlog_ready().unwrap();
    assert_eq!(
        library.next_backlog_source().unwrap(),
        Some(meetings[0]),
        "the oldest"
    );
    let first = library.enqueue_job(JobKind::Curate, meetings[0]).unwrap();
    assert_eq!(
        library.next_backlog_source().unwrap(),
        None,
        "one at a time"
    );
    assert_eq!(
        library.curator_backlog().unwrap().current,
        Some(first.clone())
    );

    // A source in the trash waits with its job, and does not hold the others.
    library.trash(meetings[0]).unwrap();
    assert_eq!(library.next_backlog_source().unwrap(), Some(meetings[1]));
    assert_eq!(library.curator_backlog().unwrap().total, 2);
    library.restore(meetings[0]).unwrap();
    assert_eq!(library.next_backlog_source().unwrap(), None);

    // A job given up on counts as such, and the backlog goes on.
    let claimed = library.claim_job(&[JobKind::Curate]).unwrap().unwrap();
    assert_eq!(claimed.id, first.id);
    library
        .fail_job(first.id, "invalid_reply", "", false)
        .unwrap();
    let backlog = library.curator_backlog().unwrap();
    assert_eq!(
        (backlog.done, backlog.failed, backlog.remaining()),
        (0, 1, 2)
    );
    assert_eq!(library.next_backlog_source().unwrap(), Some(meetings[1]));
    for source in [meetings[1], note] {
        let job = library.enqueue_job(JobKind::Curate, source).unwrap();
        library.claim_job(&[JobKind::Curate]).unwrap().unwrap();
        library.finish_job(job.id).unwrap();
    }
    let backlog = library.curator_backlog().unwrap();
    assert_eq!((backlog.done, backlog.failed), (2, 1));
    assert!(backlog.is_finished());
    assert_eq!(library.next_backlog_source().unwrap(), None);

    // Once the backlog reached it, an edited note is curated the usual way again.
    library
        .save_note(note, "Per Orsa: scrivere a Paola e a Marco.")
        .unwrap();
    setup.clock.advance(10 * MINUTE);
    let idle_since = library.now() - 10 * MINUTE;
    assert_eq!(library.idle_open_notes(idle_since).unwrap(), vec![note]);
}

#[test]
fn a_meeting_recorded_meanwhile_goes_before_the_older_sources() {
    let server = MockServer::start_with(series);
    let (setup, meetings) = Setup::phase_1(&server, |library| record_series(library, 3));
    setup.lib().clear_task_model(ModelTask::Extraction).unwrap();
    let (runner, events) = setup.start();
    setup.finish_welcome(&runner);

    // Without the curator's model the oldest waits, and holds the rest.
    let waiting = events.curation_waits();
    assert_eq!(waiting.target_id, Some(meetings[0]));
    assert_eq!(waiting.error_code.as_deref(), Some(JOB_ERROR_NO_MODEL));
    {
        let library = setup.lib();
        let backlog = library.curator_backlog().unwrap();
        assert_eq!(backlog.paused, Some(BacklogPause::Model));
        assert_eq!(library.active_jobs().unwrap().len(), 1);
    }

    // A meeting recorded today, then the model is chosen.
    let today = {
        let mut library = setup.lib();
        let id = series_meeting(&mut library, 4, ManualClock::START + DAY);
        drop(library);
        runner.enqueue(JobKind::Curate, id).unwrap();
        events.curation_waits();
        id
    };
    setup
        .lib()
        .set_task_model(ModelTask::Extraction, setup.provider, MODEL)
        .unwrap();
    runner.notify();
    let done = events.curations_done(5);
    runner.stop();
    // The one already waiting, then today's, then the rest of the backlog, then today's
    // again, now that the backlog is over (#117).
    assert_eq!(
        done,
        vec![meetings[0], today, meetings[1], meetings[2], today]
    );

    let library = setup.lib();
    assert!(library.curator_backlog().unwrap().is_finished());
    // The older meetings, read after today's, never saw report 4 among the known items:
    // it was opened after them.
    let mut checked = 0;
    for request in server.requests().iter().filter(|r| step(r) == "linking") {
        if meeting_number(request).is_some_and(|n| n < 4) {
            let known = linking_list(request, "KNOWN ITEMS").to_string();
            assert!(!known.contains(&report(4)), "{known}");
            checked += 1;
        }
    }
    assert_eq!(
        checked, 2,
        "meetings 2 and 3 linked to the reports before them"
    );
    // Read first, today's meeting could not close report 3, not read yet. Read again
    // once the backlog is over, it does; report 4 stays open.
    let open: Vec<String> = library
        .items(&ItemFilter {
            kind: Some(ItemKind::Action),
            state: Some(ItemState::Open),
            ..ItemFilter::default()
        })
        .unwrap()
        .into_iter()
        .map(|a| a.item.text)
        .collect();
    assert_eq!(open, vec![format!("Preparare il rapporto {}", report(4))]);
}

#[test]
fn the_backlog_pauses_at_the_budget_limit_and_resumes_after_a_restart_next_month() {
    let server = MockServer::start_with(series);
    let (setup, meetings) = Setup::phase_1(&server, |library| record_series(library, 3));
    {
        let mut library = setup.lib();
        library
            .set_model_prices(
                setup.provider,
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
                provider_id: setup.provider,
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
    let (runner, events) = setup.start();
    setup.finish_welcome(&runner);

    let paused = events.curation_waits();
    assert_eq!(paused.target_id, Some(meetings[0]));
    assert_eq!(
        paused.error_code.as_deref(),
        Some(JOB_ERROR_BUDGET_EXCEEDED)
    );
    let resumes = next_month(setup.clock.now());
    {
        let library = setup.lib();
        let backlog = library.curator_backlog().unwrap();
        assert_eq!(
            backlog.paused,
            Some(BacklogPause::Budget { until: resumes })
        );
        assert_eq!(backlog.remaining(), 3);
        assert_eq!(
            library.active_jobs().unwrap().len(),
            1,
            "nothing else queued"
        );
    }
    assert!(server.requests().is_empty(), "no call over the budget");

    // Quit and start again: still paused, and nothing queued twice.
    runner.stop();
    drop(runner);
    let (runner, events) = setup.start();
    std::thread::sleep(Duration::from_millis(200));
    assert!(server.requests().is_empty());
    assert_eq!(setup.lib().active_jobs().unwrap().len(), 1);

    // The next month the budget starts again, and the backlog goes on to the end.
    setup.clock.advance(resumes - setup.clock.now());
    runner.notify();
    assert_eq!(events.curations_done(3), meetings);
    runner.stop();
    let library = setup.lib();
    assert!(library.curator_backlog().unwrap().is_finished());
    assert_eq!(extraction_order(&server), vec![1, 2, 3]);
}

/// The action report `n` is prepared by, with its quotes: (role, version).
fn report_action(library: &Library, n: usize) -> (ItemWithEvidence, Vec<(EvidenceRole, Id)>) {
    let mut found: Vec<ItemWithEvidence> = library
        .items(&ItemFilter {
            kind: Some(ItemKind::Action),
            ..ItemFilter::default()
        })
        .unwrap()
        .into_iter()
        .filter(|a| {
            a.item
                .text
                .starts_with(&format!("Preparare il rapporto {}", report(n)))
        })
        .collect();
    assert_eq!(found.len(), 1, "one action for report {n}: {found:#?}");
    let action = found.remove(0);
    let quotes = action
        .evidence
        .iter()
        .map(|e| (e.role, e.version_id))
        .collect();
    (action, quotes)
}

fn version(library: &Library, source: Id) -> Id {
    library.current_version(source).unwrap().unwrap().id
}

/// Waits until the curate job of `source` is running.
#[track_caller]
fn wait_until_running(events: &Events, source: Id) {
    events.wait_for(|e| {
        e.job.kind == JobKind::Curate
            && e.job.state == JobState::Running
            && e.job.target_id == Some(source)
    });
}

/// The "done when" of #117.
#[test]
fn an_action_closed_in_a_meeting_recorded_during_the_backlog_is_closed_once_it_is_over() {
    // Meetings 2 and 3 take a while to read, so the test can act while they run.
    let server = MockServer::start_with(|request: &Recorded| {
        let reply = series(request);
        if step(request) == "assignment" && matches!(meeting_number(request), Some(2 | 3)) {
            reply.delayed(Duration::from_millis(800))
        } else {
            reply
        }
    });
    let (setup, meetings) = Setup::phase_1(&server, |library| record_series(library, 3));
    let (runner, events) = setup.start();
    setup.finish_welcome(&runner);
    assert_eq!(events.curations_done(1), vec![meetings[0]]);

    // While the backlog reads meeting 2, a meeting is recorded: Paola opens report 4 and
    // says report 3 is ready. Report 3 is opened by meeting 3, still waiting. The meeting
    // also says something the curator is unsure of.
    wait_until_running(&events, meetings[1]);
    let today = {
        let demo = format!("Paola: {DEMO}.");
        let mut library = setup.lib();
        series_meeting_saying(&mut library, 4, ManualClock::START + DAY, &[&demo])
    };
    runner.enqueue(JobKind::Curate, today).unwrap();
    // It goes before the rest of the backlog.
    assert_eq!(events.curations_done(2), vec![meetings[1], today]);
    let demo = {
        let library = setup.lib();
        // Report 3 is not known yet.
        let actions = library.items(&ItemFilter::default()).unwrap();
        let report_3 = format!("Preparare il rapporto {}", report(3));
        assert!(actions.iter().all(|a| a.item.text != report_3));
        // The unsure decision is recorded, and nothing is asked.
        assert!(library.open_doubts().unwrap().is_empty());
        let demo = demo_decisions(&library);
        assert_eq!(demo.len(), 1, "{demo:#?}");
        demo[0]
    };

    // While meeting 3 is read, the user renames report 4's action.
    wait_until_running(&events, meetings[2]);
    let renamed = format!("Preparare il rapporto {} per il cliente", report(4));
    {
        let mut library = setup.lib();
        let (action, _) = report_action(&library, 4);
        library
            .apply_change(NewChange::update(
                Actor::User,
                TargetKind::Item,
                action.item.id,
                json!({"text": renamed}).as_object().unwrap().clone(),
            ))
            .unwrap();
    }

    // The backlog is over: today's meeting is read again, and closes report 3.
    assert_eq!(events.curations_done(2), vec![meetings[2], today]);
    runner.stop();
    {
        let library = setup.lib();
        assert!(library.curator_backlog().unwrap().is_finished());
        let (action, quotes) = report_action(&library, 3);
        assert_eq!(action.item.state, ItemState::Done);
        assert_eq!(
            quotes,
            vec![
                (EvidenceRole::Opened, version(&library, meetings[2])),
                (EvidenceRole::Closed, version(&library, today))
            ]
        );
        // Nothing is doubled: report 4 is the same action, with the user's text.
        let (action, quotes) = report_action(&library, 4);
        assert_eq!(action.item.text, renamed);
        assert_eq!(action.item.state, ItemState::Open);
        assert_eq!(
            quotes,
            vec![(EvidenceRole::Opened, version(&library, today))]
        );
        let paola = library
            .people()
            .unwrap()
            .into_iter()
            .filter(|p| p.name == "Paola Neri")
            .count();
        assert_eq!(paola, 1);
        // The decision the first reading recorded is the only one, and still nothing is
        // asked.
        assert_eq!(demo_decisions(&library), vec![demo]);
        assert!(library.open_doubts().unwrap().is_empty());
        // The second reading is a run of its own, on the same version.
        let runs = library.curations(version(&library, today)).unwrap();
        assert_eq!(runs.len(), 2);
        assert!(runs.iter().all(|r| r.state == CurationState::Done));
    }

    // Once: a restart reads nothing again.
    let (runner, _events) = setup.start();
    runner.request_sweep();
    std::thread::sleep(Duration::from_millis(300));
    runner.stop();
    assert!(setup.lib().active_jobs().unwrap().is_empty());
    assert_eq!(extraction_order(&server), vec![1, 2, 4, 3, 4]);
}

/// Finishes a curation of `source` by hand, as the job would.
fn curate_by_hand(library: &mut Library, source: Id) -> Job {
    let job = library.enqueue_job(JobKind::Curate, source).unwrap();
    let claimed = library.claim_job(&[JobKind::Curate]).unwrap().unwrap();
    assert_eq!(claimed.id, job.id);
    let version = library.current_version(source).unwrap().unwrap().id;
    let run = library
        .start_curation(version, Some(job.id), MODEL, "test")
        .unwrap();
    library
        .finish_curation(run.id, CurationState::Done)
        .unwrap();
    library.finish_job(job.id).unwrap()
}

#[test]
fn reading_which_source_comes_next_never_starts_the_pass() {
    let server = MockServer::start();
    let (setup, meetings) = Setup::phase_1(&server, |library| record_series(library, 1));
    let mut library = setup.lib();
    let new = series_meeting(&mut library, 2, ManualClock::START + 2 * DAY);
    curate_by_hand(&mut library, new);
    library.set_curator_backlog_ready().unwrap();
    assert_eq!(
        library.start_backlog_reread().unwrap(),
        None,
        "the backlog runs"
    );
    curate_by_hand(&mut library, meetings[0]);

    // The backlog is over, but only starting the pass records it.
    assert_eq!(library.backlog_reread_source().unwrap(), None);
    assert_eq!(
        library
            .setting(setting_key::CURATOR_BACKLOG_REREAD)
            .unwrap(),
        None
    );
    let mark = library.start_backlog_reread().unwrap().expect("started");
    assert_eq!(
        library
            .setting(setting_key::CURATOR_BACKLOG_REREAD)
            .unwrap(),
        Some(mark.to_string())
    );
    assert_eq!(library.start_backlog_reread().unwrap(), Some(mark), "once");
    assert_eq!(library.backlog_reread_source().unwrap(), Some(new));
}

#[test]
fn the_pass_after_the_backlog_goes_one_at_a_time_waits_with_its_job_and_runs_once() {
    let server = MockServer::start();
    let (setup, meetings) = Setup::phase_1(&server, |library| record_series(library, 1));
    let mut library = setup.lib();
    // Meetings recorded after the upgrade: two read before the backlog started, one never.
    let new: Vec<Id> = (2..=4)
        .map(|n| series_meeting(&mut library, n, ManualClock::START + n as i64 * DAY))
        .collect();
    curate_by_hand(&mut library, new[1]);
    curate_by_hand(&mut library, new[0]);
    assert_eq!(
        library.next_backlog_reread().unwrap(),
        None,
        "no backlog yet"
    );
    assert!(!library.needs_backlog_reread(new[0]).unwrap());

    library.set_curator_backlog_ready().unwrap();
    assert_eq!(library.next_backlog_source().unwrap(), Some(meetings[0]));
    assert_eq!(
        library.next_backlog_reread().unwrap(),
        None,
        "not while the backlog runs"
    );
    assert_eq!(
        library
            .setting(setting_key::CURATOR_BACKLOG_REREAD)
            .unwrap(),
        None
    );
    curate_by_hand(&mut library, meetings[0]);
    assert!(library.curator_backlog().unwrap().is_finished());

    // The backlog is over: the meetings read before, the oldest first, one at a time.
    // The one never read is not part of it, nor is the backlog's.
    assert_eq!(library.next_backlog_reread().unwrap(), Some(new[0]));
    assert!(library.needs_backlog_reread(new[0]).unwrap());
    assert!(library.needs_backlog_reread(new[1]).unwrap());
    assert!(!library.needs_backlog_reread(new[2]).unwrap());
    assert!(!library.needs_backlog_reread(meetings[0]).unwrap());
    let job = library.enqueue_job(JobKind::Curate, new[0]).unwrap();
    assert_eq!(
        library.next_backlog_reread().unwrap(),
        None,
        "one at a time"
    );

    // Waiting for a model (or for the budget), its job holds the pass.
    library.claim_job(&[JobKind::Curate]).unwrap().unwrap();
    library
        .pause_job(job.id, Timestamp::MAX, JOB_ERROR_NO_MODEL, "")
        .unwrap();
    assert_eq!(library.next_backlog_reread().unwrap(), None);
    // Given up on, it does not.
    library.cancel_job(job.id).unwrap();
    assert_eq!(library.next_backlog_reread().unwrap(), Some(new[1]));

    // Read again, a meeting leaves the pass, which then ends.
    let mark = library
        .setting(setting_key::CURATOR_BACKLOG_REREAD)
        .unwrap()
        .expect("the pass is recorded");
    curate_by_hand(&mut library, new[1]);
    assert!(!library.needs_backlog_reread(new[1]).unwrap());
    assert_eq!(library.next_backlog_reread().unwrap(), None);
    assert_eq!(
        library
            .setting(setting_key::CURATOR_BACKLOG_REREAD)
            .unwrap(),
        Some(mark),
        "recorded once"
    );
    // What is read from now on is read the usual way.
    curate_by_hand(&mut library, new[2]);
    assert_eq!(library.next_backlog_reread().unwrap(), None);
    assert!(!library.needs_backlog_reread(new[2]).unwrap());
}

/// Starts a curation of `source` and ends it as the job does when the source goes to the
/// trash while the model reads it: the run failed, the job done. The source stays live,
/// as one restored by 0.2.0 is.
fn cut_short(library: &mut Library, source: Id) -> Job {
    let job = library.enqueue_job(JobKind::Curate, source).unwrap();
    let claimed = library.claim_job(&[JobKind::Curate]).unwrap().unwrap();
    assert_eq!(claimed.id, job.id);
    let version = library.current_version(source).unwrap().unwrap().id;
    let run = library
        .start_curation(version, Some(job.id), MODEL, "test")
        .unwrap();
    library
        .finish_curation(run.id, CurationState::Failed)
        .unwrap();
    library.finish_job(job.id).unwrap()
}

/// [`cut_short`], with the source left in the trash.
fn cut_short_by_the_trash(library: &mut Library, source: Id) -> Job {
    let job = cut_short(library, source);
    library.trash(source).unwrap();
    job
}

/// Ends the queued `curate` job of `source` as one that reads nothing does (a note still
/// being written, a meeting without words): done, with no curation.
fn read_nothing(library: &mut Library, source: Id) -> Job {
    let claimed = library.claim_job(&[JobKind::Curate]).unwrap().unwrap();
    assert_eq!(claimed.target_id, Some(source));
    library.finish_job(claimed.id).unwrap()
}

/// The `curate` jobs of `source` waiting in the queue.
fn curations_queued(library: &Library, source: Id) -> Vec<Id> {
    library
        .jobs_for(source)
        .unwrap()
        .into_iter()
        .filter(|j| j.kind == JobKind::Curate && j.state == JobState::Queued)
        .map(|j| j.id)
        .collect()
}

/// Trashes `source` and takes it out of the trash again.
fn trash_and_restore(library: &mut Library, source: Id) {
    library.trash(source).unwrap();
    library.restore(source).unwrap();
}

/// X-01 of #154: what restoring a source queues for the curator.
#[test]
fn a_source_whose_read_the_trash_cut_short_is_read_again_once_restored() {
    let server = MockServer::start();
    let (setup, meetings) = Setup::phase_1(&server, |library| record_series(library, 1));
    let mut library = setup.lib();
    let new: Vec<Id> = (2..=5)
        .map(|n| series_meeting(&mut library, n, ManualClock::START + n as i64 * DAY))
        .collect();

    // A backlog source waits for the backlog, which has not started yet.
    trash_and_restore(&mut library, meetings[0]);
    assert!(curations_queued(&library, meetings[0]).is_empty());
    // A meeting never read (its summary is still to come) waits for its summary.
    trash_and_restore(&mut library, new[0]);
    assert!(curations_queued(&library, new[0]).is_empty());
    // Read to the end: nothing to read again.
    curate_by_hand(&mut library, new[1]);
    trash_and_restore(&mut library, new[1]);
    assert!(curations_queued(&library, new[1]).is_empty());
    // Failed for good: the user retries it where it is listed.
    let job = library.enqueue_job(JobKind::Curate, new[2]).unwrap();
    library.claim_job(&[JobKind::Curate]).unwrap().unwrap();
    library.fail_job(job.id, "bad_reply", "", false).unwrap();
    trash_and_restore(&mut library, new[2]);
    assert!(curations_queued(&library, new[2]).is_empty());

    // Cut short by the trash: restoring it queues it again, once.
    cut_short_by_the_trash(&mut library, new[3]);
    library.restore(new[3]).unwrap();
    let queued = curations_queued(&library, new[3]);
    assert_eq!(queued.len(), 1);
    trash_and_restore(&mut library, new[3]);
    library.restore(new[3]).unwrap();
    assert_eq!(curations_queued(&library, new[3]), queued);
    // Read to the end this time, it is done.
    curate_by_hand(&mut library, new[3]);
    trash_and_restore(&mut library, new[3]);
    assert!(curations_queued(&library, new[3]).is_empty());
}

/// X-01 of #154, in the pass after the backlog: a source read again only in part is read
/// again once restored.
#[test]
fn a_read_again_cut_short_by_the_trash_is_done_again_once_restored() {
    let server = MockServer::start();
    let (setup, meetings) = Setup::phase_1(&server, |library| record_series(library, 1));
    let mut library = setup.lib();
    let new: Vec<Id> = (2..=3)
        .map(|n| series_meeting(&mut library, n, ManualClock::START + n as i64 * DAY))
        .collect();
    curate_by_hand(&mut library, new[0]);
    curate_by_hand(&mut library, new[1]);
    library.set_curator_backlog_ready().unwrap();
    curate_by_hand(&mut library, meetings[0]);
    assert_eq!(library.next_backlog_reread().unwrap(), Some(new[0]));

    cut_short_by_the_trash(&mut library, new[0]);
    library.restore(new[0]).unwrap();
    assert_eq!(curations_queued(&library, new[0]).len(), 1);
    assert!(library.needs_backlog_reread(new[0]).unwrap());
    // Its job holds the pass, which then goes on.
    assert_eq!(library.next_backlog_reread().unwrap(), None);
    curate_by_hand(&mut library, new[0]);
    assert!(!library.needs_backlog_reread(new[0]).unwrap());
    assert_eq!(library.next_backlog_reread().unwrap(), Some(new[1]));
}

/// X-09 (a) of #154: the pass goes on when the backlog sources leave the library.
#[test]
fn the_pass_after_the_backlog_goes_on_when_the_old_sources_are_trashed_or_deleted() {
    let server = MockServer::start();
    let (setup, meetings) = Setup::phase_1(&server, |library| record_series(library, 1));
    let mut library = setup.lib();
    let new: Vec<Id> = (2..=4)
        .map(|n| series_meeting(&mut library, n, ManualClock::START + n as i64 * DAY))
        .collect();
    for source in &new {
        curate_by_hand(&mut library, *source);
    }
    library.set_curator_backlog_ready().unwrap();
    curate_by_hand(&mut library, meetings[0]);
    assert_eq!(library.next_backlog_reread().unwrap(), Some(new[0]));
    curate_by_hand(&mut library, new[0]);

    // The only backlog source goes to the trash: the backlog is empty.
    library.trash(meetings[0]).unwrap();
    assert_eq!(library.curator_backlog().unwrap().total, 0);
    assert_eq!(library.next_backlog_reread().unwrap(), Some(new[1]));
    curate_by_hand(&mut library, new[1]);
    // And for good.
    library.delete_for_good(meetings[0]).unwrap();
    assert_eq!(library.next_backlog_reread().unwrap(), Some(new[2]));
    curate_by_hand(&mut library, new[2]);
    assert_eq!(library.next_backlog_reread().unwrap(), None);
}

/// X-09 (b) of #154, a documented limit ([`Library::next_backlog_reread`]): a backlog
/// source restored after the pass started is read, but nothing is read again for it.
#[test]
fn a_backlog_source_restored_after_the_pass_is_read_but_nothing_is_read_again_for_it() {
    let server = MockServer::start();
    let (setup, meetings) = Setup::phase_1(&server, |library| record_series(library, 2));
    let mut library = setup.lib();
    let today = series_meeting(&mut library, 3, ManualClock::START + 3 * DAY);
    curate_by_hand(&mut library, today);
    // Meeting 2 goes to the trash before the backlog reads it.
    library.trash(meetings[1]).unwrap();
    library.set_curator_backlog_ready().unwrap();
    curate_by_hand(&mut library, meetings[0]);
    assert_eq!(library.next_backlog_reread().unwrap(), Some(today));
    curate_by_hand(&mut library, today);
    assert_eq!(library.next_backlog_reread().unwrap(), None);

    // Restored, it is read like the rest of the backlog.
    library.restore(meetings[1]).unwrap();
    assert!(!library.curator_backlog().unwrap().is_finished());
    assert_eq!(library.next_backlog_source().unwrap(), Some(meetings[1]));
    curate_by_hand(&mut library, meetings[1]);
    assert!(library.curator_backlog().unwrap().is_finished());
    // Today's meeting, read before it, is not read again.
    assert!(!library.needs_backlog_reread(today).unwrap());
    assert_eq!(library.next_backlog_reread().unwrap(), None);
}

/// #154: a source that 0.2.0 restored after the trash cut its read short (no job was
/// queued then) is queued again when the queue is idle: once, oldest first, one at a
/// time. A job that then reads nothing does not queue it again.
#[test]
fn a_source_restored_by_0_2_0_after_a_cut_short_read_is_queued_once_when_idle() {
    let server = MockServer::start();
    let (setup, _) = Setup::phase_1(&server, |_| Vec::new());
    let curate = Curate::new(setup.secrets.clone(), config());
    let mut library = setup.lib();
    let new: Vec<Id> = (1..=5)
        .map(|n| series_meeting(&mut library, n, ManualClock::START + n as i64 * DAY))
        .collect();
    let idle = |library: &mut Library| curate.when_idle(library).unwrap();

    // Still in the trash: it waits to be restored.
    cut_short_by_the_trash(&mut library, new[4]);
    // Read to the end, or a job that read nothing: nothing to read again.
    curate_by_hand(&mut library, new[3]);
    library.enqueue_job(JobKind::Curate, new[2]).unwrap();
    read_nothing(&mut library, new[2]);
    assert_eq!(idle(&mut library), None);

    // Two cut short and restored, with no job queued: the oldest first.
    cut_short(&mut library, new[1]);
    cut_short(&mut library, new[0]);
    assert_eq!(idle(&mut library), Some(new[0]));
    library.enqueue_job(JobKind::Curate, new[0]).unwrap();
    assert_eq!(idle(&mut library), None, "one at a time");
    // Its job reads nothing this time: it is not queued again, the next one is.
    read_nothing(&mut library, new[0]);
    assert_eq!(idle(&mut library), Some(new[1]));
    curate_by_hand(&mut library, new[1]);
    assert_eq!(idle(&mut library), None);
    let jobs = |library: &Library, source: Id| library.jobs_for(source).unwrap().len();
    assert_eq!(jobs(&library, new[0]), 2);
    assert_eq!(jobs(&library, new[1]), 2);
    assert_eq!(jobs(&library, new[2]), 1);
    assert_eq!(jobs(&library, new[4]), 1);
}

/// #154, end to end: the runner reads such a source again when it is idle.
#[test]
fn the_runner_reads_again_a_source_restored_by_0_2_0_after_a_cut_short_read() {
    let server = MockServer::start_with(series);
    let (setup, _) = Setup::phase_1(&server, |_| Vec::new());
    let meeting = {
        let mut library = setup.lib();
        let meeting = series_meeting(&mut library, 1, ManualClock::START + DAY);
        cut_short(&mut library, meeting);
        meeting
    };
    let (runner, events) = setup.start();
    assert_eq!(events.curations_done(1), vec![meeting]);
    runner.stop();

    let library = setup.lib();
    let (action, _) = report_action(&library, 1);
    assert_eq!(action.item.state, ItemState::Open);
    let states: Vec<CurationState> = library
        .curations(version(&library, meeting))
        .unwrap()
        .iter()
        .map(|r| r.state)
        .collect();
    assert_eq!(states, vec![CurationState::Failed, CurationState::Done]);
}

#[test]
fn unreadable_reread_marker_does_not_start_another_pass() {
    let server = MockServer::start();
    let (setup, meetings) = Setup::phase_1(&server, |library| record_series(library, 1));
    let mut library = setup.lib();
    let recent = series_meeting(&mut library, 2, ManualClock::START + 2 * DAY);
    curate_by_hand(&mut library, recent);
    library.set_curator_backlog_ready().unwrap();
    curate_by_hand(&mut library, meetings[0]);
    library
        .set_setting(
            setting_key::CURATOR_BACKLOG_REREAD,
            "private-corrupt-marker",
        )
        .unwrap();
    // Unreadable means done, before and after the pass looks at it (CU-20).
    assert!(!library.needs_backlog_reread(recent).unwrap());
    assert_eq!(library.next_backlog_reread().unwrap(), None);
    assert!(!library.needs_backlog_reread(recent).unwrap());
    assert_eq!(
        library
            .setting(setting_key::CURATOR_BACKLOG_REREAD)
            .unwrap()
            .as_deref(),
        Some(Id::nil().to_string().as_str())
    );
}

/// The `curate` job of `source` once it has run and stops running: done, failed, or back
/// in the queue.
#[track_caller]
fn curation_settles(events: &Events, source: Id) -> Job {
    wait_until_running(events, source);
    events
        .wait_for(|e| {
            e.job.kind == JobKind::Curate
                && e.job.target_id == Some(source)
                && e.progress.is_none()
                && e.job.state != JobState::Running
        })
        .job
}

/// Where a source of the series comes from.
#[derive(Debug, Clone, Copy)]
enum Kind {
    Meeting,
    Note,
}

/// Meeting or note `n` of the series, recorded after the upgrade. A note is left alone
/// long enough for the curator to read it.
fn series_source(setup: &Setup, kind: Kind, n: usize) -> Id {
    let id = {
        let mut library = setup.lib();
        match kind {
            Kind::Meeting => series_meeting(&mut library, n, ManualClock::START + n as i64 * DAY),
            Kind::Note => {
                let body = format!(
                    "Sono Paola Neri, per Orsa preparo io il rapporto {} entro venerdì.",
                    report(n)
                );
                library.create_note("Rapporti", &body).unwrap().id
            }
        }
    };
    setup.clock.advance(NOTE_VERSION_PAUSE_MS + MINUTE);
    id
}

/// The `curate` jobs of `source` queued or running.
fn curations_active(library: &Library, source: Id) -> Vec<Id> {
    library
        .jobs_for(source)
        .unwrap()
        .into_iter()
        .filter(|j| j.kind == JobKind::Curate && j.is_active())
        .map(|j| j.id)
        .collect()
}

/// The states of the curations of the current version of `source`.
fn curation_states(library: &Library, source: Id) -> Vec<CurationState> {
    library
        .curations(version(library, source))
        .unwrap()
        .iter()
        .map(|r| r.state)
        .collect()
}

/// #171: a source trashed after the runner claimed its `curate` job, before the job read
/// anything, is read once it is restored, exactly once: the job waits with the source in
/// the trash, as one still in the queue does. Nothing is asked of the provider while it
/// is there. A meeting and a note; in a library upgraded from 0.1.0 with no backlog (no
/// pass after it), and in one whose curator knowledge was cleared (the pass recorded as
/// done, with the nil id).
#[test]
fn a_source_trashed_once_its_job_is_claimed_is_read_once_restored() {
    for kind in [Kind::Meeting, Kind::Note] {
        for cleared in [false, true] {
            let case = format!("{kind:?}, cleared: {cleared}");
            let server = MockServer::start_with(series);
            let (setup, _) = Setup::phase_1(&server, |_| Vec::new());
            if cleared {
                let mut library = setup.lib();
                library.clear_curator_knowledge().unwrap();
                add_orsa(&mut library);
                drop(library);
                setup.clock.advance(MINUTE);
            }
            let source = series_source(&setup, kind, 1);
            let (runner, events) = setup.start_trashing_when_claimed(source);
            runner.enqueue(JobKind::Curate, source).unwrap();
            let job = curation_settles(&events, source);
            assert_eq!(job.state, JobState::Queued, "{case}");
            assert_eq!(
                job.error_code.as_deref(),
                Some(JOB_ERROR_SOURCE_IN_TRASH),
                "{case}"
            );
            assert!(server.requests().is_empty(), "{case}");
            {
                let mut library = setup.lib();
                assert!(
                    library.source(source).unwrap().deleted_at.is_some(),
                    "{case}"
                );
                assert!(curation_states(&library, source).is_empty(), "{case}");
                library.restore(source).unwrap();
                assert_eq!(
                    curations_active(&library, source),
                    vec![job.id],
                    "{case}: {:#?}",
                    library.jobs_for(source).unwrap()
                );
                // Restored twice: still that one job.
                trash_and_restore(&mut library, source);
                assert_eq!(curations_active(&library, source), vec![job.id], "{case}");
            }
            runner.notify();
            assert_eq!(events.curations_done(1), vec![source], "{case}");
            runner.stop();

            assert_eq!(extraction_order(&server), vec![1], "{case}");
            let mut library = setup.lib();
            assert_eq!(
                curation_states(&library, source),
                vec![CurationState::Done],
                "{case}"
            );
            assert!(curations_active(&library, source).is_empty(), "{case}");
            assert_eq!(library.next_cut_short_source().unwrap(), None, "{case}");
            assert_eq!(library.next_backlog_reread().unwrap(), None, "{case}");
            // Read to the end: trashed and restored again, it is not read again.
            trash_and_restore(&mut library, source);
            assert!(curations_active(&library, source).is_empty(), "{case}");
        }
    }
}

/// #171, in the pass after the backlog (#117): a source trashed once the pass claimed it
/// is read again once restored, once.
#[test]
fn a_source_trashed_once_the_pass_after_the_backlog_claimed_it_is_read_again_once_restored() {
    let server = MockServer::start_with(series);
    let (setup, meetings) = Setup::phase_1(&server, |library| record_series(library, 1));
    let new = {
        let mut library = setup.lib();
        let new = series_meeting(&mut library, 2, ManualClock::START + 2 * DAY);
        curate_by_hand(&mut library, new);
        library.set_curator_backlog_ready().unwrap();
        curate_by_hand(&mut library, meetings[0]);
        new
    };
    // The runner starts the pass when idle, and claims `new`.
    let (runner, events) = setup.start_trashing_when_claimed(new);
    let job = curation_settles(&events, new);
    assert!(server.requests().is_empty());
    {
        let mut library = setup.lib();
        assert!(library.source(new).unwrap().deleted_at.is_some());
        library.restore(new).unwrap();
        assert_eq!(
            curations_active(&library, new),
            vec![job.id],
            "{:#?}",
            library.jobs_for(new).unwrap()
        );
    }
    runner.notify();
    assert_eq!(events.curations_done(1), vec![new]);
    runner.stop();

    assert_eq!(extraction_order(&server), vec![2]);
    let mut library = setup.lib();
    assert_eq!(
        curation_states(&library, new),
        vec![CurationState::Done, CurationState::Done]
    );
    assert!(!library.needs_backlog_reread(new).unwrap());
    assert_eq!(library.next_backlog_reread().unwrap(), None);
    assert_eq!(library.next_cut_short_source().unwrap(), None);
}

/// #171 with #153: a source trashed once its job is claimed, then the curator's knowledge
/// cleared, then the source restored, is read once, by the backlog the clear made.
#[test]
fn a_source_trashed_once_its_job_is_claimed_is_read_once_restored_after_a_clear() {
    let server = MockServer::start_with(series);
    let (setup, _) = Setup::phase_1(&server, |_| Vec::new());
    let source = series_source(&setup, Kind::Meeting, 1);
    let (runner, events) = setup.start_trashing_when_claimed(source);
    runner.enqueue(JobKind::Curate, source).unwrap();
    curation_settles(&events, source);
    {
        let mut library = setup.lib();
        assert_eq!(library.clear_curator_knowledge().unwrap(), 0);
        add_orsa(&mut library);
        library.restore(source).unwrap();
    }
    runner.notify();
    assert_eq!(events.curations_done(1), vec![source]);
    runner.stop();

    assert_eq!(extraction_order(&server), vec![1]);
    let mut library = setup.lib();
    assert_eq!(curation_states(&library, source), vec![CurationState::Done]);
    assert!(library.curator_backlog().unwrap().is_finished());
    assert!(curations_active(&library, source).is_empty());
    assert_eq!(library.next_backlog_source().unwrap(), None);
    assert_eq!(library.next_cut_short_source().unwrap(), None);
    assert_eq!(library.next_backlog_reread().unwrap(), None);
}

/// #171: what the runner stores for a job whose source went to the trash after the claim
/// (back in the queue, `source_in_trash`), and what restoring the source does with it:
/// the code goes, and the job is the one claimed next. Also when the restore lands before
/// the runner stored that outcome (the handler saw the trash, the user restored the
/// source at once): the job is due on a live source and is claimed. The interface does
/// not list jobs that wait for a source in the trash.
#[test]
fn a_job_waiting_for_its_source_in_the_trash_is_due_again_once_restored() {
    let server = MockServer::start();
    let (setup, _) = Setup::phase_1(&server, |_| Vec::new());
    let mut library = setup.lib();
    for restored_first in [false, true] {
        let source = series_meeting(&mut library, 1, ManualClock::START + DAY);
        let job = library.enqueue_job(JobKind::Curate, source).unwrap();
        assert_eq!(
            library.claim_job(&[JobKind::Curate]).unwrap().unwrap().id,
            job.id
        );
        library.trash(source).unwrap();
        if restored_first {
            library.restore(source).unwrap();
        }
        let now = library.now();
        let waiting = library
            .pause_job(job.id, now, JOB_ERROR_SOURCE_IN_TRASH, "")
            .unwrap();
        assert_eq!(waiting.state, JobState::Queued);
        assert_eq!(waiting.attempts, 0);
        if !restored_first {
            let shown: Vec<Id> = library
                .active_jobs_outside_the_trash()
                .unwrap()
                .iter()
                .map(|j| j.id)
                .collect();
            assert!(!shown.contains(&job.id));
            assert!(
                library
                    .active_jobs()
                    .unwrap()
                    .iter()
                    .any(|j| j.id == job.id)
            );
            assert!(library.claim_job(&[JobKind::Curate]).unwrap().is_none());
            library.restore(source).unwrap();
            let due = library.job(job.id).unwrap();
            assert_eq!(due.error_code, None);
            assert_eq!(due.state, JobState::Queued);
        }
        assert!(
            library
                .active_jobs_outside_the_trash()
                .unwrap()
                .iter()
                .any(|j| j.id == job.id),
            "restored first: {restored_first}"
        );
        assert_eq!(curations_active(&library, source), vec![job.id]);
        let claimed = library.claim_job(&[JobKind::Curate]).unwrap().unwrap();
        assert_eq!(claimed.id, job.id, "restored first: {restored_first}");
        library.finish_job(job.id).unwrap();
    }
}

/// #171: a `curate` job that waits in the queue (due, paused by the budget, waiting for a
/// model, or to retry) waits with its source in the trash, and stays the only one once
/// the source is restored, once or twice: restoring queues nothing more.
#[test]
fn a_curate_job_waiting_in_the_queue_waits_with_its_source_in_the_trash() {
    let server = MockServer::start();
    let (setup, _) = Setup::phase_1(&server, |_| Vec::new());
    let mut library = setup.lib();
    for (n, wait) in ["due", "budget", "model", "retry"].into_iter().enumerate() {
        let source = series_meeting(&mut library, n + 1, ManualClock::START + DAY);
        let job = library.enqueue_job(JobKind::Curate, source).unwrap();
        if wait != "due" {
            let claimed = library.claim_job(&[JobKind::Curate]).unwrap().unwrap();
            assert_eq!(claimed.id, job.id, "{wait}");
            let now = library.now();
            match wait {
                "budget" => {
                    library.pause_job(job.id, next_month(now), JOB_ERROR_BUDGET_EXCEEDED, "")
                }
                "model" => library.pause_job(job.id, JOB_WAITS_FOR_USER, JOB_ERROR_NO_MODEL, ""),
                _ => library.fail_job(job.id, "network", "", true),
            }
            .unwrap();
        }
        let before = library.job(job.id).unwrap();
        assert_eq!(before.state, JobState::Queued, "{wait}");
        // In the trash, it is not claimed.
        library.trash(source).unwrap();
        assert!(
            library
                .claim_job(&[JobKind::Curate])
                .unwrap()
                .is_none_or(|claimed| claimed.target_id != Some(source)),
            "{wait}"
        );
        library.restore(source).unwrap();
        trash_and_restore(&mut library, source);
        assert_eq!(curations_active(&library, source), vec![job.id], "{wait}");
        assert_eq!(library.job(job.id).unwrap(), before, "{wait}");
        if wait == "due" {
            // Out of the way of the next ones.
            library.cancel_job(job.id).unwrap();
        }
    }
}
