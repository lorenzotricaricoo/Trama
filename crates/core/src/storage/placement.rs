//! What the curator's read that places items reads and remembers (#335): the items of a
//! source with several projects that have none, and the sources it read already. The
//! read itself lives in `crate::curator::placement`.
//!
//! A source is **due** when it belongs to two or more projects ([`Library::source_project_ids`]),
//! has items first said in it without a project that the user did not set (or take
//! away), its current version was read by the curator (a run `done`), and it was not
//! read for these projects already. What was read is remembered in the table of the
//! checks the curator remembers (`maintenance_check`, no new table): the subject
//! `place_items <source id>`, and as basis the source's projects, sorted. A read records
//! it whatever it placed: the source is read again only once its projects change. A run
//! of the curator on the source that leaves it with several projects records it too, but
//! only when every item still to place was created by that run (its extraction chose to
//! leave it without a project): an item found again keeps the project it had, whatever
//! the extraction said, so one without a project is still read.

use rusqlite::{OptionalExtension, params};

use super::knowledge::{ChangeOutcome, CurationState, ItemWithEvidence, Project};
use super::{Id, Library, Result, changes, id_column};

/// The subject of a source's read in `maintenance_check`.
pub fn placement_subject(source_id: Id) -> String {
    format!("place_items {source_id}")
}

/// What a read of a source would place.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemsToPlace {
    pub source_id: Id,
    /// The source's projects (merges followed), in the order of the assignments.
    pub projects: Vec<Project>,
    /// The items to place, oldest first, with their quotes shown.
    pub items: Vec<ItemWithEvidence>,
    /// What a read of them records ([`Library::placement_basis`]).
    pub basis: String,
}

impl Library {
    /// The projects a source belongs to, merges followed, each once, in the order of the
    /// assignments; removed projects left out, archived ones kept.
    pub fn source_project_ids(&self, source_id: Id) -> Result<Vec<Id>> {
        Ok(changes::source_projects(&self.conn, source_id)?
            .into_iter()
            .map(|(root, _)| root)
            .collect())
    }

    /// What a read of the source's items records: its projects, sorted.
    pub fn placement_basis(&self, source_id: Id) -> Result<String> {
        let mut ids: Vec<String> = self
            .source_project_ids(source_id)?
            .iter()
            .map(ToString::to_string)
            .collect();
        ids.sort();
        Ok(ids.join(" "))
    }

    /// The basis recorded by the last read of the source, if any.
    fn placement_read(&self, source_id: Id) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT basis FROM maintenance_check WHERE subject = ?1",
                [placement_subject(source_id)],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// What a read of the source would place, when it is due (see the module
    /// documentation); `None` otherwise.
    pub fn items_to_place(&self, source_id: Id) -> Result<Option<ItemsToPlace>> {
        if self.source(source_id)?.deleted_at.is_some() {
            return Ok(None);
        }
        let project_ids = self.source_project_ids(source_id)?;
        if project_ids.len() < 2 {
            return Ok(None);
        }
        let basis = self.placement_basis(source_id)?;
        if self.placement_read(source_id)?.as_deref() == Some(basis.as_str()) {
            return Ok(None);
        }
        let Some(version) = self.current_version(source_id)? else {
            return Ok(None);
        };
        if !self
            .curations(version.id)?
            .iter()
            .any(|c| c.state == CurationState::Done)
        {
            return Ok(None);
        }
        let ids = changes::items_to_place(&self.conn, source_id)?;
        if ids.is_empty() {
            return Ok(None);
        }
        let items = ids
            .into_iter()
            .map(|id| self.item(id))
            .collect::<Result<Vec<_>>>()?;
        let projects = project_ids
            .into_iter()
            .map(|id| self.project(id))
            .collect::<Result<Vec<_>>>()?;
        Ok(Some(ItemsToPlace {
            source_id,
            projects,
            items,
            basis,
        }))
    }

