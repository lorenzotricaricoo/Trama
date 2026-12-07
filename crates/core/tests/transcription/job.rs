//! The transcription job: what it stores, what it queues next and how it fails.

use super::*;

#[test]
fn the_job_stores_a_two_track_transcript_and_marks_the_meeting_ready() {
    let (_dir, library, runner, events) = start(FakeLoader::default());
    let id = recorded_meeting(&mut lock(&library), "it");
    let job = runner.enqueue(JobKind::Transcribe, id).unwrap();
    let seen = events.wait_for(finished);
    let last = seen.last().unwrap();
    assert_eq!(last.job.state, JobState::Done, "{:?}", last.job);
    let progress: Vec<f32> = seen.iter().filter_map(|e| e.progress).collect();
    assert!(progress.windows(2).all(|w| w[0] <= w[1]), "{progress:?}");
    assert_eq!(progress.last(), Some(&1.0));

    let library = lock(&library);
    assert_eq!(library.meeting(id).unwrap().status, MeetingStatus::Ready);
    let version = library.current_version(id).unwrap().unwrap();
    assert_eq!(version.engine.as_deref(), Some("fake engine"));
    assert!(version.is_sealed());
    let segments: Vec<_> = library
        .segments(version.id)
        .unwrap()
        .into_iter()
        .map(|s| (s.role, s.text, tenths(s.start_ms)))
        .collect();
    assert_eq!(
        segments,
        [
            (Role::Me, "uno".to_owned(), 5),
            (Role::Others, "due".to_owned(), 25)
        ]
    );
    assert_eq!(library.job(job.id).unwrap().state, JobState::Done);
}

#[test]
fn a_completed_transcription_queues_the_summary() {
    let (_dir, library, runner, events) = start(FakeLoader::default());
    let id = recorded_meeting(&mut lock(&library), "it");
    let transcribe = runner.enqueue(JobKind::Transcribe, id).unwrap();
    let seen = events.wait_for(|e| e.job.id == transcribe.id && finished(e));
    assert_eq!(seen.last().unwrap().job.state, JobState::Done);

    // Queued once the transcript is stored, and announced to the interface.
    let queued = seen
        .iter()
        .find(|e| e.job.kind == JobKind::Summarize)
        .expect("no event for the summary job");
    assert_eq!(queued.job.target_id, Some(id));
    assert_eq!(queued.job.state, JobState::Queued);
    let active = lock(&library).active_jobs().unwrap();
    assert!(
        active
            .iter()
            .any(|job| job.kind == JobKind::Summarize && job.target_id == Some(id)),
        "{active:?}"
    );
}

#[test]
fn a_completed_transcription_queues_the_audio_deletion_only_when_due() {
    // "Never" (the default): the audio goes as soon as the transcript is stored.
    let (_dir, library, runner, events) = start(FakeLoader::default());
    let id = recorded_meeting(&mut lock(&library), "it");
    let transcribe = runner.enqueue(JobKind::Transcribe, id).unwrap();
    let seen = events.wait_for(|e| e.job.id == transcribe.id && finished(e));
    let queued = seen
        .iter()
        .find(|e| e.job.kind == JobKind::DeleteAudio)
        .expect("no event for the audio deletion");
    assert_eq!(queued.job.target_id, Some(id));
    drop(runner);

    // "7 days": nothing is queued yet.
    let (_dir, library, runner, events) = start(FakeLoader::default());
    {
        let mut library = lock(&library);
        let mut settings = library.library_settings().unwrap();
        settings.audio_retention = AudioRetention::Days7;
        library.set_library_settings(&settings).unwrap();
    }
    let id = recorded_meeting(&mut lock(&library), "it");
    let transcribe = runner.enqueue(JobKind::Transcribe, id).unwrap();
    let seen = events.wait_for(|e| e.job.id == transcribe.id && finished(e));
    assert!(seen.iter().all(|e| e.job.kind != JobKind::DeleteAudio));
}

