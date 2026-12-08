//! The persistent job queue and recovery after a crash.
//!
//! Jobs are rows in the `job` table, so they survive a restart. A job moves through
//! `queued → running → done`; a failure either puts it back in the queue with a delay
//! (retryable errors, up to `max_attempts`) or marks it `failed` with an error code the
//! interface translates (principle A4: no silent failures). The runner that executes
//! jobs lives in [`crate::jobs`].

use rusqlite::{Connection, OptionalExtension, Row, params};

use super::{
    Id, Library, Result, SourceKind, StorageError, Timestamp, enum_column, id_column,
    meeting_error, new_id, opt_id_column,
};

/// Attempts before a job that keeps failing is marked `failed`.
pub const JOB_MAX_ATTEMPTS: u32 = 5;

/// Delay before the first retry; it doubles with each attempt.
pub const JOB_RETRY_BASE_MS: i64 = 30 * 1000;

/// Longest delay between two attempts.
pub const JOB_RETRY_MAX_MS: i64 = 60 * 60 * 1000;

/// Error code of a job that was running when the app stopped, after its last attempt.
pub const JOB_ERROR_INTERRUPTED: &str = "interrupted";

/// Error code of a job paused because the monthly budget is reached (the provider code
/// `budget_exceeded`). It waits in the queue until the next month, or until the budget
/// settings change ([`Library::set_library_settings`]).
pub const JOB_ERROR_BUDGET_EXCEEDED: &str = "budget_exceeded";

/// Error code of a job paused because its task has no model (the provider code
/// `no_model_for_task`), like a `curate` job before the user chooses the curator's
/// model. It waits in the queue, without a date, until a task gets a model
/// ([`Library::set_task_model`]).
pub const JOB_ERROR_NO_MODEL: &str = "no_model_for_task";

/// Error code of a job put back in the queue because its source went to the trash after
/// the job was claimed, before it did anything (#171). Like a job queued on a source in
/// the trash, it is not claimed again until the source is restored.
pub const JOB_ERROR_SOURCE_IN_TRASH: &str = "source_in_trash";

/// How long a failed job is offered to the interface after a restart
/// ([`Library::recent_failed_jobs`]): older failures are history, not work to do.
pub const FAILED_JOBS_MAX_AGE_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// The most failed jobs [`Library::recent_failed_jobs`] gives, the newest.
pub const FAILED_JOBS_MAX: u32 = 20;

/// `run_after` of a job that waits for something the user does, not for a time.
pub const JOB_WAITS_FOR_USER: Timestamp = Timestamp::MAX;

text_enum! {
    /// What a job does to its target: a source, or a page for [`JobKind::WritePage`].
    JobKind {
        /// Transcribe a meeting's audio.
        Transcribe = "transcribe",
        /// Summarize and title a source.
        Summarize = "summarize",
        /// Remove a meeting's audio from disk.
        DeleteAudio = "delete_audio",
        /// Run the curator on a source's current sealed version (phase 2).
        Curate = "curate",
        /// The curator's periodic pass over the whole knowledge (people and projects
        /// created twice); it has no target.
        Maintain = "maintain",
        /// Write a new version of a stale project or person page (phase 2); the target is
        /// a page.
        WritePage = "write_page",
        /// Keep the vectors of the library up to date with its text, for the Embeddings
        /// model chosen; it has no target.
        Embed = "embed",
    }
}

impl JobKind {
    /// Whether a job of this kind works on a target (a source or a page); the passes
    /// `maintain` and `embed` do not.
    pub const fn has_target(self) -> bool {
        !matches!(self, Self::Maintain | Self::Embed)
    }
}

text_enum! {
    /// Where a job is in its life.
    JobState {
        /// Waiting to run, from `run_after` on.
        Queued = "queued",
        Running = "running",
        Done = "done",
        /// Gave up: a permanent error, or no attempts left.
        Failed = "failed",
        /// Stopped by the user.
        Cancelled = "cancelled",
    }
}

/// A unit of background work: on one source, on one page (`write_page`), or (a
/// periodic pass) on none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub id: Id,
    pub kind: JobKind,
    /// The source the job works on, or the page of a [`JobKind::WritePage`] job; `None`
    /// for a pass with no target (`maintain`).
    pub target_id: Option<Id>,
    pub state: JobState,
    /// Attempts started so far, including the running one.
    pub attempts: u32,
    pub max_attempts: u32,
    /// A queued job doesn't run before this time.
    pub run_after: Timestamp,
    /// Code of the last error, translated by the interface.
    pub error_code: Option<String>,
    /// Technical detail of the last error, for diagnostics.
    pub error_detail: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub finished_at: Option<Timestamp>,
}

