//! Pages: the written overview of a project or a person, versioned like a source
//! (`docs/architecture/data-model.md`, Page).
//!
//! A page exists once a change touches its subject: every change marks the pages it
//! touches stale ([`super::changes`]) and, when a model is chosen for the `page_writing`
//! task, queues a `write_page` job on the page, debounced: each new change moves the job
//! [`PAGE_WRITE_DELAY_MS`] later, but never more than [`PAGE_WRITE_MAX_DELAY_MS`] after
//! the page went stale, so a burst of curations rewrites the page once. Pages left stale
//! without a job (no model at the time, or a change while the job was running) are found
//! by the runner's sweep ([`Library::pages_to_write`]).
//!
//! A version never changes once written. Its body is Markdown with one section per
//! heading; each statement is one line ending with the ids of its citations, which are
//! also stored as `page_citation` rows. `sections` keeps the fingerprint of what each
//! section was written from, so the next version copies the sections whose inputs did not
//! change.

use std::collections::BTreeMap;

use rusqlite::{Connection, OptionalExtension, Row, params};

use super::{
    Id, JOB_MAX_ATTEMPTS, Library, ModelTask, Result, StorageError, Timestamp, enum_column,
    id_column, new_id,
};

/// How long a stale page waits for more changes before it is written again.
pub const PAGE_WRITE_DELAY_MS: i64 = 2 * 60 * 1000;

/// Longest a stale page waits while changes keep coming.
pub const PAGE_WRITE_MAX_DELAY_MS: i64 = 15 * 60 * 1000;

/// Delay before a stale page whose write failed or was cancelled is tried again
/// ([`Library::pages_to_write`]); it doubles after each failed write.
pub const PAGE_RETRY_BASE_MS: i64 = 60 * 60 * 1000;

/// Failed or cancelled writes of a page, since it went stale, after which it is no longer
/// tried again on its own: it waits for a change, or for the user's *Try again*. With the
/// delays of [`page_retry_delay`], the last retry comes seven hours after the first
/// failure.
pub const PAGE_WRITE_MAX_FAILURES: u32 = 4;

/// Delay before writing a stale page again after its `failures`-th failed or cancelled
/// write: one hour, then two, then four.
pub fn page_retry_delay(failures: u32) -> i64 {
    PAGE_RETRY_BASE_MS << failures.saturating_sub(1).min(20)
}

text_enum! {
    /// What a page is about.
    PageSubject {
        Project = "project",
        Person = "person",
    }
}

/// The page of a project or a person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    pub id: Id,
    pub subject_kind: PageSubject,
    pub subject_id: Id,
    /// Set when something the page shows changed after its last version was written.
    pub stale_since: Option<Timestamp>,
    pub created_at: Timestamp,
}

/// What a statement of a page cites: an item, or one quote.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PageCitation {
    Item(Id),
    Evidence(Id),
}

impl PageCitation {
    /// The marker written in the body after a statement: `[item:<id>]` or
    /// `[evidence:<id>]`.
    pub fn marker(self) -> String {
        match self {
            Self::Item(id) => format!("[item:{id}]"),
            Self::Evidence(id) => format!("[evidence:{id}]"),
        }
    }

    /// Reads a marker written by [`PageCitation::marker`].
    pub fn parse_marker(text: &str) -> Option<Self> {
        let inner = text.strip_prefix('[')?.strip_suffix(']')?;
        let (kind, id) = inner.split_once(':')?;
        let id = Id::parse_str(id).ok()?;
        match kind {
            "item" => Some(Self::Item(id)),
            "evidence" => Some(Self::Evidence(id)),
            _ => None,
        }
    }
}

/// A version of a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageVersion {
    pub id: Id,
    pub page_id: Id,
    /// 1 for the first version.
    pub number: u32,
    /// Markdown, one section per heading.
    pub body: String,
    /// The app's language when it was written.
    pub language: String,
    pub model: String,
    pub prompt_version: String,
    /// Fingerprint of the inputs of each section, by section key.
    pub sections: BTreeMap<String, String>,
    pub created_at: Timestamp,
}

/// A version to write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPageVersion {
    pub body: String,
    pub language: String,
    pub model: String,
    pub prompt_version: String,
    pub sections: BTreeMap<String, String>,
    /// Every citation of the body, each once.
    pub citations: Vec<PageCitation>,
}

