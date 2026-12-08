//! The reads and writes of phase 2 knowledge on [`Library`].

use rusqlite::{OptionalExtension, params};

use super::super::changes;
use super::super::source_changes;
use super::super::{Id, Library, Result, StorageError, Timestamp, id_column, new_id};
use super::{
    ASSIGNMENT_COLUMNS, Actor, Assignment, CHANGE_COLUMNS, CURATION_COLUMNS, Change, ChangeOutcome,
    ChangeState, Curation, CurationState, CuratorNote, DOUBT_ALREADY_ANSWERED, DOUBT_COLUMNS,
    DOUBT_NO_LONGER_APPLIES, Doubt, DoubtAnswer, DoubtKind, DoubtState, EVIDENCE_COLUMNS, Evidence,
    ITEM_COLUMNS, Item, ItemFilter, ItemOrigin, ItemWithEvidence, NOTE_COLUMNS, NewChange,
    NewDoubt, OTHER_OPTION, Operation, PERSON_COLUMNS, PROJECT_COLUMNS, Person, Project,
    TargetKind, answer_siblings, assignment_row, change_row, curation_row, doubt_row, evidence_row,
    item_row, load_doubt, load_item, load_note, load_person, load_project, merged_family, note_row,
    person_row, prefixed, project_row, proposed_project_name, to_json, visible_evidence,
};

