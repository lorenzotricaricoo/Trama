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

use std::collections::HashSet;

use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::knowledge::{
    Actor, CHANGE_COLUMNS, Change, ChangeOutcome, ChangeReason, ChangeState, ItemKind, NewChange,
    NewEvidence, Operation, SkipReason, TargetKind, change_row,
};
use super::pages::touch_page;
use super::{Id, Library, MAX_MERGE_DEPTH, PageSubject, Result, StorageError, Timestamp, new_id};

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
fn fingerprint(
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
fn edited_by_user(conn: &Connection, kind: TargetKind, id: Id, key: &str) -> Result<bool> {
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
fn refused_by_user(conn: &Connection, fingerprint: &str, source: Option<Id>) -> Result<bool> {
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
fn undone_by_user_from(conn: &Connection, item: Id, source: Option<Id>) -> Result<bool> {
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
fn refused(conn: &Connection, change: &Change) -> Result<bool> {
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
fn source_of(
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
    id.map(|id| super::parse_id(&id)).transpose()
}

/// A page subject: `project` or `person`, and its id.
pub(super) type Subject = (&'static str, Id);

/// Marks for rewriting the pages of these subjects, creating the pages they don't have
/// yet, and queues their writing ([`super::pages`]).
pub(super) fn mark_pages_stale(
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
pub(super) fn item_subjects(conn: &Connection, item_id: Id) -> Result<Vec<Subject>> {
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
            subjects.push(("project", super::parse_id(&project)?));
        }
        if let Some(owner) = owner {
            subjects.push(("person", super::parse_id(&owner)?));
        }
    }
    Ok(subjects)
}

/// Marks stale the pages a change touches: its project or person, the project and owner
/// of an item (now and in the values given), the project of an assignment, what a note
/// is about.
fn touch_pages(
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
                subjects.push(("project", super::parse_id(&project)?));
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
                let about_id = super::parse_id(&about_id)?;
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

fn insert_evidence(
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

fn ids(conn: &Connection, sql: &str, params: impl rusqlite::Params) -> Result<Vec<Id>> {
    let mut stmt = conn.prepare_cached(sql)?;
    let rows = stmt.query_map(params, |row| super::id_column(row, 0))?;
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
                (Some(into), None) => current = super::parse_id(&into)?,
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
fn project_set_by_user(conn: &Connection, item_id: Id) -> Result<bool> {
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
    let root = root_of(conn, super::parse_id(&undoes)?)?;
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
            super::source_changes::opened_in_source()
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
fn follow_source_project(conn: &Connection, now: Timestamp, change: &Change) -> Result<()> {
    match (change.operation, change.target_kind) {
        (Operation::Assign, _) => {
            let source: String = conn.query_row(
                "SELECT source_id FROM assignment WHERE id = ?1",
                [change.target_id.to_string()],
                |row| row.get(0),
            )?;
            let source = super::parse_id(&source)?;
            give_items_the_project(conn, now, change, source, None, None)
        }
        (Operation::Merge, TargetKind::Project) => {
            let sources = ids(
                conn,
                &format!(
                    "{} SELECT DISTINCT a.source_id FROM assignment a
                     WHERE a.project_id IN family AND a.removed_at IS NULL
                     ORDER BY a.source_id",
                    super::knowledge::merged_family("project")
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

/// The first change of the chain `id` belongs to.
pub(super) fn root_of(conn: &Connection, mut id: Id) -> Result<Id> {
    loop {
        match load_change(conn, id)?.undoes_id {
            Some(undone) => id = undone,
            None => return Ok(id),
        }
    }
}

/// A change and the changes that undo it, in order.
fn chain_of(conn: &Connection, root: Id) -> Result<Vec<Change>> {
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
pub(super) struct Toggler {
    actor: Actor,
    source_id: Option<Id>,
    reason: Option<ChangeReason>,
}

pub(super) const BY_USER: Toggler = Toggler {
    actor: Actor::User,
    source_id: None,
    reason: None,
};

/// Undoes the effect of a chain if it is in place, or redoes it if it is not, then does
/// the same to the changes that depend on it. Records the new changes in `out`.
pub(super) fn toggle(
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
        .map(|(_, id)| super::parse_id(id))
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
pub(super) fn toggle_by_curator(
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
pub(super) fn retract(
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

#[cfg(test)]
mod tests {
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
