//! The review queue of doubts (ADR 0009, "Doubts"): what is waiting, skipping and taking
//! back a doubt, and taking back an answer.
//!
//! Answering applies changes by the user with the doubt recorded on them. Taking an answer
//! back undoes those changes (and what depends on them) and opens the doubt again, so the
//! card can be answered once more.
//!
//! Besides its options, a doubt about people or projects can be answered with other
//! records than the proposed ones (#148, [`answer_other`]): "it's someone else" for two
//! people, "another project" for two projects, an assignment or a new project. Taking
//! such an answer back also removes the person or project it created, unless something
//! else uses it by then.

use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;

use super::changes;
use super::knowledge::{
    Actor, CHOSEN_RECORD_REMOVED, Change, ChangeOutcome, ChangeState, DOUBT_COLUMNS,
    DOUBT_NO_LONGER_APPLIES, Doubt, DoubtAnswer, DoubtKind, DoubtState, NAME_TAKEN, NewChange,
    OTHER_OPTION, Operation, OtherAnswer, ProposedChange, TargetKind, doubt_row, folded,
    load_doubt, load_person, load_project, proposed_project_name, to_json,
};
use super::{Id, Library, MAX_MERGE_DEPTH, Result, StorageError, Timestamp, new_id};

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
        source_of_doubt(&self.conn, doubt)
    }

    /// The other `new_project` doubts answered together with this one (the same project,
    /// proposed for other sources): those [`Library::answer_doubt`] answered with it, and
    /// [`Library::unanswer_doubt`] takes back with it. Empty unless it is answered.
    pub fn doubts_answered_with(&self, id: Id) -> Result<Vec<Id>> {
        let doubt = load_doubt(&self.conn, id)?;
        if doubt.state != DoubtState::Answered {
            return Ok(Vec::new());
        }
        answered_with(&self.conn, &doubt)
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
        let tx = self.conn.savepoint()?;
        let doubt = load_doubt(&tx, id)?;
        if doubt.state != DoubtState::Answered {
            return Err(StorageError::Invalid("this doubt is not answered"));
        }
        let mut doubts = vec![id];
        doubts.extend(answered_with(&tx, &doubt)?);
        // A person or a project an answer created, this one or an earlier answer whose undo
        // kept it, goes last, and only if nothing else uses it by then (#148).
        let mut created = Vec::new();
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
                let change = changes::load_change(&tx, super::parse_id(&change)?)?;
                if change.state != ChangeState::Applied {
                    continue;
                }
                if change.operation == Operation::Create
                    && matches!(change.target_kind, TargetKind::Person | TargetKind::Project)
                {
                    created.push(change);
                    continue;
                }
                let root = changes::root_of(&tx, change.id)?;
                changes::toggle(&tx, now, root, None, changes::BY_USER, &mut out)?;
            }
        }
        for change in created {
            if changes::load_change(&tx, change.id)?.state == ChangeState::Applied
                && !in_use(&tx, change.target_kind, change.target_id, &doubts)?
            {
                let root = changes::root_of(&tx, change.id)?;
                changes::toggle(&tx, now, root, None, changes::BY_USER, &mut out)?;
            }
        }
        for doubt in &doubts {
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

/// The source a doubt is about: the one its quotes come from, or the one the curator was
/// reading when it asked.
pub(super) fn source_of_doubt(conn: &Connection, doubt: &Doubt) -> Result<Option<Id>> {
    let version = match doubt.evidence.first() {
        Some(evidence) => Some(evidence.version_id.to_string()),
        None => match doubt.curation_id {
            Some(curation) => conn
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
    let source: Option<String> = conn
        .query_row(
            "SELECT source_id FROM source_version WHERE id = ?1",
            [version],
            |row| row.get(0),
        )
        .optional()?;
    source.map(|id| super::parse_id(&id)).transpose()
}

/// What an answer "another person" or "another project" comes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Other {
    /// Only a record one of the doubt's options proposes: that option.
    Option(String),
    /// Other records: existing ones (merges followed, each once) and a new one.
    Records {
        ids: Vec<Id>,
        new_name: Option<String>,
    },
}

/// The kind of record an answer "other" names for a doubt of this kind.
fn record_kind(kind: DoubtKind) -> Option<TargetKind> {
    match kind {
        DoubtKind::SamePerson => Some(TargetKind::Person),
        DoubtKind::SameProject | DoubtKind::Assignment | DoubtKind::NewProject => {
            Some(TargetKind::Project)
        }
        DoubtKind::Item | DoubtKind::CloseAction | DoubtKind::ReplaceDecision => None,
    }
}

/// `merged_into_id`, and whether it was removed, of a person or a project.
fn standing(conn: &Connection, kind: TargetKind, id: Id) -> Result<(Option<Id>, bool)> {
    Ok(match kind {
        TargetKind::Person => {
            let person = load_person(conn, id)?;
            (person.merged_into_id, person.removed_at.is_some())
        }
        _ => {
            let project = load_project(conn, id)?;
            (project.merged_into_id, project.removed_at.is_some())
        }
    })
}

/// The record `id` lives in now: itself, or the one it was merged into. A removed one is
/// refused: the user picked it before it went.
fn live_root(conn: &Connection, kind: TargetKind, mut id: Id) -> Result<Id> {
    for _ in 0..MAX_MERGE_DEPTH {
        let (into, removed) = standing(conn, kind, id)?;
        if removed {
            return Err(StorageError::Invalid(CHOSEN_RECORD_REMOVED));
        }
        match into {
            Some(into) => id = into,
            None => return Ok(id),
        }
    }
    Err(StorageError::Corrupt("a merge chain is too long".into()))
}

fn id_value(value: Option<&Value>) -> Option<Id> {
    value
        .and_then(Value::as_str)
        .and_then(|id| Id::parse_str(id).ok())
}

/// The record a `same_person` or `same_project` doubt asks about: the one its proposal
/// would merge into another.
fn merged_by_proposal(doubt: &Doubt) -> Result<Id> {
    doubt
        .question
        .options
        .iter()
        .find(|option| option.key == doubt.question.proposal)
        .and_then(|option| option.changes.first())
        .filter(|change| change.operation == Operation::Merge)
        .and_then(|change| change.target_id)
        .ok_or(StorageError::Invalid("this doubt proposes no merge"))
}

/// Reads an answer "another person" or "another project" against the doubt: which
/// records it names, or the option it is when it names only what an option proposes.
pub(super) fn resolve_other(
    conn: &Connection,
    doubt: &Doubt,
    answer: &DoubtAnswer,
) -> Result<Other> {
    let other = answer
        .other
        .as_ref()
        .ok_or(StorageError::Invalid("choose another person or project"))?;
    if answer.project.is_some() {
        return Err(StorageError::Invalid(
            "only a new project can be renamed when answering",
        ));
    }
    let kind = record_kind(doubt.kind).ok_or(StorageError::Invalid(
        "this doubt cannot be answered with another person or project",
    ))?;
    let new_name = match &other.new_name {
        Some(name) => {
            let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
            if name.is_empty() {
                return Err(StorageError::Invalid(
                    "a new person or project needs a name",
                ));
            }
            if name_taken(conn, kind, &name)? {
                return Err(StorageError::Invalid(NAME_TAKEN));
            }
            Some(name)
        }
        None => None,
    };
    let mut ids = Vec::new();
    for &id in &other.ids {
        let root = live_root(conn, kind, id)?;
        if !ids.contains(&root) {
            ids.push(root);
        }
    }
    let count = ids.len() + usize::from(new_name.is_some());
    if count == 0 {
        return Err(StorageError::Invalid("choose another person or project"));
    }
    match doubt.kind {
        DoubtKind::SamePerson | DoubtKind::SameProject => {
            if count > 1 {
                return Err(StorageError::Invalid("choose one person or project"));
            }
            let from = merged_by_proposal(doubt)?;
            if standing(conn, kind, from)? != (None, false) {
                return Err(StorageError::Invalid(DOUBT_NO_LONGER_APPLIES));
            }
            if ids.contains(&from) {
                return Err(StorageError::Invalid(
                    "a person or project cannot be merged into itself",
                ));
            }
            if let [chosen] = ids.as_slice() {
                for option in &doubt.question.options {
                    let into = option
                        .changes
                        .first()
                        .filter(|change| change.operation == Operation::Merge)
                        .and_then(|change| id_value(change.after.get("merged_into_id")));
                    if let Some(into) = into
                        && live_root(conn, kind, into).ok() == Some(*chosen)
                    {
                        return Ok(Other::Option(option.key.clone()));
                    }
                }
            }
        }
        DoubtKind::Assignment => {
            let proposed = doubt
                .question
                .options
                .iter()
                .find(|option| option.key == doubt.question.proposal)
                .and_then(|option| option.changes.first())
                .and_then(|change| id_value(change.after.get("project_id")))
                .and_then(|id| live_root(conn, kind, id).ok());
            if new_name.is_none()
                && let Some(proposed) = proposed
                && ids == [proposed]
            {
                return Ok(Other::Option(doubt.question.proposal.clone()));
            }
        }
        _ => {}
    }
    Ok(Other::Records { ids, new_name })
}

/// Whether a person or a project neither removed nor merged (archived ones too) has
/// `name` as its name or an alias, compared as the curator compares names.
fn name_taken(conn: &Connection, kind: TargetKind, name: &str) -> Result<bool> {
    let (table, alias_table, column) = match kind {
        TargetKind::Person => ("person", "person_alias", "person_id"),
        _ => ("project", "project_alias", "project_id"),
    };
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT name FROM {table} WHERE removed_at IS NULL AND merged_into_id IS NULL
         UNION ALL
         SELECT a.alias FROM {alias_table} a JOIN {table} t ON t.id = a.{column}
         WHERE t.removed_at IS NULL AND t.merged_into_id IS NULL"
    ))?;
    let key = folded(name);
    let names = stmt.query_map([], |row| row.get::<_, String>(0))?;
    for other in names {
        if folded(&other?) == key {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Answers a doubt with other records than those proposed (#148), as changes by the
/// user recorded with the doubt:
///
/// - `same_person`, `same_project`: the person or project asked about is merged into the
///   chosen one (created first for a new name), whose aliases gain the merged one's
///   names, so that later sources saying them find it ([`alias_change`]).
/// - `assignment`, `new_project`: the source is assigned to each chosen project (a new
///   one created first). A source left with a single project gives it its items without
///   a project, as any assignment does. With several, they stay without one here, and
///   the curator reads them again in the background to give each the project of the
///   source it is about, in silence (#335, `crate::curator::placement`): the source is
///   then due ([`Library::sources_to_place`]).
///
/// The project a `new_project` doubt proposes is not created, and the doubts of other
/// sources about it stay open: the answer is about this source only.
pub(super) fn answer_other(
    conn: &Connection,
    now: Timestamp,
    doubt: &Doubt,
    ids: Vec<Id>,
    new_name: Option<String>,
) -> Result<Vec<Change>> {
    let kind = record_kind(doubt.kind).ok_or(StorageError::Invalid(
        "this doubt cannot be answered with another person or project",
    ))?;
    let mut out = Vec::new();
    let mut apply = |change: NewChange| -> Result<Option<Id>> {
        Ok(match changes::apply(conn, now, change, Some(doubt.id))? {
            ChangeOutcome::Applied(change) => {
                let id = change.id;
                out.push(*change);
                Some(id)
            }
            ChangeOutcome::Skipped(_) => None,
        })
    };
    // The records chosen, each with the change that created it when the answer did.
    let mut targets: Vec<(Id, Option<Id>)> = ids.iter().map(|&id| (id, None)).collect();
    let mut created_id = None;
    if let Some(name) = &new_name {
        let mut fields = changes::Fields::new();
        fields.insert("name".into(), name.as_str().into());
        let id = new_id();
        let created = apply(NewChange::create(Actor::User, kind, fields).with_id(id))?;
        created_id = Some(id);
        targets.push((id, created));
    }
    match doubt.kind {
        DoubtKind::SamePerson | DoubtKind::SameProject => {
            let from = merged_by_proposal(doubt)?;
            let &(into, created) = targets
                .first()
                .ok_or(StorageError::Invalid("choose another person or project"))?;
            let aliases = alias_change(conn, kind, from, into)?;
            let mut merge = NewChange::merge(Actor::User, kind, from, into);
            merge.depends_on_id = created;
            let merged = apply(merge)?;
            if let Some(mut aliases) = aliases {
                aliases.depends_on_id = merged;
                apply(aliases)?;
            }
        }
        _ => {
            let source = source_of_doubt(conn, doubt)?
                .ok_or(StorageError::Invalid("this doubt has no source"))?;
            let assignments = targets
                .into_iter()
                .map(|(project, created)| {
                    let mut assign = NewChange::assign(Actor::User, source, project, None);
                    assign.depends_on_id = created;
                    assign
                })
                .collect();
            for outcome in changes::apply_together(conn, now, assignments, Some(doubt.id))? {
                if let ChangeOutcome::Applied(change) = outcome {
                    out.push(*change);
                }
            }
        }
    }
    let answer = DoubtAnswer {
        other: Some(OtherAnswer {
            ids,
            new_name,
            created_id,
        }),
        ..DoubtAnswer::choose(OTHER_OPTION)
    };
    conn.execute(
        "UPDATE doubt SET state = 'answered', answer = ?2, answered_at = ?3 WHERE id = ?1",
        params![doubt.id.to_string(), to_json(&answer)?, now],
    )?;
    Ok(out)
}

/// The name and the aliases of a person or a project.
fn names_of(conn: &Connection, kind: TargetKind, id: Id) -> Result<(String, Vec<String>)> {
    Ok(match kind {
        TargetKind::Person => {
            let person = load_person(conn, id)?;
            (person.name, person.aliases)
        }
        _ => {
            let project = load_project(conn, id)?;
            (project.name, project.aliases)
        }
    })
}

/// The change that gives `into` the names of `from` (its name and aliases) as aliases:
/// those it does not have yet and nobody else goes by, among the records neither removed
/// nor merged, compared as the curator compares names. A name someone else has would then
/// stand for two of them. `None` when no name is left to add.
fn alias_change(
    conn: &Connection,
    kind: TargetKind,
    from: Id,
    into: Id,
) -> Result<Option<NewChange>> {
    let (table, alias_table, column) = match kind {
        TargetKind::Person => ("person", "person_alias", "person_id"),
        _ => ("project", "project_alias", "project_id"),
    };
    let taken: Vec<String> = {
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT name FROM {table}
             WHERE removed_at IS NULL AND merged_into_id IS NULL AND id NOT IN (?1, ?2)
             UNION ALL
             SELECT a.alias FROM {alias_table} a JOIN {table} t ON t.id = a.{column}
             WHERE t.removed_at IS NULL AND t.merged_into_id IS NULL AND t.id NOT IN (?1, ?2)"
        ))?;
        let rows = stmt.query_map(params![from.to_string(), into.to_string()], |row| {
            row.get::<_, String>(0)
        })?;
        rows.map(|name| name.map(|name| folded(&name)))
            .collect::<rusqlite::Result<_>>()?
    };
    let (name, aliases) = names_of(conn, kind, from)?;
    let (own_name, mut own) = names_of(conn, kind, into)?;
    let mut known: Vec<String> = own.iter().map(|alias| folded(alias)).collect();
    known.push(folded(&own_name));
    let mut added = false;
    for candidate in std::iter::once(name).chain(aliases) {
        let key = folded(&candidate);
        if key.is_empty() || known.contains(&key) || taken.contains(&key) {
            continue;
        }
        known.push(key);
        own.push(candidate);
        added = true;
    }
    if !added {
        return Ok(None);
    }
    let mut fields = changes::Fields::new();
    fields.insert("aliases".into(), own.into());
    Ok(Some(NewChange::update(Actor::User, kind, into, fields)))
}

/// Whether something uses a person or a project that an answer created, once the rest of
/// the answers of `doubts` are taken back: a quote, an item, an assignment, a record
/// merged into it, a note to the curator, a change the user made to it apart from those
/// answers (a new name, a description, a style), or another doubt still waiting that
/// names it. A page the writer wrote on its own is not a use: the record is removed as by
/// hand, and its page goes with it (stays in the table, shown nowhere).
fn in_use(conn: &Connection, kind: TargetKind, id: Id, doubts: &[Id]) -> Result<bool> {
    let own = match kind {
        TargetKind::Person => {
            "EXISTS (SELECT 1 FROM person WHERE merged_into_id = ?1 AND removed_at IS NULL)
             OR EXISTS (SELECT 1 FROM evidence e LEFT JOIN change c ON c.id = e.change_id
                        WHERE e.person_id = ?1
                          AND (e.change_id IS NULL OR c.state = 'applied'))
             OR EXISTS (SELECT 1 FROM item WHERE owner_id = ?1 AND removed_at IS NULL)"
        }
        _ => {
            "EXISTS (SELECT 1 FROM project WHERE merged_into_id = ?1 AND removed_at IS NULL)
             OR EXISTS (SELECT 1 FROM assignment WHERE project_id = ?1 AND removed_at IS NULL)
             OR EXISTS (SELECT 1 FROM item WHERE project_id = ?1 AND removed_at IS NULL)"
        }
    };
    let kind_name = match kind {
        TargetKind::Person => "person",
        _ => "project",
    };
    let sql = format!(
        "SELECT {own}
             OR EXISTS (SELECT 1 FROM curator_note
                        WHERE target_kind = ?2 AND target_id = ?1 AND removed_at IS NULL)
             OR EXISTS (SELECT 1 FROM change
                        WHERE target_kind = ?2 AND target_id = ?1 AND actor = 'user'
                          AND state = 'applied' AND undoes_id IS NULL
                          AND (doubt_id IS NULL
                               OR doubt_id NOT IN (SELECT value FROM json_each(?3))))
             OR EXISTS (SELECT 1 FROM doubt
                        WHERE state IN ('open', 'skipped') AND instr(question, ?1) > 0
                          AND id NOT IN (SELECT value FROM json_each(?3)))"
    );
    let doubts: Vec<String> = doubts.iter().map(Id::to_string).collect();
    let doubts = serde_json::to_string(&doubts).map_err(|_| StorageError::Invalid("doubt ids"))?;
    Ok(
        conn.query_row(&sql, params![id.to_string(), kind_name, doubts], |row| {
            row.get(0)
        })?,
    )
}
