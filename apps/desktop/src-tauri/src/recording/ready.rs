//! The "meeting ready" notification, once the transcription and the summary of a
//! meeting stopped in this session are done, or its transcription failed for good.

use tauri::{AppHandle, Manager, Runtime};
use tauri_plugin_notification::NotificationExt;
use trama_core::jobs::lock;
use trama_core::storage::{Job, JobKind, JobState};

use super::Recorder;
use crate::command::found;
use crate::jobs::Core;

/// What a job change means for a meeting stopped in this session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    /// The summary is done or failed for good: the meeting is ready.
    Ready,
    /// The transcription failed for good.
    Failed,
    /// Cancelled by the user: nothing to tell.
    Dropped,
}

fn outcome(job: &Job) -> Option<Outcome> {
    match (job.kind, job.state) {
        (JobKind::Summarize, JobState::Done | JobState::Failed) => Some(Outcome::Ready),
        (JobKind::Transcribe, JobState::Failed) => Some(Outcome::Failed),
        (JobKind::Transcribe | JobKind::Summarize, JobState::Cancelled) => Some(Outcome::Dropped),
        _ => None,
    }
}

/// The title the "meeting ready" notification names: `None` when the meeting has none yet,
/// or is gone meanwhile; a read that failed is returned, to be logged (the notification
/// then says its generic text).
fn meeting_title(
    read: trama_core::storage::Result<trama_core::storage::Source>,
) -> trama_core::storage::Result<Option<String>> {
    Ok(found(read)?
        .map(|source| source.title)
        .filter(|title| !title.is_empty()))
}

/// Called for every job change: notifies when a meeting stopped in this session is ready
/// or its transcription failed.
pub fn on_job<R: Runtime>(app: &AppHandle<R>, job: &Job) {
    let Some(outcome) = outcome(job) else {
        return;
    };
    let (Some(recorder), Some(meeting_id)) = (app.try_state::<Recorder>(), job.target_id) else {
        return;
    };
    if !recorder.awaiting().remove(&meeting_id) || outcome == Outcome::Dropped {
        return;
    }
    let app = app.clone();
    // Job events may arrive while the runner holds the library: read it from another
    // thread.
    std::thread::spawn(move || {
        let texts = app.state::<Recorder>().texts();
        let (title, body) = match outcome {
            Outcome::Ready => {
                let name = app.try_state::<Core>().and_then(|core| {
                    meeting_title(lock(&core.library).source(meeting_id)).unwrap_or_else(|err| {
                        trama_core::diagnostic!(
                            "WARN",
                            "cannot read the title of meeting {meeting_id}: {}",
                            err.code()
                        );
                        None
                    })
                });
                (
                    texts.ready_title.clone(),
                    name.unwrap_or_else(|| texts.ready_body.clone()),
                )
            }
            _ => (texts.failed_title.clone(), texts.failed_body.clone()),
        };
        if app
            .notification()
            .builder()
            .title(title)
            .body(body)
            .show()
            .is_err()
        {
            trama_core::diagnostic!("WARN", "cannot show the meeting notification");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::test_library;
    use trama_core::storage::Id;

    #[test]
    fn a_failed_title_read_is_not_an_untitled_meeting() {
        use trama_core::storage::{StorageError, TitleOrigin};
        let (_dir, mut library) = test_library();
        let untitled = library.create_meeting("it", 0).unwrap();
        let titled = library.create_meeting("it", 0).unwrap();
        library
            .set_title(titled.id, "Weekly", TitleOrigin::User)
            .unwrap();
        assert_eq!(
            meeting_title(library.source(titled.id)).unwrap().as_deref(),
            Some("Weekly")
        );
        assert_eq!(meeting_title(library.source(untitled.id)).unwrap(), None);
        assert_eq!(meeting_title(library.source(Id::now_v7())).unwrap(), None);
        assert!(meeting_title(Err(StorageError::Corrupt("x".into()))).is_err());
    }

    fn job(kind: JobKind, state: JobState) -> Job {
        Job {
            id: Id::now_v7(),
            kind,
            target_id: Some(Id::now_v7()),
            state,
            attempts: 1,
            max_attempts: 5,
            run_after: 0,
            error_code: None,
            error_detail: None,
            created_at: 0,
            updated_at: 0,
            finished_at: None,
        }
    }

    #[test]
    fn the_meeting_is_ready_when_the_summary_ends() {
        use JobKind::{Summarize, Transcribe};
        use JobState::{Cancelled, Done, Failed, Queued, Running};
        assert_eq!(outcome(&job(Summarize, Done)), Some(Outcome::Ready));
        // A failed summary leaves the transcript: the meeting is ready all the same.
        assert_eq!(outcome(&job(Summarize, Failed)), Some(Outcome::Ready));
        assert_eq!(outcome(&job(Transcribe, Failed)), Some(Outcome::Failed));
        assert_eq!(outcome(&job(Transcribe, Cancelled)), Some(Outcome::Dropped));
        // The transcription done only queues the summary.
        assert_eq!(outcome(&job(Transcribe, Done)), None);
        assert_eq!(outcome(&job(Transcribe, Queued)), None);
        assert_eq!(outcome(&job(Summarize, Running)), None);
    }
}
