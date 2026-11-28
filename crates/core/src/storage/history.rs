//! The history of a page: the changes to a project or a person and to what belongs to
//! them, as the Cronologia drawer lists them (ADR 0009, "What the user can do").
//!
//! A page's history holds the original changes only (not their undos and redos): the
//! state of each says whether its effect is in place, so a row offers *Undo* or *Redo*.

use rusqlite::params;

use super::knowledge::{
    CHANGE_COLUMNS, Change, EVIDENCE_COLUMNS, Evidence, change_row, evidence_row,
};
use super::{Id, Library, Result};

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
