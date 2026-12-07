//! Phase 2 knowledge: projects, people, items and their evidence, the curator's runs,
//! doubts and notes. See `docs/architecture/data-model.md` (Phase 2: knowledge).
//!
//! Every write to a project, a person, an item, an assignment or a curator note goes
//! through a [`Change`] (see [`super::changes`]), so it can be undone. This module holds
//! the records and the reads; the curator itself (model calls) lives elsewhere.

mod library;
mod records;

use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Serialize;

use super::changes;
use super::{Id, Result, StorageError, Timestamp, enum_column, id_column, new_id};

pub use records::*;

fn opt_id(row: &Row<'_>, index: usize) -> rusqlite::Result<Option<Id>> {
    let text: Option<String> = row.get(index)?;
    text.map(|text| {
        Id::parse_str(&text).map_err(|err| {
            rusqlite::Error::FromSqlConversionFailure(
                index,
                rusqlite::types::Type::Text,
                err.into(),
            )
        })
    })
    .transpose()
}

fn opt_enum<T>(row: &Row<'_>, index: usize) -> rusqlite::Result<Option<T>>
where
    T: std::str::FromStr<Err = StorageError>,
{
    let text: Option<String> = row.get(index)?;
    text.map(|text| {
        text.parse().map_err(|err: StorageError| {
            rusqlite::Error::FromSqlConversionFailure(
                index,
                rusqlite::types::Type::Text,
                err.into(),
            )
        })
    })
    .transpose()
}

fn json_column<T: serde::de::DeserializeOwned>(row: &Row<'_>, index: usize) -> rusqlite::Result<T> {
    let text: String = row.get(index)?;
    serde_json::from_str(&text).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(index, rusqlite::types::Type::Text, err.into())
    })
}

fn opt_json_column<T: serde::de::DeserializeOwned>(
    row: &Row<'_>,
    index: usize,
) -> rusqlite::Result<Option<T>> {
    let text: Option<String> = row.get(index)?;
    text.map(|text| {
        serde_json::from_str(&text).map_err(|err| {
            rusqlite::Error::FromSqlConversionFailure(
                index,
                rusqlite::types::Type::Text,
                err.into(),
            )
        })
    })
    .transpose()
}

pub(super) fn to_json<T: Serialize>(value: &T) -> Result<String> {
    serde_json::to_string(value).map_err(|err| StorageError::Corrupt(err.to_string()))
}

pub(super) const PROJECT_COLUMNS: &str = "id, name, description, icon, color, merged_into_id, archived_at, \
     removed_at, created_at, updated_at";

pub(super) fn project_row(row: &Row<'_>) -> rusqlite::Result<Project> {
    Ok(Project {
        id: id_column(row, 0)?,
        name: row.get(1)?,
        description: row.get(2)?,
        icon: row.get(3)?,
        color: opt_enum(row, 4)?,
        aliases: Vec::new(),
        merged_into_id: opt_id(row, 5)?,
        archived_at: row.get(6)?,
        removed_at: row.get(7)?,
        created_at: row.get(8)?,
        updated_at: row.get(9)?,
    })
}

pub(super) const PERSON_COLUMNS: &str =
    "id, name, role, is_me, merged_into_id, removed_at, created_at, updated_at";

pub(super) fn person_row(row: &Row<'_>) -> rusqlite::Result<Person> {
    Ok(Person {
        id: id_column(row, 0)?,
        name: row.get(1)?,
        role: row.get(2)?,
        is_me: row.get(3)?,
        aliases: Vec::new(),
        merged_into_id: opt_id(row, 4)?,
        removed_at: row.get(5)?,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
    })
}

pub(super) const ASSIGNMENT_COLUMNS: &str =
    "id, source_id, project_id, confidence, removed_at, created_at, updated_at";

pub(super) fn assignment_row(row: &Row<'_>) -> rusqlite::Result<Assignment> {
    Ok(Assignment {
        id: id_column(row, 0)?,
        source_id: id_column(row, 1)?,
        project_id: id_column(row, 2)?,
        confidence: row.get(3)?,
        removed_at: row.get(4)?,
        created_at: row.get(5)?,
        updated_at: row.get(6)?,
    })
}

pub(super) const ITEM_COLUMNS: &str = "id, kind, text, project_id, state, owner_id, due_on, decided_on, \
     replaced_by_id, closed_by, merged_into_id, removed_at, created_at, updated_at";

