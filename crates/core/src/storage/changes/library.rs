//! The change log's methods on the library.

use rusqlite::params;
use serde_json::Value;

use super::super::knowledge::{
    CHANGE_COLUMNS, Change, ChangeOutcome, ChangeReason, ChangeState, NewChange, TargetKind,
    change_row,
};
use super::super::{Id, Library, Result, StorageError};
use super::{BY_USER, apply, load_change, refused, retract, root_of, toggle};

impl Library {
    /// Applies a change to a project, a person, an item, an assignment or a curator note,
    /// and records it in the history with its values before and after.
    ///
    /// A change by the curator is skipped when the user refused it before (they undid a
    /// change with the same fingerprint, for a mention of a person one made for the same
    /// source, or removed the record it created), and leaves alone the fields the user
    /// changed last (on an item, answering a doubt does not count). Fields that already
    /// hold the given values are left out; a change that would change nothing is skipped.
    pub fn apply_change(&mut self, change: NewChange) -> Result<ChangeOutcome> {
        let now = self.now();
        let tx = self.conn.savepoint()?;
        let outcome = apply(&tx, now, change, None)?;
        tx.commit()?;
        Ok(outcome)
    }

    /// What [`Self::apply_change`] would do with this change, without doing it: the
    /// curator asks it before turning a change into a doubt, so that it never asks about
    /// a change the user refused or one already in place.
    pub fn preview_change(&mut self, change: NewChange) -> Result<ChangeOutcome> {
        let now = self.now();
        let mut tx = self.conn.savepoint()?;
        let outcome = apply(&tx, now, change, None)?;
        // Undone, then released when dropped.
        tx.rollback()?;
        Ok(outcome)
    }

    /// Undoes a change whose effect is in place, and the changes that depend on it. The
    /// undo is a change by the user; undoing an undo is a redo. Returns the new changes,
    /// the undo of `id` first.
    pub fn undo_change(&mut self, id: Id) -> Result<Vec<Change>> {
        let now = self.now();
        let tx = self.conn.savepoint()?;
        if load_change(&tx, id)?.state != ChangeState::Applied {
            return Err(StorageError::Invalid("this change is already undone"));
        }
        let root = root_of(&tx, id)?;
        let mut out = Vec::new();
        toggle(&tx, now, root, None, BY_USER, &mut out)?;
        tx.commit()?;
        Ok(out)
    }

    /// Redoes a change that was undone, and the changes its undo took away. Returns the
    /// new changes, the redo of `id` first.
    pub fn redo_change(&mut self, id: Id) -> Result<Vec<Change>> {
        let now = self.now();
        let tx = self.conn.savepoint()?;
        let change = load_change(&tx, id)?;
        if change.undoes_id.is_some() {
            return Err(StorageError::Invalid(
                "redo the original change, or undo this one",
            ));
        }
        if change.state != ChangeState::Undone {
            return Err(StorageError::Invalid("this change is not undone"));
        }
        let mut out = Vec::new();
        toggle(&tx, now, id, None, BY_USER, &mut out)?;
        tx.commit()?;
        Ok(out)
    }

    /// The curator takes back one of its own changes whose effect is in place, because
    /// `source_id` changed (`reason`): an undo by the curator, with the changes that depend
    /// on it, which never counts as the user's refusal. Returns the new changes, none when
    /// the change is not the curator's or is not in place.
    pub fn retract_change(
        &mut self,
        id: Id,
        source_id: Id,
        reason: ChangeReason,
    ) -> Result<Vec<Change>> {
        let now = self.now();
        let tx = self.conn.savepoint()?;
        let out = retract(&tx, now, id, source_id, reason)?;
        tx.commit()?;
        Ok(out)
    }

    /// A change by id.
    pub fn change(&self, id: Id) -> Result<Change> {
        load_change(&self.conn, id)
    }

    /// The names that runs of the curator on any version of this source gave the people
    /// they created and the user refused: removed, or whose creation they undid (as the
    /// curator wrote them, whatever the person was renamed to since). The fingerprint of
    /// a creation holds every field, so a later read that gives such a person another
    /// role or alias would not be refused by it: the curator refuses the name. Each name
    /// comes with the quotes the creation added, to tell where the person was said.
    pub fn people_refused_by_user(&self, source_id: Id) -> Result<Vec<(String, Vec<String>)>> {
        let creations: Vec<Change> = {
            let mut stmt = self.conn.prepare_cached(&format!(
                "SELECT {CHANGE_COLUMNS} FROM change
                 WHERE target_kind = 'person' AND operation = 'create' AND undoes_id IS NULL
                   AND curation_id IN (
                       SELECT cu.id FROM curation cu
                       JOIN source_version v ON v.id = cu.version_id
                       WHERE v.source_id = ?1)
                 ORDER BY rowid"
            ))?;
            stmt.query_map([source_id.to_string()], change_row)?
                .collect::<rusqlite::Result<_>>()?
        };
        let mut names = Vec::new();
        for change in creations {
            if refused(&self.conn, &change)?
                && let Some(name) = change.after.get("name").and_then(Value::as_str)
            {
                let mut stmt = self.conn.prepare_cached(
                    "SELECT quote FROM evidence WHERE change_id = ?1 ORDER BY rowid",
                )?;
                let quotes = stmt
                    .query_map([change.id.to_string()], |row| row.get(0))?
                    .collect::<rusqlite::Result<_>>()?;
                names.push((name.to_owned(), quotes));
            }
        }
        Ok(names)
    }

    /// The history of a record, oldest first.
    pub fn history(&self, target_kind: TargetKind, target_id: Id) -> Result<Vec<Change>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {CHANGE_COLUMNS} FROM change WHERE target_kind = ?1 AND target_id = ?2
             ORDER BY rowid"
        ))?;
        let rows = stmt.query_map(
            params![target_kind.as_str(), target_id.to_string()],
            change_row,
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}
