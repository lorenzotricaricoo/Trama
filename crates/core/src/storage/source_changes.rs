//! The knowledge kept in step with sources moved to the trash, restored or purged
//! (issue #92; `docs/architecture/data-model.md`, "Sources that change").
//!
//! Every write is a change by the curator that records the source and the reason, so the
//! history says which source caused it:
//!
//! - **Trash.** Items backed only by sources in the trash are removed, the source's
//!   assignments are unassigned, and what its runs did to items first said elsewhere
//!   (closing an action, replacing a decision, updating an action) is undone. The quotes
//!   of a source in the trash are not shown, so its mentions of people are hidden too.
//! - **Restore.** Those changes are undone (their undo by the curator), and so is the
//!   hiding of items the source backs that another source in the trash hid.
//! - **Purge.** The rows that quote the source go with it (evidence, assignments, runs,
//!   doubts); items left without evidence are removed. Projects, people and changes stay.
//!
//! What the user did is never overridden: an item the user created (also by answering a
//! doubt), edited, closed or wrote a note about stays, and only loses the quote. The
//! change API itself leaves alone the fields the user changed last.

use std::collections::HashSet;

use rusqlite::{Connection, params};

use super::changes::{self, Subject};
use super::knowledge::{Actor, ChangeOutcome, ChangeReason, ChangeState, NewChange, TargetKind};
use super::{Id, Result, Timestamp, id_column};

/// Evidence shown: added by no change, or by one whose effect is in place.
const SHOWN: &str = "(e.change_id IS NULL
     OR (SELECT state FROM change WHERE id = e.change_id) = 'applied')";

/// The SQL condition that the item `i` was first said in a version of the source `?1`:
/// evidence `opened` there, shown.
/// The same condition as [`opened_in_source`], written as a set of items read from the
/// source's evidence: SQLite reads it through the evidence's index by version instead of
/// testing every item, which a library of thousands of meetings notices (#388: about
/// 100 ms a source with 2,000 meetings, a fraction of a millisecond this way).
pub(super) fn opened_in_source_ids() -> String {
    format!(
        "i.id IN (SELECT e.item_id FROM evidence e
                  JOIN source_version v ON v.id = e.version_id
                  WHERE v.source_id = ?1 AND e.role = 'opened' AND e.item_id IS NOT NULL
                    AND {SHOWN})"
    )
}

pub(super) fn opened_in_source() -> String {
    format!(
        "EXISTS (SELECT 1 FROM evidence e
                 JOIN source_version v ON v.id = e.version_id
                 WHERE e.item_id = i.id AND v.source_id = ?1 AND e.role = 'opened'
                   AND {SHOWN})"
    )
}

/// The SQL that joins each item `i` to the sources it was first said in, among the
/// sources of the id list `?1`, as `v.source_id`: evidence `opened` there, shown.
pub(super) fn opened_in_sources() -> String {
    format!(
        "JOIN evidence e ON e.item_id = i.id AND e.role = 'opened'
         JOIN source_version v ON v.id = e.version_id
         WHERE v.source_id IN (SELECT value FROM json_each(?1)) AND {SHOWN}"
    )
}