impl Job {
    /// Queued or running.
    pub fn is_active(&self) -> bool {
        matches!(self.state, JobState::Queued | JobState::Running)
    }

    /// The source (or page, for `write_page`) of a job that has one: every kind but `maintain`.
    pub fn target(&self) -> Result<Id> {
        self.target_id
            .ok_or(StorageError::Invalid("this job has no target"))
    }
}

/// What [`Library::open`] found and repaired from a previous run that did not stop cleanly.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Recovery {
    /// Jobs that were running, put back in the queue in their original place.
    pub requeued_jobs: Vec<Id>,
    /// Transcription jobs queued for meetings found `processing` with none: stopped by a
    /// version that wrote the status and queued the job in two steps, and died between
    /// them (#199, B21).
    pub missing_transcriptions: Vec<Id>,
    /// Jobs that were running on their last attempt, marked failed. A transcription among
    /// them also fails its meeting, still `processing`, with [`JOB_ERROR_INTERRUPTED`].
    pub failed_jobs: Vec<Id>,
    /// Meetings that were recording, marked failed with
    /// [`meeting_error::RECORDING_INTERRUPTED`].
    pub interrupted_recordings: Vec<Id>,
}

impl Recovery {
    pub fn is_empty(&self) -> bool {
        self.requeued_jobs.is_empty()
            && self.failed_jobs.is_empty()
            && self.missing_transcriptions.is_empty()
            && self.interrupted_recordings.is_empty()
    }
}

/// Delay before attempt `attempts + 1`, after `attempts` failed ones.
pub fn retry_delay(attempts: u32) -> i64 {
    let doublings = attempts.saturating_sub(1).min(20);
    (JOB_RETRY_BASE_MS << doublings).min(JOB_RETRY_MAX_MS)
}

const JOB_COLUMNS: &str = "id, kind, target_id, state, attempts, max_attempts, run_after, \
     error_code, error_detail, created_at, updated_at, finished_at";

fn job_row(row: &Row<'_>) -> rusqlite::Result<Job> {
    Ok(Job {
        id: id_column(row, 0)?,
        kind: enum_column(row, 1)?,
        target_id: opt_id_column(row, 2)?,
        state: enum_column(row, 3)?,
        attempts: row.get(4)?,
        max_attempts: row.get(5)?,
        run_after: row.get(6)?,
        error_code: row.get(7)?,
        error_detail: row.get(8)?,
        created_at: row.get(9)?,
        updated_at: row.get(10)?,
        finished_at: row.get(11)?,
    })
}

fn insert_job(conn: &Connection, kind: JobKind, target_id: Id, now: Timestamp) -> Result<Id> {
    let id = new_id();
    conn.execute(
        "INSERT INTO job (id, kind, target_id, state, max_attempts, run_after, created_at, updated_at)
         VALUES (?1, ?2, ?3, 'queued', ?4, ?5, ?5, ?5)",
        params![id.to_string(), kind.as_str(), target_id.to_string(), JOB_MAX_ATTEMPTS, now],
    )?;
    Ok(id)
}

/// Refuses to transcribe a meeting whose audio was deleted (#199, B13): the job could
/// only fail, and its failure would hide the transcript the meeting has.
fn check_audio(conn: &Connection, kind: JobKind, target_id: Id) -> Result<()> {
    if kind == JobKind::Transcribe
        && conn.query_row(
            "SELECT audio_deleted_at IS NOT NULL FROM meeting WHERE source_id = ?1",
            [target_id.to_string()],
            |row| row.get::<_, bool>(0),
        )?
    {
        return Err(StorageError::MeetingAudioDeleted);
    }
    Ok(())
}

fn load_job(conn: &Connection, id: Id) -> Result<Job> {
    conn.query_row(
        &format!("SELECT {JOB_COLUMNS} FROM job WHERE id = ?1"),
        [id.to_string()],
        job_row,
    )
    .optional()?
    .ok_or_else(|| StorageError::not_found("job", id))
}

