//! Items follow the project of their source.

use rusqlite::{Connection, OptionalExtension, params};

use super::super::knowledge::{Actor, Change, NewChange, Operation, TargetKind};
use super::super::{Id, MAX_MERGE_DEPTH, Result, Timestamp};
use super::{Fields, Guard, assignment_change, load_change, root_of, write};

fn ids(conn: &Connection, sql: &str, params: impl rusqlite::Params) -> Result<Vec<Id>> {
    let mut stmt = conn.prepare_cached(sql)?;
    let rows = stmt.query_map(params, |row| super::super::id_column(row, 0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The project a source belongs to when it belongs to exactly one, with the project of
/// the assignment that brings it: assignments not removed, to projects not removed, a
/// merged project read as the one it was merged into.
///
/// A merge chain longer than [`MAX_MERGE_DEPTH`] (a cycle, in a damaged library) is
/// dropped like a removed project: on its own, the source has no project and its items
/// get none; next to an assignment to a live project, the source counts as that
/// project's alone, and its items go there.
fn single_project(conn: &Connection, source_id: Id) -> Result<Option<(Id, Id)>> {
    let assigned = ids(
        conn,
        "SELECT project_id FROM assignment WHERE source_id = ?1 AND removed_at IS NULL
         ORDER BY created_at, id",
        [source_id.to_string()],
    )?;
    let mut found: Vec<(Id, Id)> = Vec::new();
    for project in assigned {
        let mut current = project;
        // A chain longer than that is a damaged library: read as a removed project.
        let mut live = false;
        for _ in 0..MAX_MERGE_DEPTH {
            let (merged_into, removed): (Option<String>, Option<i64>) = conn.query_row(
                "SELECT merged_into_id, removed_at FROM project WHERE id = ?1",
                [current.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            match (merged_into, removed) {
                (_, Some(_)) => break,
                (Some(into), None) => current = super::super::parse_id(&into)?,
                (None, None) => {
                    live = true;
                    break;
                }
            }
        }
        if live {
            found.push((current, project));
        }
    }
    let Some(&(root, _)) = found.first() else {
        return Ok(None);
    };
    if found.iter().any(|(other, _)| *other != root) {
        return Ok(None);
    }
    // The assignment to the project itself, rather than to one merged into it.
    let through = found
        .iter()
        .find(|(_, project)| *project == root)
        .unwrap_or(&found[0])
        .1;
    Ok(Some((root, through)))
}

/// Whether the user chose the project of an item, or chose to leave it without one: the
/// last change to write `project_id` is the user's own. An undo that went with another
/// one (the assignment that brought the project) and an answer taken back are not.
pub(super) fn project_set_by_user(conn: &Connection, item_id: Id) -> Result<bool> {
    let last: Option<(String, Option<String>, Option<String>)> = conn
        .query_row(
            "SELECT actor, undoes_id, depends_on_id FROM change
             WHERE target_kind = 'item' AND target_id = ?1
               AND EXISTS (SELECT 1 FROM json_each(change.after) WHERE json_each.key = 'project_id')
             ORDER BY rowid DESC LIMIT 1",
            [item_id.to_string()],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let Some((actor, undoes, depends_on)) = last else {
        return Ok(false);
    };
    if actor.parse::<Actor>()? != Actor::User {
        return Ok(false);
    }
    let Some(undoes) = undoes else {
        return Ok(true);
    };
    if depends_on.is_some() {
        return Ok(false);
    }
    let root = root_of(conn, super::super::parse_id(&undoes)?)?;
    Ok(load_change(conn, root)?.doubt_id.is_none())
}

/// Gives the items of a source that have no project the source's project, when it has
/// exactly one (data model, "How the tables work together"): `only` limits it to one
/// item. Each is a change by whoever made `trigger`, depending on `depends_on` or else on
/// the assignment, so undoing that takes the item out again. An item whose project the
/// user chose (or took away) is left alone.
fn give_items_the_project(
    conn: &Connection,
    now: Timestamp,
    trigger: &Change,
    source_id: Id,
    only: Option<Id>,
    depends_on: Option<Id>,
) -> Result<()> {
    let Some((project, through)) = single_project(conn, source_id)? else {
        return Ok(());
    };
    let depends_on = match depends_on {
        Some(id) => Some(id),
        None => assignment_change(conn, source_id, through)?,
    };
    let items = ids(
        conn,
        &format!(
            "SELECT i.id FROM item i
             WHERE i.project_id IS NULL AND i.removed_at IS NULL AND i.merged_into_id IS NULL
               AND (?2 IS NULL OR i.id = ?2)
               AND {}
             ORDER BY i.created_at, i.id",
            super::super::source_changes::opened_in_source()
        ),
        params![source_id.to_string(), only.map(|id| id.to_string())],
    )?;
    for item in items {
        if project_set_by_user(conn, item)? {
            continue;
        }
        let mut after = Fields::new();
        after.insert("project_id".into(), project.to_string().into());
        let change = NewChange {
            actor: trigger.actor,
            operation: Operation::Update,
            target_kind: TargetKind::Item,
            target_id: Some(item),
            after,
            evidence: Vec::new(),
            curation_id: trigger.curation_id,
            confidence: trigger.confidence,
            depends_on_id: depends_on,
            source_id: trigger.source_id,
            reason: None,
        };
        write(conn, now, change, None, Guard::Checked)?;
    }
    Ok(())
}

/// What a change means for the projects of items, which follow their source's:
///
/// - an assignment, or a merge of projects, may leave a source with a single project:
///   its items without a project go there, depending on that change;
/// - an item the user creates (answering a doubt) in a source that already has a single
///   project goes there, depending on the assignment. The curator's own items get their
///   project when they are created ([`crate::curator`]).
///
/// The changes for the items are not recorded with the doubt the trigger answers, so
/// taking that answer back undoes them through the assignment, like the user's undo.
pub(super) fn follow_source_project(
    conn: &Connection,
    now: Timestamp,
    change: &Change,
) -> Result<()> {
    match (change.operation, change.target_kind) {
        (Operation::Assign, _) => {
            let source: String = conn.query_row(
                "SELECT source_id FROM assignment WHERE id = ?1",
                [change.target_id.to_string()],
                |row| row.get(0),
            )?;
            let source = super::super::parse_id(&source)?;
            give_items_the_project(conn, now, change, source, None, None)
        }
        (Operation::Merge, TargetKind::Project) => {
            let sources = ids(
                conn,
                &format!(
                    "{} SELECT DISTINCT a.source_id FROM assignment a
                     WHERE a.project_id IN family AND a.removed_at IS NULL
                     ORDER BY a.source_id",
                    super::super::knowledge::merged_family("project")
                ),
                [change.target_id.to_string()],
            )?;
            for source in sources {
                give_items_the_project(conn, now, change, source, None, Some(change.id))?;
            }
            Ok(())
        }
        (Operation::Create, TargetKind::Item)
            if change.actor == Actor::User && !change.after.contains_key("project_id") =>
        {
            let sources = ids(
                conn,
                "SELECT DISTINCT v.source_id FROM evidence e
                 JOIN source_version v ON v.id = e.version_id
                 WHERE e.change_id = ?1 AND e.role = 'opened'",
                [change.id.to_string()],
            )?;
            if let [source] = sources.as_slice() {
                give_items_the_project(conn, now, change, *source, Some(change.target_id), None)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::Library;
    use super::*;

    #[test]
    fn a_cycle_of_merged_projects_gives_no_single_project() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut library = Library::open(dir.path()).unwrap();
        let mut project = |name: &str| {
            let mut fields = Fields::new();
            fields.insert("name".into(), name.into());
            library
                .apply_change(NewChange::create(Actor::User, TargetKind::Project, fields))
                .unwrap()
                .applied()
                .unwrap()
                .target_id
        };
        let (a, b) = (project("A"), project("B"));
        let source = library.create_meeting("it", 0).unwrap().id;
        library
            .apply_change(NewChange::assign(Actor::User, source, a, None))
            .unwrap();
        assert_eq!(single_project(&library.conn, source).unwrap(), Some((a, a)));
        // A damaged library, each project merged into the other: the walk ends.
        for (from, into) in [(a, b), (b, a)] {
            library
                .conn
                .execute(
                    "UPDATE project SET merged_into_id = ?2 WHERE id = ?1",
                    params![from.to_string(), into.to_string()],
                )
                .unwrap();
        }
        assert_eq!(single_project(&library.conn, source).unwrap(), None);
        // Next to a live project, the cycle is dropped like a removed project.
        let c = {
            let mut fields = Fields::new();
            fields.insert("name".into(), "C".into());
            library
                .apply_change(NewChange::create(Actor::User, TargetKind::Project, fields))
                .unwrap()
                .applied()
                .unwrap()
                .target_id
        };
        library
            .apply_change(NewChange::assign(Actor::User, source, c, None))
            .unwrap();
        assert_eq!(single_project(&library.conn, source).unwrap(), Some((c, c)));
    }
}