pub(super) fn item_row(row: &Row<'_>) -> rusqlite::Result<Item> {
    Ok(Item {
        id: id_column(row, 0)?,
        kind: enum_column(row, 1)?,
        text: row.get(2)?,
        project_id: opt_id(row, 3)?,
        state: enum_column(row, 4)?,
        owner_id: opt_id(row, 5)?,
        due_on: row.get(6)?,
        decided_on: row.get(7)?,
        replaced_by_id: opt_id(row, 8)?,
        closed_by: opt_enum(row, 9)?,
        merged_into_id: opt_id(row, 10)?,
        removed_at: row.get(11)?,
        created_at: row.get(12)?,
        updated_at: row.get(13)?,
    })
}

pub(super) const EVIDENCE_COLUMNS: &str = "e.id, e.item_id, e.person_id, e.change_id, e.role, e.version_id, \
     e.segment_id, e.recording_note_id, e.char_start, e.char_end, e.quote, e.created_at";

pub(super) fn evidence_row(row: &Row<'_>) -> rusqlite::Result<Evidence> {
    Ok(Evidence {
        id: id_column(row, 0)?,
        item_id: opt_id(row, 1)?,
        person_id: opt_id(row, 2)?,
        change_id: opt_id(row, 3)?,
        role: enum_column(row, 4)?,
        version_id: id_column(row, 5)?,
        segment_id: row.get(6)?,
        recording_note_id: opt_id(row, 7)?,
        char_start: row.get(8)?,
        char_end: row.get(9)?,
        quote: row.get(10)?,
        created_at: row.get(11)?,
    })
}

pub(super) const CURATION_COLUMNS: &str =
    "id, version_id, job_id, model, prompt_version, state, started_at, finished_at";

pub(super) fn curation_row(row: &Row<'_>) -> rusqlite::Result<Curation> {
    Ok(Curation {
        id: id_column(row, 0)?,
        version_id: id_column(row, 1)?,
        job_id: opt_id(row, 2)?,
        model: row.get(3)?,
        prompt_version: row.get(4)?,
        state: enum_column(row, 5)?,
        started_at: row.get(6)?,
        finished_at: row.get(7)?,
    })
}

pub(super) const CHANGE_COLUMNS: &str = "id, at, actor, operation, target_kind, target_id, before, \
     after, curation_id, confidence, doubt_id, depends_on_id, undoes_id, state, fingerprint, \
     source_id, reason";

pub(super) fn change_row(row: &Row<'_>) -> rusqlite::Result<Change> {
    change_row_at(row, 0)
}

/// A change read from [`CHANGE_COLUMNS`] starting at column `at`.
pub(super) fn change_row_at(row: &Row<'_>, at: usize) -> rusqlite::Result<Change> {
    Ok(Change {
        id: id_column(row, at)?,
        at: row.get(at + 1)?,
        actor: enum_column(row, at + 2)?,
        operation: enum_column(row, at + 3)?,
        target_kind: enum_column(row, at + 4)?,
        target_id: id_column(row, at + 5)?,
        before: opt_json_column(row, at + 6)?,
        after: json_column(row, at + 7)?,
        curation_id: opt_id(row, at + 8)?,
        confidence: row.get(at + 9)?,
        doubt_id: opt_id(row, at + 10)?,
        depends_on_id: opt_id(row, at + 11)?,
        undoes_id: opt_id(row, at + 12)?,
        state: enum_column(row, at + 13)?,
        fingerprint: row.get(at + 14)?,
        source_id: opt_id(row, at + 15)?,
        reason: opt_enum(row, at + 16)?,
    })
}

pub(super) const NOTE_COLUMNS: &str =
    "id, target_kind, target_id, text, removed_at, created_at, updated_at";

pub(super) fn note_row(row: &Row<'_>) -> rusqlite::Result<CuratorNote> {
    Ok(CuratorNote {
        id: id_column(row, 0)?,
        target_kind: enum_column(row, 1)?,
        target_id: id_column(row, 2)?,
        text: row.get(3)?,
        removed_at: row.get(4)?,
        created_at: row.get(5)?,
        updated_at: row.get(6)?,
    })
}

pub(super) const DOUBT_COLUMNS: &str =
    "id, kind, curation_id, question, evidence, state, answer, created_at, answered_at";