impl Library {
    /// Projects that are neither removed nor merged, archived ones included, by name.
    pub fn projects(&self) -> Result<Vec<Project>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {PROJECT_COLUMNS} FROM project
             WHERE removed_at IS NULL AND merged_into_id IS NULL
             ORDER BY name COLLATE trama_name, id"
        ))?;
        let projects = stmt
            .query_map([], project_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut aliases =
            super::super::reads::all_aliases(&self.conn, "project_alias", "project_id")?;
        Ok(projects
            .into_iter()
            .map(|mut project| {
                project.aliases = aliases.remove(&project.id).unwrap_or_default();
                project
            })
            .collect())
    }

    /// A project by id, whatever its state.
    pub fn project(&self, id: Id) -> Result<Project> {
        load_project(&self.conn, id)
    }

    /// People who are neither removed nor merged, the user first, then by name.
    pub fn people(&self) -> Result<Vec<Person>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {PERSON_COLUMNS} FROM person
             WHERE removed_at IS NULL AND merged_into_id IS NULL
             ORDER BY is_me DESC, name COLLATE trama_name, id"
        ))?;
        let people = stmt
            .query_map([], person_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut aliases =
            super::super::reads::all_aliases(&self.conn, "person_alias", "person_id")?;
        Ok(people
            .into_iter()
            .map(|mut person| {
                person.aliases = aliases.remove(&person.id).unwrap_or_default();
                person
            })
            .collect())
    }

    /// A person by id, whatever their state.
    pub fn person(&self, id: Id) -> Result<Person> {
        load_person(&self.conn, id)
    }

    /// The user.
    pub fn me(&self) -> Result<Person> {
        let id: String = self
            .conn
            .query_row("SELECT id FROM person WHERE is_me = 1", [], |row| {
                row.get(0)
            })
            .optional()?
            .ok_or_else(|| StorageError::Corrupt("the library has no user".into()))?;
        load_person(&self.conn, super::super::parse_id(&id)?)
    }

    /// Quotes that mention a person (or the people merged into them), oldest first. Quotes
    /// from sources in the trash are not shown.
    pub fn person_evidence(&self, id: Id) -> Result<Vec<Evidence>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "{} SELECT {EVIDENCE_COLUMNS} FROM evidence e LEFT JOIN change c ON c.id = e.change_id
             JOIN source_version v ON v.id = e.version_id
             JOIN source s ON s.id = v.source_id
             WHERE e.person_id IN (SELECT id FROM family)
               AND (e.change_id IS NULL OR c.state = 'applied')
               AND s.deleted_at IS NULL
             ORDER BY e.created_at, e.rowid",
            merged_family("person")
        ))?;
        let rows = stmt.query_map([id.to_string()], evidence_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// A quote by id, unless its change was undone or its source is in the trash: what a
    /// page cites.
    pub fn visible_quote(&self, id: Id) -> Result<Option<Evidence>> {
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT {EVIDENCE_COLUMNS} FROM evidence e LEFT JOIN change c ON c.id = e.change_id
                     JOIN source_version v ON v.id = e.version_id
                     JOIN source s ON s.id = v.source_id
                     WHERE e.id = ?1 AND (e.change_id IS NULL OR c.state = 'applied')
                       AND s.deleted_at IS NULL"
                ),
                [id.to_string()],
                evidence_row,
            )
            .optional()?)
    }

    /// Items matching `filter` with their evidence, oldest first.
    pub fn items(&self, filter: &ItemFilter) -> Result<Vec<ItemWithEvidence>> {
        let (condition, args) = item_filter_sql(filter);
        let sql =
            format!("SELECT {ITEM_COLUMNS} FROM item WHERE {condition} ORDER BY created_at, id");
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let items = stmt
            .query_map(rusqlite::params_from_iter(args), item_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        // Their quotes in one statement (#230).
        let ids: Vec<Id> = items.iter().map(|item| item.id).collect();
        let mut evidence = self.items_evidence(&ids)?;
        Ok(items
            .into_iter()
            .map(|item| ItemWithEvidence {
                evidence: evidence.remove(&item.id).unwrap_or_default(),
                item,
            })
            .collect())
    }

    /// How many items [`Library::items`] returns for `filter`, without reading them: one
    /// statement (the fold of the closed actions counts them before they are read, #377).
    pub fn count_items(&self, filter: &ItemFilter) -> Result<u32> {
        let (condition, args) = item_filter_sql(filter);
        let sql = format!("SELECT COUNT(*) FROM item WHERE {condition}");
        let mut stmt = self.conn.prepare_cached(&sql)?;
        Ok(stmt.query_row(rusqlite::params_from_iter(args), |row| row.get(0))?)
    }

    /// An item by id, whatever its state, with its evidence.
    pub fn item(&self, id: Id) -> Result<ItemWithEvidence> {
        let item = load_item(&self.conn, id)?;
        let evidence = visible_evidence(&self.conn, "item_id", id)?;
        Ok(ItemWithEvidence { item, evidence })
    }

    /// The projects a source belongs to, as assignments that are not removed.
    pub fn assignments(&self, source_id: Id) -> Result<Vec<Assignment>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {ASSIGNMENT_COLUMNS} FROM assignment
             WHERE source_id = ?1 AND removed_at IS NULL ORDER BY created_at, id"
        ))?;
        let rows = stmt.query_map([source_id.to_string()], assignment_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// An assignment by id, whatever its state.
    pub fn assignment(&self, id: Id) -> Result<Assignment> {
        self.conn
            .query_row(
                &format!("SELECT {ASSIGNMENT_COLUMNS} FROM assignment WHERE id = ?1"),
                [id.to_string()],
                assignment_row,
            )
            .optional()?
            .ok_or_else(|| StorageError::not_found("assignment", id))
    }

    /// The sources of a project (and of the projects merged into it) that are not in the
    /// trash, newest first.
    pub fn project_sources(&self, project_id: Id) -> Result<Vec<Id>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "{} SELECT DISTINCT s.id, s.occurred_at FROM assignment a
             JOIN source s ON s.id = a.source_id
             WHERE a.project_id IN (SELECT id FROM family) AND a.removed_at IS NULL
               AND s.deleted_at IS NULL
             ORDER BY s.occurred_at DESC, s.id DESC",
            merged_family("project")
        ))?;
        let rows = stmt.query_map([project_id.to_string()], |row| id_column(row, 0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Starts a run of the curator on a source version.
    pub fn start_curation(
        &mut self,
        version_id: Id,
        job_id: Option<Id>,
        model: &str,
        prompt_version: &str,
    ) -> Result<Curation> {
        let id = new_id();
        let now = self.now();
        self.conn.execute(
            "INSERT INTO curation (id, version_id, job_id, model, prompt_version, state, started_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 'running', ?6)",
            params![
                id.to_string(),
                version_id.to_string(),
                job_id.map(|id| id.to_string()),
                model,
                prompt_version,
                now
            ],
        )?;
        self.curation(id)
    }

    /// Marks a run of the curator as `done` or `failed`. A run that ends done forgets the
    /// replies kept for a retry by the runs of every version of its source (#174).
    pub fn finish_curation(&mut self, id: Id, state: CurationState) -> Result<Curation> {
        if state == CurationState::Running {
            return Err(StorageError::Invalid("a curation finishes done or failed"));
        }
        let now = self.now();
        let tx = self.conn.savepoint()?;
        let finished = tx.execute(
            "UPDATE curation SET state = ?2, finished_at = ?3 WHERE id = ?1 AND state = 'running'",
            params![id.to_string(), state.as_str(), now],
        )?;
        if finished > 0 && state == CurationState::Done {
            super::super::replies::forget_for_source_of(&tx, id)?;
        }
        tx.commit()?;
        self.curation(id)
    }

    /// A run of the curator by id.
    pub fn curation(&self, id: Id) -> Result<Curation> {
        self.conn
            .query_row(
                &format!("SELECT {CURATION_COLUMNS} FROM curation WHERE id = ?1"),
                [id.to_string()],
                curation_row,
            )
            .optional()?
            .ok_or_else(|| StorageError::not_found("curation", id))
    }

    /// The notes about a project, a person or an item that are not removed, oldest first.
    /// A project or a person also has the notes about those merged into it, as its page
    /// history does ([`Library::project_history`]): a merge only sets `merged_into_id`.
    pub fn curator_notes(
        &self,
        target_kind: TargetKind,
        target_id: Id,
    ) -> Result<Vec<CuratorNote>> {
        let family = match target_kind {
            TargetKind::Project => {
                "SELECT ?2 UNION SELECT t.id FROM project t
                                    JOIN family f ON t.merged_into_id = f.id"
            }
            TargetKind::Person => {
                "SELECT ?2 UNION SELECT t.id FROM person t
                                   JOIN family f ON t.merged_into_id = f.id"
            }
            _ => "SELECT ?2",
        };
        let mut stmt = self.conn.prepare_cached(&format!(
            "WITH RECURSIVE family (id) AS ({family})
             SELECT {NOTE_COLUMNS} FROM curator_note
             WHERE target_kind = ?1 AND target_id IN family AND removed_at IS NULL
             ORDER BY created_at, id"
        ))?;
        let rows = stmt.query_map(
            params![target_kind.as_str(), target_id.to_string()],
            note_row,
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// A curator note by id, whatever its state.
    pub fn curator_note(&self, id: Id) -> Result<CuratorNote> {
        load_note(&self.conn, id)
    }

    /// Stores a doubt for the review queue.
    pub fn add_doubt(&mut self, doubt: NewDoubt) -> Result<Doubt> {
        if !doubt
            .question
            .options
            .iter()
            .any(|option| option.key == doubt.question.proposal)
        {
            return Err(StorageError::Invalid(
                "the proposal must be one of the options",
            ));
        }
        let id = new_id();
        let now = self.now();
        self.conn.execute(
            "INSERT INTO doubt (id, kind, curation_id, question, evidence, state, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 'open', ?6)",
            params![
                id.to_string(),
                doubt.kind.as_str(),
                doubt.curation_id.map(|id| id.to_string()),
                to_json(&doubt.question)?,
                to_json(&doubt.evidence)?,
                now
            ],
        )?;
        load_doubt(&self.conn, id)
    }

    /// A doubt by id.
    pub fn doubt(&self, id: Id) -> Result<Doubt> {
        load_doubt(&self.conn, id)
    }

    /// Open doubts for the review queue, oldest first.
    ///
    /// The doubts of a source in the trash wait until it is restored. When several sources
    /// propose the same new project, only the oldest doubt is listed: answering it answers
    /// the others too ([`Library::answer_doubt`]).
    pub fn open_doubts(&self) -> Result<Vec<Doubt>> {
        let columns = prefixed(DOUBT_COLUMNS, "d");
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {columns} FROM doubt d
             LEFT JOIN curation c ON c.id = d.curation_id
             LEFT JOIN source_version v ON v.id = c.version_id
             LEFT JOIN source s ON s.id = v.source_id
             WHERE d.state = 'open' AND s.deleted_at IS NULL
             ORDER BY d.created_at, d.id"
        ))?;
        let rows = stmt.query_map([], doubt_row)?;
        let mut names = std::collections::HashSet::new();
        let mut doubts = Vec::new();
        for doubt in rows {
            let doubt = doubt?;
            if doubt.kind == DoubtKind::NewProject
                && let Some(name) = proposed_project_name(&doubt.question)
                && !names.insert(name)
            {
                continue;
            }
            doubts.push(doubt);
        }
        Ok(doubts)
    }

    /// Answers a doubt: applies the changes of the chosen option as changes by the user,
    /// with the doubt recorded on them, and returns those that changed something. For a
    /// new project, `answer.project` gives it another name, icon or colour.
    ///
    /// The answer [`OTHER_OPTION`] ([`DoubtAnswer::other`]) names other records than the
    /// proposed ones (see [`super::super::doubts`]); one that names only a record an option
    /// proposes is that option.
    pub fn answer_doubt(&mut self, id: Id, mut answer: DoubtAnswer) -> Result<Vec<Change>> {
        let now = self.now();
        let tx = self.conn.savepoint()?;
        let doubt = load_doubt(&tx, id)?;
        if !matches!(doubt.state, DoubtState::Open | DoubtState::Skipped) {
            return Err(StorageError::Invalid(DOUBT_ALREADY_ANSWERED));
        }
        if answer.option == OTHER_OPTION {
            let resolved = match super::super::doubts::resolve_other(&tx, &doubt, &answer) {
                // What the doubt asks about is gone (merged or removed meanwhile): the
                // doubt no longer applies, and leaves the queue as obsolete (#148).
                Err(StorageError::Invalid(DOUBT_NO_LONGER_APPLIES)) => {
                    tx.execute(
                        "UPDATE doubt SET state = ?2 WHERE id = ?1",
                        params![id.to_string(), DoubtState::Obsolete.as_str()],
                    )?;
                    tx.commit()?;
                    return Err(StorageError::Invalid(DOUBT_NO_LONGER_APPLIES));
                }
                other => other?,
            };
            match resolved {
                super::super::doubts::Other::Option(key) => answer = DoubtAnswer::choose(key),
                super::super::doubts::Other::Records { ids, new_name } => {
                    let changes =
                        super::super::doubts::answer_other(&tx, now, &doubt, ids, new_name)?;
                    tx.commit()?;
                    return Ok(changes);
                }
            }
        } else if answer.other.is_some() {
            return Err(StorageError::Invalid(
                "only the answer \"other\" names other records",
            ));
        }
        let option = doubt
            .question
            .options
            .iter()
            .find(|option| option.key == answer.option)
            .ok_or(StorageError::Invalid("no such option"))?;
        if answer.project.is_some() && doubt.kind != DoubtKind::NewProject {
            return Err(StorageError::Invalid(
                "only a new project can be renamed when answering",
            ));
        }
        let mut overrides = answer.project.clone();
        let mut applied: Vec<Option<Id>> = Vec::with_capacity(option.changes.len());
        let mut changes = Vec::new();
        // An answer taken back leaves the records it created: answering again makes new ones.
        let proposals = super::super::doubts::with_fresh_ids(&tx, &option.changes)?;
        for proposed in &proposals {
            let mut after = proposed.after.clone();
            if proposed.operation == Operation::Create
                && proposed.target_kind == TargetKind::Project
                && let Some(overrides) = overrides.take()
            {
                if let Some(name) = overrides.name {
                    after.insert("name".into(), name.into());
                }
                if let Some(icon) = overrides.icon {
                    after.insert("icon".into(), icon.into());
                }
                if let Some(color) = overrides.color {
                    after.insert("color".into(), color.as_str().into());
                }
            }
            let depends_on_id = match proposed.depends_on {
                Some(index) => *applied.get(index).ok_or(StorageError::Invalid(
                    "a change can only depend on an earlier one",
                ))?,
                None => match proposed.depends_on_id {
                    Some(id) => changes::load_change(&tx, id)
                        .ok()
                        .filter(|change| change.state == ChangeState::Applied)
                        .map(|change| change.id),
                    None => None,
                },
            };
            let change = NewChange {
                actor: Actor::User,
                operation: proposed.operation,
                target_kind: proposed.target_kind,
                target_id: proposed.target_id,
                after,
                evidence: proposed.evidence.clone(),
                curation_id: None,
                confidence: doubt.question.confidence,
                depends_on_id,
                source_id: None,
                reason: None,
            };
            match changes::apply(&tx, now, change, Some(id))? {
                ChangeOutcome::Applied(change) => {
                    applied.push(Some(change.id));
                    changes.push(*change);
                }
                ChangeOutcome::Skipped(_) => applied.push(None),
            }
        }
        tx.execute(
            "UPDATE doubt SET state = 'answered', answer = ?2, answered_at = ?3 WHERE id = ?1",
            params![id.to_string(), to_json(&answer)?, now],
        )?;
        if doubt.kind == DoubtKind::NewProject {
            // The id the project was created with, which is new if an earlier answer was
            // taken back.
            let created = proposals
                .iter()
                .zip(&applied)
                .find(|(proposed, _)| {
                    proposed.operation == Operation::Create
                        && proposed.target_kind == TargetKind::Project
                })
                .and_then(|(proposed, change)| Some((proposed.target_id?, (*change)?)));
            changes.extend(answer_siblings(&tx, now, &doubt, &answer, created)?);
        }
        tx.commit()?;
        Ok(changes)
    }

    /// Puts a doubt aside without answering it; it can still be answered later.
    pub fn skip_doubt(&mut self, id: Id) -> Result<Doubt> {
        self.close_doubt(id, DoubtState::Skipped)
    }

    /// Marks a doubt that no longer applies (for example, the user already merged those
    /// people).
    pub fn mark_doubt_obsolete(&mut self, id: Id) -> Result<Doubt> {
        self.close_doubt(id, DoubtState::Obsolete)
    }

    /// The runs of the curator on a version, oldest first.
    pub fn curations(&self, version_id: Id) -> Result<Vec<Curation>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {CURATION_COLUMNS} FROM curation WHERE version_id = ?1
             ORDER BY started_at, rowid"
        ))?;
        let rows = stmt.query_map([version_id.to_string()], curation_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Items first said in a version of this source (evidence `opened` whose change is
    /// applied) that are neither removed nor merged, oldest first: what an earlier run of
    /// the curator on the source found.
    pub fn items_from_source(&self, source_id: Id) -> Result<Vec<Item>> {
        let columns = prefixed(ITEM_COLUMNS, "i");
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {columns} FROM item i
             WHERE i.removed_at IS NULL AND i.merged_into_id IS NULL
               AND {}
             ORDER BY i.created_at, i.id",
            source_changes::opened_in_source()
        ))?;
        let rows = stmt.query_map([source_id.to_string()], item_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// [`Library::items_from_source`] for several sources in one statement (Home's latest
    /// meetings, #387): each item with the source it was first said in, oldest first; an
    /// item first said in two of them comes once for each.
    pub fn items_from_sources(&self, source_ids: &[Id]) -> Result<Vec<(Id, Item)>> {
        if source_ids.is_empty() {
            return Ok(Vec::new());
        }
        let columns = prefixed(ITEM_COLUMNS, "i");
        let source_column = ITEM_COLUMNS.split(", ").count();
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT DISTINCT {columns}, v.source_id FROM item i
             {}
               AND i.removed_at IS NULL AND i.merged_into_id IS NULL
             ORDER BY i.created_at, i.id, v.source_id",
            source_changes::opened_in_sources()
        ))?;
        let rows = stmt.query_map([super::super::id_list(source_ids)], |row| {
            Ok((id_column(row, source_column)?, item_row(row)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Items first said in a version of this source whose creation the user undid (or
    /// that went with an assignment they undid): the curator does not bring them back.
    /// Items the curator took back itself (the source no longer said them) are not
    /// among them.
    pub fn undone_items_from_source(&self, source_id: Id) -> Result<Vec<Item>> {
        let columns = prefixed(ITEM_COLUMNS, "i");
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {columns} FROM item i
             WHERE EXISTS (
                   SELECT 1 FROM evidence e
                   JOIN source_version v ON v.id = e.version_id
                   JOIN change c ON c.id = e.change_id
                   WHERE e.item_id = i.id AND v.source_id = ?1 AND e.role = 'opened'
                     AND c.state = 'undone')
               AND (SELECT ch.actor FROM change ch
                    WHERE ch.target_kind = 'item' AND ch.target_id = i.id
                      AND (ch.before IS NULL
                           OR EXISTS (SELECT 1 FROM json_each(ch.after) j
                                      WHERE j.key = 'removed_at'))
                    ORDER BY ch.rowid DESC LIMIT 1) = 'user'
             ORDER BY i.created_at, i.id"
        ))?;
        let rows = stmt.query_map([source_id.to_string()], item_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// People with a quote from a version of this source that is shown.
    pub fn source_people(&self, source_id: Id) -> Result<Vec<Id>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT DISTINCT e.person_id FROM evidence e
             JOIN source_version v ON v.id = e.version_id
             LEFT JOIN change c ON c.id = e.change_id
             WHERE e.person_id IS NOT NULL AND v.source_id = ?1
               AND (e.change_id IS NULL OR c.state = 'applied')",
        )?;
        let rows = stmt.query_map([source_id.to_string()], |row| id_column(row, 0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// People that runs of the curator on any version of this source created, and whose
    /// creation is in place (they may since be merged into someone else).
    pub fn people_created_by_source(&self, source_id: Id) -> Result<Vec<Id>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT DISTINCT c.target_id FROM change c
             JOIN curation cu ON cu.id = c.curation_id
             JOIN source_version v ON v.id = cu.version_id
             WHERE v.source_id = ?1 AND c.target_kind = 'person' AND c.operation = 'create'
               AND c.state = 'applied'",
        )?;
        let rows = stmt.query_map([source_id.to_string()], |row| id_column(row, 0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Open or skipped doubts asked by runs of the curator on any version of this source.
    pub fn pending_source_doubts(&self, source_id: Id) -> Result<Vec<Doubt>> {
        self.source_doubts(source_id, "'open', 'skipped'")
    }

    /// Answered doubts asked by runs of the curator on any version of this source, oldest
    /// first.
    pub fn answered_source_doubts(&self, source_id: Id) -> Result<Vec<Doubt>> {
        self.source_doubts(source_id, "'answered'")
    }

    /// Doubts in one of `states` (an SQL list) asked by runs on this source.
    fn source_doubts(&self, source_id: Id, states: &str) -> Result<Vec<Doubt>> {
        let columns = prefixed(DOUBT_COLUMNS, "d");
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {columns} FROM doubt d
             JOIN curation c ON c.id = d.curation_id
             JOIN source_version v ON v.id = c.version_id
             WHERE v.source_id = ?1 AND d.state IN ({states})
             ORDER BY d.created_at, d.id"
        ))?;
        let rows = stmt.query_map([source_id.to_string()], doubt_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Whether the user acted on an item: created it (also by answering a doubt), changed
    /// one of its fields (other than moving it to a project by answering a doubt), undid
    /// one of the curator's changes to it, or wrote a note to the curator about it. The
    /// curator never removes such an item because of what happened to a source.
    pub fn item_is_users(&self, item_id: Id) -> Result<bool> {
        source_changes::user_owned_item(&self.conn, item_id)
    }

    /// What vouches for an item, for [`crate::curator::confidence`]: the user's own hand,
    /// or the confidence the curator recorded it with and the model of that run.
    pub fn item_origin(&self, item_id: Id) -> Result<ItemOrigin> {
        Ok(self
            .item_origins(&[item_id])?
            .remove(&item_id)
            .unwrap_or(ItemOrigin {
                by_user: false,
                curator: None,
            }))
    }

    /// Whether a source other than `source_id` acted on an item: closed, updated or
    /// replaced it, adding its quote, and that change is in place. A source that stops
    /// saying such an item does not take it back: the other source still backs it.
    pub fn item_is_held_by_other_source(&self, item_id: Id, source_id: Id) -> Result<bool> {
        source_changes::item_held_by_other_source(&self.conn, item_id, source_id)
    }

    /// The curator's changes from earlier runs on a source to items first said in another
    /// source (closing an action, replacing a decision, updating an action) whose effect
    /// is in place, oldest first, with the quotes they added; `except` is the current run.
    pub fn changes_to_other_items(
        &self,
        source_id: Id,
        except: Option<Id>,
    ) -> Result<Vec<(Change, Vec<Evidence>)>> {
        let mut out = Vec::new();
        for id in source_changes::changes_to_other_items(&self.conn, source_id, except)? {
            let change = changes::load_change(&self.conn, id)?;
            let mut stmt = self.conn.prepare_cached(&format!(
                "SELECT {EVIDENCE_COLUMNS} FROM evidence e WHERE e.change_id = ?1
                 ORDER BY e.created_at, e.rowid"
            ))?;
            let quotes = stmt
                .query_map([id.to_string()], evidence_row)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            out.push((change, quotes));
        }
        Ok(out)
    }

    /// The change that created a record, if any.
    pub fn creation(&self, target_kind: TargetKind, target_id: Id) -> Result<Option<Change>> {
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT {CHANGE_COLUMNS} FROM change
                     WHERE target_kind = ?1 AND target_id = ?2 AND before IS NULL
                       AND undoes_id IS NULL
                     ORDER BY rowid LIMIT 1"
                ),
                params![target_kind.as_str(), target_id.to_string()],
                change_row,
            )
            .optional()?)
    }

    /// Answered doubts of a kind, oldest first.
    pub fn answered_doubts(&self, kind: DoubtKind) -> Result<Vec<Doubt>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {DOUBT_COLUMNS} FROM doubt WHERE kind = ?1 AND state = 'answered'
             ORDER BY created_at, id"
        ))?;
        let rows = stmt.query_map([kind.as_str()], doubt_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The change that assigned a source to a project and whose effect is in place, so
    /// that what the assignment brought can depend on it; `None` if the assignment is
    /// removed or was never made.
    pub fn assignment_change(&self, source_id: Id, project_id: Id) -> Result<Option<Id>> {
        changes::assignment_change(&self.conn, source_id, project_id)
    }

    /// Notes whose current version is still open and was last edited at or before
    /// `idle_since`, with no curate job queued or running: the curator seals and reads
    /// them (ADR 0009, "When it runs"). A note whose reading the user cancelled after
    /// its last edit is left out until it is edited again, as a cancelled page write is
    /// ([`Library::pages_to_write`]): the cancel left the version open (#200). Notes in the trash are left out, and so are the
    /// notes of the backlog the curator has not reached yet: they wait for their turn,
    /// oldest first ([`Library::next_backlog_source`]).
    pub fn idle_open_notes(&self, idle_since: Timestamp) -> Result<Vec<Id>> {
        let since = self.curator_since()?;
        let mut stmt = self.conn.prepare_cached(
            "SELECT s.id FROM source s
             JOIN source_version v ON v.source_id = s.id
                 AND v.number = (SELECT MAX(number) FROM source_version WHERE source_id = s.id)
             WHERE s.kind = 'note' AND s.deleted_at IS NULL
               AND v.sealed_at IS NULL AND v.edited_at <= ?1
               AND NOT EXISTS (SELECT 1 FROM job j WHERE j.kind = 'curate' AND j.target_id = s.id
                                   AND j.state IN ('queued', 'running'))
               AND NOT EXISTS (SELECT 1 FROM job j WHERE j.kind = 'curate' AND j.target_id = s.id
                                   AND j.state = 'cancelled' AND j.updated_at >= v.edited_at)
               AND (s.created_at >= ?2
                    OR EXISTS (SELECT 1 FROM job j WHERE j.kind = 'curate' AND j.target_id = s.id))
             ORDER BY v.edited_at, s.id",
        )?;
        let rows = stmt.query_map(params![idle_since, since], |row| id_column(row, 0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn close_doubt(&mut self, id: Id, state: DoubtState) -> Result<Doubt> {
        let doubt = load_doubt(&self.conn, id)?;
        if !matches!(doubt.state, DoubtState::Open | DoubtState::Skipped) {
            return Err(StorageError::Invalid(DOUBT_ALREADY_ANSWERED));
        }
        self.conn.execute(
            "UPDATE doubt SET state = ?2 WHERE id = ?1",
            params![id.to_string(), state.as_str()],
        )?;
        load_doubt(&self.conn, id)
    }
}

/// The condition of [`Library::items`] and [`Library::count_items`] for `filter`, with its
/// arguments: items neither removed nor merged, of a project or owner and those merged into
/// them, of a kind, in a state.
fn item_filter_sql(filter: &ItemFilter) -> (String, Vec<String>) {
    let mut sql = String::from("removed_at IS NULL AND merged_into_id IS NULL");
    let mut args: Vec<String> = Vec::new();
    let family = |table: &str, column: &str, id: Id, args: &mut Vec<String>| {
        args.push(id.to_string());
        let n = args.len();
        format!(
            " AND {column} IN (WITH RECURSIVE family (id) AS (
                 SELECT ?{n}
                 UNION SELECT t.id FROM {table} t JOIN family f ON t.merged_into_id = f.id
             ) SELECT id FROM family)"
        )
    };
    if let Some(project) = filter.project_id {
        sql += &family("project", "project_id", project, &mut args);
    }
    if let Some(owner) = filter.owner_id {
        sql += &family("person", "owner_id", owner, &mut args);
    }
    if let Some(kind) = filter.kind {
        args.push(kind.as_str().to_owned());
        sql += &format!(" AND kind = ?{}", args.len());
    }
    if let Some(state) = filter.state {
        args.push(state.as_str().to_owned());
        sql += &format!(" AND state = ?{}", args.len());
    }
    (sql, args)
}
