//! The curator's backlog (#87): the sources a library had before the curator.
//!
//! A library upgraded from 0.1.0 has sources that no `curate` job was ever queued for.
//! The first time a build with the curator opens a library it stores when
//! ([`setting_key::CURATOR_SINCE`]); the **backlog** is every live source created before
//! then. Nothing else is stored: whether a backlog source still waits, was read or was
//! given up on is derived from its `curate` jobs, so the progress survives a restart and
//! queueing is idempotent.
//!
//! - The backlog starts once the user has answered or skipped the phase 2 welcome
//!   ([`Library::curator_backlog_ready`]). A new library has no backlog: it was empty
//!   when the curator first opened it.
//! - It is fed **one source at a time**, oldest first (`occurred_at`), and only when the
//!   queue has nothing else due ([`crate::jobs::JobHandler::when_idle`]): new sources go
//!   first, and a backlog source is never curated before an older one, because the next
//!   one is queued only once the previous job is over (done, failed or cancelled).
//! - A job paused by the monthly budget or waiting for the curator's model holds the
//!   backlog with it: nothing else from the backlog is queued until it runs.

use rusqlite::{Connection, OptionalExtension, params};

use super::{
    Id, JOB_ERROR_BUDGET_EXCEEDED, JOB_ERROR_NO_MODEL, Job, JobState, Library, Result, Timestamp,
    id_column, setting_key,
};

/// Why the backlog waits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BacklogPause {
    /// The monthly budget is reached: it resumes at `until` (the next month), or as soon
    /// as the budget settings change.
    Budget { until: Timestamp },
    /// The `extraction` task has no model: it resumes once the user chooses one.
    Model,
}

/// How far the curator got through the sources the library had before it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CuratorBacklog {
    /// The user answered or skipped the phase 2 welcome, so the backlog may run.
    pub started: bool,
    /// Live sources created before the curator, in the trash excluded.
    pub total: u32,
    /// Those the curator has read (a `curate` job finished).
    pub done: u32,
    /// Those whose last `curate` job failed for good or was cancelled, with none done:
    /// the user can retry them where the source is listed. The backlog goes on.
    pub failed: u32,
    /// The backlog job queued or running, if any.
    pub current: Option<Job>,
    /// Set while [`Self::current`] waits for the budget or for a model.
    pub paused: Option<BacklogPause>,
}

impl CuratorBacklog {
    /// Sources still to read.
    pub fn remaining(&self) -> u32 {
        self.total.saturating_sub(self.done + self.failed)
    }

    /// Started and nothing left to read.
    pub fn is_finished(&self) -> bool {
        self.started && self.remaining() == 0
    }
}

/// Stores when a build with the curator first opened the library, once. Called on every
/// open: the library a 0.1.0 build left keeps every source it had in the backlog, and a
/// new library starts with an empty one.
pub(super) fn ensure_curator_since(conn: &Connection, now: Timestamp) -> Result<()> {
    conn.execute(
        "INSERT INTO setting (key, value) VALUES (?1, ?2) ON CONFLICT (key) DO NOTHING",
        params![setting_key::CURATOR_SINCE, now.to_string()],
    )?;
    Ok(())
}

/// SQL condition on `s` (a `source` row): a live source of the backlog. `?1` is
/// [`Library::curator_since`].
const BACKLOG_SOURCE: &str = "s.deleted_at IS NULL AND s.created_at < ?1";

impl Library {
    /// When a build with the curator first opened this library
    /// ([`setting_key::CURATOR_SINCE`]): sources created before belong to the backlog. A
    /// value that can't be read leaves the backlog empty.
    pub fn curator_since(&self) -> Result<Timestamp> {
        Ok(self
            .setting(setting_key::CURATOR_SINCE)?
            .and_then(|value| value.trim().parse().ok())
            .unwrap_or(Timestamp::MIN))
    }

    /// Progress of the backlog, for the processing indicator and the Home screen.
    pub fn curator_backlog(&self) -> Result<CuratorBacklog> {
        let since = self.curator_since()?;
        let started = self.curator_backlog_ready()?;
        let (total, done, failed): (u32, u32, u32) = self.conn.query_row(
            &format!(
                "SELECT COUNT(*),
                    COALESCE(SUM(EXISTS (SELECT 1 FROM job j WHERE j.kind = 'curate'
                        AND j.target_id = s.id AND j.state = 'done')), 0),
                    COALESCE(SUM(
                        NOT EXISTS (SELECT 1 FROM job j WHERE j.kind = 'curate'
                            AND j.target_id = s.id AND j.state IN ('done', 'queued', 'running'))
                        AND EXISTS (SELECT 1 FROM job j WHERE j.kind = 'curate'
                            AND j.target_id = s.id AND j.state IN ('failed', 'cancelled'))), 0)
                 FROM source s WHERE {BACKLOG_SOURCE}"
            ),
            [since],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        let current = self.current_backlog_job(since)?;
        let now = self.now();
        let paused = current.as_ref().and_then(|job| {
            if job.state != JobState::Queued || job.run_after <= now {
                return None;
            }
            match job.error_code.as_deref() {
                Some(JOB_ERROR_BUDGET_EXCEEDED) => Some(BacklogPause::Budget {
                    until: job.run_after,
                }),
                Some(JOB_ERROR_NO_MODEL) => Some(BacklogPause::Model),
                _ => None,
            }
        });
        Ok(CuratorBacklog {
            started,
            total,
            done,
            failed,
            current,
            paused,
        })
    }

    /// The next backlog source to queue for the curator: the oldest (`occurred_at`) that
    /// never had a `curate` job. `None` before the welcome is answered or skipped, while
    /// a backlog job is queued or running (so they run in order, one at a time), and once
    /// the backlog is over.
    pub fn next_backlog_source(&self) -> Result<Option<Id>> {
        if !self.curator_backlog_ready()? {
            return Ok(None);
        }
        let since = self.curator_since()?;
        if self.current_backlog_job(since)?.is_some() {
            return Ok(None);
        }
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT s.id FROM source s
                     WHERE {BACKLOG_SOURCE}
                       AND NOT EXISTS (SELECT 1 FROM job j WHERE j.kind = 'curate'
                                       AND j.target_id = s.id)
                     ORDER BY s.occurred_at, s.created_at, s.id LIMIT 1"
                ),
                [since],
                |row| id_column(row, 0),
            )
            .optional()?)
    }

    /// The queued or running `curate` job on a live backlog source, the oldest source
    /// first. Jobs on sources in the trash wait with them, so they do not hold the
    /// backlog.
    fn current_backlog_job(&self, since: Timestamp) -> Result<Option<Job>> {
        let id: Option<Id> = self
            .conn
            .query_row(
                &format!(
                    "SELECT j.id FROM job j JOIN source s ON s.id = j.target_id
                     WHERE j.kind = 'curate' AND j.state IN ('queued', 'running')
                       AND {BACKLOG_SOURCE}
                     ORDER BY s.occurred_at, s.created_at, s.id LIMIT 1"
                ),
                [since],
                |row| id_column(row, 0),
            )
            .optional()?;
        id.map(|id| self.job(id)).transpose()
    }
}
