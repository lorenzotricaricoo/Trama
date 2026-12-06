//! Undo and redo: the chain of a change, the revert of its fields, and the toggles
//! by the user and by the curator.

use std::collections::HashSet;

use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;

#[cfg(doc)] // For the links of the docs.
use super::super::Library;
use super::super::knowledge::{
    Actor, CHANGE_COLUMNS, Change, ChangeReason, ChangeState, change_row,
};
use super::super::{Id, Result, StorageError, Timestamp, new_id};
use super::record::touch_pages;
use super::{
    ALIASES, ChangeRow, Fields, REMOVED_AT, insert_change, load_change, normalize_aliases,
    read_fields, record_exists, table, write_fields,
};

/// The first change of the chain `id` belongs to.
pub(in crate::storage) fn root_of(conn: &Connection, mut id: Id) -> Result<Id> {
    loop {
        match load_change(conn, id)?.undoes_id {
            Some(undone) => id = undone,
            None => return Ok(id),
        }
    }
}

/// A change and the changes that undo it, in order.
pub(super) fn chain_of(conn: &Connection, root: Id) -> Result<Vec<Change>> {
    let mut chain = vec![load_change(conn, root)?];
    loop {
        let last = chain.last().map(|change| change.id).unwrap_or(root);
        let next: Option<Change> = conn
            .query_row(
                &format!("SELECT {CHANGE_COLUMNS} FROM change WHERE undoes_id = ?1"),
                [last.to_string()],
                change_row,
            )
            .optional()?;
        match next {
            Some(change) => chain.push(change),
            None => return Ok(chain),
        }
    }
}

/// Writes back the values before `change`, for the fields that still hold its values
/// after (a field changed since keeps its newer value). Returns the fields reverted,
/// with their values before and after the revert.
fn revert(conn: &Connection, now: Timestamp, change: &Change) -> Result<(Fields, Fields)> {
    let mut was = Fields::new();
    let mut now_is = Fields::new();
    if !record_exists(conn, change.target_kind, change.target_id)? {
        // Purged with its source (an assignment): the history still undoes and redoes.
        return Ok((was, now_is));
    }
    match &change.before {
        // A creation is reverted by removing the record.
        None => {
            let key = REMOVED_AT.to_owned();
            let current = read_fields(conn, change.target_kind, change.target_id, [&key])?;
            if current[REMOVED_AT].is_null() {
                was.insert(key.clone(), Value::Null);
                now_is.insert(key, now.into());
            }
        }
        Some(before) => {
            // The names come from the stored change: refuse one `write()` would refuse
            // (an update never creates), before any of them goes into SQL.
            let table = table(change.target_kind);
            if change.after.keys().any(|key| !table.allows(key, false)) {
                return Err(StorageError::Invalid("unknown field"));
            }
            let current = read_fields(
                conn,
                change.target_kind,
                change.target_id,
                change.after.keys(),
            )?;
            for (key, value) in &change.after {
                if current[key] == *value {
                    was.insert(key.clone(), value.clone());
                    now_is.insert(key.clone(), before.get(key).cloned().unwrap_or(Value::Null));
                } else if key == ALIASES {
                    // Aliases are a set: the names the change added go, the names it took
                    // away come back, and the ones changed since stay as they are.
                    let reverted = revert_aliases(&current[key], before.get(key), value)?;
                    if reverted != current[key] {
                        was.insert(key.clone(), current[key].clone());
                        now_is.insert(key.clone(), reverted);
                    }
                }
            }
        }
    }
    if !now_is.is_empty() {
        write_fields(conn, change.target_kind, change.target_id, &now_is, now)?;
    }
    Ok((was, now_is))
}