fn ids(conn: &Connection, sql: &str, source_id: Id) -> Result<Vec<Id>> {
    let mut stmt = conn.prepare_cached(sql)?;
    let rows = stmt.query_map([source_id.to_string()], |row| id_column(row, 0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Items with a quote shown from a version of the source, neither removed nor merged.
fn items_quoting(conn: &Connection, source_id: Id) -> Result<Vec<Id>> {
    ids(
        conn,
        &format!(
            "SELECT DISTINCT i.id FROM item i
             JOIN evidence e ON e.item_id = i.id
             JOIN source_version v ON v.id = e.version_id
             WHERE v.source_id = ?1 AND {SHOWN}
               AND i.removed_at IS NULL AND i.merged_into_id IS NULL
             ORDER BY i.created_at, i.id"
        ),
        source_id,
    )
}

/// Whether an item has a quote shown from a source that is not in the trash.
fn backed_by_live_source(conn: &Connection, item_id: Id) -> Result<bool> {
    Ok(conn.query_row(
        &format!(
            "SELECT EXISTS (
                 SELECT 1 FROM evidence e
                 JOIN source_version v ON v.id = e.version_id
                 JOIN source s ON s.id = v.source_id
                 WHERE e.item_id = ?1 AND s.deleted_at IS NULL AND {SHOWN})"
        ),
        [item_id.to_string()],
        |row| row.get(0),
    )?)
}

/// Whether an item has any quote shown.
fn has_evidence(conn: &Connection, item_id: Id) -> Result<bool> {
    Ok(conn.query_row(
        &format!("SELECT EXISTS (SELECT 1 FROM evidence e WHERE e.item_id = ?1 AND {SHOWN})"),
        [item_id.to_string()],
        |row| row.get(0),
    )?)
}

/// Whether the user acted on an item: created it (also by answering a doubt), changed
/// one of its fields (moving it to a project by answering a doubt does not count),
/// undid one of the curator's changes to it, or wrote a note to the curator about it.
///
/// A sibling of [`ItemOrigin::by_user`](super::ItemOrigin) (read by
/// `curator::confidence`), on purpose wider. This rule protects the item: anything the
/// user did to it, even undone, even a note, means a source must not take it away. That
/// one says the item is right: only a creation or an edit of what it says, still in
/// place, counts; an undo, a note, a move or removing it do not. So an item can be the
/// user's here and still be less certain there.
pub(super) fn user_owned_item(conn: &Connection, item_id: Id) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (
             SELECT 1 FROM change c
             WHERE c.target_kind = 'item' AND c.target_id = ?1 AND c.actor = 'user'
               AND (c.before IS NULL
                    OR EXISTS (SELECT 1 FROM json_each(c.after) j
                               WHERE j.key NOT IN ('project_id', 'merged_into_id')))
         ) OR EXISTS (
             SELECT 1 FROM curator_note n
             WHERE n.target_kind = 'item' AND n.target_id = ?1 AND n.removed_at IS NULL
         )",
        [item_id.to_string()],
        |row| row.get(0),
    )?)
}

/// Whether a source other than `source_id` acted on an item: one of its changes to the
/// item (closing, updating or replacing it, with its quote) is in place.
pub(super) fn item_held_by_other_source(
    conn: &Connection,
    item_id: Id,
    source_id: Id,
) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (
             SELECT 1 FROM change c
             WHERE c.target_kind = 'item' AND c.target_id = ?1
               AND c.source_id IS NOT NULL AND c.source_id <> ?2
               AND c.state = 'applied' AND c.undoes_id IS NULL
         )",
        params![item_id.to_string(), source_id.to_string()],
        |row| row.get(0),
    )?)
}

