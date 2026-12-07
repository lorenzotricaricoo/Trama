//! Changes: every write to the knowledge, with its history, undo and redo.
//!
//! A change records the values of the fields it changed, before and after. Applying it
//! writes the values after; undoing it writes the values before back, and is itself a
//! change (`undoes_id`), so undoing an undo is a redo. The changes of one chain (a change,
//! its undo, the redo…) alternate in state: `applied` means the change's effect is in
//! place. Undoing a change also undoes the changes that depend on it (`depends_on_id`),
//! and redoing it redoes those that the undo took away.
//!
//! The curator never overrides the user (ADR 0009):
//! - a change whose fingerprint the user undid, or whose record the user removed, is not
//!   applied again;
//! - a field the user changed last is left alone.
//!
//! The curator can also take back one of its own changes ([`Library::retract_change`]),
//! when the source behind it was moved to the trash or no longer says it: that undo is a
//! change by the curator, so it does not count as the user's refusal.
//!
//! Items follow the project of their source ([`follow_source_project`]): when an applied
//! assignment or merge of projects leaves a source with exactly one project, the items of
//! the source without a project go there, and so does an item the user creates in a
//! source that has one; each move is a change that depends on the assignment. Only these
//! three changes move items: removing one of two assignments, for one, leaves the items
//! of the source where they are.
//!
//! Every change marks for rewriting the pages of the projects and people it touches
//! (`page.stale_since`).

mod library;
mod projects;
mod record;
mod undo;

use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;

#[cfg(doc)] // For the links of the docs.
use super::Library;
use super::knowledge::{
    Actor, CHANGE_COLUMNS, Change, ChangeOutcome, ChangeReason, ItemKind, NewChange, Operation,
    SkipReason, TargetKind, change_row,
};
use super::{Id, Result, StorageError, Timestamp, new_id};
use projects::follow_source_project;
#[cfg(doc)] // For the links of the docs.
use projects::project_set_by_user;
pub(super) use projects::{items_to_place, place_item, source_projects};
pub(super) use record::{Subject, item_subjects, mark_pages_stale};
use record::{
    edited_by_user, fingerprint, insert_evidence, refused, refused_by_user, source_of, touch_pages,
    undone_by_user_from,
};
pub(super) use undo::{BY_USER, retract, root_of, toggle, toggle_by_curator};

/// Field values by column name, as stored in a change.
pub type Fields = serde_json::Map<String, Value>;

/// The pseudo-field with the aliases of a project or a person.
const ALIASES: &str = "aliases";
const REMOVED_AT: &str = "removed_at";

/// How the fields of one kind of record are stored.
struct Table {
    name: &'static str,
    /// Fields given only when the record is created.
    create_only: &'static [&'static str],
    /// Fields a change may write.
    mutable: &'static [&'static str],
    /// Table and column of the aliases, for projects and people.
    aliases: Option<(&'static str, &'static str)>,
}

impl Table {
    /// Whether a change may write `key`, which then goes into SQL as a column name: the
    /// one check for every path that writes fields, from a request or from the history.
    fn allows(&self, key: &str, creating: bool) -> bool {
        self.mutable.contains(&key)
            || (creating && self.create_only.contains(&key))
            || (key == ALIASES && self.aliases.is_some())
    }
}

fn table(kind: TargetKind) -> &'static Table {
    match kind {
        TargetKind::Project => &Table {
            name: "project",
            create_only: &[],
            mutable: &[
                "name",
                "description",
                "icon",
                "color",
                "merged_into_id",
                "archived_at",
                REMOVED_AT,
            ],
            aliases: Some(("project_alias", "project_id")),
        },
        TargetKind::Person => &Table {
            name: "person",
            create_only: &[],
            mutable: &["name", "role", "merged_into_id", REMOVED_AT],
            aliases: Some(("person_alias", "person_id")),
        },
        TargetKind::Item => &Table {
            name: "item",
            create_only: &["kind"],
            mutable: &[
                "text",
                "project_id",
                "state",
                "owner_id",
                "due_on",
                "decided_on",
                "replaced_by_id",
                "closed_by",
                "merged_into_id",
                REMOVED_AT,
            ],
            aliases: None,
        },
        TargetKind::Assignment => &Table {
            name: "assignment",
            create_only: &["source_id", "project_id"],
            mutable: &["confidence", REMOVED_AT],
            aliases: None,
        },
        TargetKind::CuratorNote => &Table {
            name: "curator_note",
            create_only: &["target_kind", "target_id"],
            mutable: &["text", REMOVED_AT],
            aliases: None,
        },
    }
}

