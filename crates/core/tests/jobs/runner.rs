//! The runner: handlers run on the worker thread, survive stopping the core, retry, fail and cancel.

use super::*;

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

#[test]
fn jobs_survive_stopping_the_core_mid_way() {
    let dir = TempDir::new().unwrap();
    let runs = Arc::new(AtomicU32::new(0));
    let (targets, jobs) = {
        let library = Arc::new(Mutex::new(Library::open(dir.path()).unwrap()));
        let targets: Vec<Id> = (0..3).map(|_| meeting(&mut lock(&library))).collect();
        let (sink, events) = Events::sink_with(PATIENCE);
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
    let (sink, events) = Events::sink_with(PATIENCE);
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
    let (sink, events) = Events::sink_with(PATIENCE);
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

    let (sink, events) = Events::sink_with(PATIENCE);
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
    let (sink, events) = Events::sink_with(PATIENCE);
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
    let (sink, events) = Events::sink_with(PATIENCE);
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
    let (sink, events) = Events::sink_with(PATIENCE);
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
    let (sink, events) = Events::sink_with(PATIENCE);
    let runner = Runner::start(Arc::clone(&library), vec![Arc::new(DeleteAudio)], sink);
    let job = runner.enqueue(JobKind::DeleteAudio, target).unwrap();
    events.wait_for(state_is(job.id, JobState::Done));
    drop(runner);

    assert!(!dir.path().join(&audio_dir).exists());
    let library = lock(&library);
    assert!(library.meeting(target).unwrap().audio_deleted_at.is_some());
    assert_eq!(library.segments(version.id).unwrap()[0].text, "resta");
}

/// A database where marking a job `done` fails the next `refusals` times, as a database
/// busy for a moment would; a connection of the test's own.
fn refuse_done(dir: &TempDir, refusals: u32) -> rusqlite::Connection {
    let database = rusqlite::Connection::open(dir.path().join(DATABASE_FILE)).unwrap();
    database
        .execute_batch(&format!(
            "CREATE TABLE refusals (n INTEGER NOT NULL);
             INSERT INTO refusals VALUES ({refusals});
             CREATE TRIGGER refuse_done BEFORE UPDATE OF state ON job
             WHEN NEW.state = 'done' AND (SELECT n FROM refusals) > 0
             BEGIN
                 UPDATE refusals SET n = n - 1;
                 SELECT RAISE(FAIL, 'injected failure');
             END;"
        ))
        .unwrap();
    database
}

fn refusals_left(database: &rusqlite::Connection) -> i64 {
    database
        .query_row("SELECT n FROM refusals", [], |row| row.get(0))
        .unwrap()
}

#[test]
fn an_outcome_that_cannot_be_stored_at_once_is_stored_after_a_short_wait() {
    // #380: the job did its work; storing that it is done fails twice, then works.
    let (dir, _, library) = library();
    let database = refuse_done(&dir, 2);
    let library = Arc::new(Mutex::new(library));
    let runs = Arc::new(AtomicU32::new(0));
    let (sink, events) = Events::sink_with(PATIENCE);
    let runner = Runner::start(
        Arc::clone(&library),
        vec![Arc::new(Flaky {
            failures: 0,
            error: JobError::permanent("unused", ""),
            runs: Arc::clone(&runs),
        })],
        sink,
    );
    let target = meeting(&mut lock(&library));
    let job = runner.enqueue(JobKind::Summarize, target).unwrap();
    events.wait_for(state_is(job.id, JobState::Done));
    runner.stop();
    assert_eq!(refusals_left(&database), 0);
    assert_eq!(lock(&library).job(job.id).unwrap().state, JobState::Done);
    // Run once: its outcome was kept while it was stored.
    assert_eq!(runs.load(Ordering::SeqCst), 1);
}

#[test]
fn an_outcome_that_cannot_be_stored_leaves_the_job_to_the_next_start() {
    // Storing keeps failing: after its few tries the runner moves on, the job stays
    // `running` (nothing else claims it), and the next start queues it again.
    let (dir, _, library) = library();
    let database = refuse_done(&dir, 100);
    let library = Arc::new(Mutex::new(library));
    let runs = Arc::new(AtomicU32::new(0));
    let (sink, _events) = Events::sink_with(PATIENCE);
    let runner = Runner::start(
        Arc::clone(&library),
        vec![Arc::new(Flaky {
            failures: 0,
            error: JobError::permanent("unused", ""),
            runs: Arc::clone(&runs),
        })],
        sink,
    );
    let target = meeting(&mut lock(&library));
    let job = runner.enqueue(JobKind::Summarize, target).unwrap();
    assert!(runner.wait_idle(PATIENCE));
    runner.stop();
    // The first try and three more.
    assert_eq!(refusals_left(&database), 96);
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    assert_eq!(lock(&library).job(job.id).unwrap().state, JobState::Running);
    drop(runner);
    drop(library);

    let library = Library::open(dir.path()).unwrap();
    assert_eq!(library.recovery().requeued_jobs, [job.id]);
    assert_eq!(library.job(job.id).unwrap().state, JobState::Queued);
}