const PAGE_COLUMNS: &str = "id, subject_kind, subject_id, stale_since, created_at";
const VERSION_COLUMNS: &str =
    "id, page_id, number, body, language, model, prompt_version, sections, created_at";

fn page_row(row: &Row<'_>) -> rusqlite::Result<Page> {
    Ok(Page {
        id: id_column(row, 0)?,
        subject_kind: enum_column(row, 1)?,
        subject_id: id_column(row, 2)?,
        stale_since: row.get(3)?,
        created_at: row.get(4)?,
    })
}

fn version_row(row: &Row<'_>) -> rusqlite::Result<PageVersion> {
    let sections: String = row.get(7)?;
    let sections = serde_json::from_str(&sections).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(7, rusqlite::types::Type::Text, err.into())
    })?;
    Ok(PageVersion {
        id: id_column(row, 0)?,
        page_id: id_column(row, 1)?,
        number: row.get(2)?,
        body: row.get(3)?,
        language: row.get(4)?,
        model: row.get(5)?,
        prompt_version: row.get(6)?,
        sections,
        created_at: row.get(8)?,
    })
}

fn load_page(conn: &Connection, id: Id) -> Result<Page> {
    conn.query_row(
        &format!("SELECT {PAGE_COLUMNS} FROM page WHERE id = ?1"),
        [id.to_string()],
        page_row,
    )
    .optional()?
    .ok_or_else(|| StorageError::not_found("page", id))
}

/// Whether a model is chosen for the `page_writing` task.
fn page_writer_chosen(conn: &Connection) -> Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM task_model WHERE task = ?1",
            [ModelTask::PageWriting.as_str()],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// Marks a subject's page stale, creating the page if it has none yet, and queues or