/// Which operations apply to which records.
fn check_operation(operation: Operation, kind: TargetKind) -> Result<()> {
    use Operation as O;
    use TargetKind as K;
    let ok = match operation {
        O::Create => matches!(kind, K::Project | K::Person | K::Item),
        O::Update => true,
        O::Remove => kind != K::Assignment,
        O::Merge => matches!(kind, K::Project | K::Person | K::Item),
        O::Close => kind == K::Item,
        O::Assign | O::Unassign => kind == K::Assignment,
        O::Note => kind == K::CuratorNote,
    };
    if ok {
        Ok(())
    } else {
        Err(StorageError::Invalid(
            "this operation does not apply to this record",
        ))
    }
}

/// Checks that `fields` holds exactly the keys of `allowed`.
fn only_keys(fields: &Fields, allowed: &[&str]) -> Result<()> {
    if fields.keys().all(|key| allowed.contains(&key.as_str())) {
        Ok(())
    } else {
        Err(StorageError::Invalid("unexpected field for this operation"))
    }
}

fn to_sql(value: &Value) -> Result<SqlValue> {
    Ok(match value {
        Value::Null => SqlValue::Null,
        Value::Bool(flag) => SqlValue::Integer(i64::from(*flag)),
        Value::Number(number) => match number.as_i64() {
            Some(int) => SqlValue::Integer(int),
            None => SqlValue::Real(
                number
                    .as_f64()
                    .ok_or(StorageError::Invalid("number out of range"))?,
            ),
        },
        Value::String(text) => SqlValue::Text(text.clone()),
        Value::Array(_) | Value::Object(_) => {
            return Err(StorageError::Invalid("field values are scalars"));
        }
    })
}

fn from_sql(value: SqlValue) -> Value {
    match value {
        SqlValue::Null => Value::Null,
        SqlValue::Integer(int) => int.into(),
        SqlValue::Real(real) => real.into(),
        SqlValue::Text(text) => text.into(),
        SqlValue::Blob(_) => Value::Null,
    }
}

/// Trims, drops empty and duplicate (ignoring case) aliases, and sorts them.
fn normalize_aliases(value: &Value) -> Result<Value> {
    let Value::Array(list) = value else {
        return Err(StorageError::Invalid("aliases are a list of names"));
    };
    let mut names: Vec<String> = Vec::new();
    for entry in list {
        let name = entry
            .as_str()
            .ok_or(StorageError::Invalid("aliases are a list of names"))?
            .trim();
        if !name.is_empty()
            && !names
                .iter()
                .any(|n| n.to_lowercase() == name.to_lowercase())
        {
            names.push(name.to_owned());
        }
    }
    names.sort_by_key(|name| name.to_lowercase());
    Ok(Value::Array(names.into_iter().map(Value::from).collect()))
}