pub(super) fn doubt_row(row: &Row<'_>) -> rusqlite::Result<Doubt> {
    Ok(Doubt {
        id: id_column(row, 0)?,
        kind: enum_column(row, 1)?,
        curation_id: opt_id(row, 2)?,
        question: json_column(row, 3)?,
        evidence: json_column(row, 4)?,
        state: enum_column(row, 5)?,
        answer: opt_json_column(row, 6)?,
        created_at: row.get(7)?,
        answered_at: row.get(8)?,
    })
}

fn aliases(conn: &Connection, table: &str, column: &str, id: Id) -> Result<Vec<String>> {
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT alias FROM {table} WHERE {column} = ?1 ORDER BY alias COLLATE trama_name"
    ))?;
    let rows = stmt.query_map([id.to_string()], |row| row.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn with_project_aliases(conn: &Connection, mut project: Project) -> Result<Project> {
    project.aliases = aliases(conn, "project_alias", "project_id", project.id)?;
    Ok(project)
}

fn with_person_aliases(conn: &Connection, mut person: Person) -> Result<Person> {
    person.aliases = aliases(conn, "person_alias", "person_id", person.id)?;
    Ok(person)
}

pub(super) fn load_project(conn: &Connection, id: Id) -> Result<Project> {
    let project = conn
        .query_row(
            &format!("SELECT {PROJECT_COLUMNS} FROM project WHERE id = ?1"),
            [id.to_string()],
            project_row,
        )
        .optional()?
        .ok_or_else(|| StorageError::not_found("project", id))?;
    with_project_aliases(conn, project)
}

pub(super) fn load_person(conn: &Connection, id: Id) -> Result<Person> {
    let person = conn
        .query_row(
            &format!("SELECT {PERSON_COLUMNS} FROM person WHERE id = ?1"),
            [id.to_string()],
            person_row,
        )
        .optional()?
        .ok_or_else(|| StorageError::not_found("person", id))?;
    with_person_aliases(conn, person)
}

fn load_item(conn: &Connection, id: Id) -> Result<Item> {
    conn.query_row(
        &format!("SELECT {ITEM_COLUMNS} FROM item WHERE id = ?1"),
        [id.to_string()],
        item_row,
    )
    .optional()?
    .ok_or_else(|| StorageError::not_found("item", id))
}

/// Quotes shown for an item or a person: those added by a change that is applied, or
/// by no change, from sources that are not in the trash.
fn visible_evidence(conn: &Connection, column: &str, id: Id) -> Result<Vec<Evidence>> {
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT {EVIDENCE_COLUMNS} FROM evidence e LEFT JOIN change c ON c.id = e.change_id
         JOIN source_version v ON v.id = e.version_id
         JOIN source s ON s.id = v.source_id
         WHERE e.{column} = ?1 AND (e.change_id IS NULL OR c.state = 'applied')
           AND s.deleted_at IS NULL
         ORDER BY e.created_at, e.rowid"
    ))?;
    let rows = stmt.query_map([id.to_string()], evidence_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub(super) fn load_doubt(conn: &Connection, id: Id) -> Result<Doubt> {
    conn.query_row(
        &format!("SELECT {DOUBT_COLUMNS} FROM doubt WHERE id = ?1"),
        [id.to_string()],
        doubt_row,
    )
    .optional()?
    .ok_or_else(|| StorageError::not_found("doubt", id))
}

pub(super) fn load_note(conn: &Connection, id: Id) -> Result<CuratorNote> {
    conn.query_row(
        &format!("SELECT {NOTE_COLUMNS} FROM curator_note WHERE id = ?1"),
        [id.to_string()],
        note_row,
    )
    .optional()?
    .ok_or_else(|| StorageError::not_found("curator note", id))
}

/// Creates the user's person if the library has none yet (a new library, or one from
/// phase 1). Their name stays empty until they give one.
pub(super) fn ensure_me(conn: &Connection, now: Timestamp) -> Result<()> {
    conn.execute(
        "INSERT INTO person (id, name, is_me, created_at, updated_at)
         SELECT ?1, '', 1, ?2, ?2 WHERE NOT EXISTS (SELECT 1 FROM person WHERE is_me = 1)",
        params![new_id().to_string(), now],
    )?;
    Ok(())
}

/// The columns of a list, each with a table alias.
pub(super) fn prefixed(columns: &str, alias: &str) -> String {
    columns
        .split(", ")
        .map(|c| format!("{alias}.{c}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// A name as compared across sources: its words, in lower case.
pub(super) fn folded(name: &str) -> String {
    name.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

/// The name of the project a `new_project` doubt proposes, folded: the doubts that
/// propose the same name are answered together.
pub fn proposed_project_name(question: &DoubtQuestion) -> Option<String> {
    question
        .options
        .iter()
        .flat_map(|option| &option.changes)
        .find(|c| c.operation == Operation::Create && c.target_kind == TargetKind::Project)
        .and_then(|c| c.after.get("name"))
        .and_then(serde_json::Value::as_str)
        .map(folded)
        .filter(|name| !name.is_empty())
}

/// Answers the other open or skipped `new_project` doubts proposing the same project as
/// `doubt` (other sources whose run proposed it) like `doubt` was answered. When it was
/// accepted (`created` is the proposed project id and the change that created it), each
/// of their sources is assigned to the new project at the confidence of its run, with
/// the items that go with it: changes by the curator, recorded with that run and
/// depending on the creation of the project.
fn answer_siblings(
    conn: &Connection,
    now: Timestamp,
    doubt: &Doubt,
    answer: &DoubtAnswer,
    created: Option<(Id, Id)>,
) -> Result<Vec<Change>> {
    let Some(name) = proposed_project_name(&doubt.question) else {
        return Ok(Vec::new());
    };
    let siblings: Vec<Doubt> = {
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT {DOUBT_COLUMNS} FROM doubt
             WHERE kind = 'new_project' AND state IN ('open', 'skipped') AND id <> ?1
             ORDER BY created_at, id"
        ))?;
        stmt.query_map([doubt.id.to_string()], doubt_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    let mut out = Vec::new();
    for sibling in siblings {
        if proposed_project_name(&sibling.question).as_deref() != Some(name.as_str()) {
            continue;
        }
        let option = sibling
            .question
            .options
            .iter()
            .find(|option| option.key == answer.option);
        if let (Some(option), Some((project, created_change))) = (option, created) {
            let proposed_project = option
                .changes
                .iter()
                .find(|c| c.operation == Operation::Create && c.target_kind == TargetKind::Project)
                .and_then(|c| c.target_id);
            if let Some(proposed_project) = proposed_project {
                let swap = |value: &serde_json::Value| match value.as_str() {
                    Some(text) if text == proposed_project.to_string() => {
                        serde_json::Value::from(project.to_string())
                    }
                    _ => value.clone(),
                };
                let mut applied: Vec<Option<Id>> = Vec::with_capacity(option.changes.len());
                for proposed in &option.changes {
                    if proposed.operation == Operation::Create
                        && proposed.target_kind == TargetKind::Project
                    {
                        applied.push(Some(created_change));
                        continue;
                    }
                    let depends_on_id = match proposed.depends_on {
                        Some(index) => applied.get(index).copied().flatten(),
                        None => proposed.depends_on_id,
                    };
                    let confidence = sibling.question.confidence.map(|c| c.clamp(0.0, 1.0));
                    let change = NewChange {
                        actor: Actor::Curator,
                        operation: proposed.operation,
                        target_kind: proposed.target_kind,
                        target_id: proposed
                            .target_id
                            .map(|id| if id == proposed_project { project } else { id }),
                        after: proposed
                            .after
                            .iter()
                            .map(|(key, value)| (key.clone(), swap(value)))
                            .collect(),
                        evidence: proposed.evidence.clone(),
                        curation_id: sibling.curation_id,
                        confidence,
                        depends_on_id,
                        source_id: None,
                        reason: None,
                    };
                    match changes::apply(conn, now, change, Some(sibling.id))? {
                        ChangeOutcome::Applied(change) => {
                            applied.push(Some(change.id));
                            out.push(*change);
                        }
                        ChangeOutcome::Skipped(_) => applied.push(None),
                    }
                }
            }
        }
        conn.execute(
            "UPDATE doubt SET state = 'answered', answer = ?2, answered_at = ?3 WHERE id = ?1",
            params![
                sibling.id.to_string(),
                to_json(&DoubtAnswer::choose(answer.option.clone()))?,
                now
            ],
        )?;
    }
    Ok(out)
}

/// A record and every record merged into it, directly or through others.
pub(super) fn merged_family(table: &str) -> String {
    format!(
        "WITH RECURSIVE family (id) AS (
             SELECT ?1
             UNION SELECT t.id FROM {table} t JOIN family f ON t.merged_into_id = f.id
         )"
    )
}
