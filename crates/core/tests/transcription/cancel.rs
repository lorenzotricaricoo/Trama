//! Cancelling a transcription: running, as it starts, before its handler reads it, in the queue.

use super::*;

#[test]
fn cancelling_a_running_transcription_marks_the_meeting() {
    let gate = Arc::new(AtomicBool::new(false));
    let (_dir, library, runner, events) = start(FakeLoader {
        error: None,
        gate: Some(Arc::clone(&gate)),
    });
    let id = recorded_meeting(&mut lock(&library), "it");
    let job = runner.enqueue(JobKind::Transcribe, id).unwrap();
    events.wait_for(|e| e.job.state == JobState::Running);
    runner.cancel(job.id).unwrap();
    gate.store(true, Ordering::SeqCst);

    let deadline = Instant::now() + PATIENCE;
    loop {
        let meeting = lock(&library).meeting(id).unwrap();
        if meeting.status == MeetingStatus::Failed {
            assert_eq!(meeting.error_code.as_deref(), Some(error_code::CANCELLED));
            break;
        }
        assert!(Instant::now() < deadline, "the meeting was not marked");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        lock(&library).job(job.id).unwrap().state,
        JobState::Cancelled
    );
    assert!(lock(&library).current_version(id).unwrap().is_none());
    // #200: no partial result, the audio kept for *Try again*, and the meeting no longer
    // busy: it can go to the trash.
    let mut library = lock(&library);
    let audio = library.root().join(Library::meeting_audio_dir(id));
    for track in ["me.wav", "others.wav"] {
        assert!(audio.join(track).is_file(), "{track} was not kept");
    }
    assert_eq!(library.tracks(id).unwrap().len(), 2);
    assert_eq!(library.meeting(id).unwrap().audio_deleted_at, None);
    library.trash(id).unwrap();
    assert!(library.source(id).unwrap().deleted_at.is_some());
}

/// #222: a transcription cancelled as the runner says it started (its progress-0 event)
/// is not run, and its meeting is still marked cancelled. The cancel is made from the
/// event sink, on the worker thread, so it always lands in that window.
#[test]
fn a_transcription_cancelled_as_it_starts_marks_the_meeting() {
    let (_dir, _clock, library) = library();
    let library = Arc::new(Mutex::new(library));
    let id = recorded_meeting(&mut lock(&library), "it");
    let loads = Arc::new(AtomicU64::new(0));
    let runner: Arc<OnceLock<Weak<Runner>>> = Arc::new(OnceLock::new());
    let (cancelled_tx, cancelled) = channel();
    let sink = {
        let runner = Arc::clone(&runner);
        let cancelled_tx = Mutex::new(cancelled_tx);
        move |event: JobEvent| {
            if event.job.state == JobState::Running
                && event.progress == Some(0.0)
                && let Some(runner) = runner.get().and_then(Weak::upgrade)
            {
                runner.cancel(event.job.id).unwrap();
                let _ = cancelled_tx.lock().unwrap().send(event.job.id);
            }
        }
    };
    let started = Arc::new(Runner::start(
        Arc::clone(&library),
        vec![Arc::new(Transcribe::new(CountedLoader(Arc::clone(&loads))))],
        Arc::new(sink),
    ));
    runner.set(Arc::downgrade(&started)).unwrap();
    let job = started.enqueue(JobKind::Transcribe, id).unwrap();
    assert_eq!(cancelled.recv_timeout(PATIENCE), Ok(job.id));
    // Waits for the worker to be done with the job.
    started.stop();

    assert_eq!(loads.load(Ordering::SeqCst), 0, "the model was loaded");
    let library = lock(&library);
    assert_eq!(library.job(job.id).unwrap().state, JobState::Cancelled);
    let meeting = library.meeting(id).unwrap();
    assert_eq!(meeting.status, MeetingStatus::Failed);
    assert_eq!(meeting.error_code.as_deref(), Some(error_code::CANCELLED));
    assert!(library.current_version(id).unwrap().is_none());
}