/// The current values of `keys` of a record.
fn read_fields<'a>(
    conn: &Connection,
    kind: TargetKind,
    id: Id,
    keys: impl IntoIterator<Item = &'a String>,
) -> Result<Fields> {
    let table = table(kind);
    let mut fields = Fields::new();
    for key in keys {
        let value = if key == ALIASES {
            let (alias_table, column) = table
                .aliases
                .ok_or(StorageError::Invalid("this record has no aliases"))?;
            let mut stmt = conn.prepare_cached(&format!(
                "SELECT alias FROM {alias_table} WHERE {column} = ?1 ORDER BY alias COLLATE trama_name"
            ))?;
            let names = stmt
                .query_map([id.to_string()], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            normalize_aliases(&Value::Array(names.into_iter().map(Value::from).collect()))?
        } else {
            let value: SqlValue = conn
                .query_row(
                    &format!("SELECT \"{key}\" FROM {} WHERE id = ?1", table.name),
                    [id.to_string()],
                    |row| row.get(0),
                )
                .optional()?
                .ok_or_else(|| StorageError::not_found(table.name, id))?;
            from_sql(value)
        };
        fields.insert(key.clone(), value);
    }
    Ok(fields)
}

fn write_aliases(conn: &Connection, kind: TargetKind, id: Id, value: &Value) -> Result<()> {
    let (alias_table, column) = table(kind)
        .aliases
        .ok_or(StorageError::Invalid("this record has no aliases"))?;
    conn.execute(
        &format!("DELETE FROM {alias_table} WHERE {column} = ?1"),
        [id.to_string()],
    )?;
    for name in normalize_aliases(value)?.as_array().into_iter().flatten() {
        conn.execute(
            &format!("INSERT INTO {alias_table} ({column}, alias) VALUES (?1, ?2)"),
            params![id.to_string(), name.as_str()],
        )?;
    }
    Ok(())
}

/// Writes field values to an existing record.
fn write_fields(
    conn: &Connection,
    kind: TargetKind,
    id: Id,
    fields: &Fields,
    now: Timestamp,
) -> Result<()> {
    let table = table(kind);
    let mut sets = Vec::new();
    let mut values = Vec::new();
    for (key, value) in fields {
        if key == ALIASES {
            write_aliases(conn, kind, id, value)?;
        } else {
            values.push(to_sql(value)?);
            sets.push(format!("\"{key}\" = ?{}", values.len()));
        }
    }
    values.push(SqlValue::Integer(now));
    sets.push(format!("updated_at = ?{}", values.len()));
    values.push(SqlValue::Text(id.to_string()));
    conn.execute(
        &format!(
            "UPDATE {} SET {} WHERE id = ?{}",
            table.name,
            sets.join(", "),
            values.len()
        ),
        rusqlite::params_from_iter(values),
    )?;
    Ok(())
}

fn insert_record(
    conn: &Connection,
    kind: TargetKind,
    id: Id,
    fields: &Fields,
    now: Timestamp,
) -> Result<()> {
    let table = table(kind);
    let mut columns = vec!["id".to_owned(), "created_at".into(), "updated_at".into()];
    let mut values = vec![
        SqlValue::Text(id.to_string()),
        SqlValue::Integer(now),
        SqlValue::Integer(now),
    ];
    for (key, value) in fields {
        if key != ALIASES {
            columns.push(format!("\"{key}\""));
            values.push(to_sql(value)?);
        }
    }
    let placeholders: Vec<String> = (1..=values.len()).map(|n| format!("?{n}")).collect();
    conn.execute(
        &format!(
            "INSERT INTO {} ({}) VALUES ({})",
            table.name,
            columns.join(", "),
            placeholders.join(", ")
        ),
        rusqlite::params_from_iter(values),
    )?;
    if let Some(aliases) = fields.get(ALIASES) {
        write_aliases(conn, kind, id, aliases)?;
    }
    Ok(())
}

fn record_exists(conn: &Connection, kind: TargetKind, id: Id) -> Result<bool> {
    Ok(conn
        .query_row(
            &format!("SELECT 1 FROM {} WHERE id = ?1", table(kind).name),
            [id.to_string()],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

fn id_field(fields: &Fields, key: &str) -> Result<Id> {
    fields
        .get(key)
        .and_then(Value::as_str)
        .and_then(|text| Id::parse_str(text).ok())
        .ok_or(StorageError::Invalid("missing or invalid id field"))
}

fn json_text(fields: &Fields) -> String {
    Value::Object(fields.clone()).to_string()
}

pub(super) fn load_change(conn: &Connection, id: Id) -> Result<Change> {
    conn.query_row(
        &format!("SELECT {CHANGE_COLUMNS} FROM change WHERE id = ?1"),
        [id.to_string()],
        change_row,
    )
    .optional()?
    .ok_or_else(|| StorageError::not_found("change", id))
}

struct ChangeRow<'a> {
    id: Id,
    source_id: Option<Id>,
    reason: Option<ChangeReason>,
    now: Timestamp,
    actor: Actor,
    operation: Operation,
    kind: TargetKind,
    target_id: Id,
    before: Option<&'a Fields>,
    after: &'a Fields,
    curation_id: Option<Id>,
    confidence: Option<f64>,
    doubt_id: Option<Id>,
    depends_on_id: Option<Id>,
    undoes_id: Option<Id>,
    fingerprint: Option<String>,
}

fn insert_change(conn: &Connection, row: ChangeRow<'_>) -> Result<()> {
    let opt = |id: Option<Id>| id.map(|id| id.to_string());
    conn.execute(
        "INSERT INTO change (id, at, actor, operation, target_kind, target_id, before, after,
             curation_id, confidence, doubt_id, depends_on_id, undoes_id, state, fingerprint,
             source_id, reason, model)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, 'applied', ?14,
                 ?15, ?16, (SELECT model FROM curation WHERE id = ?9))",
        params![
            row.id.to_string(),
            row.now,
            row.actor.as_str(),
            row.operation.as_str(),
            row.kind.as_str(),
            row.target_id.to_string(),
            row.before.map(json_text),
            json_text(row.after),
            opt(row.curation_id),
            row.confidence,
            opt(row.doubt_id),
            opt(row.depends_on_id),
            opt(row.undoes_id),
            row.fingerprint,
            opt(row.source_id),
            row.reason.map(ChangeReason::as_str),
        ],
    )?;
    Ok(())
}

/// The source a run read, or the one the run of an answered doubt read.
/// Applies a change inside the caller's transaction, with what follows from it: the items
/// of a source that gets a single project go to that project ([`follow_source_project`]).
pub(super) fn apply(
    conn: &Connection,
    now: Timestamp,
    change: NewChange,
    doubt_id: Option<Id>,
) -> Result<ChangeOutcome> {
    let outcome = write(conn, now, change, doubt_id, Guard::UsersFields)?;
    if let ChangeOutcome::Applied(change) = &outcome {
        follow_source_project(conn, now, change)?;
    }
    Ok(outcome)
}

/// Applies changes inside the caller's transaction, then what follows from them once they
/// are all in place: several assignments of one source give its items no project, where
/// applying them one by one would give them the first ([`follow_source_project`]).
pub(super) fn apply_together(
    conn: &Connection,
    now: Timestamp,
    changes: Vec<NewChange>,
    doubt_id: Option<Id>,
) -> Result<Vec<ChangeOutcome>> {
    let mut outcomes = Vec::with_capacity(changes.len());
    for change in changes {
        outcomes.push(write(conn, now, change, doubt_id, Guard::UsersFields)?);
    }
    if let Some(ChangeOutcome::Applied(last)) = outcomes
        .iter()
        .rev()
        .find(|outcome| matches!(outcome, ChangeOutcome::Applied(_)))
    {
        follow_source_project(conn, now, last)?;
    }
    Ok(outcomes)
}

/// Which fields a change by the curator leaves alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Guard {
    /// Those the user changed last (a creation by the user counts as changing them all).
    UsersFields,
    /// None: the caller checked them already ([`project_set_by_user`]).
    Checked,
}

