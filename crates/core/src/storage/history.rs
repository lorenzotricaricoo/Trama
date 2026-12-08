//! The history of a page: the changes to a project or a person and to what belongs to
//! them, as the Cronologia drawer lists them (ADR 0009, "What the user can do").
//!
//! A page's history holds the original changes only (not their undos and redos): the
//! state of each says whether its effect is in place, so a row offers *Undo* or *Redo*.

use rusqlite::params;

use std::collections::HashMap;

use super::knowledge::{
    Actor, CHANGE_COLUMNS, Change, ChangeState, EVIDENCE_COLUMNS, Evidence, change_row,
    change_row_at, evidence_row,
};
use super::{Id, Library, Result, Timestamp, id_column};

/// The changes of a project page: the project and the projects merged into it, its items
/// (also those moved in or out, and removed ones), its sources and the notes about them.
const PROJECT_HISTORY: &str = "
    WITH RECURSIVE family (id) AS (
        SELECT ?1
        UNION SELECT p.id FROM project p JOIN family f ON p.merged_into_id = f.id
    ),
    items (id) AS (SELECT id FROM item WHERE project_id IN family),
    notes (id) AS (
        SELECT id FROM curator_note
        WHERE (target_kind = 'project' AND target_id IN family)
           OR (target_kind = 'item' AND target_id IN items)
    )
    SELECT {columns} FROM change
    WHERE undoes_id IS NULL AND (
        (target_kind = 'project'
            AND (target_id IN family OR json_extract(after, '$.merged_into_id') IN family))
        OR (target_kind = 'item'
            AND (target_id IN items
                 OR json_extract(after, '$.project_id') IN family
                 OR json_extract(before, '$.project_id') IN family))
        OR (target_kind = 'assignment'
            AND target_id IN (SELECT id FROM assignment WHERE project_id IN family))
        OR (target_kind = 'curator_note' AND target_id IN notes)
    )
    ORDER BY rowid DESC";

/// The changes of a person page: the person and the people merged into them, the actions
/// they own (also those given to or taken from them) and the notes about them.
const PERSON_HISTORY: &str = "
    WITH RECURSIVE family (id) AS (
        SELECT ?1
        UNION SELECT p.id FROM person p JOIN family f ON p.merged_into_id = f.id
    ),
    items (id) AS (SELECT id FROM item WHERE owner_id IN family),
    notes (id) AS (
        SELECT id FROM curator_note
        WHERE (target_kind = 'person' AND target_id IN family)
           OR (target_kind = 'item' AND target_id IN items)
    )
    SELECT {columns} FROM change
    WHERE undoes_id IS NULL AND (
        (target_kind = 'person'
            AND (target_id IN family OR json_extract(after, '$.merged_into_id') IN family))
        OR (target_kind = 'item'
            AND (target_id IN items
                 OR json_extract(after, '$.owner_id') IN family
                 OR json_extract(before, '$.owner_id') IN family))
        OR (target_kind = 'curator_note' AND target_id IN notes)
    )
    ORDER BY rowid DESC";

/// The changes of every project page at once, as [`PROJECT_HISTORY`] reads one:
/// `page (root, rowid)`, `root` the project at the end of the merges (#230).
const PAGES_OF_PROJECTS: &str = "
    WITH RECURSIVE family (root, id) AS (
        SELECT id, id FROM project WHERE merged_into_id IS NULL
        UNION SELECT f.root, p.id FROM project p JOIN family f ON p.merged_into_id = f.id
    ),
    items (root, id) AS (
        SELECT f.root, i.id FROM item i JOIN family f ON i.project_id = f.id
    ),
    notes (root, id) AS (
        SELECT f.root, n.id FROM curator_note n
        JOIN family f ON n.target_kind = 'project' AND n.target_id = f.id
        UNION SELECT it.root, n.id FROM curator_note n
        JOIN items it ON n.target_kind = 'item' AND n.target_id = it.id
    ),
    page (root, rowid) AS (
        SELECT f.root, c.rowid FROM change c JOIN family f
            ON c.target_kind = 'project'
           AND (c.target_id = f.id OR json_extract(c.after, '$.merged_into_id') = f.id)
        UNION SELECT it.root, c.rowid FROM change c
            JOIN items it ON c.target_kind = 'item' AND c.target_id = it.id
        UNION SELECT f.root, c.rowid FROM change c JOIN family f
            ON c.target_kind = 'item'
           AND (json_extract(c.after, '$.project_id') = f.id
                OR json_extract(c.before, '$.project_id') = f.id)
        UNION SELECT f.root, c.rowid FROM change c
            JOIN assignment a ON c.target_kind = 'assignment' AND c.target_id = a.id
            JOIN family f ON f.id = a.project_id
        UNION SELECT nt.root, c.rowid FROM change c
            JOIN notes nt ON c.target_kind = 'curator_note' AND c.target_id = nt.id
    )";

impl Library {
    /// The history of a project page, newest first: original changes only, each with its
    /// state (an undone change can be redone).
    pub fn project_history(&self, project_id: Id) -> Result<Vec<Change>> {
        self.page_history(PROJECT_HISTORY, project_id)
    }

    /// The history of a person page, newest first, as [`Library::project_history`].
    pub fn person_history(&self, person_id: Id) -> Result<Vec<Change>> {
        self.page_history(PERSON_HISTORY, person_id)
    }

