//! What goes with a change: its fingerprint and the user's refusals, its source, the
//! pages it marks for rewriting and its evidence.

use std::collections::HashSet;

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::super::knowledge::{
    Actor, CHANGE_COLUMNS, Change, ChangeState, NewEvidence, Operation, TargetKind, change_row,
};
use super::super::pages::touch_page;
use super::super::{Id, PageSubject, Result, StorageError, Timestamp, new_id};
use super::undo::chain_of;
use super::{Fields, REMOVED_AT, read_fields, record_exists};

/// JSON with object keys sorted, so equal values hash the same.
fn canonical(value: &Value) -> String {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let body: Vec<String> = keys
                .into_iter()
                .map(|key| format!("{}:{}", Value::from(key.as_str()), canonical(&map[key])))
                .collect();
            format!("{{{}}}", body.join(","))
        }
        Value::Array(list) => {
            let body: Vec<String> = list.iter().map(canonical).collect();
            format!("[{}]", body.join(","))
        }
        other => other.to_string(),
    }
}

/// A hash of the target, the operation and the values after. For a creation the target
/// is left out (a new record gets a new id each time); so are the confidence and the
/// times of removal or archiving, which differ from one run to the next.
pub(super) fn fingerprint(
    kind: TargetKind,
    operation: Operation,
    target_id: Option<Id>,
    after: &Fields,
) -> String {
    let mut values = Fields::new();
    for (key, value) in after {
        match key.as_str() {
            "confidence" => {}
            REMOVED_AT | "archived_at" => {
                values.insert(key.clone(), Value::Bool(!value.is_null()));
            }
            _ => {
                values.insert(key.clone(), value.clone());
            }
        }
    }
    let mut subject = Fields::new();
    subject.insert("kind".into(), kind.as_str().into());
    subject.insert("operation".into(), operation.as_str().into());
    if let Some(id) = target_id {
        subject.insert("target".into(), id.to_string().into());
    }
    subject.insert("after".into(), Value::Object(values));
    let digest = Sha256::digest(canonical(&Value::Object(subject)).as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Who changed `key` of a record last. A creation counts as changing every field.
fn last_actor(conn: &Connection, kind: TargetKind, id: Id, key: &str) -> Result<Option<Actor>> {
    let actor: Option<String> = conn
        .query_row(
            "SELECT actor FROM change
             WHERE target_kind = ?1 AND target_id = ?2
               AND (before IS NULL
                    OR EXISTS (SELECT 1 FROM json_each(change.after) WHERE json_each.key = ?3))
             ORDER BY rowid DESC LIMIT 1",
            params![kind.as_str(), id.to_string(), key],
            |row| row.get(0),
        )
        .optional()?;
    actor.map(|actor| actor.parse()).transpose()
}

/// Whether the user edited `key` of a record last (data model, "What the curator may not
/// do"): the last change to write it, or the creation, is the user's own, made by hand or
/// by undoing or redoing. On an item, accepting a doubt applies the curator's proposal, so
/// it is not an edit by the user (decision of 2026-11-29, #178); on the other records (a
/// project created or an assignment made by answering) it still is.
pub(super) fn edited_by_user(
    conn: &Connection,
    kind: TargetKind,
    id: Id,
    key: &str,
) -> Result<bool> {
    let last: Option<(String, Option<String>)> = conn
        .query_row(
            "SELECT actor, doubt_id FROM change
             WHERE target_kind = ?1 AND target_id = ?2
               AND (before IS NULL
                    OR EXISTS (SELECT 1 FROM json_each(change.after) WHERE json_each.key = ?3))
             ORDER BY rowid DESC LIMIT 1",
            params![kind.as_str(), id.to_string(), key],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    Ok(match last {
        Some((actor, doubt_id)) => {
            actor.parse::<Actor>()? == Actor::User
                && (doubt_id.is_none() || kind != TargetKind::Item)
        }
        None => false,
    })
}

/// Whether the user refused a change with this fingerprint: they undid it, or removed
/// the record it created. An undo by the curator (a source moved to the trash or
/// edited) is not a refusal, and neither is a record purged with its source. With
/// `source`, only the changes made for that source count.
pub(super) fn refused_by_user(
    conn: &Connection,
    fingerprint: &str,
    source: Option<Id>,
) -> Result<bool> {
    let earlier: Vec<Change> = {
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT {CHANGE_COLUMNS} FROM change
             WHERE fingerprint = ?1 AND undoes_id IS NULL AND (?2 IS NULL OR source_id = ?2)"
        ))?;
        stmt.query_map(
            params![fingerprint, source.map(|id| id.to_string())],
            change_row,
        )?
        .collect::<rusqlite::Result<_>>()?
    };
    for change in earlier {
        if refused(conn, &change)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the user undid a change made for `source` on the item `item`.
pub(super) fn undone_by_user_from(conn: &Connection, item: Id, source: Option<Id>) -> Result<bool> {
    let Some(source) = source else {
        return Ok(false);
    };
    let earlier: Vec<Change> = {
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT {CHANGE_COLUMNS} FROM change
             WHERE target_kind = 'item' AND target_id = ?1 AND source_id = ?2
               AND undoes_id IS NULL"
        ))?;
        stmt.query_map(params![item.to_string(), source.to_string()], change_row)?
            .collect::<rusqlite::Result<_>>()?
    };
    for change in earlier {
        if change.state == ChangeState::Undone && refused(conn, &change)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the user refused this change: they undid it, or removed the record it created.
pub(super) fn refused(conn: &Connection, change: &Change) -> Result<bool> {
    if change.state == ChangeState::Undone {
        let chain = chain_of(conn, change.id)?;
        return Ok(chain.last().map(|undo| undo.actor) == Some(Actor::User));
    }
    let creates = matches!(
        change.operation,
        Operation::Create | Operation::Assign | Operation::Note
    );
    if creates && record_exists(conn, change.target_kind, change.target_id)? {
        let removed = read_fields(
            conn,
            change.target_kind,
            change.target_id,
            [&REMOVED_AT.to_owned()],
        )?;
        return Ok(!removed[REMOVED_AT].is_null()
            && last_actor(conn, change.target_kind, change.target_id, REMOVED_AT)?
                == Some(Actor::User));
    }
    Ok(false)
}

pub(super) fn source_of(
    conn: &Connection,
    curation_id: Option<Id>,
    doubt_id: Option<Id>,
) -> Result<Option<Id>> {
    let id: Option<String> = match (curation_id, doubt_id) {
        (Some(curation), _) => conn
            .query_row(
                "SELECT v.source_id FROM curation c JOIN source_version v ON v.id = c.version_id
                 WHERE c.id = ?1",
                [curation.to_string()],
                |row| row.get(0),
            )
            .optional()?,
        (None, Some(doubt)) => conn
            .query_row(
                "SELECT v.source_id FROM doubt d
                 JOIN curation c ON c.id = d.curation_id
                 JOIN source_version v ON v.id = c.version_id
                 WHERE d.id = ?1",
                [doubt.to_string()],
                |row| row.get(0),
            )
            .optional()?,
        (None, None) => None,
    };
    id.map(|id| super::super::parse_id(&id)).transpose()
}

/// A page subject: `project` or `person`, and its id.
pub(in crate::storage) type Subject = (&'static str, Id);

/// Marks for rewriting the pages of these subjects, creating the pages they don't have
/// yet, and queues their writing ([`super::super::pages`]).
pub(in crate::storage) fn mark_pages_stale(
    conn: &Connection,
    now: Timestamp,
    subjects: impl IntoIterator<Item = Subject>,
) -> Result<()> {
    let mut seen = HashSet::new();
    for (kind, id) in subjects {
        if seen.insert((kind, id)) {
            let kind = kind.parse::<PageSubject>()?;
            touch_page(conn, now, kind, id)?;
        }
    }
    Ok(())
}

/// The subjects whose pages show an item: its project and its owner.
pub(in crate::storage) fn item_subjects(conn: &Connection, item_id: Id) -> Result<Vec<Subject>> {
    let row: Option<(Option<String>, Option<String>)> = conn
        .query_row(
            "SELECT project_id, owner_id FROM item WHERE id = ?1",
            [item_id.to_string()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let mut subjects = Vec::new();
    if let Some((project, owner)) = row {
        if let Some(project) = project {
            subjects.push(("project", super::super::parse_id(&project)?));
        }
        if let Some(owner) = owner {
            subjects.push(("person", super::super::parse_id(&owner)?));
        }
    }
    Ok(subjects)
}

/// Marks stale the pages a change touches: its project or person, the project and owner
/// of an item (now and in the values given), the project of an assignment, what a note
/// is about.
pub(super) fn touch_pages(
    conn: &Connection,
    now: Timestamp,
    kind: TargetKind,
    id: Id,
    values: &[&Fields],
) -> Result<()> {
    let mut subjects = Vec::new();
    match kind {
        TargetKind::Project => subjects.push(("project", id)),
        TargetKind::Person => subjects.push(("person", id)),
        TargetKind::Item => {
            subjects.extend(item_subjects(conn, id)?);
            for fields in values {
                for (key, subject) in [("project_id", "project"), ("owner_id", "person")] {
                    if let Some(Ok(id)) = fields.get(key).and_then(Value::as_str).map(Id::parse_str)
                    {
                        subjects.push((subject, id));
                    }
                }
            }
        }
        TargetKind::Assignment => {
            let project: Option<String> = conn
                .query_row(
                    "SELECT project_id FROM assignment WHERE id = ?1",
                    [id.to_string()],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(project) = project {
                subjects.push(("project", super::super::parse_id(&project)?));
            }
        }
        TargetKind::CuratorNote => {
            let about: Option<(String, String)> = conn
                .query_row(
                    "SELECT target_kind, target_id FROM curator_note WHERE id = ?1",
                    [id.to_string()],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            if let Some((about_kind, about_id)) = about {
                let about_id = super::super::parse_id(&about_id)?;
                match about_kind.parse::<TargetKind>()? {
                    TargetKind::Project => subjects.push(("project", about_id)),
                    TargetKind::Person => subjects.push(("person", about_id)),
                    TargetKind::Item => subjects.extend(item_subjects(conn, about_id)?),
                    _ => {}
                }
            }
        }
    }
    mark_pages_stale(conn, now, subjects)
}

pub(super) fn insert_evidence(
    conn: &Connection,
    kind: TargetKind,
    target_id: Id,
    change_id: Id,
    evidence: &[NewEvidence],
    now: Timestamp,
) -> Result<()> {
    let column = match kind {
        TargetKind::Item => "item_id",
        TargetKind::Person => "person_id",
        _ if evidence.is_empty() => return Ok(()),
        _ => {
            return Err(StorageError::Invalid("only items and people have evidence"));
        }
    };
    for quote in evidence {
        conn.execute(
            &format!(
                "INSERT INTO evidence (id, {column}, change_id, role, version_id, segment_id,
                     recording_note_id, char_start, char_end, quote, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)"
            ),
            params![
                new_id().to_string(),
                target_id.to_string(),
                change_id.to_string(),
                quote.role.as_str(),
                quote.version_id.to_string(),
                quote.segment_id,
                quote.recording_note_id.map(|id| id.to_string()),
                quote.char_start,
                quote.char_end,
                quote.quote,
                now
            ],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_json_sorts_keys() {
        let a: Value =
            serde_json::from_str(r#"{"b":1,"a":{"d":[1,{"z":0,"y":1}],"c":null}}"#).unwrap();
        let b: Value =
            serde_json::from_str(r#"{"a":{"c":null,"d":[1,{"y":1,"z":0}]},"b":1}"#).unwrap();
        assert_eq!(canonical(&a), canonical(&b));
        assert_eq!(
            canonical(&a),
            r#"{"a":{"c":null,"d":[1,{"y":1,"z":0}]},"b":1}"#
        );
    }

    #[test]
    fn fingerprints_ignore_volatile_values() {
        let mut first = Fields::new();
        first.insert("text".into(), "Ship it".into());
        first.insert("confidence".into(), 0.81.into());
        let mut second = first.clone();
        second.insert("confidence".into(), 0.93.into());
        let a = fingerprint(TargetKind::Item, Operation::Create, None, &first);
        assert_eq!(
            a,
            fingerprint(TargetKind::Item, Operation::Create, None, &second)
        );
        assert_eq!(a.len(), 64);
        let mut removed = Fields::new();
        removed.insert(REMOVED_AT.into(), 5.into());
        let mut later = Fields::new();
        later.insert(REMOVED_AT.into(), 9.into());
        let id = new_id();
        assert_eq!(
            fingerprint(TargetKind::Item, Operation::Remove, Some(id), &removed),
            fingerprint(TargetKind::Item, Operation::Remove, Some(id), &later)
        );
        assert_ne!(
            fingerprint(TargetKind::Item, Operation::Remove, Some(id), &removed),
            fingerprint(
                TargetKind::Item,
                Operation::Remove,
                Some(new_id()),
                &removed
            )
        );
    }
}