/// Writes a change and records it.
fn write(
    conn: &Connection,
    now: Timestamp,
    change: NewChange,
    doubt_id: Option<Id>,
    guard: Guard,
) -> Result<ChangeOutcome> {
    let NewChange {
        actor,
        operation,
        target_kind,
        target_id,
        mut after,
        evidence,
        curation_id,
        confidence,
        depends_on_id,
        source_id,
        reason,
    } = change;
    check_operation(operation, target_kind)?;
    if confidence.is_some_and(|c| !(0.0..=1.0).contains(&c)) {
        return Err(StorageError::Invalid("a confidence is between 0 and 1"));
    }
    let table = table(target_kind);

    // What the operation writes.
    match operation {
        Operation::Remove | Operation::Unassign => {
            only_keys(&after, &[])?;
            after.insert(REMOVED_AT.into(), now.into());
        }
        Operation::Merge => {
            only_keys(&after, &["merged_into_id"])?;
            id_field(&after, "merged_into_id")?;
        }
        Operation::Close => {
            only_keys(&after, &["state"])?;
            after.insert("closed_by".into(), actor.as_str().into());
        }
        Operation::Assign => {
            only_keys(&after, &["source_id", "project_id"])?;
            id_field(&after, "source_id")?;
            id_field(&after, "project_id")?;
        }
        Operation::Note => {
            only_keys(&after, &["target_kind", "target_id", "text"])?;
            let kind: TargetKind = after
                .get("target_kind")
                .and_then(Value::as_str)
                .ok_or(StorageError::Invalid("a note needs a target"))?
                .parse()
                .map_err(|_| StorageError::Invalid("a note needs a target"))?;
            if !matches!(
                kind,
                TargetKind::Project | TargetKind::Person | TargetKind::Item
            ) {
                return Err(StorageError::Invalid(
                    "notes are about projects, people and items",
                ));
            }
            let about = id_field(&after, "target_id")?;
            if !record_exists(conn, kind, about)? {
                return Err(StorageError::not_found(table_name(kind), about));
            }
        }
        Operation::Create | Operation::Update => {}
    }
    if let Some(aliases) = after.get(ALIASES) {
        let normalized = normalize_aliases(aliases)?;
        after.insert(ALIASES.into(), normalized);
    }

    let creates = matches!(
        operation,
        Operation::Create | Operation::Assign | Operation::Note
    );
    let fingerprint = Some(fingerprint(
        target_kind,
        operation,
        if creates { None } else { target_id },
        &after,
    ));

    // The record: a new one, or an existing one (an assignment made before is revived).
    let (target_id, creating) = match operation {
        Operation::Create | Operation::Note => (target_id.unwrap_or_else(new_id), true),
        Operation::Assign => {
            let existing: Option<String> = conn
                .query_row(
                    "SELECT id FROM assignment WHERE source_id = ?1 AND project_id = ?2",
                    params![
                        id_field(&after, "source_id")?.to_string(),
                        id_field(&after, "project_id")?.to_string()
                    ],
                    |row| row.get(0),
                )
                .optional()?;
            let user_value = |c: Option<f64>| match actor {
                Actor::User => Value::Null,
                Actor::Curator => c.map_or(Value::Null, Value::from),
            };
            match existing {
                Some(id) => {
                    after = Fields::new();
                    after.insert(REMOVED_AT.into(), Value::Null);
                    after.insert("confidence".into(), user_value(confidence));
                    (super::parse_id(&id)?, false)
                }
                None => {
                    after.insert("confidence".into(), user_value(confidence));
                    (new_id(), true)
                }
            }
        }
        _ => (
            target_id.ok_or(StorageError::Invalid("this change needs a target"))?,
            false,
        ),
    };

    if let Some(key) = after.keys().find(|key| !table.allows(key, creating)) {
        return Err(if table.create_only.contains(&key.as_str()) {
            StorageError::Invalid("this field is set when the record is created")
        } else {
            StorageError::Invalid("unknown field")
        });
    }

    let source_id = match source_id {
        Some(id) => Some(id),
        None => source_of(conn, curation_id, doubt_id)?,
    };
    // A mention of a person (a quote of a source, and a role they had none) is the same
    // change in every source: the user undoing it refuses it from that source only. The
    // role they undid stays theirs, as a field they changed last (#178). Any other update
    // of a person (a new name) is refused from every source, as before.
    let mention = operation == Operation::Update
        && target_kind == TargetKind::Person
        && after.keys().all(|key| key == "role");
    let refused_in = if mention { source_id } else { None };
    if actor == Actor::Curator
        && let Some(fingerprint) = &fingerprint
        && refused_by_user(conn, fingerprint, refused_in)?
    {
        return Ok(ChangeOutcome::Skipped(SkipReason::RefusedByUser));
    }

    let mut before = None;
    if creating {
        if record_exists(conn, target_kind, target_id)? {
            return Err(StorageError::Invalid(
                "a record with this id already exists",
            ));
        }
        if target_kind == TargetKind::Item && !after.contains_key("state") {
            let kind: ItemKind = after
                .get("kind")
                .and_then(Value::as_str)
                .ok_or(StorageError::Invalid("an item needs a kind"))?
                .parse()
                .map_err(|_| StorageError::Invalid("unknown item kind"))?;
            after.insert("state".into(), kind.initial_state().as_str().into());
        }
    } else {
        if !record_exists(conn, target_kind, target_id)? {
            return Err(StorageError::not_found(table.name, target_id));
        }
        let current = read_fields(conn, target_kind, target_id, after.keys())?;
        after.retain(|key, value| current[key] != *value);
        let mut dropped = false;
        if actor == Actor::Curator && guard == Guard::UsersFields {
            let keys: Vec<String> = after.keys().cloned().collect();
            for key in keys {
                if edited_by_user(conn, target_kind, target_id, &key)? {
                    after.remove(&key);
                    dropped = true;
                    if operation == Operation::Assign && key == REMOVED_AT {
                        // The user removed this assignment: the curator does not bring it back.
                        return Ok(ChangeOutcome::Skipped(SkipReason::ChangedByUser));
                    }
                }
            }
        }
        // An update of an item the guard left with no field still attaches its quote (the
        // source is news of the item), unless the user undid a change of this source on
        // the item: that took its quote away on purpose, and it would come back (#171).
        if after.is_empty()
            && (evidence.is_empty()
                || (dropped
                    && target_kind == TargetKind::Item
                    && undone_by_user_from(conn, target_id, source_id)?))
        {
            return Ok(ChangeOutcome::Skipped(if dropped {
                SkipReason::ChangedByUser
            } else {
                SkipReason::NoChange
            }));
        }
        before = Some(
            after
                .keys()
                .map(|key| (key.clone(), current[key].clone()))
                .collect::<Fields>(),
        );
    }

    if creating {
        insert_record(conn, target_kind, target_id, &after, now)?;
    } else if !after.is_empty() {
        write_fields(conn, target_kind, target_id, &after, now)?;
    }
    let change_id = new_id();
    insert_change(
        conn,
        ChangeRow {
            id: change_id,
            source_id,
            reason,
            now,
            actor,
            operation,
            kind: target_kind,
            target_id,
            before: before.as_ref(),
            after: &after,
            curation_id,
            confidence,
            doubt_id,
            depends_on_id,
            undoes_id: None,
            fingerprint,
        },
    )?;
    insert_evidence(conn, target_kind, target_id, change_id, &evidence, now)?;
    let mut values = vec![&after];
    values.extend(before.as_ref());
    touch_pages(conn, now, target_kind, target_id, &values)?;
    Ok(ChangeOutcome::Applied(Box::new(load_change(
        conn, change_id,
    )?)))
}

