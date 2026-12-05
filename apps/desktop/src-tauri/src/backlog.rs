//! The curator's backlog (#87): how far it got through the sources the library had
//! before the curator, for the processing indicator and the Home screen.
//!
//! The core queues them on its own, one at a time and oldest first, once the phase 2
//! welcome is answered or skipped ([`trama_core::storage::Library::curator_backlog`]).
//! The frontend reads the progress with `curator_backlog_progress` and reads it again
//! after every `job` event of a `curate` job.

use serde::Serialize;
use tauri::AppHandle;
use trama_core::storage::{BacklogPause, CuratorBacklog};

use crate::command::{CommandResult, with_library};

/// The backlog as the frontend sees it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct CuratorBacklogPayload {
    /// The welcome was answered or skipped, so the backlog may run.
    pub started: bool,
    /// Sources from before the curator (those in the trash left out).
    pub total: u32,
    /// Read by the curator.
    pub done: u32,
    /// Given up on (failed for good or cancelled); they can be retried from the source.
    pub failed: u32,
    /// Still to read.
    pub remaining: u32,
    /// The backlog job queued or running, to tell it from the other jobs.
    pub job_id: Option<String>,
    /// Why it waits: `budget` (the monthly budget is reached) or `model` (the curator
    /// has no model); `null` otherwise.
    #[cfg_attr(test, specta(type = Option<crate::bindings::unions::BacklogPause>))]
    pub paused: Option<&'static str>,
    /// When a budget pause ends on its own (the next month), in milliseconds.
    pub resumes_at: Option<i64>,
}

impl From<&CuratorBacklog> for CuratorBacklogPayload {
    fn from(backlog: &CuratorBacklog) -> Self {
        let (paused, resumes_at) = match backlog.paused {
            Some(BacklogPause::Budget { until }) => (Some("budget"), Some(until)),
            Some(BacklogPause::Model) => (Some("model"), None),
            None => (None, None),
        };
        Self {
            started: backlog.started,
            total: backlog.total,
            done: backlog.done,
            failed: backlog.failed,
            remaining: backlog.remaining(),
            job_id: backlog.current.as_ref().map(|job| job.id.to_string()),
            paused,
            resumes_at,
        }
    }
}

/// Progress of the curator's backlog.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn curator_backlog_progress(app: AppHandle) -> CommandResult<CuratorBacklogPayload> {
    with_library(app, |library| {
        Ok(CuratorBacklogPayload::from(&library.curator_backlog()?))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use trama_core::storage::{Id, Job, JobKind, JobState};

    fn backlog(paused: Option<BacklogPause>) -> CuratorBacklog {
        CuratorBacklog {
            started: true,
            total: 120,
            done: 33,
            failed: 1,
            current: Some(Job {
                id: Id::now_v7(),
                kind: JobKind::Curate,
                target_id: Some(Id::now_v7()),
                state: JobState::Queued,
                attempts: 0,
                max_attempts: 5,
                run_after: 0,
                error_code: None,
                error_detail: None,
                created_at: 0,
                updated_at: 0,
                finished_at: None,
            }),
            paused,
        }
    }

    #[test]
    fn payload_uses_the_frontend_names() {
        let value = serde_json::to_value(CuratorBacklogPayload::from(&backlog(None))).unwrap();
        assert_eq!(value["started"], true);
        assert_eq!(value["total"], 120);
        assert_eq!(value["done"], 33);
        assert_eq!(value["failed"], 1);
        assert_eq!(value["remaining"], 86);
        assert!(value["jobId"].is_string());
        assert!(value["paused"].is_null());
        assert!(value["resumesAt"].is_null());
    }

    #[test]
    fn pauses_say_why() {
        let budget = CuratorBacklogPayload::from(&backlog(Some(BacklogPause::Budget {
            until: 1_801_000_000_000,
        })));
        assert_eq!(budget.paused, Some("budget"));
        assert_eq!(budget.resumes_at, Some(1_801_000_000_000));
        let model = CuratorBacklogPayload::from(&backlog(Some(BacklogPause::Model)));
        assert_eq!((model.paused, model.resumes_at), (Some("model"), None));
    }
}
