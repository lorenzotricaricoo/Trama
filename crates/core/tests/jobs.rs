//! Job queue and runner tests, headless: a real library on disk and the real worker thread.

mod common;

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{DAY, ManualClock, library};
use tempfile::TempDir;
use trama_core::jobs::*;
use trama_core::storage::*;

const PATIENCE: Duration = Duration::from_secs(10);

fn meeting(library: &mut Library) -> Id {
    library.create_meeting("it", ManualClock::START).unwrap().id
}

/// Events from a runner, and a way to wait for one.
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

    /// Waits for an event matching `want`, returning every event seen up to it.
    #[track_caller]
    fn wait_for(&self, want: impl Fn(&JobEvent) -> bool) -> Vec<JobEvent> {
        let deadline = Instant::now() + PATIENCE;
        let mut seen = Vec::new();
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let Ok(event) = self.0.recv_timeout(left) else {
                panic!("event not received; seen: {seen:#?}");
            };
            let done = want(&event);
            seen.push(event);
            if done {
                return seen;
            }
        }
    }
}

fn state_is(id: Id, state: JobState) -> impl Fn(&JobEvent) -> bool {
    move |event| event.job.id == id && event.job.state == state && event.progress.is_none()
}

struct IdleEvents(std::sync::mpsc::Sender<(Timestamp, bool)>);

impl EventSink for IdleEvents {
    fn send(&self, _event: JobEvent) {}

    fn idle_day(&self, library: &SharedLibrary) -> bool {
        let result = match library.try_lock() {
            Ok(library) => (library.now(), true),
            Err(_) => (0, false),
        };
        let _ = self.0.send(result);
        true
    }
}

#[test]
fn idle_day_runs_outside_the_lock_after_wall_time_advances() {
    let (_dir, clock, library) = common::library();
    let library = Arc::new(Mutex::new(library));
    let (tx, rx) = channel();
    let runner = Runner::start(Arc::clone(&library), vec![], Arc::new(IdleEvents(tx)));

    let (first, first_unlocked) = rx.recv_timeout(PATIENCE).unwrap();
    assert_eq!(first, ManualClock::START);
    assert!(
        first_unlocked,
        "the idle callback must run outside the library lock"
    );

    clock.advance(DAY + 1);
    runner.request_sweep();
    let (second, second_unlocked) = rx.recv_timeout(PATIENCE).unwrap();
    assert_eq!(second, ManualClock::START + DAY + 1);
    assert!(
        second_unlocked,
        "the daily callback must run outside the library lock"
    );

    runner.stop();
}

/// Idle maintenance that fails until `works` is set, and says when it ran.
struct FailingIdle {
    ran: std::sync::mpsc::Sender<Timestamp>,
    works: Arc<AtomicBool>,
}

impl EventSink for FailingIdle {
    fn send(&self, _event: JobEvent) {}

    fn idle_day(&self, library: &SharedLibrary) -> bool {
        // Whether it works is decided before saying it ran: a test that sets `works` once
        // it hears of a run changes the next run, never this one. Read after the send, a
        // test that set it at once could turn this failed run into a success, and the
        // next run would then be a day away instead of an hour.
        let works = self.works.load(Ordering::SeqCst);
        let _ = self.ran.send(lock(library).now());
        works
    }
}

/// A purge that keeps failing is tried again after 30 seconds, then once an hour (and
/// logged as often), and once a day again when it works.
#[test]
fn failing_idle_maintenance_backs_off_to_an_hour() {
    const HOUR: i64 = 60 * 60 * 1000;
    let (_dir, clock, library) = common::library();
    let library = Arc::new(Mutex::new(library));
    let (ran, runs) = channel();
    let works = Arc::new(AtomicBool::new(false));
    let events = FailingIdle {
        ran,
        works: Arc::clone(&works),
    };
    let runner = Runner::start(Arc::clone(&library), vec![], Arc::new(events));
    let nothing_more = |runs: &Receiver<Timestamp>| {
        assert!(runs.recv_timeout(Duration::from_millis(300)).is_err());
    };
    let advance = |by: i64| {
        clock.advance(by);
        runner.request_sweep();
    };

    assert_eq!(runs.recv_timeout(PATIENCE).unwrap(), ManualClock::START);
    advance(IDLE_DAY_RETRY_MS);
    assert_eq!(
        runs.recv_timeout(PATIENCE).unwrap(),
        ManualClock::START + IDLE_DAY_RETRY_MS
    );
    // Failed twice: not again 30 seconds later, but an hour later.
    advance(IDLE_DAY_RETRY_MS);
    nothing_more(&runs);
    advance(HOUR - IDLE_DAY_RETRY_MS);
    assert_eq!(
        runs.recv_timeout(PATIENCE).unwrap(),
        ManualClock::START + IDLE_DAY_RETRY_MS + HOUR
    );
    assert_eq!(IDLE_DAY_BACKOFF_MS, HOUR);

    // It works: the next one is a day later, not an hour.
    works.store(true, Ordering::SeqCst);
    advance(HOUR);
    assert_eq!(
        runs.recv_timeout(PATIENCE).unwrap(),
        ManualClock::START + IDLE_DAY_RETRY_MS + 2 * HOUR
    );
    advance(HOUR);
    nothing_more(&runs);
    advance(DAY);
    assert!(runs.recv_timeout(PATIENCE).is_ok());

    runner.stop();
}

