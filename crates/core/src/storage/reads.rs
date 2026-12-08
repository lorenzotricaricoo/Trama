//! Reads in bulk, for the read models of [`crate::knowledge::views`] (#230): each one reads
//! many records in one statement, so a page or a list runs the same number of statements
//! whatever the size of the library. Missing records are left out of the results.

use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, Row, params};

use super::knowledge::{
    ASSIGNMENT_COLUMNS, CURATION_COLUMNS, EVIDENCE_COLUMNS, ITEM_COLUMNS, NOTE_COLUMNS,
    PERSON_COLUMNS, PROJECT_COLUMNS, assignment_row, curation_row, evidence_row, item_row,
    note_row, person_row, project_row,
};
use super::sources::{SOURCE_COLUMNS, source_row};
use super::{
    Assignment, Curation, CuratorNote, Evidence, Id, Item, ItemOrigin, Library, Person, Project,
    Result, Source, TargetKind, Timestamp, id_column, id_list,
};

/// A record that carries its other names: [`Project`] and [`Person`] both do, which lets
/// [`Library::records_by_ids`] attach them in bulk after a directory's subset read.
trait Aliased {
    fn id(&self) -> Id;
    fn set_aliases(&mut self, aliases: Vec<String>);
}

impl Aliased for Project {
    fn id(&self) -> Id {
        self.id
    }
    fn set_aliases(&mut self, aliases: Vec<String>) {
        self.aliases = aliases;
    }
}

impl Aliased for Person {
    fn id(&self) -> Id {
        self.id
    }
    fn set_aliases(&mut self, aliases: Vec<String>) {
        self.aliases = aliases;
    }
}

/// A source in place in a project: an assignment that is not removed, of a source that
/// is not in the trash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AssignedSource {
    /// The project as assigned: follow its merges to find where it lives now.
    pub project_id: Id,
    pub source_id: Id,
    pub occurred_at: Timestamp,
}

/// The other names of every record of `table`, by record, in the order of names.
pub(super) fn all_aliases(
    conn: &Connection,
    table: &str,
    column: &str,
) -> Result<HashMap<Id, Vec<String>>> {
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT {column}, alias FROM {table} ORDER BY {column}, alias COLLATE trama_name"
    ))?;
    let rows = stmt.query_map([], |row| Ok((id_column(row, 0)?, row.get::<_, String>(1)?)))?;
    let mut aliases: HashMap<Id, Vec<String>> = HashMap::new();
    for row in rows {
        let (id, alias) = row?;
        aliases.entry(id).or_default().push(alias);
    }
    Ok(aliases)
}