    /// The sources whose items a read should place now ([`Library::items_to_place`]),
    /// leaving out those with a `curate` job queued or running, and those whose last
    /// `curate` job failed or was cancelled: a read that failed for good is not queued
    /// again and again; the user's retry, or the next run on the source, reads it.
    pub fn sources_to_place(&self) -> Result<Vec<Id>> {
        let candidates: Vec<Id> = {
            let mut stmt = self.conn.prepare_cached(
                "SELECT a.source_id FROM assignment a JOIN source s ON s.id = a.source_id
                 WHERE a.removed_at IS NULL AND s.deleted_at IS NULL
                   AND NOT EXISTS (
                       SELECT 1 FROM job j
                       WHERE j.id = (SELECT MAX(id) FROM job
                                     WHERE kind = 'curate' AND target_id = s.id)
                         AND j.state IN ('queued', 'running', 'failed', 'cancelled'))
                 GROUP BY a.source_id HAVING COUNT(*) >= 2
                 ORDER BY a.source_id",
            )?;
            stmt.query_map([], |row| id_column(row, 0))?
                .collect::<rusqlite::Result<_>>()?
        };
        let mut due = Vec::new();
        for source in candidates {
            if self.items_to_place(source)?.is_some() {
                due.push(source);
            }
        }
        Ok(due)
    }

    /// Records that the source's items were read for the projects of `basis`, by `model`:
    /// the source is not read again until its projects change.
    pub fn record_placement_read(&mut self, source_id: Id, basis: &str, model: &str) -> Result<()> {
        let now = self.now();
        self.conn.execute(
            "INSERT INTO maintenance_check (subject, basis, model, confidence, checked_at)
             VALUES (?1, ?2, ?3, NULL, ?4)
             ON CONFLICT (subject) DO UPDATE SET basis = excluded.basis, model = excluded.model,
                 confidence = NULL, checked_at = excluded.checked_at",
            params![placement_subject(source_id), basis, model, now],
        )?;
        Ok(())
    }

    /// After the run `curation_id` of the curator on a source that leaves it with several
    /// projects: records them as read when every item still to place was created by that
    /// run, whose extraction chose to leave it without a project. An item found again
    /// keeps the project it had (none), whatever the extraction said: when one of them is
    /// still to place, nothing is recorded, and the sweep reads the source.
    pub fn record_placement_after_curation(
        &mut self,
        source_id: Id,
        curation_id: Id,
        model: &str,
    ) -> Result<()> {
        if self.source_project_ids(source_id)?.len() < 2 {
            return Ok(());
        }
        for item in changes::items_to_place(&self.conn, source_id)? {
            let created_by_this_run: bool = self.conn.query_row(
                "SELECT EXISTS (SELECT 1 FROM change
                                WHERE target_kind = 'item' AND target_id = ?1
                                  AND operation = 'create' AND undoes_id IS NULL
                                  AND curation_id = ?2)",
                params![item.to_string(), curation_id.to_string()],
                |row| row.get(0),
            )?;
            if !created_by_this_run {
                return Ok(());
            }
        }
        let basis = self.placement_basis(source_id)?;
        self.record_placement_read(source_id, &basis, model)
    }

    /// Places an item without a project in one of its source's projects, as a change by
    /// the curator that records `model` and `confidence` and depends on the assignment
    /// that brings the project. Skipped when the item is no longer one to place or the
    /// user undid the same change; refused (`Invalid`) for a project the source does not
    /// belong to.
    pub fn place_item(
        &mut self,
        source_id: Id,
        item_id: Id,
        project_id: Id,
        model: &str,
        confidence: f64,
    ) -> Result<ChangeOutcome> {
        let now = self.now();
        let tx = self.conn.savepoint()?;
        let outcome =
            changes::place_item(&tx, now, source_id, item_id, project_id, model, confidence)?;
        tx.commit()?;
        Ok(outcome)
    }
}