fn table_name(kind: TargetKind) -> &'static str {
    table(kind).name
}

/// The change that assigned a source to a project and whose effect is in place; `None`
/// if the assignment is removed or was never made.
pub(super) fn assignment_change(
    conn: &Connection,
    source_id: Id,
    project_id: Id,
) -> Result<Option<Id>> {
    let id: Option<String> = conn
        .query_row(
            "SELECT c.id FROM change c JOIN assignment a ON a.id = c.target_id
             WHERE c.target_kind = 'assignment' AND a.source_id = ?1 AND a.project_id = ?2
               AND a.removed_at IS NULL AND c.operation = 'assign'
               AND c.undoes_id IS NULL AND c.state = 'applied'
             ORDER BY c.rowid DESC LIMIT 1",
            params![source_id.to_string(), project_id.to_string()],
            |row| row.get(0),
        )
        .optional()?;
    id.map(|id| super::parse_id(&id)).transpose()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aliases_are_trimmed_deduplicated_and_sorted() {
        let value = serde_json::json!([" Zeta ", "alpha", "ALPHA", "", "Beta"]);
        assert_eq!(
            normalize_aliases(&value).unwrap(),
            serde_json::json!(["alpha", "Beta", "Zeta"])
        );
        assert!(normalize_aliases(&serde_json::json!("x")).is_err());
    }
}