/// The curator's changes from runs on the source to items first said in another source
/// (closing an action, replacing a decision, updating an action) whose effect is in
/// place, oldest first. `except` leaves out one run.
pub(super) fn changes_to_other_items(
    conn: &Connection,
    source_id: Id,
    except: Option<Id>,
) -> Result<Vec<Id>> {
    let mut stmt = conn.prepare_cached(
        "SELECT c.id FROM change c
         WHERE c.source_id = ?1 AND c.actor = 'curator' AND c.curation_id IS NOT NULL
           AND (?2 IS NULL OR c.curation_id <> ?2)
           AND c.target_kind = 'item' AND c.operation IN ('close', 'update')
           AND c.undoes_id IS NULL AND c.state = 'applied' AND c.reason IS NULL
           AND NOT EXISTS (
               SELECT 1 FROM evidence e JOIN source_version v ON v.id = e.version_id
               WHERE e.item_id = c.target_id AND v.source_id = ?1 AND e.role = 'opened')
         ORDER BY c.rowid",
    )?;
    let rows = stmt.query_map(
        params![source_id.to_string(), except.map(|id| id.to_string())],
        |row| id_column(row, 0),
    )?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The pages a source shows on: the projects it is assigned to, the projects and owners
/// of the items it backs, the people it mentions.
fn subjects(conn: &Connection, source_id: Id) -> Result<Vec<Subject>> {
    let mut subjects: Vec<Subject> = Vec::new();
    for project in ids(
        conn,
        "SELECT project_id FROM assignment WHERE source_id = ?1",
        source_id,
    )? {
        subjects.push(("project", project));
    }
    for item in ids(
        conn,
        "SELECT DISTINCT e.item_id FROM evidence e JOIN source_version v ON v.id = e.version_id
         WHERE v.source_id = ?1 AND e.item_id IS NOT NULL",
        source_id,
    )? {
        subjects.extend(changes::item_subjects(conn, item)?);
    }
    for person in ids(
        conn,
        "SELECT DISTINCT e.person_id FROM evidence e JOIN source_version v ON v.id = e.version_id
         WHERE v.source_id = ?1 AND e.person_id IS NOT NULL",
        source_id,
    )? {
        subjects.push(("person", person));
    }
    Ok(subjects)
}

/// A change by the curator caused by the source; skipped quietly when the change API
/// leaves it out (the user changed that field last, or nothing changes).
fn by_curator(
    conn: &Connection,
    now: Timestamp,
    change: NewChange,
    source_id: Id,
    reason: ChangeReason,
) -> Result<()> {
    match changes::apply(conn, now, change.because(source_id, reason), None)? {
        ChangeOutcome::Applied(_) | ChangeOutcome::Skipped(_) => Ok(()),
    }
}

/// Hides what only the source backs, right after it was moved to the trash.
pub(super) fn hide(conn: &Connection, now: Timestamp, source_id: Id) -> Result<()> {
    let reason = ChangeReason::SourceTrashed;
    let pages = subjects(conn, source_id)?;
    for item in items_quoting(conn, source_id)? {
        if !backed_by_live_source(conn, item)? && !user_owned_item(conn, item)? {
            let remove = NewChange::remove(Actor::Curator, TargetKind::Item, item);
            by_curator(conn, now, remove, source_id, reason)?;
        }
    }
    for change in changes_to_other_items(conn, source_id, None)? {
        changes::retract(conn, now, change, source_id, reason)?;
    }
    for assignment in ids(
        conn,
        "SELECT id FROM assignment WHERE source_id = ?1 AND removed_at IS NULL ORDER BY created_at",
        source_id,
    )? {
        let unassign = NewChange::unassign(Actor::Curator, assignment);
        by_curator(conn, now, unassign, source_id, reason)?;
    }
    changes::mark_pages_stale(conn, now, pages)
}

/// Whether a change is the last of its chain: nothing undid it since.
fn is_last_of_chain(conn: &Connection, change_id: Id) -> Result<bool> {
    Ok(!conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM change WHERE undoes_id = ?1)",
        [change_id.to_string()],
        |row| row.get(0),
    )?)
}