#[test]
fn a_failed_transcription_queues_no_summary() {
    let (_dir, library, runner, events) = start(FakeLoader {
        error: Some(TranscriptionError::permanent(
            error_code::MODEL_MISSING,
            "/models",
        )),
        gate: None,
    });
    let id = recorded_meeting(&mut lock(&library), "it");
    runner.enqueue(JobKind::Transcribe, id).unwrap();
    let seen = events.wait_for(finished);
    assert!(seen.iter().all(|e| e.job.kind == JobKind::Transcribe));
    assert!(lock(&library).active_jobs().unwrap().is_empty());
}

#[test]
fn without_the_model_the_job_fails_at_once_and_says_why() {
    let (_dir, library, runner, events) = start(FakeLoader {
        error: Some(TranscriptionError::permanent(
            error_code::MODEL_MISSING,
            "/models",
        )),
        gate: None,
    });
    let id = recorded_meeting(&mut lock(&library), "it");
    runner.enqueue(JobKind::Transcribe, id).unwrap();
    let last = events.wait_for(finished).pop().unwrap();
    assert_eq!(last.job.state, JobState::Failed);
    assert_eq!(last.job.attempts, 1);
    assert_eq!(
        last.job.error_code.as_deref(),
        Some(error_code::MODEL_MISSING)
    );
    let meeting = lock(&library).meeting(id).unwrap();
    assert_eq!(meeting.status, MeetingStatus::Failed);
    assert_eq!(
        meeting.error_code.as_deref(),
        Some(error_code::MODEL_MISSING)
    );
}

#[test]
fn a_retryable_failure_keeps_the_meeting_processing() {
    let (_dir, library, runner, events) = start(FakeLoader {
        error: Some(TranscriptionError::retryable(
            error_code::MODEL_LOAD_FAILED,
            "out of memory",
        )),
        gate: None,
    });
    let id = recorded_meeting(&mut lock(&library), "it");
    runner.enqueue(JobKind::Transcribe, id).unwrap();
    let last = events
        .wait_for(|e| e.job.state == JobState::Queued && e.job.attempts == 1)
        .pop()
        .unwrap();
    assert_eq!(
        last.job.error_code.as_deref(),
        Some(error_code::MODEL_LOAD_FAILED)
    );
    assert_eq!(
        lock(&library).meeting(id).unwrap().status,
        MeetingStatus::Processing
    );
}

/// A meeting transcribed, whose audio retention then deleted: `ready`, with a transcript.
fn transcribed_without_audio(library: &mut Library) -> (Id, Id) {
    let id = recorded_meeting(library, "it");
    let version = library
        .complete_transcription(
            id,
            "test",
            &[NewSegment {
                role: Role::Me,
                start_ms: 500,
                end_ms: 1_500,
                text: "uno".into(),
            }],
        )
        .unwrap();
    library.mark_audio_deleted(id).unwrap();
    (id, version.id)
}

#[track_caller]
fn assert_keeps_its_transcript(library: &SharedLibrary, id: Id, version: Id) {
    let db = lock(library);
    let meeting = db.meeting(id).unwrap();
    assert_eq!(
        (meeting.status, meeting.error_code.as_deref()),
        (MeetingStatus::Ready, None)
    );
    assert_eq!(db.current_version(id).unwrap().unwrap().id, version);
    assert_eq!(db.segments(version).unwrap().len(), 1);
}

