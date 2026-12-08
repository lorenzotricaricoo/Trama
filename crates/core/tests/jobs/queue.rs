//! The queue in the library: enqueueing, claiming, retries, cancelling, and sources in the trash.

use super::*;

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

/// Fails a new job of `kind` on `target` for good with `code`.
fn failed(library: &mut Library, kind: JobKind, target: Id, code: &str) -> Job {
    let job = library.enqueue_job(kind, target).unwrap();
    library.claim_job(&[kind]).unwrap().unwrap();
    library.fail_job(job.id, code, "", false).unwrap()
}

#[test]
fn recent_failures_are_the_latest_of_each_kind_and_target_bounded() {
    // #380: what the interface reads after a restart to offer *Try again*.
    let (_dir, clock, mut library) = library();
    let a = meeting(&mut library);
    let b = meeting(&mut library);
    let old = failed(&mut library, JobKind::Summarize, a, "network");
    clock.advance(FAILED_JOBS_MAX_AGE_MS + 1);
    let summary = failed(&mut library, JobKind::Summarize, b, "auth_failed");
    // Retried by the user, the same job fails again: it is still the latest.
    library.retry_job(summary.id).unwrap();
    library.claim_job(&[JobKind::Summarize]).unwrap().unwrap();
    library
        .fail_job(summary.id, "invalid_json", "", false)
        .unwrap();
    // Another kind on the same source is its own failure; a later job of the same kind
    // supersedes one, even before it is done.
    let curation = failed(&mut library, JobKind::Curate, b, "auth_failed");
    let gone = failed(&mut library, JobKind::Curate, a, "auth_failed");
    library.enqueue_job(JobKind::Curate, a).unwrap();
    let recent = library.recent_failed_jobs().unwrap();
    let ids: Vec<Id> = recent.iter().map(|job| job.id).collect();
    // `old` failed more than a week ago: history, not work to do.
    assert_eq!(ids, [summary.id, curation.id]);
    assert!(!ids.contains(&old.id) && !ids.contains(&gone.id));
    assert_eq!(recent[0].error_code.as_deref(), Some("invalid_json"));

    // Bounded: the newest only.
    for _ in 0..FAILED_JOBS_MAX + 3 {
        let target = meeting(&mut library);
        clock.advance(1);
        failed(&mut library, JobKind::Summarize, target, "network");
    }
    let recent = library.recent_failed_jobs().unwrap();
    assert_eq!(recent.len(), FAILED_JOBS_MAX as usize);
    assert!(
        recent
            .windows(2)
            .all(|w| w[0].finished_at <= w[1].finished_at)
    );
    assert!(!recent.iter().any(|job| job.id == summary.id));
}
