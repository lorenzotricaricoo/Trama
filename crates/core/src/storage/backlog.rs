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
//! - The exception: a backlog source whose read the trash cut short is queued again when
//!   it is restored ([`queue_cut_short_curation`]), so it may run next to the current
//!   backlog job.
//!
//! A source recorded while the backlog runs goes first, so it is read before older
//! sources still waiting: it cannot close their actions or update their items. Once the
//! backlog is over, the curator **reads those sources again** (#117), once, oldest first
//! and one at a time, in the same idle time ([`Library::next_backlog_reread`]). The pass
//! is recorded when it starts ([`setting_key::CURATOR_BACKLOG_REREAD`]); everything else
//! is derived from the curations and jobs, so it survives a restart too.
//!
//! Clearing what the curator knows (#153) makes every source the backlog again, but
//! records that pass as started before any curation, so it has nothing to read: each
//! source is read once, by the backlog or by its own job
//! ([`Library::clear_curator_knowledge`]).

use rusqlite::{Connection, OptionalExtension, params};

use super::{
    Id, JOB_ERROR_BUDGET_EXCEEDED, JOB_ERROR_NO_MODEL, JOB_MAX_ATTEMPTS, Job, JobState, Library,
    Result, Timestamp, id_column, new_id, setting_key,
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

/// SQL condition on `s` (a `source` row): a live source that the pass after the backlog
/// reads again. It is not from the backlog, and its last finished curation was created
/// before the pass started, so it may have missed the items of backlog sources read
/// after it. `?1` is [`Library::curator_since`] and `?2` the id recorded when the pass
/// started (ids sort by creation).
const REREAD_SOURCE: &str = "s.deleted_at IS NULL AND s.created_at >= ?1
    AND EXISTS (SELECT 1 FROM curation c JOIN source_version v ON v.id = c.version_id
                WHERE v.source_id = s.id AND c.state = 'done' AND c.id < ?2)
    AND NOT EXISTS (SELECT 1 FROM curation c JOIN source_version v ON v.id = c.version_id
                    WHERE v.source_id = s.id AND c.state = 'done' AND c.id > ?2)";

/// SQL condition on `s` (a `source` row): a source whose last read the trash cut short
/// (#154). It went to the trash while its `curate` job ran, so the run was recorded
/// `failed` and the job ended `done` ([`crate::curator::Curate`]): its last `curate` job
/// is `done`, started a curation and finished none. And its current version has no
/// finished curation, or the pass after the backlog was reading it again (the job came
/// after the pass started, and the source is still to read again): neither the backlog
/// nor that pass picks it up any more.
///
/// It is false for a source whose last job finished a curation, failed for good or was
/// cancelled (the user retries those), or read nothing (a note still being written, a
/// meeting without words: no curation was started), and for one that never had a job (a
/// backlog source waits for the backlog, a meeting for its summary); also while a job is
/// queued or running, since the last job is not `done` then. A job queued because of it
/// that reads nothing leaves the condition false, so it is never queued again and again.
///
/// `?1` is [`Library::curator_since`] and `?2` the pass's mark, `NULL` before the pass
/// started (the pass's half is then false).
fn cut_short_source() -> String {
    format!(
        "EXISTS (
             SELECT 1 FROM job j
             WHERE j.id = (SELECT MAX(id) FROM job WHERE kind = 'curate' AND target_id = s.id)
               AND j.state = 'done'
               AND (j.interrupted_by_trash = 1 OR
                    EXISTS (SELECT 1 FROM curation c
                            WHERE c.job_id = j.id AND c.state = 'failed'))
               AND NOT EXISTS (SELECT 1 FROM curation c
                               WHERE c.job_id = j.id AND c.state = 'done')
               AND (NOT EXISTS (SELECT 1 FROM curation c
                                WHERE c.state = 'done' AND c.version_id = (
                                    SELECT id FROM source_version WHERE source_id = s.id
                                    ORDER BY number DESC LIMIT 1))
                    OR (j.id > ?2 AND {REREAD_SOURCE})))"
    )
}

