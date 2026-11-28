//! The review queue of doubts (ADR 0009, "Doubts"): what is waiting, skipping and taking
//! back a doubt, and taking back an answer.
//!
//! Answering applies changes by the user with the doubt recorded on them. Taking an answer
//! back undoes those changes (and what depends on them) and opens the doubt again, so the
//! card can be answered once more.

use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;

use super::changes;
use super::knowledge::{
    Change, ChangeState, DOUBT_COLUMNS, Doubt, DoubtKind, DoubtState, Operation, ProposedChange,
    TargetKind, doubt_row, load_doubt, proposed_project_name,
};
use super::{Id, Library, Result, StorageError, new_id};

/// Whether the record a creation would make is already there (an answer taken back leaves
/// the record it created, removed).
fn taken(conn: &Connection, kind: TargetKind, id: Id) -> Result<bool> {
    let table = match kind {
        TargetKind::Project => "project",
        TargetKind::Person => "person",
        TargetKind::Item => "item",
        TargetKind::CuratorNote => "curator_note",
        _ => return Ok(false),
    };
    Ok(conn
        .query_row(
            &format!("SELECT 1 FROM {table} WHERE id = ?1"),
            [id.to_string()],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

fn replace_id(value: &mut Value, from: &str, to: &str) {
    match value {
        Value::String(text) if text == from => *text = to.to_owned(),
        Value::Array(values) => values.iter_mut().for_each(|v| replace_id(v, from, to)),
        Value::Object(map) => map.values_mut().for_each(|v| replace_id(v, from, to)),
        _ => {}
    }
}

/// The changes of an option, with a new id for each record to create whose id is taken,
/// and every mention of that id in the later changes following it.
pub(super) fn with_fresh_ids(
    conn: &Connection,
    proposed: &[ProposedChange],
) -> Result<Vec<ProposedChange>> {
    let mut renamed: HashMap<Id, Id> = HashMap::new();
    let mut out = Vec::with_capacity(proposed.len());
    for change in proposed {
        let mut change = change.clone();
        for (from, to) in &renamed {
            let (from, to) = (from.to_string(), to.to_string());
            change
                .after
                .values_mut()
                .for_each(|value| replace_id(value, &from, &to));
        }
        if let Some(id) = change.target_id {
            if let Some(new) = renamed.get(&id) {
                change.target_id = Some(*new);
            } else if change.operation == Operation::Create && taken(conn, change.target_kind, id)?
            {
                let new = new_id();
                renamed.insert(id, new);
                change.target_id = Some(new);
            }
        }
        out.push(change);
    }
    Ok(out)
}

impl Library {
    /// Doubts waiting for the user, open or skipped, oldest first.
    pub fn pending_doubts(&self) -> Result<Vec<Doubt>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {DOUBT_COLUMNS} FROM doubt WHERE state IN ('open', 'skipped')
             ORDER BY created_at, id"
        ))?;
        let rows = stmt.query_map([], doubt_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// How many doubts are waiting, open or skipped.
    pub fn pending_doubt_count(&self) -> Result<u32> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM doubt WHERE state IN ('open', 'skipped')",
            [],
            |row| row.get(0),
        )?)
    }

    /// Open doubts asked by the run of the curator that a job made.
    pub fn open_doubts_of_job(&self, job_id: Id) -> Result<u32> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM doubt d JOIN curation c ON c.id = d.curation_id
             WHERE c.job_id = ?1 AND d.state = 'open'",
            [job_id.to_string()],
            |row| row.get(0),
        )?)
    }

    /// The source a doubt is about: the one its quotes come from, or the one the curator
    /// was reading when it asked.
    pub fn doubt_source(&self, doubt: &Doubt) -> Result<Option<Id>> {
        let version = match doubt.evidence.first() {
            Some(evidence) => Some(evidence.version_id.to_string()),
            None => match doubt.curation_id {
                Some(curation) => self
                    .conn
                    .query_row(
                        "SELECT version_id FROM curation WHERE id = ?1",
                        [curation.to_string()],
                        |row| row.get::<_, String>(0),
                    )
                    .optional()?,
                None => None,
            },
        };
        let Some(version) = version else {
            return Ok(None);
        };
        let source: Option<String> = self
            .conn
            .query_row(
                "SELECT source_id FROM source_version WHERE id = ?1",
                [version],
                |row| row.get(0),
            )
            .optional()?;
        source.map(|id| super::parse_id(&id)).transpose()
    }

    /// Opens a skipped doubt again, to answer it now.
    pub fn reopen_doubt(&mut self, id: Id) -> Result<Doubt> {
        let doubt = load_doubt(&self.conn, id)?;
        if doubt.state != DoubtState::Skipped {
            return Err(StorageError::Invalid(
                "only a skipped doubt can be reopened",
            ));
        }
        self.conn.execute(
            "UPDATE doubt SET state = 'open' WHERE id = ?1",
            [id.to_string()],
        )?;
        load_doubt(&self.conn, id)
    }

    /// Takes an answer back: undoes the changes the answer applied that are still in
    /// place (with what depends on them) and opens the doubt again. The `new_project`
    /// doubts answered with it (the same project, proposed for other sources) are taken
    /// back too. Returns the undos.
    pub fn unanswer_doubt(&mut self, id: Id) -> Result<Vec<Change>> {
        let now = self.now();
        let tx = self.conn.transaction()?;
        let doubt = load_doubt(&tx, id)?;
        if doubt.state != DoubtState::Answered {
            return Err(StorageError::Invalid("this doubt is not answered"));
        }
        let mut doubts = vec![id];
        doubts.extend(answered_with(&tx, &doubt)?);
        let mut out = Vec::new();
        for doubt in &doubts {
            // Newest first, so a change is undone before the one it depends on.
            let ids: Vec<String> = {
                let mut stmt = tx.prepare_cached(
                    "SELECT id FROM change WHERE doubt_id = ?1 AND undoes_id IS NULL
                     ORDER BY rowid DESC",
                )?;
                let rows = stmt.query_map([doubt.to_string()], |row| row.get(0))?;
                rows.collect::<rusqlite::Result<_>>()?
            };
            for change in ids {
                let change = super::parse_id(&change)?;
                if changes::load_change(&tx, change)?.state != ChangeState::Applied {
                    continue;
                }
                let root = changes::root_of(&tx, change)?;
                changes::toggle(&tx, now, root, None, changes::BY_USER, &mut out)?;
            }
            tx.execute(
                "UPDATE doubt SET state = 'open', answer = NULL, answered_at = NULL
                 WHERE id = ?1",
                params![doubt.to_string()],
            )?;
        }
        tx.commit()?;
        Ok(out)
    }
}

/// The other `new_project` doubts answered together with `doubt`: proposing the same
/// project and answered at the same moment.
fn answered_with(conn: &Connection, doubt: &Doubt) -> Result<Vec<Id>> {
    if doubt.kind != DoubtKind::NewProject {
        return Ok(Vec::new());
    }
    let (Some(name), Some(at)) = (proposed_project_name(&doubt.question), doubt.answered_at) else {
        return Ok(Vec::new());
    };
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT {DOUBT_COLUMNS} FROM doubt
         WHERE kind = 'new_project' AND state = 'answered' AND answered_at = ?2 AND id <> ?1
         ORDER BY created_at, id"
    ))?;
    let rows = stmt.query_map(params![doubt.id.to_string(), at], doubt_row)?;
    let mut out = Vec::new();
    for sibling in rows {
        let sibling = sibling?;
        if proposed_project_name(&sibling.question).as_deref() == Some(name.as_str()) {
            out.push(sibling.id);
        }
    }
    Ok(out)
}
