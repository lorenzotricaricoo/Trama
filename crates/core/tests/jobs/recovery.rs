//! Recovery after a crash: nothing stays stuck, and missing transcriptions are queued again.

use super::*;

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
    let (sink, _events) = Events::sink_with(PATIENCE);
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