/// The aliases `current` without the names a change from `before` to `after` added, and
/// with the names it took away, compared without case.
fn revert_aliases(current: &Value, before: Option<&Value>, after: &Value) -> Result<Value> {
    let names = |value: Option<&Value>| -> Vec<String> {
        value
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|name| name.as_str().map(str::to_owned))
            .collect()
    };
    let has = |list: &[String], name: &str| {
        list.iter()
            .any(|other| other.to_lowercase() == name.to_lowercase())
    };
    let (before, after) = (names(before), names(Some(after)));
    let mut out: Vec<Value> = names(Some(current))
        .into_iter()
        .filter(|name| !has(&after, name) || has(&before, name))
        .map(Value::from)
        .collect();
    out.extend(
        before
            .iter()
            .filter(|name| !has(&after, name))
            .map(|name| Value::from(name.as_str())),
    );
    normalize_aliases(&Value::Array(out))
}

/// Who undoes or redoes a chain: the user, or the curator because a source changed.
#[derive(Debug, Clone, Copy)]
pub(in crate::storage) struct Toggler {
    actor: Actor,
    source_id: Option<Id>,
    reason: Option<ChangeReason>,
}

pub(in crate::storage) const BY_USER: Toggler = Toggler {
    actor: Actor::User,
    source_id: None,
    reason: None,
};

/// Undoes the effect of a chain if it is in place, or redoes it if it is not, then does
/// the same to the changes that depend on it. Records the new changes in `out`.
pub(in crate::storage) fn toggle(
    conn: &Connection,
    now: Timestamp,
    root: Id,
    parent: Option<Id>,
    by: Toggler,
    out: &mut Vec<Change>,
) -> Result<()> {
    let chain = chain_of(conn, root)?;
    let restoring = chain[0].state == ChangeState::Undone;
    let head = chain.last().expect("a chain has its root").clone();
    let (was, now_is) = revert(conn, now, &head)?;
    for change in &chain {
        conn.execute(
            "UPDATE change SET state = CASE state WHEN 'applied' THEN 'undone' ELSE 'applied' END
             WHERE id = ?1",
            [change.id.to_string()],
        )?;
    }
    let id = new_id();
    insert_change(
        conn,
        ChangeRow {
            id,
            source_id: by.source_id,
            reason: by.reason,
            now,
            actor: by.actor,
            operation: head.operation,
            kind: head.target_kind,
            target_id: head.target_id,
            before: Some(&was),
            after: &now_is,
            curation_id: None,
            confidence: None,
            doubt_id: None,
            depends_on_id: parent,
            undoes_id: Some(head.id),
            fingerprint: None,
        },
    )?;
    touch_pages(
        conn,
        now,
        head.target_kind,
        head.target_id,
        &[&was, &now_is],
    )?;
    out.push(load_change(conn, id)?);

    // The changes that depend on this chain, newest first.
    let chain_ids: HashSet<Id> = chain.iter().map(|change| change.id).collect();
    let mut found: Vec<(i64, String)> = Vec::new();
    for member in &chain_ids {
        let mut stmt =
            conn.prepare_cached("SELECT rowid, id FROM change WHERE depends_on_id = ?1")?;
        let rows = stmt.query_map([member.to_string()], |row| Ok((row.get(0)?, row.get(1)?)))?;
        found.extend(rows.collect::<rusqlite::Result<Vec<_>>>()?);
    }
    found.sort_by_key(|(rowid, _)| std::cmp::Reverse(*rowid));
    let dependents = found
        .iter()
        .map(|(_, id)| super::super::parse_id(id))
        .collect::<Result<Vec<_>>>()?;
    let mut seen = HashSet::new();
    for dependent in dependents {
        let root = root_of(conn, dependent)?;
        if chain_ids.contains(&root) || !seen.insert(root) {
            continue;
        }
        let dependent_chain = chain_of(conn, root)?;
        let in_place = dependent_chain[0].state == ChangeState::Applied;
        let go = if restoring {
            // Redo only what the undo of this chain took away.
            let head = dependent_chain.last().expect("a chain has its root");
            !in_place && head.depends_on_id.is_some_and(|d| chain_ids.contains(&d))
        } else {
            in_place
        };
        if go {
            toggle(conn, now, root, Some(id), by, out)?;
        }
    }
    Ok(())
}