#[test]
fn transcribing_again_without_the_audio_is_refused_and_keeps_the_transcript() {
    // #199, B13: queued anyway, the job failed on the missing audio and marked the
    // meeting failed, hiding a transcript that was fine.
    let (_dir, library, runner, _) = start(FakeLoader::default());
    let (id, version) = transcribed_without_audio(&mut lock(&library));
    let err = runner.enqueue(JobKind::Transcribe, id).unwrap_err();
    assert!(matches!(err, StorageError::MeetingAudioDeleted), "{err}");
    assert_eq!(err.code(), "audio_deleted");
    assert_keeps_its_transcript(&library, id, version);
    assert!(lock(&library).active_jobs().unwrap().is_empty());

    // Nor can an old failed transcription of it be retried. Claimed and failed under
    // the lock, so the runner never sees it queued.
    let (other, other_version, failed) = {
        let mut db = lock(&library);
        let other = recorded_meeting(&mut db, "it");
        let job = db.enqueue_job(JobKind::Transcribe, other).unwrap();
        db.claim_job(&[JobKind::Transcribe]).unwrap().unwrap();
        db.fail_job(job.id, error_code::MODEL_MISSING, "", false)
            .unwrap();
        let version = db.complete_transcription(other, "test", &[]).unwrap();
        db.mark_audio_deleted(other).unwrap();
        (other, version.id, job.id)
    };
    let err = runner.retry(failed).unwrap_err();
    assert!(matches!(err, StorageError::MeetingAudioDeleted), "{err}");
    assert_eq!(lock(&library).job(failed).unwrap().state, JobState::Failed);
    let db = lock(&library);
    assert_eq!(db.meeting(other).unwrap().status, MeetingStatus::Ready);
    assert_eq!(
        db.current_version(other).unwrap().unwrap().id,
        other_version
    );
}

#[test]
fn a_transcription_queued_before_the_audio_was_deleted_keeps_the_transcript() {
    // The refusal cannot cover a job queued before retention deleted the audio: it fails
    // when it runs, and the meeting keeps the transcript it has.
    let (_dir, library, runner, events) = start(FakeLoader::default());
    let (id, version, job) = {
        let mut db = lock(&library);
        let id = recorded_meeting(&mut db, "it");
        let version = db.complete_transcription(id, "test", &[]).unwrap();
        let job = db.enqueue_job(JobKind::Transcribe, id).unwrap();
        db.mark_audio_deleted(id).unwrap();
        (id, version.id, job.id)
    };
    runner.notify();
    let last = events.wait_for(finished).pop().unwrap();
    assert_eq!(last.job.id, job);
    assert_eq!(last.job.state, JobState::Failed);
    assert_eq!(
        last.job.error_code.as_deref(),
        Some(error_code::AUDIO_MISSING)
    );
    let db = lock(&library);
    let meeting = db.meeting(id).unwrap();
    assert_eq!(
        (meeting.status, meeting.error_code.as_deref()),
        (MeetingStatus::Ready, None)
    );
    assert_eq!(db.current_version(id).unwrap().unwrap().id, version);
}

#[test]
fn deleted_audio_and_unknown_languages_fail_the_meeting() {
    let (_dir, library, runner, events) = start(FakeLoader::default());
    let deleted = recorded_meeting(&mut lock(&library), "it");
    // A meeting not transcribed yet whose audio is gone (queued first: the queue now
    // refuses it) fails with the code.
    {
        let mut db = lock(&library);
        db.enqueue_job(JobKind::Transcribe, deleted).unwrap();
        db.mark_audio_deleted(deleted).unwrap();
    }
    runner.notify();
    let last = events.wait_for(finished).pop().unwrap();
    assert_eq!(
        last.job.error_code.as_deref(),
        Some(error_code::AUDIO_MISSING)
    );
    assert_eq!(
        lock(&library)
            .meeting(deleted)
            .unwrap()
            .error_code
            .as_deref(),
        Some(error_code::AUDIO_MISSING)
    );

    let japanese = recorded_meeting(&mut lock(&library), "ja");
    runner.enqueue(JobKind::Transcribe, japanese).unwrap();
    let last = events.wait_for(finished).pop().unwrap();
    assert_eq!(
        last.job.error_code.as_deref(),
        Some(error_code::LANGUAGE_UNSUPPORTED)
    );
}

#[test]
fn a_meeting_still_recording_waits() {
    let (_dir, library, runner, events) = start(FakeLoader::default());
    let id = lock(&library)
        .create_meeting("it", ManualClock::START)
        .unwrap()
        .id;
    runner.enqueue(JobKind::Transcribe, id).unwrap();
    let last = events
        .wait_for(|e| e.job.state == JobState::Queued && e.job.attempts == 1)
        .pop()
        .unwrap();
    assert_eq!(
        last.job.error_code.as_deref(),
        Some(error_code::STILL_RECORDING)
    );
    assert_eq!(
        lock(&library).meeting(id).unwrap().status,
        MeetingStatus::Recording
    );
}