/// Runs `sql` with the id list as `?1` and collects its rows.
fn rows_for<T>(
    conn: &Connection,
    sql: &str,
    ids: &[Id],
    row: impl FnMut(&Row<'_>) -> rusqlite::Result<T>,
) -> Result<Vec<T>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare_cached(sql)?;
    let rows = stmt.query_map([id_list(ids)], row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Groups quotes by one of their ids, keeping their order.
fn by<K: std::hash::Hash + Eq>(
    quotes: Vec<Evidence>,
    key: impl Fn(&Evidence) -> Option<K>,
) -> HashMap<K, Vec<Evidence>> {
    let mut grouped: HashMap<K, Vec<Evidence>> = HashMap::new();
    for quote in quotes {
        if let Some(key) = key(&quote) {
            grouped.entry(key).or_default().push(quote);
        }
    }
    grouped
}

/// The quotes shown (`visible_evidence`): added by a change that is applied, or by none,
/// from sources not in the trash. Needs `e`, `c`, `v` and `s` as below.
const VISIBLE_EVIDENCE: &str = "FROM evidence e LEFT JOIN change c ON c.id = e.change_id
     JOIN source_version v ON v.id = e.version_id
     JOIN source s ON s.id = v.source_id
     WHERE (e.change_id IS NULL OR c.state = 'applied') AND s.deleted_at IS NULL";

impl Library {
    /// Every project, whatever its state, with its other names.
    pub fn all_projects(&self) -> Result<Vec<Project>> {
        let mut stmt = self
            .conn
            .prepare_cached(&format!("SELECT {PROJECT_COLUMNS} FROM project"))?;
        let projects = stmt
            .query_map([], project_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut aliases = all_aliases(&self.conn, "project_alias", "project_id")?;
        Ok(projects
            .into_iter()
            .map(|mut project| {
                project.aliases = aliases.remove(&project.id).unwrap_or_default();
                project
            })
            .collect())
    }

    /// Every person, whatever their state, with their other names.
    pub fn all_people(&self) -> Result<Vec<Person>> {
        let mut stmt = self
            .conn
            .prepare_cached(&format!("SELECT {PERSON_COLUMNS} FROM person"))?;
        let people = stmt
            .query_map([], person_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut aliases = all_aliases(&self.conn, "person_alias", "person_id")?;
        Ok(people
            .into_iter()
            .map(|mut person| {
                person.aliases = aliases.remove(&person.id).unwrap_or_default();
                person
            })
            .collect())
    }

    /// These projects, whatever their state, and every project they were merged into,
    /// with their other names: the records a view needs to resolve them and their merges.
    pub fn projects_by_ids(&self, ids: &[Id]) -> Result<Vec<Project>> {
        self.records_by_ids(
            ids,
            "project",
            "project_alias",
            PROJECT_COLUMNS,
            project_row,
        )
    }

    /// These people, whatever their state, and every person they were merged into, with
    /// their other names: the records a view needs to resolve them and their merges.
    pub fn people_by_ids(&self, ids: &[Id]) -> Result<Vec<Person>> {
        self.records_by_ids(ids, "person", "person_alias", PERSON_COLUMNS, person_row)
    }

    /// The records of `table` whose id is in `ids` or reachable by following its
    /// `merged_into_id` upward, with their other names: a view's directory needs them
    /// to resolve the merges of exactly the records it looks up. Missing records are
    /// left out.
    fn records_by_ids<T: Aliased>(
        &self,
        ids: &[Id],
        table: &str,
        alias_table: &str,
        columns: &str,
        mut row: impl FnMut(&Row<'_>) -> rusqlite::Result<T>,
    ) -> Result<Vec<T>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut stmt = self.conn.prepare_cached(&format!(
            "WITH RECURSIVE anc(id) AS (
                 SELECT value FROM json_each(?1)
                 UNION
                 SELECT t.merged_into_id FROM {table} t JOIN anc ON t.id = anc.id
                 WHERE t.merged_into_id IS NOT NULL
             )
             SELECT {columns} FROM {table} WHERE id IN (SELECT id FROM anc)"
        ))?;
        let records = stmt
            .query_map([id_list(ids)], &mut row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let loaded: HashSet<Id> = records.iter().map(Aliased::id).collect();
        let id_column = match table {
            "project" => "project_id",
            _ => "person_id",
        };
        let mut aliases = all_aliases(&self.conn, alias_table, id_column)?;
        aliases.retain(|id, _| loaded.contains(id));
        Ok(records
            .into_iter()
            .map(|mut record| {
                let id = record.id();
                record.set_aliases(aliases.remove(&id).unwrap_or_default());
                record
            })
            .collect())
    }

    /// These items, whatever their state, oldest first.
    pub fn items_by_ids(&self, ids: &[Id]) -> Result<Vec<Item>> {
        rows_for(
            &self.conn,
            &format!(
                "SELECT {ITEM_COLUMNS} FROM item WHERE id IN (SELECT value FROM json_each(?1))
                 ORDER BY created_at, id"
            ),
            ids,
            item_row,
        )
    }

    /// The quotes shown for each of these items, oldest first, as [`Library::item`]
    /// reads them.
    pub fn items_evidence(&self, ids: &[Id]) -> Result<HashMap<Id, Vec<Evidence>>> {
        let quotes = rows_for(
            &self.conn,
            &format!(
                "SELECT {EVIDENCE_COLUMNS} {VISIBLE_EVIDENCE}
                   AND e.item_id IN (SELECT value FROM json_each(?1))
                 ORDER BY e.created_at, e.rowid"
            ),
            ids,
            evidence_row,
        )?;
        Ok(by(quotes, |quote| quote.item_id))
    }

    /// Every quote shown that mentions a person, oldest first: what
    /// [`Library::person_evidence`] reads for each person, the merged ones apart.
    pub fn mentions(&self) -> Result<Vec<Evidence>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {EVIDENCE_COLUMNS} {VISIBLE_EVIDENCE} AND e.person_id IS NOT NULL
             ORDER BY e.created_at, e.rowid"
        ))?;
        let rows = stmt.query_map([], evidence_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// What vouches for each of these items (see [`Library::item_origin`]).
    pub fn item_origins(&self, ids: &[Id]) -> Result<HashMap<Id, ItemOrigin>> {
        let mut origins: HashMap<Id, ItemOrigin> = ids
            .iter()
            .map(|id| {
                (
                    *id,
                    ItemOrigin {
                        by_user: false,
                        curator: None,
                    },
                )
            })
            .collect();
        let by_user = rows_for(
            &self.conn,
            "SELECT DISTINCT c.target_id FROM change c
             WHERE c.target_kind = 'item' AND c.target_id IN (SELECT value FROM json_each(?1))
               AND c.actor = 'user' AND c.state = 'applied' AND c.undoes_id IS NULL
               AND (c.before IS NULL
                    OR EXISTS (SELECT 1 FROM json_each(c.after) j
                               WHERE j.key NOT IN ('project_id', 'merged_into_id',
                                                   'removed_at')))",
            ids,
            |row| id_column(row, 0),
        )?;
        for id in by_user {
            if let Some(origin) = origins.get_mut(&id) {
                origin.by_user = true;
            }
        }
        // The first creation by the curator of each item; the model is kept on the change.
        let recorded = rows_for(
            &self.conn,
            "SELECT c.target_id, c.confidence, c.model FROM change c
             WHERE c.target_kind = 'item' AND c.target_id IN (SELECT value FROM json_each(?1))
               AND c.actor = 'curator' AND c.operation = 'create' AND c.undoes_id IS NULL
             ORDER BY c.rowid",
            ids,
            |row| {
                Ok((
                    id_column(row, 0)?,
                    row.get::<_, Option<f64>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            },
        )?;
        let mut first: HashMap<Id, (Option<f64>, Option<String>)> = HashMap::new();
        for (id, confidence, model) in recorded {
            first.entry(id).or_insert((confidence, model));
        }
        for (id, (confidence, model)) in first {
            if let Some(origin) = origins.get_mut(&id) {
                origin.curator =
                    confidence.map(|confidence| (confidence, model.unwrap_or_default()));
            }
        }
        Ok(origins)
    }

    /// The source of each of these versions.
    pub fn version_sources(&self, ids: &[Id]) -> Result<HashMap<Id, Id>> {
        Ok(rows_for(
            &self.conn,
            "SELECT id, source_id FROM source_version WHERE id IN (SELECT value FROM json_each(?1))",
            ids,
            |row| Ok((id_column(row, 0)?, id_column(row, 1)?)),
        )?
        .into_iter()
        .collect())
    }

    /// Where each page starts, in characters, page 1 first, for those of these versions
    /// that have pages (a PDF's); the others are left out.
    pub fn version_pages(&self, ids: &[Id]) -> Result<HashMap<Id, Vec<usize>>> {
        let rows = rows_for(
            &self.conn,
            "SELECT version_id, char_start FROM document_page
             WHERE version_id IN (SELECT value FROM json_each(?1)) ORDER BY version_id, page",
            ids,
            |row| Ok((id_column(row, 0)?, row.get::<_, i64>(1)?)),
        )?;
        let mut pages: HashMap<Id, Vec<usize>> = HashMap::new();
        for (version, start) in rows {
            pages
                .entry(version)
                .or_default()
                .push(usize::try_from(start).unwrap_or_default());
        }
        Ok(pages)
    }

    /// The version and the start of each of these transcript segments.
    pub fn segment_starts(&self, ids: &[i64]) -> Result<HashMap<i64, (Id, i64)>> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, version_id, start_ms FROM transcript_segment
             WHERE id IN (SELECT value FROM json_each(?1))",
        )?;
        let list = serde_json::Value::from(ids.to_vec()).to_string();
        let rows = stmt.query_map([list], |row| {
            Ok((row.get::<_, i64>(0)?, (id_column(row, 1)?, row.get(2)?)))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The meeting and the moment of each of these recording notes.
    pub fn recording_note_moments(&self, ids: &[Id]) -> Result<HashMap<Id, (Id, i64)>> {
        Ok(rows_for(
            &self.conn,
            "SELECT id, meeting_id, at_ms FROM recording_note
             WHERE id IN (SELECT value FROM json_each(?1))",
            ids,
            |row| Ok((id_column(row, 0)?, (id_column(row, 1)?, row.get(2)?))),
        )?
        .into_iter()
        .collect())
    }

    /// Every source in place in a project, the most recent first.
    pub fn assigned_sources(&self) -> Result<Vec<AssignedSource>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT a.project_id, s.id, s.occurred_at FROM assignment a
             JOIN source s ON s.id = a.source_id
             WHERE a.removed_at IS NULL AND s.deleted_at IS NULL
             ORDER BY s.occurred_at DESC, s.id DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(AssignedSource {
                project_id: id_column(row, 0)?,
                source_id: id_column(row, 1)?,
                occurred_at: row.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The notes about these projects, people or items that are not removed, oldest
    /// first.
    pub fn curator_notes_about(&self, kind: TargetKind, ids: &[Id]) -> Result<Vec<CuratorNote>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {NOTE_COLUMNS} FROM curator_note
             WHERE target_kind = ?1 AND target_id IN (SELECT value FROM json_each(?2))
               AND removed_at IS NULL
             ORDER BY created_at, id"
        ))?;
        let rows = stmt.query_map(params![kind.as_str(), id_list(ids)], note_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// These quotes, unless their change was undone or their source is in the trash (see
    /// [`Library::visible_quote`]).
    pub fn visible_quotes(&self, ids: &[Id]) -> Result<HashMap<Id, Evidence>> {
        Ok(rows_for(
            &self.conn,
            &format!(
                "SELECT {EVIDENCE_COLUMNS} {VISIBLE_EVIDENCE}
                   AND e.id IN (SELECT value FROM json_each(?1))"
            ),
            ids,
            evidence_row,
        )?
        .into_iter()
        .map(|quote| (quote.id, quote))
        .collect())
    }

    /// The quotes each of these changes added, in order (see
    /// [`Library::change_evidence`]).
    pub fn changes_evidence(&self, ids: &[Id]) -> Result<HashMap<Id, Vec<Evidence>>> {
        let quotes = rows_for(
            &self.conn,
            &format!(
                "SELECT {EVIDENCE_COLUMNS} FROM evidence e
                 WHERE e.change_id IN (SELECT value FROM json_each(?1))
                 ORDER BY e.created_at, e.rowid"
            ),
            ids,
            evidence_row,
        )?;
        Ok(by(quotes, |quote| quote.change_id))
    }

    /// The assignments in place of these sources, oldest first (see
    /// [`Library::assignments`]).
    pub fn assignments_of(&self, source_ids: &[Id]) -> Result<Vec<Assignment>> {
        rows_for(
            &self.conn,
            &format!(
                "SELECT {ASSIGNMENT_COLUMNS} FROM assignment
                 WHERE source_id IN (SELECT value FROM json_each(?1)) AND removed_at IS NULL
                 ORDER BY created_at, id"
            ),
            source_ids,
            assignment_row,
        )
    }

    /// The runs of the curator on each of these versions, in the order they started
    /// (see [`Library::curations`]).
    pub fn curations_of_versions(&self, version_ids: &[Id]) -> Result<HashMap<Id, Vec<Curation>>> {
        let runs = rows_for(
            &self.conn,
            &format!(
                "SELECT {CURATION_COLUMNS} FROM curation
                 WHERE version_id IN (SELECT value FROM json_each(?1))
                 ORDER BY started_at, rowid"
            ),
            version_ids,
            curation_row,
        )?;
        let mut grouped: HashMap<Id, Vec<Curation>> = HashMap::new();
        for run in runs {
            grouped.entry(run.version_id).or_default().push(run);
        }
        Ok(grouped)
    }

    /// These runs of the curator.
    pub fn curations_by_ids(&self, ids: &[Id]) -> Result<HashMap<Id, Curation>> {
        Ok(rows_for(
            &self.conn,
            &format!(
                "SELECT {CURATION_COLUMNS} FROM curation
                 WHERE id IN (SELECT value FROM json_each(?1))"
            ),
            ids,
            curation_row,
        )?
        .into_iter()
        .map(|run| (run.id, run))
        .collect())
    }

    /// These assignments, whatever their state.
    pub fn assignments_by_ids(&self, ids: &[Id]) -> Result<HashMap<Id, Assignment>> {
        Ok(rows_for(
            &self.conn,
            &format!(
                "SELECT {ASSIGNMENT_COLUMNS} FROM assignment
                 WHERE id IN (SELECT value FROM json_each(?1))"
            ),
            ids,
            assignment_row,
        )?
        .into_iter()
        .map(|assignment| (assignment.id, assignment))
        .collect())
    }

    /// These notes to the curator, whatever their state.
    pub fn curator_notes_by_ids(&self, ids: &[Id]) -> Result<HashMap<Id, CuratorNote>> {
        Ok(rows_for(
            &self.conn,
            &format!(
                "SELECT {NOTE_COLUMNS} FROM curator_note
                 WHERE id IN (SELECT value FROM json_each(?1))"
            ),
            ids,
            note_row,
        )?
        .into_iter()
        .map(|note| (note.id, note))
        .collect())
    }

    /// These sources, in the trash or not.
    pub fn sources_by_ids(&self, ids: &[Id]) -> Result<HashMap<Id, Source>> {
        Ok(rows_for(
            &self.conn,
            &format!(
                "SELECT {SOURCE_COLUMNS} FROM source WHERE id IN (SELECT value FROM json_each(?1))"
            ),
            ids,
            source_row,
        )?
        .into_iter()
        .map(|source| (source.id, source))
        .collect())
    }

    /// The text of the current version of each of these sources, when it has one.
    pub fn current_bodies(&self, ids: &[Id]) -> Result<HashMap<Id, String>> {
        Ok(rows_for(
            &self.conn,
            "SELECT v.source_id, v.body FROM source_version v
             WHERE v.source_id IN (SELECT value FROM json_each(?1))
               AND v.number = (SELECT MAX(number) FROM source_version
                               WHERE source_id = v.source_id)
               AND v.body IS NOT NULL",
            ids,
            |row| Ok((id_column(row, 0)?, row.get::<_, String>(1)?)),
        )?
        .into_iter()
        .collect())
    }
}