/// Undoes (or, when it is undone, redoes) the chain of `id` as the curator, because
/// `source_id` changed; see [`Library::retract_change`].
pub(in crate::storage) fn toggle_by_curator(
    conn: &Connection,
    now: Timestamp,
    id: Id,
    source_id: Id,
    reason: ChangeReason,
) -> Result<Vec<Change>> {
    let root = root_of(conn, id)?;
    let mut out = Vec::new();
    let by = Toggler {
        actor: Actor::Curator,
        source_id: Some(source_id),
        reason: Some(reason),
    };
    toggle(conn, now, root, None, by, &mut out)?;
    Ok(out)
}

/// Undoes a change of the curator whose effect is in place, as the curator.
pub(in crate::storage) fn retract(
    conn: &Connection,
    now: Timestamp,
    id: Id,
    source_id: Id,
    reason: ChangeReason,
) -> Result<Vec<Change>> {
    let change = load_change(conn, id)?;
    if change.actor != Actor::Curator
        || change.state != ChangeState::Applied
        || change.undoes_id.is_some()
    {
        return Ok(Vec::new());
    }
    toggle_by_curator(conn, now, id, source_id, reason)
}

#[cfg(test)]
mod tests {
    use rusqlite::params;

    use super::super::super::Library;
    use super::super::super::knowledge::{NewChange, TargetKind};
    use super::*;

    #[test]
    fn undo_refuses_a_stored_field_write_would_refuse() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut library = Library::open(dir.path()).unwrap();
        let mut fields = Fields::new();
        fields.insert("name".into(), "A".into());
        let project = library
            .apply_change(NewChange::create(Actor::User, TargetKind::Project, fields))
            .unwrap()
            .applied()
            .unwrap()
            .target_id;
        let rename = |library: &mut Library| {
            let mut fields = Fields::new();
            fields.insert("name".into(), "B".into());
            library
                .apply_change(NewChange::update(
                    Actor::User,
                    TargetKind::Project,
                    project,
                    fields,
                ))
                .unwrap()
                .applied()
                .unwrap()
                .id
        };
        let row = |library: &Library| -> (String, i64, i64) {
            library
                .conn
                .query_row(
                    "SELECT name, created_at, updated_at FROM project WHERE id = ?1",
                    [project.to_string()],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .unwrap()
        };

        // A change row edited in the library file: a real column outside the allowlist,
        // holding its current value so that undo would write `before` into it.
        let change = rename(&mut library);
        let (_, created_at, _) = row(&library);
        library
            .conn
            .execute(
                "UPDATE change SET after = json_set(after, '$.created_at', ?2),
                                   before = json_set(before, '$.created_at', 0)
                 WHERE id = ?1",
                params![change.to_string(), created_at],
            )
            .unwrap();
        let untouched = row(&library);
        let err = library.undo_change(change).unwrap_err();
        assert!(
            matches!(err, StorageError::Invalid("unknown field")),
            "{err}"
        );
        assert_eq!(row(&library), untouched);
        assert_eq!(
            load_change(&library.conn, change).unwrap().state,
            ChangeState::Applied
        );

        // A name with a quote, which would end the quoted identifier.
        library
            .conn
            .execute(
                "UPDATE change SET after = json_object('name', 'B', 'name\" = 1, \"text', 1),
                                   before = json_object('name', 'A')
                 WHERE id = ?1",
                [change.to_string()],
            )
            .unwrap();
        let err = library.undo_change(change).unwrap_err();
        assert!(
            matches!(err, StorageError::Invalid("unknown field")),
            "{err}"
        );
        assert_eq!(row(&library), untouched);

        // An untouched change still undoes and redoes.
        library
            .conn
            .execute(
                "UPDATE change SET after = json_object('name', 'B'),
                                   before = json_object('name', 'A')
                 WHERE id = ?1",
                [change.to_string()],
            )
            .unwrap();
        library.undo_change(change).unwrap();
        assert_eq!(row(&library).0, "A");
        library.redo_change(change).unwrap();
        assert_eq!(row(&library).0, "B");
    }
}
