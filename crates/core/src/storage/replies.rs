//! The replies of a curator run that did not finish, kept so that a retry of the same
//! version of the source does not pay for them again (#174, table `curation_reply`).
//!
//! They are derived from the source, so they never outlive what they were made for: they
//! go with their curation (and so with the source when it is purged), when a run of any
//! version of the source ends done ([`Library::finish_curation`]), when a curate job of
//! the source fails for good ([`Library::fail_job`], and the recovery after a crash)
//! other than on a bad reply of the model (#342), and when the library opens, a week
//! old, if no queued or running job will use them.
//! Nothing here logs them.

use rusqlite::{Connection, OptionalExtension, params};

use super::{Id, Library, Result, Timestamp};

/// A reply of the curator kept for a retry of its run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeptReply {
    /// The checked JSON reply.
    Reply(String),
    /// The reply was still cut at this output limit after the client's raises.
    CutAt(u32),
}

impl Library {
    /// Keeps `reply` under `key` for the run `curation_id`, replacing what it kept there.
    pub fn keep_curation_reply(
        &mut self,
        curation_id: Id,
        key: &str,
        reply: &KeptReply,
    ) -> Result<()> {
        let (text, cut_at) = match reply {
            KeptReply::Reply(text) => (Some(text.as_str()), None),
            KeptReply::CutAt(limit) => (None, Some(*limit)),
        };
        let now = self.now();
        self.conn.execute(
            "INSERT INTO curation_reply (curation_id, key, reply, cut_at, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (curation_id, key) DO UPDATE
                 SET reply = excluded.reply, cut_at = excluded.cut_at,
                     created_at = excluded.created_at",
            params![curation_id.to_string(), key, text, cut_at, now],
        )?;
        Ok(())
    }

    /// The reply kept under `key` by a run of the version `version_id` that did not end
    /// done, the latest first.
    pub fn kept_curation_reply(&self, version_id: Id, key: &str) -> Result<Option<KeptReply>> {
        let row: Option<(Option<String>, Option<u32>)> = self
            .conn
            .query_row(
                "SELECT r.reply, r.cut_at FROM curation_reply r
                 JOIN curation c ON c.id = r.curation_id
                 WHERE c.version_id = ?1 AND r.key = ?2 AND c.state <> 'done'
                 ORDER BY r.created_at DESC, c.started_at DESC, c.id DESC LIMIT 1",
                params![version_id.to_string(), key],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        Ok(row.and_then(|(reply, cut_at)| match (reply, cut_at) {
            (Some(reply), _) => Some(KeptReply::Reply(reply)),
            (None, Some(limit)) => Some(KeptReply::CutAt(limit)),
            (None, None) => None,
        }))
    }

    /// How many replies are kept for the runs of the versions of `source_id`.
    pub fn kept_curation_replies(&self, source_id: Id) -> Result<usize> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM curation_reply r
             JOIN curation c ON c.id = r.curation_id
             JOIN source_version v ON v.id = c.version_id
             WHERE v.source_id = ?1",
            [source_id.to_string()],
            |row| row.get(0),
        )?;
        Ok(usize::try_from(count).unwrap_or(0))
    }
}

/// Forgets the replies kept for the runs of every version of the source of the run
/// `curation_id`: that run ended done.
pub(super) fn forget_for_source_of(conn: &Connection, curation_id: Id) -> Result<()> {
    conn.execute(
        "DELETE FROM curation_reply WHERE curation_id IN (
             SELECT c.id FROM curation c
             JOIN source_version v ON v.id = c.version_id
             WHERE v.source_id = (
                 SELECT v2.source_id FROM curation c2
                 JOIN source_version v2 ON v2.id = c2.version_id
                 WHERE c2.id = ?1))",
        [curation_id.to_string()],
    )?;
    Ok(())
}

/// How long a reply is kept when no queued or running job will use it.
const UNUSED_REPLY_MAX_AGE_MS: Timestamp = 7 * 24 * 60 * 60 * 1000;

/// Forgets the replies older than [`UNUSED_REPLY_MAX_AGE_MS`] whose run has no queued or
/// running job: a job cancelled and never retried, a run of no job, or replies under
/// keys no request makes any more (after a new prompt version). Returns how many went.
pub(super) fn forget_unused(conn: &Connection, now: Timestamp) -> Result<usize> {
    Ok(conn.execute(
        "DELETE FROM curation_reply
         WHERE created_at < ?1 AND curation_id IN (
             SELECT c.id FROM curation c LEFT JOIN job j ON j.id = c.job_id
             WHERE j.id IS NULL OR j.state NOT IN ('queued', 'running'))",
        [now - UNUSED_REPLY_MAX_AGE_MS],
    )?)
}

/// Whether the replies of a curate job that failed for good with `error_code` are kept:
/// it failed on a bad reply of the model (empty, not JSON, off the schema, degenerate),
/// which is never kept, so a retry by the user asks that request again and reuses the
/// replies already paid for (#342). They can only serve the same version of the source
/// with the same provider, model, prompt version and requests (the key), each is checked
/// again before it is used, and when the library opens they go a week after they were
/// kept if nobody retried the job ([`forget_unused`]).
pub(super) fn kept_after(error_code: &str) -> bool {
    crate::providers::error_code::BAD_CONTENT.contains(&error_code)
}

/// Forgets the replies kept for the runs of every version of the source of the curate job
/// `job_id`: it failed for good, other than on a bad reply ([`kept_after`]). Those of the
/// runs of earlier jobs go too, since a run reuses any reply kept for its version, and a
/// retry by the user must not be failed again by a reply it would reuse.
pub(super) fn forget_for_job(conn: &Connection, job_id: Id) -> Result<()> {
    conn.execute(
        "DELETE FROM curation_reply WHERE curation_id IN (
             SELECT c.id FROM curation c
             JOIN source_version v ON v.id = c.version_id
             WHERE v.source_id = (
                 SELECT target_id FROM job WHERE id = ?1 AND kind = 'curate'))",
        [job_id.to_string()],
    )?;
    Ok(())
}