/// Queues the curator again for a source taken out of the trash, in the restore's
/// transaction, when the trash cut its last read short ([`cut_short_source`]). Sources
/// restored before this existed are found by [`Library::next_cut_short_source`].
///
/// `since` is [`Library::curator_since`] and `mark` the pass's
/// ([`Library::backlog_reread_mark`]).
pub(super) fn queue_cut_short_curation(
    conn: &Connection,
    now: Timestamp,
    source_id: Id,
    since: Timestamp,
    mark: Option<Id>,
) -> Result<()> {
    conn.execute(
        &format!(
            "INSERT INTO job (id, kind, target_id, state, max_attempts, run_after, created_at, updated_at)
             SELECT ?4, 'curate', s.id, 'queued', ?5, ?6, ?6, ?6 FROM source s
             WHERE s.id = ?3 AND s.deleted_at IS NULL AND {}",
            cut_short_source()
        ),
        params![
            since,
            mark.map(|mark| mark.to_string()),
            source_id.to_string(),
            new_id().to_string(),
            JOB_MAX_ATTEMPTS,
            now
        ],
    )?;
    Ok(())
}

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

    /// Starts the pass that reads sources again once the backlog is over (#117), and
    /// gives its next source: [`Library::start_backlog_reread`], then
    /// [`Library::backlog_reread_source`].
    pub fn next_backlog_reread(&mut self) -> Result<Option<Id>> {
        self.start_backlog_reread()?;
        self.backlog_reread_source()
    }

    /// Records that the pass reading sources again started
    /// ([`setting_key::CURATOR_BACKLOG_REREAD`]), the first time it is called after the
    /// backlog is over, and returns the pass's mark. `None` while the backlog runs, and
    /// when it never had a source. Once started, the pass goes on when the backlog sources
    /// are trashed or deleted for good: the sources still to read again were read before
    /// them all the same.
    pub fn start_backlog_reread(&mut self) -> Result<Option<Id>> {
        let backlog = self.curator_backlog()?;
        if !backlog.is_finished() {
            return Ok(None);
        }
        Ok(match self.setting(setting_key::CURATOR_BACKLOG_REREAD)? {
            Some(value) => match Id::parse_str(value.trim()) {
                Ok(mark) => Some(mark),
                Err(_) => {
                    // Ids sort by creation and no curation comes before the nil id: the
                    // pass is done, without reading (and paying for) every source again.
                    crate::diagnostic!(
                        "WARN",
                        "unreadable {}: the pass is taken as done",
                        setting_key::CURATOR_BACKLOG_REREAD
                    );
                    let done = Id::nil();
                    self.set_setting(setting_key::CURATOR_BACKLOG_REREAD, &done.to_string())?;
                    Some(done)
                }
            },
            None if backlog.total == 0 => None,
            None => {
                let mark = new_id();
                self.set_setting(setting_key::CURATOR_BACKLOG_REREAD, &mark.to_string())?;
                Some(mark)
            }
        })
    }

    /// The next source to read again once the backlog is over (#117): a source curated
    /// before the backlog was over, which could not see the items of the older sources
    /// still waiting. The oldest (`occurred_at`) first, one at a time, each once. It only
    /// reads: the pass must have started ([`Library::start_backlog_reread`]).
    ///
    /// `None` before the pass started, while the backlog runs, while a source of the pass
    /// has a job queued or running (also one paused by the budget or waiting for a model),
    /// and once every source was read again or given up on (its job failed or was
    /// cancelled).
    ///
    /// The pass runs once. A backlog source restored from the trash after it started is
    /// read like the rest of the backlog, but nothing is read again for it: the sources
    /// read before it cannot close its actions or update its items. Reading them again
    /// would mean, for one old source, reading again (and paying for) every source
    /// recorded since the upgrade.
    pub fn backlog_reread_source(&self) -> Result<Option<Id>> {
        if !self.curator_backlog()?.is_finished() {
            return Ok(None);
        }
        let Some(mark) = self.backlog_reread_mark()? else {
            return Ok(None);
        };
        let since = self.curator_since()?;
        let mark = mark.to_string();
        let params = params![since, mark];
        let busy: bool = self.conn.query_row(
            &format!(
                "SELECT EXISTS (SELECT 1 FROM job j JOIN source s ON s.id = j.target_id
                     WHERE j.kind = 'curate' AND j.state IN ('queued', 'running')
                       AND {REREAD_SOURCE})"
            ),
            params,
            |row| row.get(0),
        )?;
        if busy {
            return Ok(None);
        }
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT s.id FROM source s
                     WHERE {REREAD_SOURCE}
                       AND NOT EXISTS (SELECT 1 FROM job j WHERE j.kind = 'curate'
                                       AND j.target_id = s.id AND j.id > ?2)
                     ORDER BY s.occurred_at, s.created_at, s.id LIMIT 1"
                ),
                params,
                |row| id_column(row, 0),
            )
            .optional()?)
    }

    /// The next live source whose last read the trash cut short ([`cut_short_source`]):
    /// one restored before [`Library::restore`] queued such sources again (0.2.0), which
    /// nothing else would read. The oldest (`occurred_at`) first, and only while no
    /// `curate` job is queued or running on a live source, so they go one at a time.
    pub fn next_cut_short_source(&self) -> Result<Option<Id>> {
        let busy: bool = self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM job j JOIN source s ON s.id = j.target_id
                 WHERE j.kind = 'curate' AND j.state IN ('queued', 'running')
                   AND s.deleted_at IS NULL)",
            [],
            |row| row.get(0),
        )?;
        if busy {
            return Ok(None);
        }
        let since = self.curator_since()?;
        let mark = self.backlog_reread_mark()?;
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT s.id FROM source s WHERE s.deleted_at IS NULL AND {}
                     ORDER BY s.occurred_at, s.created_at, s.id LIMIT 1",
                    cut_short_source()
                ),
                params![since, mark.map(|mark| mark.to_string())],
                |row| id_column(row, 0),
            )
            .optional()?)
    }

    /// Whether the pass after the backlog reads this source again, even though the
    /// curator already read its current version (#117).
    pub fn needs_backlog_reread(&self, source_id: Id) -> Result<bool> {
        let Some(mark) = self.backlog_reread_mark()? else {
            return Ok(false);
        };
        let since = self.curator_since()?;
        Ok(self.conn.query_row(
            &format!("SELECT EXISTS (SELECT 1 FROM source s WHERE s.id = ?3 AND {REREAD_SOURCE})"),
            params![since, mark.to_string(), source_id.to_string()],
            |row| row.get(0),
        )?)
    }

    /// The id recorded when the pass after the backlog started, if it did. A value that
    /// can't be read means the pass is done (the nil id, before every curation): reading
    /// it as "not started" would read, and pay for, every source again (CU-20).
    /// [`Library::start_backlog_reread`] logs it and writes the nil id in its place.
    pub(super) fn backlog_reread_mark(&self) -> Result<Option<Id>> {
        Ok(self
            .setting(setting_key::CURATOR_BACKLOG_REREAD)?
            .map(|value| Id::parse_str(value.trim()).unwrap_or_else(|_| Id::nil())))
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