/// Brings back what hiding the source took away, right after it left the trash.
pub(super) fn bring_back(conn: &Connection, now: Timestamp, source_id: Id) -> Result<()> {
    let reason = ChangeReason::SourceRestored;
    // What trashing this source did, newest first.
    let mut hidden = ids(
        conn,
        "SELECT id FROM change WHERE source_id = ?1 AND reason = 'source_trashed'
         ORDER BY rowid DESC",
        source_id,
    )?;
    // Items this source backs that another source in the trash hid.
    let items: HashSet<Id> = ids(
        conn,
        &format!(
            "SELECT DISTINCT e.item_id FROM evidence e
             JOIN source_version v ON v.id = e.version_id
             WHERE v.source_id = ?1 AND e.item_id IS NOT NULL AND {SHOWN}"
        ),
        source_id,
    )?
    .into_iter()
    .collect();
    let mut stmt = conn.prepare_cached(
        "SELECT id, target_id FROM change
         WHERE target_kind = 'item' AND operation = 'remove' AND reason = 'source_trashed'
           AND source_id <> ?1 AND state = 'applied' AND undoes_id IS NULL
         ORDER BY rowid DESC",
    )?;
    let others = stmt
        .query_map([source_id.to_string()], |row| {
            Ok((id_column(row, 0)?, id_column(row, 1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    hidden.extend(
        others
            .into_iter()
            .filter(|(_, item)| items.contains(item))
            .map(|(change, _)| change),
    );

    for change in hidden {
        // The user may have undone it already, or a cascade may have redone it.
        if !is_last_of_chain(conn, change)? {
            continue;
        }
        let current = changes::load_change(conn, change)?;
        let in_place = match current.undoes_id {
            None => current.state == ChangeState::Applied,
            // An undo by the trash: in place while its chain's first change is undone.
            Some(_) => true,
        };
        if in_place {
            changes::toggle_by_curator(conn, now, change, source_id, reason)?;
        }
    }
    let pages = subjects(conn, source_id)?;
    changes::mark_pages_stale(conn, now, pages)
}

/// What the purge of a source will touch, read before its rows are deleted.
pub(super) struct BeforePurge {
    items: Vec<Id>,
    pages: Vec<Subject>,
}

/// Reads what the purge of the source will touch.
pub(super) fn before_purge(conn: &Connection, source_id: Id) -> Result<BeforePurge> {
    Ok(BeforePurge {
        items: ids(
            conn,
            "SELECT DISTINCT e.item_id FROM evidence e JOIN source_version v ON v.id = e.version_id
             WHERE v.source_id = ?1 AND e.item_id IS NOT NULL",
            source_id,
        )?,
        pages: subjects(conn, source_id)?,
    })
}

/// Removes the items the purged source left without evidence.
pub(super) fn after_purge(
    conn: &Connection,
    now: Timestamp,
    source_id: Id,
    before: BeforePurge,
) -> Result<()> {
    for item in before.items {
        let live: bool = conn.query_row(
            "SELECT removed_at IS NULL AND merged_into_id IS NULL FROM item WHERE id = ?1",
            [item.to_string()],
            |row| row.get(0),
        )?;
        if live && !has_evidence(conn, item)? && !user_owned_item(conn, item)? {
            let remove = NewChange::remove(Actor::Curator, TargetKind::Item, item);
            by_curator(conn, now, remove, source_id, ChangeReason::SourcePurged)?;
        }
    }
    changes::mark_pages_stale(conn, now, before.pages)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{EvidenceRole, Fields, Library, NewEvidence, Operation};

    fn fields(value: serde_json::Value) -> Fields {
        value.as_object().unwrap().clone()
    }

    #[test]
    fn pages_of_what_a_source_touches_are_marked_stale() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(dir.path()).unwrap();
        let note = library
            .import_note("Kickoff", "Anna reviews the contract.", 1)
            .unwrap()
            .unwrap();
        let version = library.current_version(note.id).unwrap().unwrap();
        let project = library
            .apply_change(NewChange::create(
                Actor::User,
                TargetKind::Project,
                fields(serde_json::json!({"name": "Atlas"})),
            ))
            .unwrap()
            .applied()
            .unwrap()
            .target_id;
        library
            .apply_change(NewChange::assign(
                Actor::Curator,
                note.id,
                project,
                Some(0.9),
            ))
            .unwrap();
        let item = library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Item,
                    fields(serde_json::json!({
                        "kind": "decision", "text": "Review the contract",
                        "project_id": project.to_string()})),
                )
                .with_evidence(vec![NewEvidence {
                    role: EvidenceRole::Opened,
                    version_id: version.id,
                    segment_id: None,
                    recording_note_id: None,
                    char_start: Some(0),
                    char_end: Some(5),
                    quote: "Anna reviews".into(),
                }]),
            )
            .unwrap()
            .applied()
            .unwrap();
        // The changes created the project's page; a version written since, not stale.
        library
            .conn
            .execute(
                "UPDATE page SET stale_since = NULL WHERE subject_id = ?1",
                [project.to_string()],
            )
            .unwrap();
        let stale = |library: &Library| -> Option<i64> {
            library
                .conn
                .query_row("SELECT stale_since FROM page", [], |row| row.get(0))
                .unwrap()
        };
        assert_eq!(stale(&library), None);

        library.trash(note.id).unwrap();
        assert!(stale(&library).is_some());
        let history = library.history(TargetKind::Item, item.target_id).unwrap();
        let hide = history.last().unwrap();
        assert_eq!(hide.operation, Operation::Remove);
        assert_eq!(hide.reason, Some(ChangeReason::SourceTrashed));
    }
}
