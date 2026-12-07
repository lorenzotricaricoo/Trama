//! A meeting in the trash while it is transcribed, or restored with its job queued.

use super::*;

/// Puts a meeting in the trash back to `processing` behind the library's back: the core
/// refuses to trash a meeting being transcribed, so a state a race could leave is made
/// by hand.
fn force_processing(library: &Library, id: Id) {
    let db = rusqlite::Connection::open(library.root().join(DATABASE_FILE)).unwrap();
    db.execute(
        "UPDATE meeting SET status = 'processing' WHERE source_id = ?1",
        [id.to_string()],
    )
    .unwrap();
}

#[test]
fn a_meeting_trashed_while_it_is_transcribed_gets_nothing_and_fails_on_restore() {
    let gate = Arc::new(AtomicBool::new(false));
    let (_dir, library, runner, events) = start(FakeLoader {
        error: None,
        gate: Some(Arc::clone(&gate)),
    });
    let id = recorded_meeting(&mut lock(&library), "it");
    runner.enqueue(JobKind::Transcribe, id).unwrap();
    events.wait_for(|e| e.job.state == JobState::Running);
    // The core refuses to trash a meeting being transcribed, so the status is moved out
    // of the way and back: this tests what the handler does if it meets a meeting in
    // the trash anyway.
    {
        let mut library = lock(&library);
        library
            .set_meeting_status(id, MeetingStatus::Failed, None)
            .unwrap();
        library.trash(id).unwrap();
        force_processing(&library, id);
    }
    gate.store(true, Ordering::SeqCst);

    let last = events.wait_for(finished).pop().unwrap();
    assert_eq!(last.job.state, JobState::Failed, "{:?}", last.job);
    assert_eq!(last.job.attempts, 1, "not retried");
    assert_eq!(
        last.job.error_code.as_deref(),
        Some(error_code::MEETING_DELETED)
    );
    {
        let library = lock(&library);
        assert!(library.current_version(id).unwrap().is_none());
        // Nothing written to the meeting in the trash, not even the failure.
        assert_eq!(
            library.meeting(id).unwrap().status,
            MeetingStatus::Processing
        );
    }

    // No job is left to settle it: restoring it marks it failed, to transcribe again.
    lock(&library).restore(id).unwrap();
    let meeting = lock(&library).meeting(id).unwrap();
    assert_eq!(meeting.status, MeetingStatus::Failed);
    assert_eq!(
        meeting.error_code.as_deref(),
        Some(error_code::MEETING_DELETED)
    );
}

#[test]
fn a_meeting_restored_with_its_transcription_queued_stays_processing() {
    let (_dir, _clock, mut library) = library();
    let id = recorded_meeting(&mut library, "it");
    library.enqueue_job(JobKind::Transcribe, id).unwrap();
    // The core refuses to trash it while the job is queued: the status is moved out of
    // the way and back.
    library
        .set_meeting_status(id, MeetingStatus::Failed, None)
        .unwrap();
    library.trash(id).unwrap();
    force_processing(&library, id);
    library.restore(id).unwrap();
    let meeting = library.meeting(id).unwrap();
    assert_eq!(meeting.status, MeetingStatus::Processing);
    assert_eq!(meeting.error_code, None);
}