/// A clock set back by more than a day would put the next purge further away than a
/// day: it runs at once instead, then a day later as usual.
#[test]
fn idle_maintenance_runs_at_once_when_the_clock_is_set_back() {
    let (_dir, clock, library) = common::library();
    let library = Arc::new(Mutex::new(library));
    let (ran, runs) = channel();
    let events = FailingIdle {
        ran,
        works: Arc::new(AtomicBool::new(true)),
    };
    let runner = Runner::start(Arc::clone(&library), vec![], Arc::new(events));
    assert_eq!(runs.recv_timeout(PATIENCE).unwrap(), ManualClock::START);

    // Half a day on, then set back a quarter: the next one is still less than a day away.
    clock.advance(DAY / 2);
    runner.request_sweep();
    assert!(runs.recv_timeout(Duration::from_millis(300)).is_err());
    clock.advance(-DAY / 4);
    runner.request_sweep();
    assert!(runs.recv_timeout(Duration::from_millis(300)).is_err());

    // Set back further: it would be more than a day away, so it runs now.
    clock.advance(-DAY / 2);
    runner.request_sweep();
    let back = ManualClock::START - DAY / 4;
    assert_eq!(runs.recv_timeout(PATIENCE).unwrap(), back);
    clock.advance(DAY - 1);
    runner.request_sweep();
    assert!(runs.recv_timeout(Duration::from_millis(300)).is_err());
    clock.advance(1);
    runner.request_sweep();
    assert_eq!(runs.recv_timeout(PATIENCE).unwrap(), back + DAY);

    runner.stop();
}

/// Simulates a transcription: ten steps, reporting progress, stopping when asked. Steps
/// after `pause_at` wait until `gate` opens, so a test can stop the core mid-way.
struct Steps {
    gate: Arc<AtomicBool>,
    pause_at: u32,
    runs: Arc<AtomicU32>,
}

impl JobHandler for Steps {
    fn kind(&self) -> JobKind {
        JobKind::Transcribe
    }

