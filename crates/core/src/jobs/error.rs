//! Why a job attempt failed, and the error codes the runner sets itself.

use crate::storage::{StorageError, Timestamp};

/// Error codes set by the runner itself.
pub mod error_code {
    /// A handler panicked; a bug.
    pub const PANICKED: &str = "panicked";
    /// The runner could not store the outcome of a job.
    pub const STORAGE: &str = "storage";
}

/// Why an attempt failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobError {
    /// Stable code the interface translates, for example `"model_missing"`.
    pub code: String,
    /// Technical detail for diagnostics; not shown as is.
    pub detail: String,
    /// Whether trying again later may succeed (a busy resource, a network error).
    pub retryable: bool,
    /// Set when the job should wait in the queue until then instead of failing, without
    /// counting the attempt: something outside it must change first, like the monthly
    /// budget ([`crate::storage::Library::pause_job`]).
    pub resume_at: Option<Timestamp>,
}

impl JobError {
    /// An error worth retrying later.
    pub fn retryable(code: &str, detail: impl ToString) -> Self {
        Self {
            code: code.to_owned(),
            detail: detail.to_string(),
            retryable: true,
            resume_at: None,
        }
    }

    /// An error that retrying won't fix.
    pub fn permanent(code: &str, detail: impl ToString) -> Self {
        Self {
            code: code.to_owned(),
            detail: detail.to_string(),
            retryable: false,
            resume_at: None,
        }
    }

    /// The same error, but the job pauses until `at` instead of failing.
    pub fn paused_until(mut self, at: Timestamp) -> Self {
        self.resume_at = Some(at);
        self
    }

    /// The handler stopped because [`super::JobContext::should_stop`] said so.
    pub fn stopped() -> Self {
        Self::retryable("stopped", "")
    }
}

impl From<StorageError> for JobError {
    fn from(err: StorageError) -> Self {
        Self::retryable(error_code::STORAGE, err)
    }
}