    fn page_history(&self, query: &str, id: Id) -> Result<Vec<Change>> {
        let mut stmt = self
            .conn
            .prepare_cached(&query.replace("{columns}", CHANGE_COLUMNS))?;
        let rows = stmt.query_map(params![id.to_string()], change_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The latest original changes made by `actor` whose effect is in place, newest first:
    /// what Home lists under the curator's changes, each with *Undo*.
    pub fn recent_changes(&self, actor: Actor, limit: u32) -> Result<Vec<Change>> {
        self.recent_changes_from(actor, 0, limit)
    }

    /// Like [`Library::recent_changes`], skipping the `offset` most recent: the next
    /// page of a reading that goes on.
    pub fn recent_changes_from(
        &self,
        actor: Actor,
        offset: u32,
        limit: u32,
    ) -> Result<Vec<Change>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {CHANGE_COLUMNS} FROM change
             WHERE undoes_id IS NULL AND actor = ?1 AND state = ?2
             ORDER BY rowid DESC LIMIT ?3 OFFSET ?4"
        ))?;
        let rows = stmt.query_map(
            params![actor.as_str(), ChangeState::Applied.as_str(), limit, offset],
            change_row,
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// For every project that is not merged: when the latest change of its page history
    /// was made (the first of [`Library::project_history`]). One statement (#230).
    pub fn projects_latest_change(&self) -> Result<HashMap<Id, Timestamp>> {
        // SQLite reads the bare `c.at` from the row of the MAX.
        let mut stmt = self.conn.prepare_cached(&format!(
            "{PAGES_OF_PROJECTS}
             SELECT p.root, MAX(c.rowid), c.at FROM page p JOIN change c ON c.rowid = p.rowid
             WHERE c.undoes_id IS NULL
             GROUP BY p.root"
        ))?;
        let rows = stmt.query_map([], |row| Ok((id_column(row, 0)?, row.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The changes by `actor` in place made since `since` to the page of every project
    /// that is not merged, newest first, with the project: what
    /// [`Library::project_history`] lists of them for each. One statement (#230).
    pub fn projects_changes_since(
        &self,
        actor: Actor,
        since: Timestamp,
    ) -> Result<Vec<(Id, Change)>> {
        let columns = CHANGE_COLUMNS
            .split(", ")
            .map(|column| format!("c.{column}"))
            .collect::<Vec<_>>()
            .join(", ");
        let mut stmt = self.conn.prepare_cached(&format!(
            "{PAGES_OF_PROJECTS}
             SELECT p.root, {columns} FROM page p JOIN change c ON c.rowid = p.rowid
             WHERE c.undoes_id IS NULL AND c.actor = ?1 AND c.state = ?2 AND c.at >= ?3
             ORDER BY c.rowid DESC"
        ))?;
        let rows = stmt.query_map(
            params![actor.as_str(), ChangeState::Applied.as_str(), since],
            |row| {
                // The change's columns follow the project's.
                Ok((id_column(row, 0)?, change_row_at(row, 1)?))
            },
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Every change, undos and redos included, in the order they were made: at most
    /// `limit` after the one at `after` (a position this returns with each change, `None`
    /// to start). What the export of the library (#388) reads in steps, so that it never
    /// holds the library for the whole history.
    pub fn changes_after(&self, after: Option<i64>, limit: u32) -> Result<Vec<(i64, Change)>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT rowid, {CHANGE_COLUMNS} FROM change WHERE rowid > ?1
             ORDER BY rowid LIMIT ?2"
        ))?;
        let rows = stmt.query_map(params![after.unwrap_or(0), limit], |row| {
            Ok((row.get(0)?, change_row_at(row, 1)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The quotes a change added, in order: where the curator read what it changed.
    pub fn change_evidence(&self, change_id: Id) -> Result<Vec<Evidence>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {EVIDENCE_COLUMNS} FROM evidence e WHERE e.change_id = ?1
             ORDER BY e.created_at, e.rowid"
        ))?;
        let rows = stmt.query_map([change_id.to_string()], evidence_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::storage::{Fields, NewChange, TargetKind};

    fn project(library: &mut Library, actor: Actor, name: &str) -> Change {
        let mut fields = Fields::new();
        fields.insert("name".into(), json!(name));
        library
            .apply_change(NewChange::create(actor, TargetKind::Project, fields))
            .unwrap()
            .applied()
            .unwrap()
    }

    #[test]
    fn recent_changes_are_the_actors_applied_ones_newest_first() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut library = Library::open(dir.path()).unwrap();
        let atlas = project(&mut library, Actor::Curator, "Atlas");
        let hosting = project(&mut library, Actor::Curator, "Hosting");
        project(&mut library, Actor::User, "Mine");
        let onboarding = project(&mut library, Actor::Curator, "Onboarding");
        library.undo_change(hosting.id).unwrap();

        let recent = library.recent_changes(Actor::Curator, 10).unwrap();
        let ids: Vec<Id> = recent.iter().map(|change| change.id).collect();
        // The undone change and its undo are left out, and so is the user's.
        assert_eq!(ids, vec![onboarding.id, atlas.id]);
        assert_eq!(library.recent_changes(Actor::Curator, 1).unwrap().len(), 1);
        let next: Vec<Id> = library
            .recent_changes_from(Actor::Curator, 1, 10)
            .unwrap()
            .iter()
            .map(|change| change.id)
            .collect();
        assert_eq!(next, vec![atlas.id], "the next page skips the first");
        assert_eq!(library.recent_changes(Actor::User, 10).unwrap().len(), 1);
    }
}