/// postpones its `write_page` job when a page writer is chosen (see the module
/// documentation). Called inside the transaction of every change.
pub(super) fn touch_page(
    conn: &Connection,
    now: Timestamp,
    kind: PageSubject,
    subject_id: Id,
) -> Result<()> {
    // The user has no page of their own: their actions show on their projects.
    if kind == PageSubject::Person {
        let is_me: Option<bool> = conn
            .query_row(
                "SELECT is_me FROM person WHERE id = ?1",
                [subject_id.to_string()],
                |row| row.get(0),
            )
            .optional()?;
        if is_me != Some(false) {
            return Ok(());
        }
    }
    conn.prepare_cached(
        "INSERT INTO page (id, subject_kind, subject_id, stale_since, created_at)
         VALUES (?1, ?2, ?3, ?4, ?4)
         ON CONFLICT (subject_kind, subject_id)
         DO UPDATE SET stale_since = CASE
             WHEN page.stale_since IS NULL OR EXISTS (
                 SELECT 1 FROM job j WHERE j.kind = 'write_page' AND j.target_id = page.id
                   AND j.state IN ('failed', 'cancelled') AND j.updated_at >= page.stale_since)
             THEN excluded.stale_since
             ELSE page.stale_since END",
    )?
    .execute(params![
        new_id().to_string(),
        kind.as_str(),
        subject_id.to_string(),
        now
    ])?;
    if !page_writer_chosen(conn)? {
        return Ok(());
    }
    let (page_id, stale_since): (String, Option<Timestamp>) = conn.query_row(
        "SELECT id, stale_since FROM page WHERE subject_kind = ?1 AND subject_id = ?2",
        params![kind.as_str(), subject_id.to_string()],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let since = stale_since.unwrap_or(now);
    let run_after = (now + PAGE_WRITE_DELAY_MS).min(since + PAGE_WRITE_MAX_DELAY_MS);
    let active: Option<(String, String, Option<String>)> = conn
        .query_row(
            "SELECT id, state, error_code FROM job
             WHERE kind = 'write_page' AND target_id = ?1 AND state IN ('queued', 'running')",
            [&page_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    match active {
        None => {
            conn.execute(
                "INSERT INTO job (id, kind, target_id, state, max_attempts, run_after,
                                  created_at, updated_at)
                 VALUES (?1, 'write_page', ?2, 'queued', ?3, ?4, ?5, ?5)",
                params![
                    new_id().to_string(),
                    page_id,
                    JOB_MAX_ATTEMPTS,
                    run_after,
                    now
                ],
            )?;
        }
        // Waiting for more changes: wait a little longer. A paused or retrying job keeps its
        // own deadline.
        Some((id, state, None)) if state == "queued" => {
            conn.execute(
                "UPDATE job SET run_after = ?2, updated_at = ?3 WHERE id = ?1",
                params![id, run_after, now],
            )?;
        }
        // Running: the sweep queues the page again once that run is over.
        Some(_) => {}
    }
    Ok(())
}

impl Library {
    /// A page by id.
    pub fn page(&self, id: Id) -> Result<Page> {
        load_page(&self.conn, id)
    }

    /// The page of a project or a person, if a change ever touched them.
    pub fn page_for(&self, kind: PageSubject, subject_id: Id) -> Result<Option<Page>> {
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT {PAGE_COLUMNS} FROM page WHERE subject_kind = ?1 AND subject_id = ?2"
                ),
                params![kind.as_str(), subject_id.to_string()],
                page_row,
            )
            .optional()?)
    }

    /// Marks a subject's page stale, creating it if needed, as a change would; for
    /// example to write the page of a project the curator has not touched since the page
    /// writer was chosen.
    pub fn mark_page_stale(&mut self, kind: PageSubject, subject_id: Id) -> Result<Page> {
        let now = self.now();
        let tx = self.conn.savepoint()?;
        touch_page(&tx, now, kind, subject_id)?;
        let page = tx.query_row(
            &format!("SELECT {PAGE_COLUMNS} FROM page WHERE subject_kind = ?1 AND subject_id = ?2"),
            params![kind.as_str(), subject_id.to_string()],
            page_row,
        )?;
        tx.commit()?;
        Ok(page)
    }

    /// The versions of a page, the newest first.
    pub fn page_versions(&self, page_id: Id) -> Result<Vec<PageVersion>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {VERSION_COLUMNS} FROM page_version WHERE page_id = ?1 ORDER BY number DESC"
        ))?;
        let rows = stmt.query_map([page_id.to_string()], version_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The newest version of a page.
    pub fn latest_page_version(&self, page_id: Id) -> Result<Option<PageVersion>> {
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT {VERSION_COLUMNS} FROM page_version WHERE page_id = ?1
                     ORDER BY number DESC LIMIT 1"
                ),
                [page_id.to_string()],
                version_row,
            )
            .optional()?)
    }

    /// A version of a page by id.
    pub fn page_version(&self, id: Id) -> Result<PageVersion> {
        self.conn
            .query_row(
                &format!("SELECT {VERSION_COLUMNS} FROM page_version WHERE id = ?1"),
                [id.to_string()],
                version_row,
            )
            .optional()?
            .ok_or_else(|| StorageError::not_found("page version", id))
    }

    /// The citations stored with a version. A quote purged with its source is gone.
    pub fn page_citations(&self, version_id: Id) -> Result<Vec<PageCitation>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT item_id, evidence_id FROM page_citation WHERE page_version_id = ?1
             ORDER BY rowid",
        )?;
        let rows = stmt.query_map([version_id.to_string()], |row| {
            Ok((
                row.get::<_, Option<String>>(0)?,
                row.get::<_, Option<String>>(1)?,
            ))
        })?;
        let mut citations = Vec::new();
        for row in rows {
            match row? {
                (Some(item), _) => citations.push(PageCitation::Item(super::parse_id(&item)?)),
                (None, Some(evidence)) => {
                    citations.push(PageCitation::Evidence(super::parse_id(&evidence)?));
                }
                (None, None) => {}
            }
        }
        Ok(citations)
    }

    /// Takes the stale mark off a page as its writer starts reading, and returns when it
    /// went stale. A change made while the writer runs marks it stale again.
    pub fn take_page_stale(&mut self, page_id: Id) -> Result<Option<Timestamp>> {
        let tx = self.conn.savepoint()?;
        let since = load_page(&tx, page_id)?.stale_since;
        tx.execute(
            "UPDATE page SET stale_since = NULL WHERE id = ?1",
            [page_id.to_string()],
        )?;
        tx.commit()?;
        Ok(since)
    }

    /// Puts back the stale mark taken by [`Library::take_page_stale`] when the writer
    /// fails, unless a change marked the page again meanwhile.
    pub fn restore_page_stale(&mut self, page_id: Id, since: Timestamp) -> Result<()> {
        self.conn.execute(
            "UPDATE page SET stale_since = ifnull(stale_since, ?2) WHERE id = ?1",
            params![page_id.to_string(), since],
        )?;
        Ok(())
    }

    /// Writes a new version of a page, numbered after the last one. An empty version (no
    /// body, sections or citations) says the page has nothing left to say.
    pub fn add_page_version(
        &mut self,
        page_id: Id,
        version: &NewPageVersion,
    ) -> Result<PageVersion> {
        if version.body.trim().is_empty()
            && !(version.sections.is_empty() && version.citations.is_empty())
        {
            return Err(StorageError::Invalid("a page version needs a body"));
        }
        let now = self.now();
        let tx = self.conn.savepoint()?;
        load_page(&tx, page_id)?;
        let number: u32 = tx.query_row(
            "SELECT ifnull(MAX(number), 0) + 1 FROM page_version WHERE page_id = ?1",
            [page_id.to_string()],
            |row| row.get(0),
        )?;
        let id = new_id();
        let sections = serde_json::to_string(&version.sections)
            .map_err(|err| StorageError::Corrupt(err.to_string()))?;
        tx.execute(
            "INSERT INTO page_version (id, page_id, number, body, language, model,
                                       prompt_version, sections, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                id.to_string(),
                page_id.to_string(),
                number,
                version.body,
                version.language,
                version.model,
                version.prompt_version,
                sections,
                now
            ],
        )?;
        {
            let mut insert = tx.prepare_cached(
                "INSERT INTO page_citation (id, page_version_id, item_id, evidence_id)
                 VALUES (?1, ?2, ?3, ?4)",
            )?;
            for citation in &version.citations {
                let (item, evidence) = match citation {
                    PageCitation::Item(id) => (Some(id.to_string()), None),
                    PageCitation::Evidence(id) => (None, Some(id.to_string())),
                };
                insert.execute(params![
                    new_id().to_string(),
                    id.to_string(),
                    item,
                    evidence
                ])?;
            }
        }
        let written = tx.query_row(
            &format!("SELECT {VERSION_COLUMNS} FROM page_version WHERE id = ?1"),
            [id.to_string()],
            version_row,
        )?;
        tx.commit()?;
        Ok(written)
    }

    /// Stale pages that waited [`PAGE_WRITE_DELAY_MS`] without a `write_page` job queued
    /// or running, oldest first: what the runner's sweep queues. None while no model is
    /// chosen for the `page_writing` task.
    ///
    /// A page whose write failed or was cancelled after it went stale is tried again
    /// (#380), since nothing else would write it until a change touches it: after
    /// [`page_retry_delay`] from its last failed write, and only while it failed fewer
    /// than [`PAGE_WRITE_MAX_FAILURES`] times since it went stale, so a page that keeps
    /// failing is not paid for forever. The failed and cancelled `write_page` jobs are the
    /// count: a change that touches the page marks it stale anew ([`touch_page`]), which
    /// starts the count again. No page is tried again while the monthly budget refuses
    /// the calls: its write would only wait in the queue.
    pub fn pages_to_write(&self) -> Result<Vec<Id>> {
        if !page_writer_chosen(&self.conn)? {
            return Ok(Vec::new());
        }
        let now = self.now();
        let settled = now - PAGE_WRITE_DELAY_MS;
        let mut stmt = self.conn.prepare_cached(
            "SELECT p.id, COUNT(j.id), MAX(j.updated_at) FROM page p
             LEFT JOIN job j ON j.kind = 'write_page' AND j.target_id = p.id
                            AND j.state IN ('failed', 'cancelled')
                            AND j.updated_at >= p.stale_since
             WHERE p.stale_since IS NOT NULL AND p.stale_since <= ?1
               AND NOT EXISTS (SELECT 1 FROM job a WHERE a.kind = 'write_page'
                               AND a.target_id = p.id AND a.state IN ('queued', 'running'))
             GROUP BY p.id
             ORDER BY p.stale_since, p.id",
        )?;
        let rows = stmt
            .query_map([settled], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, u32>(1)?,
                    row.get::<_, Option<Timestamp>>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut budget_blocks: Option<bool> = None;
        let mut due = Vec::new();
        for (id, failures, last_failed) in rows {
            if failures > 0 {
                if failures >= PAGE_WRITE_MAX_FAILURES
                    || last_failed.unwrap_or(now) + page_retry_delay(failures) > now
                {
                    continue;
                }
                let blocks = match budget_blocks {
                    Some(blocks) => blocks,
                    None => *budget_blocks.insert(self.budget_status()?.blocks_calls()),
                };
                if blocks {
                    continue;
                }
            }
            due.push(super::parse_id(&id)?);
        }
        Ok(due)
    }
}