/// Runs a transcription of a meeting in `language` whose cancel is stored as the runner
/// says it started, without raising the runner's flag: the handler runs, and only the
/// stored state tells it the job was cancelled (a user's cancel commits before its flag
/// is raised). Returns the library, the meeting, the job and the model loads, once the
/// runner stored the job's outcome.
fn cancel_stored_as_it_starts(language: &str) -> (tempfile::TempDir, SharedLibrary, Id, Job, u64) {
    let (dir, _clock, library) = library();
    let library = Arc::new(Mutex::new(library));
    let id = recorded_meeting(&mut lock(&library), language);
    let loads = Arc::new(AtomicU64::new(0));
    let (done_tx, done) = channel();
    let sink = {
        let library = Arc::clone(&library);
        let done_tx = Mutex::new(done_tx);
        move |event: JobEvent| {
            if event.job.state == JobState::Running && event.progress == Some(0.0) {
                lock(&library).cancel_job(event.job.id).unwrap();
            } else if !event.job.is_active() && event.progress.is_none() {
                let _ = done_tx.lock().unwrap().send(event.job.id);
            }
        }
    };
    let runner = Runner::start(
        Arc::clone(&library),
        vec![Arc::new(Transcribe::new(CountedLoader(Arc::clone(&loads))))],
        Arc::new(sink),
    );
    let job = runner.enqueue(JobKind::Transcribe, id).unwrap();
    assert_eq!(done.recv_timeout(PATIENCE), Ok(job.id));
    runner.stop();
    let loads = loads.load(Ordering::SeqCst);
    (dir, library, id, job, loads)
}

/// #222: the handler does not put a meeting whose cancel is already stored back to
/// `processing`, and does not load the model for it.
#[test]
fn a_transcription_cancelled_before_its_handler_reads_it_does_not_run() {
    let (_dir, library, id, job, loads) = cancel_stored_as_it_starts("it");
    assert_eq!(loads, 0, "the model was loaded");
    let library = lock(&library);
    assert_eq!(library.job(job.id).unwrap().state, JobState::Cancelled);
    let meeting = library.meeting(id).unwrap();
    assert_eq!(meeting.status, MeetingStatus::Failed);
    assert_eq!(meeting.error_code.as_deref(), Some(error_code::CANCELLED));
    assert!(library.current_version(id).unwrap().is_none());
}

/// #222: a cancelled transcription that then fails for good on the same attempt keeps
/// its meeting marked cancelled; the job keeps its state.
#[test]
fn a_cancelled_transcription_that_fails_keeps_the_meeting_cancelled() {
    let (_dir, library, id, job, loads) = cancel_stored_as_it_starts("ja");
    assert_eq!(loads, 0, "the model was loaded");
    let library = lock(&library);
    assert_eq!(library.job(job.id).unwrap().state, JobState::Cancelled);
    let meeting = library.meeting(id).unwrap();
    assert_eq!(meeting.status, MeetingStatus::Failed);
    assert_eq!(meeting.error_code.as_deref(), Some(error_code::CANCELLED));
}

/// #222: a transcription cancelled while it waits in the queue marks its meeting as a
/// cancelled one would be; a meeting not waiting for it is left as it is.
#[test]
fn a_transcription_cancelled_in_the_queue_marks_the_meeting() {
    let (_dir, _clock, mut library) = library();
    let waiting = recorded_meeting(&mut library, "it");
    let job = library.enqueue_job(JobKind::Transcribe, waiting).unwrap();
    assert_eq!(
        library.cancel_job(job.id).unwrap().state,
        JobState::Cancelled
    );
    let meeting = library.meeting(waiting).unwrap();
    assert_eq!(meeting.status, MeetingStatus::Failed);
    assert_eq!(meeting.error_code.as_deref(), Some(error_code::CANCELLED));
    // It can be transcribed again.
    assert_eq!(library.retry_job(job.id).unwrap().state, JobState::Queued);

    // Still recording: the job would have waited for it.
    let recording = library.create_meeting("it", ManualClock::START).unwrap().id;
    let job = library.enqueue_job(JobKind::Transcribe, recording).unwrap();
    library.cancel_job(job.id).unwrap();
    assert_eq!(
        library.meeting(recording).unwrap().status,
        MeetingStatus::Recording
    );
}

/// Counts the model loads; the engine never gets that far in the tests that use it.
struct CountedLoader(Arc<AtomicU64>);

impl EngineLoader for CountedLoader {
    fn load(&self) -> trama_core::transcription::Result<Box<dyn Engine>> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(fake_engine()))
    }
}