fn query_jobs(conn: &Connection, filter: &str, param: Option<String>) -> Result<Vec<Job>> {
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT {JOB_COLUMNS} FROM job WHERE {filter} ORDER BY created_at, id"
    ))?;
    let rows = match param {
        Some(param) => stmt.query_map([param], job_row)?,
        None => stmt.query_map([], job_row)?,
    };
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// SQL list of the kinds, for an `IN (…)` filter. Kinds are fixed identifiers, never user input.
fn kinds_list(kinds: &[JobKind]) -> String {
    kinds
        .iter()
        .map(|kind| format!("'{}'", kind.as_str()))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Repairs the state left by a process that stopped without finishing its work. Only the
/// owner of the library calls it, when opening it, so nothing else can be running.
pub(super) fn recover(conn: &mut Connection, now: Timestamp) -> Result<Recovery> {
    let tx = conn.transaction()?;
    let running = query_jobs(&tx, "state = 'running'", None)?;
    let mut recovery = Recovery::default();
    for job in running {
        if job.attempts >= job.max_attempts {
            tx.execute(
                "UPDATE job SET state = 'failed', error_code = ?2, error_detail = NULL,
                     updated_at = ?3, finished_at = ?3 WHERE id = ?1",
                params![job.id.to_string(), JOB_ERROR_INTERRUPTED, now],
            )?;
            super::replies::forget_for_job(&tx, job.id)?;
            // Its handler never recorded the failure: without this the meeting would stay
            // `processing`, with nothing left to run.
            if job.kind == JobKind::Transcribe
                && let Some(meeting) = job.target_id
            {
                tx.execute(
                    "UPDATE meeting SET status = 'failed', error_code = ?2
                     WHERE source_id = ?1 AND status = 'processing'",
                    params![meeting.to_string(), JOB_ERROR_INTERRUPTED],
                )?;
            }
            recovery.failed_jobs.push(job.id);
        } else {
            tx.execute(
                "UPDATE job SET state = 'queued', updated_at = ?2 WHERE id = ?1",
                params![job.id.to_string(), now],
            )?;
            recovery.requeued_jobs.push(job.id);
        }
    }
    // Shells before #199 wrote `processing` and queued the transcription in two steps; a
    // crash between them left the meeting waiting for a job that never comes. Only that
    // gap is repaired: a meeting with any transcription job, even a cancelled or failed
    // one, is left as it is.
    let orphaned: Vec<Id> = {
        let mut stmt = tx.prepare(
            "SELECT m.source_id FROM meeting m JOIN source s ON s.id = m.source_id
             WHERE m.status = 'processing' AND s.deleted_at IS NULL AND m.audio_deleted_at IS NULL
               AND NOT EXISTS (SELECT 1 FROM job j WHERE j.kind = 'transcribe' AND j.target_id = m.source_id)
             ORDER BY m.source_id",
        )?;
        stmt.query_map([], |row| id_column(row, 0))?
            .collect::<rusqlite::Result<_>>()?
    };
    for id in orphaned {
        recovery
            .missing_transcriptions
            .push(insert_job(&tx, JobKind::Transcribe, id, now)?);
    }
    let recordings: Vec<String> = {
        let mut stmt = tx.prepare(
            "SELECT source_id FROM meeting WHERE status = 'recording' ORDER BY source_id",
        )?;
        stmt.query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?
    };
    for id in recordings {
        tx.execute(
            "UPDATE meeting SET status = 'failed', error_code = ?2 WHERE source_id = ?1",
            params![id, meeting_error::RECORDING_INTERRUPTED],
        )?;
        tx.execute(
            "UPDATE source SET updated_at = ?2 WHERE id = ?1",
            params![id, now],
        )?;
        recovery.interrupted_recordings.push(super::parse_id(&id)?);
    }
    // A run of the curator cut short wrote nothing: its changes are written with its end,
    // in one transaction (#174). Its job, handled above, either goes back in the queue
    // and starts a new run, or, if that was its last attempt, fails as interrupted.
    tx.execute(
        "UPDATE curation SET state = 'failed', finished_at = ?1 WHERE state = 'running'",
        [now],
    )?;
    tx.commit()?;
    // Housekeeping, after the repairs: it never stops the library from opening.
    if let Err(err) = super::replies::forget_unused(conn, now) {
        crate::diagnostic!(
            "WARN",
            "cannot forget the curator replies no job will use: {}",
            err.code()
        );
    }
    Ok(recovery)
}

impl Library {
    /// What opening the library repaired from a run that did not stop cleanly.
    pub fn recovery(&self) -> &Recovery {
        &self.recovery
    }

    /// Queues a job on a source. If the same kind of job is already queued or running for
    /// that source, returns it instead of adding another. A transcription of a meeting
    /// whose audio was deleted is refused with [`StorageError::MeetingAudioDeleted`].
    pub fn enqueue_job(&mut self, kind: JobKind, target_id: Id) -> Result<Job> {
        if !kind.has_target() {
            return Err(StorageError::Invalid("this job has no target"));
        }
        let now = self.now();
        let tx = self.conn.savepoint()?;
        if kind == JobKind::WritePage {
            let page: Option<String> = tx
                .query_row(
                    "SELECT id FROM page WHERE id = ?1",
                    [target_id.to_string()],
                    |row| row.get(0),
                )
                .optional()?;
            if page.is_none() {
                return Err(StorageError::not_found("page", target_id));
            }
        } else {
            let source = super::sources::load_source(&tx, target_id)?;
            if source.deleted_at.is_some() {
                return Err(StorageError::not_found("source", target_id));
            }
            if matches!(kind, JobKind::Transcribe | JobKind::DeleteAudio)
                && source.kind != SourceKind::Meeting
            {
                return Err(StorageError::Invalid("this job only applies to meetings"));
            }
            check_audio(&tx, kind, target_id)?;
        }
        let existing = tx
            .query_row(
                &format!(
                    "SELECT {JOB_COLUMNS} FROM job
                     WHERE kind = ?1 AND target_id = ?2 AND state IN ('queued', 'running')"
                ),
                params![kind.as_str(), target_id.to_string()],
                job_row,
            )
            .optional()?;
        let job = match existing {
            Some(job) => job,
            None => {
                let id = insert_job(&tx, kind, target_id, now)?;
                load_job(&tx, id)?
            }
        };
        tx.commit()?;
        Ok(job)
    }

    /// Queues a job with no target (the `maintain` pass). If one is already queued or
    /// running, returns it instead of adding another: there is never more than one.
    pub fn enqueue_pass(&mut self, kind: JobKind) -> Result<Job> {
        if kind.has_target() {
            return Err(StorageError::Invalid("this job needs a target"));
        }
        let now = self.now();
        let tx = self.conn.savepoint()?;
        let existing = tx
            .query_row(
                &format!(
                    "SELECT {JOB_COLUMNS} FROM job
                     WHERE kind = ?1 AND target_id IS NULL AND state IN ('queued', 'running')"
                ),
                [kind.as_str()],
                job_row,
            )
            .optional()?;
        let job = match existing {
            Some(job) => job,
            None => {
                let id = new_id();
                tx.execute(
                    "INSERT INTO job (id, kind, target_id, state, max_attempts, run_after, created_at, updated_at)
                     VALUES (?1, ?2, NULL, 'queued', ?3, ?4, ?4, ?4)",
                    params![id.to_string(), kind.as_str(), JOB_MAX_ATTEMPTS, now],
                )?;
                load_job(&tx, id)?
            }
        };
        tx.commit()?;
        Ok(job)
    }

    /// When the last job of `kind` with no target finished (done, failed or cancelled),
    /// if one ever did.
    pub fn last_pass_finished(&self, kind: JobKind) -> Result<Option<Timestamp>> {
        Ok(self.conn.query_row(
            "SELECT MAX(finished_at) FROM job WHERE kind = ?1 AND target_id IS NULL",
            [kind.as_str()],
            |row| row.get(0),
        )?)
    }

    /// The last job of `kind` with no target, the newest first, whatever its state.
    pub fn last_pass(&self, kind: JobKind) -> Result<Option<Job>> {
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT {JOB_COLUMNS} FROM job WHERE kind = ?1 AND target_id IS NULL
                     ORDER BY created_at DESC, id DESC LIMIT 1"
                ),
                [kind.as_str()],
                job_row,
            )
            .optional()?)
    }

    /// Whether work should go before the running job `running`: another job due now on a
    /// source that is not in the trash, or a meeting being recorded. A long pass checks it
    /// between its steps and gives the queue back.
    pub fn other_work_waits(&self, running: Id) -> Result<bool> {
        let now = self.now();
        Ok(self.conn.query_row(
            "SELECT EXISTS (
                 SELECT 1 FROM job LEFT JOIN source s ON s.id = job.target_id
                 WHERE job.state = 'queued' AND job.run_after <= ?1 AND job.id <> ?2
                   AND s.deleted_at IS NULL)
             OR EXISTS (SELECT 1 FROM meeting WHERE status = 'recording')",
            params![now, running.to_string()],
            |row| row.get(0),
        )?)
    }

    /// A job by id.
    pub fn job(&self, id: Id) -> Result<Job> {
        load_job(&self.conn, id)
    }

    /// Queued and running jobs, oldest first.
    pub fn active_jobs(&self) -> Result<Vec<Job>> {
        query_jobs(&self.conn, "state IN ('queued', 'running')", None)
    }

    /// [`Library::active_jobs`] without those on a source in the trash, which wait for
    /// it and are not shown as work to do (#171). Jobs on a page, and a job with no
    /// target, are kept.
    pub fn active_jobs_outside_the_trash(&self) -> Result<Vec<Job>> {
        query_jobs(
            &self.conn,
            "state IN ('queued', 'running') AND NOT EXISTS (
                 SELECT 1 FROM source s WHERE s.id = job.target_id AND s.deleted_at IS NOT NULL)",
            None,
        )
    }

    /// The failures the interface still offers to try again, also after a restart (#380):
    /// for each kind of job and target, the latest job when it failed (so no later job of
    /// that kind on that target superseded it, done or not), that failed in the last
    /// [`FAILED_JOBS_MAX_AGE_MS`]; the newest [`FAILED_JOBS_MAX`] of them, oldest first.
    /// Those on a source in the trash are left out, as they are from the active jobs.
    pub fn recent_failed_jobs(&self) -> Result<Vec<Job>> {
        let since = self.now().saturating_sub(FAILED_JOBS_MAX_AGE_MS);
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {JOB_COLUMNS} FROM job
             WHERE state = 'failed' AND finished_at >= ?1
               AND NOT EXISTS (
                   SELECT 1 FROM job later
                   WHERE later.kind = job.kind AND later.target_id IS job.target_id
                     AND (later.created_at > job.created_at
                          OR (later.created_at = job.created_at AND later.id > job.id)))
               AND NOT EXISTS (
                   SELECT 1 FROM source s WHERE s.id = job.target_id AND s.deleted_at IS NOT NULL)
             ORDER BY finished_at DESC, id DESC LIMIT ?2"
        ))?;
        let mut jobs = stmt
            .query_map(params![since, FAILED_JOBS_MAX], job_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        jobs.reverse();
        Ok(jobs)
    }

    /// Every job of a source, oldest first.
    pub fn jobs_for(&self, target_id: Id) -> Result<Vec<Job>> {
        query_jobs(&self.conn, "target_id = ?1", Some(target_id.to_string()))
    }

    /// Takes the next due job of one of `kinds` and marks it running. Jobs on sources in
    /// the trash wait until the source is restored (or purged with it); jobs on a page,
    /// and a job with no target, run whenever they are due.
    pub fn claim_job(&mut self, kinds: &[JobKind]) -> Result<Option<Job>> {
        if kinds.is_empty() {
            return Ok(None);
        }
        let now = self.now();
        let tx = self.conn.savepoint()?;
        let next: Option<String> = tx
            .query_row(
                &format!(
                    "SELECT job.id FROM job LEFT JOIN source ON source.id = job.target_id
                     WHERE job.state = 'queued' AND job.run_after <= ?1
                       AND job.kind IN ({}) AND source.deleted_at IS NULL
                     ORDER BY job.run_after, job.created_at, job.id LIMIT 1",
                    kinds_list(kinds)
                ),
                [now],
                |row| row.get(0),
            )
            .optional()?;
        let Some(id) = next else {
            return Ok(None);
        };
        tx.execute(
            "UPDATE job SET state = 'running', attempts = attempts + 1, updated_at = ?2 WHERE id = ?1",
            params![id, now],
        )?;
        let job = load_job(&tx, super::parse_id(&id)?)?;
        tx.commit()?;
        Ok(Some(job))
    }

    /// When the next queued job of one of `kinds` becomes due, if any.
    pub fn next_job_due(&self, kinds: &[JobKind]) -> Result<Option<Timestamp>> {
        if kinds.is_empty() {
            return Ok(None);
        }
        Ok(self.conn.query_row(
            &format!(
                "SELECT MIN(job.run_after) FROM job LEFT JOIN source ON source.id = job.target_id
                 WHERE job.state = 'queued' AND job.kind IN ({}) AND source.deleted_at IS NULL",
                kinds_list(kinds)
            ),
            [],
            |row| row.get(0),
        )?)
    }

    /// Marks a running job as done. A job cancelled meanwhile stays cancelled.
    pub fn finish_job(&mut self, id: Id) -> Result<Job> {
        let now = self.now();
        self.conn.execute(
            "UPDATE job SET state = 'done', error_code = NULL, error_detail = NULL,
                 updated_at = ?2, finished_at = ?2
             WHERE id = ?1 AND state = 'running'",
            params![id.to_string(), now],
        )?;
        load_job(&self.conn, id)
    }

    /// Records a failed attempt of a running job. A retryable error puts it back in the
    /// queue after [`retry_delay`] while attempts are left; otherwise it is marked failed.
    pub fn fail_job(
        &mut self,
        id: Id,
        error_code: &str,
        error_detail: &str,
        retryable: bool,
    ) -> Result<Job> {
        let now = self.now();
        let job = load_job(&self.conn, id)?;
        if job.state != JobState::Running {
            return Ok(job);
        }
        if retryable && job.attempts < job.max_attempts {
            self.conn.execute(
                "UPDATE job SET state = 'queued', run_after = ?2, error_code = ?3, error_detail = ?4,
                     updated_at = ?5 WHERE id = ?1",
                params![
                    id.to_string(),
                    now + retry_delay(job.attempts),
                    error_code,
                    error_detail,
                    now
                ],
            )?;
        } else {
            let tx = self.conn.savepoint()?;
            tx.execute(
                "UPDATE job SET state = 'failed', error_code = ?2, error_detail = ?3,
                     updated_at = ?4, finished_at = ?4 WHERE id = ?1",
                params![id.to_string(), error_code, error_detail, now],
            )?;
            // Failed for good: the replies kept for a retry of its source go (#174), unless
            // it failed on a bad reply of the model, which a retry by the user asks again
            // without paying for the others (#342).
            if !super::replies::kept_after(error_code) {
                super::replies::forget_for_job(&tx, id)?;
            }
            tx.commit()?;
        }
        load_job(&self.conn, id)
    }

    /// Puts a running job back in the queue without counting the attempt, because the app
    /// is stopping, not because the job failed. It keeps its place in the queue.
    pub fn release_job(&mut self, id: Id) -> Result<Job> {
        let now = self.now();
        self.conn.execute(
            "UPDATE job SET state = 'queued', attempts = MAX(attempts - 1, 0), updated_at = ?2
             WHERE id = ?1 AND state = 'running'",
            params![id.to_string(), now],
        )?;
        load_job(&self.conn, id)
    }

    /// Puts a running job back in the queue until `until`, without counting the attempt,
    /// because something outside it must change first (the monthly budget). The error is
    /// kept, so the interface can say why it waits.
    pub fn pause_job(
        &mut self,
        id: Id,
        until: Timestamp,
        error_code: &str,
        error_detail: &str,
    ) -> Result<Job> {
        let now = self.now();
        self.conn.execute(
            "UPDATE job SET state = 'queued', attempts = MAX(attempts - 1, 0), run_after = ?2,
                 error_code = ?3, error_detail = ?4, updated_at = ?5
             WHERE id = ?1 AND state = 'running'",
            params![
                id.to_string(),
                until.max(now),
                error_code,
                error_detail,
                now
            ],
        )?;
        load_job(&self.conn, id)
    }

    /// Makes the jobs paused by the budget due now, after the budget settings changed:
    /// they run again, and pause again if the budget still refuses them.
    pub(super) fn resume_budget_paused_jobs(&mut self) -> Result<usize> {
        let now = self.now();
        Ok(self.conn.execute(
            "UPDATE job SET run_after = ?2, updated_at = ?2
             WHERE state = 'queued' AND error_code = ?1 AND run_after > ?2",
            params![JOB_ERROR_BUDGET_EXCEEDED, now],
        )?)
    }

    /// Makes the jobs that waited for a task's model due now, after a model was chosen:
    /// they run again, and wait again if their own task still has none.
    pub(super) fn resume_jobs_waiting_for_model(&mut self) -> Result<usize> {
        let now = self.now();
        Ok(self.conn.execute(
            "UPDATE job SET run_after = ?2, updated_at = ?2
             WHERE state = 'queued' AND error_code = ?1 AND run_after > ?2",
            params![JOB_ERROR_NO_MODEL, now],
        )?)
    }

    /// Cancels a queued or running job. A running job is told to stop by the runner.
    ///
    /// A cancelled transcription marks its meeting, if it is `processing` and not in the
    /// trash, `failed` with [`crate::transcription::error_code::CANCELLED`], in the same
    /// transaction: the job may never reach its handler (cancelled in the queue, or as
    /// the runner starts it), and the meeting would stay `processing` for good (#222).
    /// This is the only place that marks a cancelled transcription: its handler sets
    /// `processing` only while the job is still `running`, and records no failure once it
    /// is not ([`crate::jobs::Transcribe`]).
    pub fn cancel_job(&mut self, id: Id) -> Result<Job> {
        let now = self.now();
        let tx = self.conn.savepoint()?;
        let job = load_job(&tx, id)?;
        if !job.is_active() {
            return Err(StorageError::Invalid(
                "only queued or running jobs can be cancelled",
            ));
        }
        tx.execute(
            "UPDATE job SET state = 'cancelled', updated_at = ?2, finished_at = ?2 WHERE id = ?1",
            params![id.to_string(), now],
        )?;
        if job.kind == JobKind::Transcribe
            && let Some(meeting) = job.target_id
        {
            let marked = tx.execute(
                "UPDATE meeting SET status = 'failed', error_code = ?2
                 WHERE source_id = ?1 AND status = 'processing'
                   AND EXISTS (SELECT 1 FROM source s WHERE s.id = ?1 AND s.deleted_at IS NULL)",
                params![
                    meeting.to_string(),
                    crate::transcription::error_code::CANCELLED
                ],
            )?;
            if marked > 0 {
                super::sources::touch_source(&tx, meeting, now)?;
            }
        }
        let job = load_job(&tx, id)?;
        tx.commit()?;
        Ok(job)
    }

    /// Queues a failed or cancelled job again, with all its attempts and no error: what
    /// stopped it is in the past. An error kept would say why the job waits when it
    /// does not: [`JOB_ERROR_SOURCE_IN_TRASH`] would hide a job on a live source from
    /// the interface, the budget's code would show it paused (#200). On a source in the
    /// trash, the job gets [`JOB_ERROR_SOURCE_IN_TRASH`]: it waits for the restore. Like
    /// [`enqueue_job`](Self::enqueue_job), refuses a transcription whose audio was deleted.
    pub fn retry_job(&mut self, id: Id) -> Result<Job> {
        let now = self.now();
        let job = load_job(&self.conn, id)?;
        if !matches!(job.state, JobState::Failed | JobState::Cancelled) {
            return Err(StorageError::Invalid(
                "only failed or cancelled jobs can be retried",
            ));
        }
        if let Some(target_id) = job.target_id {
            check_audio(&self.conn, job.kind, target_id)?;
        }
        // A job on a source in the trash waits for it with the code that says so, which
        // the restore clears: without it the job would look due, shown and counted as
        // work to do (#200).
        let duplicate = self.conn.execute(
            "UPDATE job SET state = 'queued', attempts = 0, run_after = ?2, updated_at = ?2,
                 finished_at = NULL, error_detail = NULL,
                 error_code = CASE WHEN EXISTS (SELECT 1 FROM source s
                                                WHERE s.id = job.target_id
                                                  AND s.deleted_at IS NOT NULL)
                              THEN ?3 END
             WHERE id = ?1",
            params![id.to_string(), now, JOB_ERROR_SOURCE_IN_TRASH],
        );
        match duplicate {
            Ok(_) => load_job(&self.conn, id),
            Err(rusqlite::Error::SqliteFailure(err, _))
                if err.code == rusqlite::ErrorCode::ConstraintViolation =>
            {
                Err(StorageError::Invalid("the same job is already queued"))
            }
            Err(err) => Err(err.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_delay_doubles_up_to_a_limit() {
        assert_eq!(retry_delay(1), 30_000);
        assert_eq!(retry_delay(2), 60_000);
        assert_eq!(retry_delay(3), 120_000);
        assert_eq!(retry_delay(10), JOB_RETRY_MAX_MS);
        assert_eq!(retry_delay(u32::MAX), JOB_RETRY_MAX_MS);
        assert_eq!(retry_delay(0), 30_000);
    }
}