    fn run(&self, _job: &Job, ctx: &JobContext) -> Result<(), JobError> {
        self.runs.fetch_add(1, Ordering::SeqCst);
        for step in 1..=10 {
            while step > self.pause_at && !self.gate.load(Ordering::SeqCst) {
                if ctx.should_stop() {
                    return Err(JobError::stopped());
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            ctx.progress(step as f32 / 10.0);
        }
        Ok(())
    }
}

/// Fails with the given error the first `failures` times, then succeeds.
struct Flaky {
    failures: u32,
    error: JobError,
    runs: Arc<AtomicU32>,
}

impl JobHandler for Flaky {
    fn kind(&self) -> JobKind {
        JobKind::Summarize
    }

    fn run(&self, _job: &Job, _ctx: &JobContext) -> Result<(), JobError> {
        if self.runs.fetch_add(1, Ordering::SeqCst) < self.failures {
            Err(self.error.clone())
        } else {
            Ok(())
        }
    }
}

struct Panics;

impl JobHandler for Panics {
    fn kind(&self) -> JobKind {
        JobKind::Summarize
    }

    fn run(&self, _job: &Job, _ctx: &JobContext) -> Result<(), JobError> {
        panic!("boom")
    }
}

// --- The queue in the library ---

#[test]
fn enqueueing_the_same_job_twice_returns_the_first() {
    let (_dir, _, mut library) = library();
    let target = meeting(&mut library);
    let first = library.enqueue_job(JobKind::Transcribe, target).unwrap();
    let again = library.enqueue_job(JobKind::Transcribe, target).unwrap();
    assert_eq!(first.id, again.id);
    assert_eq!(first.state, JobState::Queued);
    assert_eq!(first.max_attempts, JOB_MAX_ATTEMPTS);
    let other = library.enqueue_job(JobKind::Summarize, target).unwrap();
    assert_ne!(other.id, first.id);
    assert_eq!(library.active_jobs().unwrap().len(), 2);

    let note = library.create_note("N", "").unwrap();
    assert!(matches!(
        library.enqueue_job(JobKind::Transcribe, note.id),
        Err(StorageError::Invalid(_))
    ));
}

#[test]
fn claims_due_jobs_in_order_and_only_known_kinds() {
    let (_dir, clock, mut library) = library();
    let a = meeting(&mut library);
    let b = meeting(&mut library);
    let first = library.enqueue_job(JobKind::Transcribe, a).unwrap();
    clock.advance(1);
    let second = library.enqueue_job(JobKind::Transcribe, b).unwrap();
    library.enqueue_job(JobKind::Summarize, a).unwrap();

    assert_eq!(library.claim_job(&[]).unwrap(), None);
    let claimed = library.claim_job(&[JobKind::Transcribe]).unwrap().unwrap();
    assert_eq!(claimed.id, first.id);
    assert_eq!(claimed.state, JobState::Running);
    assert_eq!(claimed.attempts, 1);
    assert_eq!(
        library
            .claim_job(&[JobKind::Transcribe])
            .unwrap()
            .unwrap()
            .id,
        second.id
    );
    assert_eq!(library.claim_job(&[JobKind::Transcribe]).unwrap(), None);
}

#[test]
fn retryable_failures_back_off_then_give_up() {
    let (_dir, clock, mut library) = library();
    let target = meeting(&mut library);
    let job = library.enqueue_job(JobKind::Transcribe, target).unwrap();
    let kinds = [JobKind::Transcribe];

    for attempt in 1..JOB_MAX_ATTEMPTS {
        let claimed = library.claim_job(&kinds).unwrap().unwrap();
        assert_eq!(claimed.attempts, attempt);
        let failed = library.fail_job(job.id, "busy", "detail", true).unwrap();
        assert_eq!(failed.state, JobState::Queued);
        assert_eq!(failed.error_code.as_deref(), Some("busy"));
        assert_eq!(failed.run_after, clock.now() + retry_delay(attempt));
        // Not due yet.
        assert_eq!(library.claim_job(&kinds).unwrap(), None);
        assert_eq!(
            library.next_job_due(&kinds).unwrap(),
            Some(failed.run_after)
        );
        clock.advance(retry_delay(attempt));
    }
    library.claim_job(&kinds).unwrap().unwrap();
    let failed = library.fail_job(job.id, "busy", "detail", true).unwrap();
    assert_eq!(failed.state, JobState::Failed);
    assert_eq!(failed.finished_at, Some(clock.now()));
    assert!(library.active_jobs().unwrap().is_empty());

    // The user retries it: all attempts again.
    let retried = library.retry_job(job.id).unwrap();
    assert_eq!((retried.state, retried.attempts), (JobState::Queued, 0));
}

/// A job that waits for its source in the trash (#171) can be cancelled: the cancel
/// (#222) stores only the job, and restoring the source leaves the job cancelled.
#[test]
fn a_job_waiting_for_its_source_in_the_trash_can_be_cancelled() {
    let (_dir, _, mut library) = library();
    let note = library.create_note("Note", "Some words").unwrap().id;
    let job = library.enqueue_job(JobKind::Curate, note).unwrap();
    library.claim_job(&[JobKind::Curate]).unwrap().unwrap();
    library.trash(note).unwrap();
    let now = library.now();
    let paused = library
        .pause_job(job.id, now, JOB_ERROR_SOURCE_IN_TRASH, "")
        .unwrap();
    assert_eq!(paused.state, JobState::Queued);

    let cancelled = library.cancel_job(job.id).unwrap();
    assert_eq!(cancelled.state, JobState::Cancelled);
    assert!(library.active_jobs_outside_the_trash().unwrap().is_empty());
    library.restore(note).unwrap();
    assert_eq!(library.job(job.id).unwrap().state, JobState::Cancelled);
    assert!(library.active_jobs().unwrap().is_empty());
}

/// #200: a job cancelled while it waited for its source in the trash, or for the
/// budget, and retried once the source is back starts afresh: no code says it still
/// waits. Kept, `source_in_trash` hid it from the interface (`isShown` in `useJobs.ts`)
/// though it was about to run, and the budget's code showed it paused.
#[test]
fn a_retried_job_no_longer_says_why_it_waited() {
    let (_dir, _, mut library) = library();
    let note = library.create_note("Note", "Some words").unwrap().id;
    let job = library.enqueue_job(JobKind::Curate, note).unwrap();
    library.claim_job(&[JobKind::Curate]).unwrap().unwrap();
    library.trash(note).unwrap();
    let now = library.now();
    library
        .pause_job(job.id, now, JOB_ERROR_SOURCE_IN_TRASH, "")
        .unwrap();
    library.cancel_job(job.id).unwrap();
    library.restore(note).unwrap();
    assert_eq!(
        library.job(job.id).unwrap().error_code.as_deref(),
        Some(JOB_ERROR_SOURCE_IN_TRASH)
    );

    let retried = library.retry_job(job.id).unwrap();
    assert_eq!(retried.state, JobState::Queued);
    assert_eq!((retried.error_code, retried.error_detail), (None, None));
    assert_eq!(
        library
            .active_jobs_outside_the_trash()
            .unwrap()
            .iter()
            .map(|job| job.id)
            .collect::<Vec<_>>(),
        vec![job.id]
    );
    assert_eq!(
        library.claim_job(&[JobKind::Curate]).unwrap().map(|j| j.id),
        Some(job.id)
    );

    // Paused by the budget, cancelled, retried: not said to be paused any more.
    let now = library.now();
    library
        .pause_job(job.id, now + 1_000, JOB_ERROR_BUDGET_EXCEEDED, "budget")
        .unwrap();
    library.cancel_job(job.id).unwrap();
    let retried = library.retry_job(job.id).unwrap();
    assert_eq!((retried.error_code, retried.error_detail), (None, None));
}

#[test]
fn a_job_retried_on_a_source_in_the_trash_waits_for_it() {
    let (_dir, _, mut library) = library();
    let note = library.create_note("Note", "Some words").unwrap().id;
    let job = library.enqueue_job(JobKind::Curate, note).unwrap();
    library.cancel_job(job.id).unwrap();
    library.trash(note).unwrap();

    // It waits, and says so: not shown, not counted, not claimed (#200).
    let retried = library.retry_job(job.id).unwrap();
    assert_eq!(retried.state, JobState::Queued);
    assert_eq!(
        retried.error_code.as_deref(),
        Some(JOB_ERROR_SOURCE_IN_TRASH)
    );
    assert!(library.active_jobs_outside_the_trash().unwrap().is_empty());
    assert_eq!(library.claim_job(&[JobKind::Curate]).unwrap(), None);

    // Restored, it is due.
    library.restore(note).unwrap();
    assert_eq!(library.job(job.id).unwrap().error_code, None);
    assert_eq!(
        library.claim_job(&[JobKind::Curate]).unwrap().map(|j| j.id),
        Some(job.id)
    );
}

#[test]
fn permanent_failures_and_cancellation_stop_at_once() {
    let (_dir, _, mut library) = library();
    let target = meeting(&mut library);
    let job = library.enqueue_job(JobKind::Transcribe, target).unwrap();
    library.claim_job(&[JobKind::Transcribe]).unwrap();
    let failed = library
        .fail_job(job.id, "model_missing", "", false)
        .unwrap();
    assert_eq!(failed.state, JobState::Failed);
    assert_eq!(failed.attempts, 1);

    let other = library.enqueue_job(JobKind::Summarize, target).unwrap();
    let cancelled = library.cancel_job(other.id).unwrap();
    assert_eq!(cancelled.state, JobState::Cancelled);
    assert!(matches!(
        library.cancel_job(other.id),
        Err(StorageError::Invalid(_))
    ));

    // A retry is refused while the same job is queued again.
    library.enqueue_job(JobKind::Summarize, target).unwrap();
    assert!(matches!(
        library.retry_job(other.id),
        Err(StorageError::Invalid(_))
    ));
}

#[test]
fn released_jobs_keep_their_attempts() {
    let (_dir, _, mut library) = library();
    let target = meeting(&mut library);
    let job = library.enqueue_job(JobKind::Transcribe, target).unwrap();
    library.claim_job(&[JobKind::Transcribe]).unwrap();
    let released = library.release_job(job.id).unwrap();
    assert_eq!((released.state, released.attempts), (JobState::Queued, 0));
}

#[test]
fn jobs_wait_while_their_source_is_in_the_trash_and_go_with_it() {
    let (_dir, clock, mut library) = library();
    let target = meeting(&mut library);
    library.enqueue_job(JobKind::Transcribe, target).unwrap();
    // Recording meetings can't be trashed; this one is done.
    library
        .set_meeting_status(target, MeetingStatus::Failed, None)
        .unwrap();
    library.trash(target).unwrap();
    assert_eq!(library.claim_job(&[JobKind::Transcribe]).unwrap(), None);
    assert_eq!(library.next_job_due(&[JobKind::Transcribe]).unwrap(), None);
    assert!(matches!(
        library.enqueue_job(JobKind::Summarize, target),
        Err(StorageError::NotFound { .. })
    ));

    library.restore(target).unwrap();
    assert!(library.claim_job(&[JobKind::Transcribe]).unwrap().is_some());

    library.trash(target).unwrap();
    clock.advance(31 * DAY);
    library.purge_trash(clock.now()).unwrap();
    assert!(library.active_jobs().unwrap().is_empty());
}

// --- Recovery after a crash ---

#[test]
fn a_crash_leaves_nothing_stuck() {
    let dir = TempDir::new().unwrap();
    let clock = ManualClock::new();
    let (interrupted, recording, last_try) = {
        let mut library = Library::open_with_clock(dir.path(), Box::new(clock.clone())).unwrap();
        assert!(library.recovery().is_empty());
        let target = meeting(&mut library);
        library
            .set_meeting_status(target, MeetingStatus::Processing, None)
            .unwrap();
        let interrupted = library.enqueue_job(JobKind::Transcribe, target).unwrap();
        library.claim_job(&[JobKind::Transcribe]).unwrap();

        let last_try = library.enqueue_job(JobKind::Summarize, target).unwrap();
        for attempt in 1..JOB_MAX_ATTEMPTS {
            library.claim_job(&[JobKind::Summarize]).unwrap().unwrap();
            library.fail_job(last_try.id, "busy", "", true).unwrap();
            clock.advance(retry_delay(attempt));
        }
        library.claim_job(&[JobKind::Summarize]).unwrap().unwrap();

        let recording = meeting(&mut library);
        // The process dies here: two jobs running, a meeting recording.
        (interrupted.id, recording, last_try.id)
    };

    let library = Library::open(dir.path()).unwrap();
    let recovery = library.recovery();
    assert_eq!(recovery.requeued_jobs, [interrupted]);
    assert_eq!(recovery.failed_jobs, [last_try]);
    assert!(recovery.interrupted_recordings.contains(&recording));

    assert_eq!(library.job(interrupted).unwrap().state, JobState::Queued);
    let gave_up = library.job(last_try).unwrap();
    assert_eq!(gave_up.state, JobState::Failed);
    assert_eq!(gave_up.error_code.as_deref(), Some(JOB_ERROR_INTERRUPTED));
    let meeting = library.meeting(recording).unwrap();
    assert_eq!(meeting.status, MeetingStatus::Failed);
    assert_eq!(
        meeting.error_code.as_deref(),
        Some(meeting_error::RECORDING_INTERRUPTED)
    );
    drop(library);

    assert!(Library::open(dir.path()).unwrap().recovery().is_empty());
}

#[test]
fn recovery_queues_the_transcription_missing_after_stop_only_once() {
    // #199, B21: a shell before the fix wrote `processing`, then queued the job; a crash
    // between the two left the meeting waiting for a job that never comes.
    let (dir, _, mut library) = library();
    let id = meeting(&mut library);
    library
        .set_meeting_status(id, MeetingStatus::Processing, Some(5_000))
        .unwrap();
    // Not repaired: a meeting already transcribed once, now processing again, and one
    // whose audio is gone.
    let transcribed = meeting(&mut library);
    library
        .set_meeting_status(transcribed, MeetingStatus::Processing, Some(5_000))
        .unwrap();
    let job = library
        .enqueue_job(JobKind::Transcribe, transcribed)
        .unwrap();
    library.claim_job(&[JobKind::Transcribe]).unwrap();
    library.finish_job(job.id).unwrap();
    let gone = meeting(&mut library);
    library
        .set_meeting_status(gone, MeetingStatus::Processing, Some(5_000))
        .unwrap();
    library.mark_audio_deleted(gone).unwrap();
    drop(library);

    let library = Library::open(dir.path()).unwrap();
    let jobs = library.active_jobs().unwrap();
    assert_eq!(jobs.len(), 1, "a stopped recording must reach the runner");
    assert_eq!(
        (jobs[0].kind, jobs[0].target_id, jobs[0].state),
        (JobKind::Transcribe, Some(id), JobState::Queued)
    );
    assert_eq!(library.recovery().missing_transcriptions, [jobs[0].id]);
    assert!(!library.recovery().is_empty());
    drop(library);
    let library = Library::open(dir.path()).unwrap();
    assert_eq!(library.active_jobs().unwrap(), jobs);
    assert!(library.recovery().is_empty());
}

#[test]
fn a_transcription_cut_short_on_its_last_attempt_fails_its_meeting() {
    // The same stuck meeting, the other way: its job ran out of attempts while the app
    // stopped, so its handler never recorded the failure.
    let dir = TempDir::new().unwrap();
    let clock = ManualClock::new();
    let (id, job) = {
        let mut library = Library::open_with_clock(dir.path(), Box::new(clock.clone())).unwrap();
        let id = meeting(&mut library);
        library
            .set_meeting_status(id, MeetingStatus::Processing, Some(5_000))
            .unwrap();
        let job = library.enqueue_job(JobKind::Transcribe, id).unwrap();
        for attempt in 1..JOB_MAX_ATTEMPTS {
            library.claim_job(&[JobKind::Transcribe]).unwrap().unwrap();
            library.fail_job(job.id, "busy", "", true).unwrap();
            clock.advance(retry_delay(attempt));
        }
        library.claim_job(&[JobKind::Transcribe]).unwrap().unwrap();
        (id, job.id)
    };
    let library = Library::open(dir.path()).unwrap();
    assert_eq!(library.recovery().failed_jobs, [job]);
    let meeting = library.meeting(id).unwrap();
    assert_eq!(meeting.status, MeetingStatus::Failed);
    assert_eq!(meeting.error_code.as_deref(), Some(JOB_ERROR_INTERRUPTED));
    // The transcript page offers the retry: the job is there to retry.
    assert_eq!(library.job(job).unwrap().state, JobState::Failed);
    assert!(library.recovery().missing_transcriptions.is_empty());
}

#[test]
fn stopping_a_recording_writes_its_status_and_its_transcription_together() {
    let (_dir, _, library) = library();
    let library = Arc::new(Mutex::new(library));
    let (sink, _events) = Events::sink();
    let runner = Runner::start(Arc::clone(&library), vec![], sink);

    let id = meeting(&mut lock(&library));
    let job = runner.finish_recording(id, 61_000).unwrap();
    assert_eq!(
        (job.kind, job.target_id, job.state),
        (JobKind::Transcribe, Some(id), JobState::Queued)
    );
    let stopped = lock(&library).meeting(id).unwrap();
    assert_eq!(
        (stopped.status, stopped.duration_ms),
        (MeetingStatus::Processing, Some(61_000))
    );

    // When the job cannot be queued (here the audio is gone, which a recording cannot
    // be), the status is not written either: the meeting stays as it was, for the shell
    // to mark failed (`finish` in `src-tauri/src/recording.rs`, tested there).
    let refused = meeting(&mut lock(&library));
    lock(&library).mark_audio_deleted(refused).unwrap();
    assert!(runner.finish_recording(refused, 61_000).is_err());
    let left = lock(&library).meeting(refused).unwrap();
    assert_eq!(
        (left.status, left.duration_ms),
        (MeetingStatus::Recording, None)
    );
    assert_eq!(lock(&library).active_jobs().unwrap(), [job]);
    runner.stop();
}

// --- The runner ---

#[test]
fn jobs_survive_stopping_the_core_mid_way() {
    let dir = TempDir::new().unwrap();
    let runs = Arc::new(AtomicU32::new(0));
    let (targets, jobs) = {
        let library = Arc::new(Mutex::new(Library::open(dir.path()).unwrap()));
        let targets: Vec<Id> = (0..3).map(|_| meeting(&mut lock(&library))).collect();
        let (sink, events) = Events::sink();
        let runner = Runner::start(
            Arc::clone(&library),
            vec![Arc::new(Steps {
                gate: Arc::new(AtomicBool::new(false)),
                pause_at: 5,
                runs: Arc::clone(&runs),
            })],
            sink,
        );
        let jobs: Vec<Job> = targets
            .iter()
            .map(|t| runner.enqueue(JobKind::Transcribe, *t).unwrap())
            .collect();

        // The first job reaches 50%, then waits on the gate: stop the core there.
        let seen = events.wait_for(|e| e.job.id == jobs[0].id && e.progress == Some(0.5));
        let progress: Vec<f32> = seen
            .iter()
            .filter(|e| e.job.id == jobs[0].id)
            .filter_map(|e| e.progress)
            .collect();
        assert_eq!(progress, [0.0, 0.1, 0.2, 0.3, 0.4, 0.5]);
        runner.stop();
        events.wait_for(state_is(jobs[0].id, JobState::Queued));
        drop(runner);
        let library = lock(&library);
        let stopped = library.job(jobs[0].id).unwrap();
        assert_eq!((stopped.state, stopped.attempts), (JobState::Queued, 0));
        (targets, jobs)
    };
    assert_eq!(runs.load(Ordering::SeqCst), 1);

    // Restart: everything completes.
    let library = Arc::new(Mutex::new(Library::open(dir.path()).unwrap()));
    let (sink, events) = Events::sink();
    let runner = Runner::start(
        Arc::clone(&library),
        vec![Arc::new(Steps {
            gate: Arc::new(AtomicBool::new(true)),
            pause_at: 0,
            runs: Arc::clone(&runs),
        })],
        sink,
    );
    let seen = events.wait_for(|e| e.job.id == jobs[2].id && e.job.state == JobState::Done);
    let finished: Vec<Id> = seen
        .iter()
        .filter(|e| e.job.state == JobState::Done)
        .map(|e| e.job.id)
        .collect();
    // The interrupted job keeps its place at the head of the queue.
    assert_eq!(finished, jobs.iter().map(|j| j.id).collect::<Vec<_>>());
    drop(runner);
    let library = lock(&library);
    for (job, target) in jobs.iter().zip(&targets) {
        let done = library.job(job.id).unwrap();
        assert_eq!(
            (done.state, done.attempts, done.target_id),
            (JobState::Done, 1, Some(*target))
        );
    }
    assert_eq!(runs.load(Ordering::SeqCst), 4);
}

#[test]
fn runner_retries_after_the_backoff() {
    let (_dir, clock, mut library) = library();
    let target = meeting(&mut library);
    let library = Arc::new(Mutex::new(library));
    let runs = Arc::new(AtomicU32::new(0));
    let (sink, events) = Events::sink();
    let runner = Runner::start(
        Arc::clone(&library),
        vec![Arc::new(Flaky {
            failures: 1,
            error: JobError::retryable("provider_unavailable", "503"),
            runs: Arc::clone(&runs),
        })],
        sink,
    );
    let job = runner.enqueue(JobKind::Summarize, target).unwrap();
    let seen = events.wait_for(|e| e.job.id == job.id && e.job.error_code.is_some());
    let retry = seen.last().unwrap().job.clone();
    assert_eq!(retry.state, JobState::Queued);
    assert_eq!(retry.error_code.as_deref(), Some("provider_unavailable"));
    assert_eq!(retry.run_after, clock.now() + retry_delay(1));

    clock.advance(retry_delay(1));
    runner.notify();
    events.wait_for(state_is(job.id, JobState::Done));
    assert_eq!(runs.load(Ordering::SeqCst), 2);
    let done = lock(&library).job(job.id).unwrap();
    assert_eq!(done.error_code, None);
}

#[test]
fn errors_are_never_silent() {
    let (_dir, _, mut library) = library();
    let a = meeting(&mut library);
    let library = Arc::new(Mutex::new(library));

    let (sink, events) = Events::sink();
    let runner = Runner::start(
        Arc::clone(&library),
        vec![Arc::new(Flaky {
            failures: u32::MAX,
            error: JobError::permanent("unsupported_language", "xx"),
            runs: Arc::new(AtomicU32::new(0)),
        })],
        sink,
    );
    let job = runner.enqueue(JobKind::Summarize, a).unwrap();
    let failed = events.wait_for(state_is(job.id, JobState::Failed));
    let failed = &failed.last().unwrap().job;
    assert_eq!(failed.error_code.as_deref(), Some("unsupported_language"));
    assert_eq!(failed.error_detail.as_deref(), Some("xx"));
    drop(runner);

    let retried = lock(&library).retry_job(job.id).unwrap();
    let (sink, events) = Events::sink();
    let runner = Runner::start(Arc::clone(&library), vec![Arc::new(Panics)], sink);
    runner.notify();
    let failed = events.wait_for(state_is(retried.id, JobState::Failed));
    let failed = &failed.last().unwrap().job;
    assert_eq!(failed.error_code.as_deref(), Some(error_code::PANICKED));
    assert_eq!(failed.error_detail.as_deref(), Some("boom"));
}

#[test]
fn cancelling_stops_a_running_job() {
    let (_dir, _, mut library) = library();
    let target = meeting(&mut library);
    let library = Arc::new(Mutex::new(library));
    let (sink, events) = Events::sink();
    let runner = Runner::start(
        Arc::clone(&library),
        vec![Arc::new(Steps {
            gate: Arc::new(AtomicBool::new(false)),
            pause_at: 2,
            runs: Arc::new(AtomicU32::new(0)),
        })],
        sink,
    );
    let job = runner.enqueue(JobKind::Transcribe, target).unwrap();
    events.wait_for(|e| e.job.id == job.id && e.progress == Some(0.2));
    assert_eq!(runner.cancel(job.id).unwrap().state, JobState::Cancelled);
    events.wait_for(state_is(job.id, JobState::Cancelled));
    drop(runner);
    assert_eq!(
        lock(&library).job(job.id).unwrap().state,
        JobState::Cancelled
    );
}

#[test]
fn interrupting_stops_a_running_job_and_stores_nothing() {
    let (_dir, _, mut library) = library();
    let targets: Vec<Id> = (0..4).map(|_| meeting(&mut library)).collect();
    let library = Arc::new(Mutex::new(library));
    let (sink, events) = Events::sink();
    let runs = Arc::new(AtomicU32::new(0));
    let gate = Arc::new(AtomicBool::new(false));
    let runner = Runner::start(
        Arc::clone(&library),
        vec![Arc::new(Steps {
            gate: Arc::clone(&gate),
            pause_at: 2,
            runs: Arc::clone(&runs),
        })],
        sink,
    );
    let job = runner.enqueue(JobKind::Transcribe, targets[0]).unwrap();
    events.wait_for(|e| e.job.id == job.id && e.progress == Some(0.2));
    let next = runner.enqueue(JobKind::Transcribe, targets[1]).unwrap();
    // Another job's id does nothing: the first one keeps running, and once its gate
    // opens it is stored as done, which an interrupted job never is.
    runner.interrupt(next.id);
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    gate.store(true, Ordering::SeqCst);
    events.wait_for(state_is(job.id, JobState::Done));
    events.wait_for(state_is(next.id, JobState::Done));
    assert_eq!(runs.load(Ordering::SeqCst), 2);
    gate.store(false, Ordering::SeqCst);
    assert!(runner.wait_idle(PATIENCE));

    let job = runner.enqueue(JobKind::Transcribe, targets[2]).unwrap();
    events.wait_for(|e| e.job.id == job.id && e.progress == Some(0.2));
    let next = runner.enqueue(JobKind::Transcribe, targets[3]).unwrap();

    // For a job whose row is gone (the library started over): its handler stops, the
    // next job runs, and nothing is stored or announced for the interrupted one.
    runner.interrupt(job.id);
    let seen = events.wait_for(|e| e.job.id == next.id && e.progress == Some(0.2));
    assert!(seen.iter().all(|e| e.job.id != job.id), "{seen:#?}");
    assert_eq!(lock(&library).job(job.id).unwrap().state, JobState::Running);
    drop(runner);
}

/// A job queued while the worker is free is said to be queued before it is said to run,
/// even when the thread that queued it is slow to pass its event on: the event is sent
/// before the library is unlocked, so the worker cannot claim the job meanwhile (#225).
/// Sent after the unlock, the interface could be told "queued" last and show a job that
/// already ran, or finished, as waiting.
#[test]
fn a_job_is_said_to_be_queued_before_it_is_said_to_run() {
    let (_dir, _, mut library) = library();
    let target = meeting(&mut library);
    let library = Arc::new(Mutex::new(library));
    let seen = Arc::new((
        Mutex::new(Vec::<JobEvent>::new()),
        std::sync::Condvar::new(),
    ));
    let sink = {
        let seen = Arc::clone(&seen);
        move |event: JobEvent| {
            let (events, changed) = &*seen;
            let mut events = events.lock().unwrap();
            if event.job.state == JobState::Queued && events.is_empty() {
                // The thread that queued the job is slow to pass the event on: whatever
                // the worker sends meanwhile goes first.
                events = changed
                    .wait_timeout_while(events, Duration::from_millis(500), |events| {
                        events.is_empty()
                    })
                    .unwrap()
                    .0;
            }
            events.push(event);
            changed.notify_all();
        }
    };
    let runner = Runner::start(
        Arc::clone(&library),
        vec![Arc::new(Steps {
            gate: Arc::new(AtomicBool::new(true)),
            pause_at: 10,
            runs: Arc::new(AtomicU32::new(0)),
        })],
        Arc::new(sink),
    );
    let job = runner.enqueue(JobKind::Transcribe, target).unwrap();

    let (events, changed) = &*seen;
    let events = changed
        .wait_timeout_while(events.lock().unwrap(), PATIENCE, |events| {
            !events.iter().any(|e| e.job.state == JobState::Done)
        })
        .unwrap()
        .0;
    let states: Vec<_> = events
        .iter()
        .filter(|e| e.job.id == job.id && e.progress.is_none_or(|p| p == 0.0))
        .map(|e| e.job.state)
        .collect();
    assert_eq!(
        states,
        [JobState::Queued, JobState::Running, JobState::Done],
        "{events:#?}"
    );
    drop(events);
    drop(runner);
}

/// A job interrupted after it was claimed but before its handler started is not run at
/// all: a handler that calls a provider makes no call.
#[test]
fn a_job_interrupted_before_it_starts_is_not_run() {
    let (_dir, _, mut library) = library();
    let target = meeting(&mut library);
    let library = Arc::new(Mutex::new(library));
    let runs = Arc::new(AtomicU32::new(0));
    // The runner says the job started, then waits here until the test lets it go.
    let gate = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
    let (started_tx, started) = channel();
    let sink = {
        let gate = Arc::clone(&gate);
        let started_tx = Mutex::new(started_tx);
        move |event: JobEvent| {
            if event.progress == Some(0.0) {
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
        Arc::clone(&library),
        vec![Arc::new(Steps {
            gate: Arc::new(AtomicBool::new(true)),
            pause_at: 10,
            runs: Arc::clone(&runs),
        })],
        Arc::new(sink),
    );
    let job = runner.enqueue(JobKind::Transcribe, target).unwrap();
    assert_eq!(
        started.recv_timeout(Duration::from_secs(10)).unwrap(),
        job.id
    );
    {
        let _library = lock(&library);
        runner.interrupt(job.id);
    }
    let (open, opened) = &*gate;
    *open.lock().unwrap() = true;
    opened.notify_all();

    assert!(runner.wait_idle(PATIENCE));
    assert_eq!(runs.load(Ordering::SeqCst), 0, "the handler ran");
    // Nothing stored for it: still as claimed.
    assert_eq!(lock(&library).job(job.id).unwrap().state, JobState::Running);
    drop(runner);
}

#[test]
fn delete_audio_removes_files_and_keeps_the_transcript() {
    let (dir, _, mut library) = library();
    let target = meeting(&mut library);
    let audio_dir = Library::meeting_audio_dir(target);
    std::fs::create_dir_all(dir.path().join(&audio_dir)).unwrap();
    for role in [Role::Me, Role::Others] {
        let audio_path = audio_dir.join(format!("{}.wav", role.as_str()));
        std::fs::write(dir.path().join(&audio_path), b"RIFF").unwrap();
        library
            .add_track(
                target,
                &NewTrack {
                    role,
                    audio_path,
                    timing_path: None,
                    device: None,
                },
            )
            .unwrap();
    }
    let version = library
        .add_transcription(
            target,
            "engine",
            &[NewSegment {
                role: Role::Me,
                start_ms: 0,
                end_ms: 1,
                text: "resta".into(),
            }],
        )
        .unwrap();
    library
        .set_meeting_status(target, MeetingStatus::Ready, None)
        .unwrap();

    let library = Arc::new(Mutex::new(library));
    let (sink, events) = Events::sink();
    let runner = Runner::start(Arc::clone(&library), vec![Arc::new(DeleteAudio)], sink);
    let job = runner.enqueue(JobKind::DeleteAudio, target).unwrap();
    events.wait_for(state_is(job.id, JobState::Done));
    drop(runner);

    assert!(!dir.path().join(&audio_dir).exists());
    let library = lock(&library);
    assert!(library.meeting(target).unwrap().audio_deleted_at.is_some());
    assert_eq!(library.segments(version.id).unwrap()[0].text, "resta");
}
