//! The history of a page (the Cronologia drawer): each change with what it changed, read
//! as names, and where the curator read it (ADR 0009, "What the user can do").

use std::collections::{HashMap, HashSet};

use serde::Serialize;
use serde_json::Value;

use super::{
    CitationView, Citations, Directory, SourceRow, ViewError, ViewResult, kind_str, preview,
};
use crate::knowledge::{live_person, live_project};
use crate::storage::{
    Change, ChangeReason, ChangeState, Id, Item, Library, Operation, Result, TargetKind,
};

/// One field a change changed, with its values as the drawer shows them: ids are read
/// as names, lists are joined.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct HistoryField {
    /// `text`, `state`, `owner`, `project`, `dueOn`, `decidedOn`, `name`, `role`, `icon`,
    /// `color`, `aliases`, `mergedInto`, `replacedBy` or `closedBy`.
    #[cfg_attr(feature = "specta", specta(type = super::unions::HistoryFieldKey))]
    pub key: &'static str,
    pub before: Option<String>,
    pub after: Option<String>,
}

/// A row of the history.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    /// The change: undo it while `applied`, redo it once `undone`.
    pub id: String,
    pub at: i64,
    /// `curator` or `user`.
    #[cfg_attr(feature = "specta", specta(type = super::unions::Actor))]
    pub actor: &'static str,
    /// `create`, `update`, `remove`, `merge`, `assign`, `unassign`, `close` or `note`.
    #[cfg_attr(feature = "specta", specta(type = super::unions::Operation))]
    pub operation: &'static str,
    /// `project`, `person`, `item`, `assignment` or `curatorNote`.
    #[cfg_attr(feature = "specta", specta(type = super::unions::HistoryTarget))]
    pub target_kind: &'static str,
    pub target_id: String,
    /// `applied` or `undone`.
    #[cfg_attr(feature = "specta", specta(type = super::unions::ChangeState))]
    pub state: &'static str,
    /// What changed: the item's text, the project's or person's name, the note's text,
    /// or the title of the source assigned.
    pub subject: String,
    /// For an item, or a note about an item: the item's kind.
    #[cfg_attr(feature = "specta", specta(type = Option<super::unions::ItemKind>))]
    pub item_kind: Option<&'static str>,
    /// For a note about an item: the item's text.
    pub about: Option<String>,
    pub fields: Vec<HistoryField>,
    /// Where the curator read it: the first quote the change added.
    pub citation: Option<CitationView>,
    /// The source of that quote, of the curator's run, or of the assignment.
    pub source: Option<SourceRow>,
    /// Applied by answering a doubt.
    pub from_doubt: bool,
    /// Why the curator made it when the source changed state, not by reading it:
    /// `sourceTrashed`, `sourceRestored`, `sourcePurged` or `sourceEdited`.
    #[cfg_attr(feature = "specta", specta(type = Option<super::unions::HistoryReason>))]
    pub reason: Option<&'static str>,
    /// For a change with a reason: the title of the source that caused it (or the start
    /// of its text), also while it is in the trash; `None` once it is deleted for good.
    pub reason_source: Option<String>,
    /// The chip of the row, what kind of change it is: the interface shows it as
    /// `history-tag-<tag>` (with the item's kind). See [`tag`].
    pub tag: &'static str,
    /// The keys of `fields` the row lists with their old and new value; the tag says the
    /// rest (a closing, a reopening, who closed it).
    pub shown_fields: Vec<&'static str>,
}

/// Whether a change opens an item again.
fn reopens(fields: &[HistoryField]) -> bool {
    fields
        .iter()
        .any(|field| field.key == "state" && field.after.as_deref() == Some("open"))
}

/// What kind of change a row is: `added`, `updated`, `closed`, `reopened`, `removed`,
/// `merged`, `assigned`, `unassigned`, `note`, `note-edited`, `note-removed`,
/// `project-created`, `project-renamed`, `project-changed`, `person-added` or
/// `person-changed`.
pub fn tag(operation: Operation, target_kind: TargetKind, fields: &[HistoryField]) -> &'static str {
    match target_kind {
        TargetKind::CuratorNote => match operation {
            Operation::Remove => "note-removed",
            Operation::Update => "note-edited",
            _ => "note",
        },
        TargetKind::Assignment => match operation {
            Operation::Unassign | Operation::Remove => "unassigned",
            _ => "assigned",
        },
        TargetKind::Project => match operation {
            Operation::Create => "project-created",
            Operation::Merge => "merged",
            Operation::Remove => "removed",
            _ if fields.len() == 1 && fields[0].key == "name" => "project-renamed",
            _ => "project-changed",
        },
        TargetKind::Person => match operation {
            Operation::Create => "person-added",
            Operation::Merge => "merged",
            Operation::Remove => "removed",
            _ => "person-changed",
        },
        TargetKind::Item => match operation {
            Operation::Create => "added",
            Operation::Close => "closed",
            Operation::Merge => "merged",
            Operation::Remove => "removed",
            _ if reopens(fields) => "reopened",
            _ => "updated",
        },
    }
}

/// The fields a row lists: none for a closing or a reopening, which the tag says; never
/// who closed it.
pub fn shown_fields(operation: Operation, fields: &[HistoryField]) -> Vec<&'static str> {
    if operation == Operation::Close || reopens(fields) {
        return Vec::new();
    }
    fields
        .iter()
        .map(|field| field.key)
        .filter(|key| *key != "closedBy")
        .collect()
}

const fn target_kind_str(kind: TargetKind) -> &'static str {
    match kind {
        TargetKind::Project => "project",
        TargetKind::Person => "person",
        TargetKind::Item => "item",
        TargetKind::Assignment => "assignment",
        TargetKind::CuratorNote => "curatorNote",
    }
}

const fn reason_str(reason: ChangeReason) -> &'static str {
    match reason {
        ChangeReason::SourceTrashed => "sourceTrashed",
        ChangeReason::SourceRestored => "sourceRestored",
        ChangeReason::SourcePurged => "sourcePurged",
        ChangeReason::SourceEdited => "sourceEdited",
    }
}

/// The drawer's name for a stored field, or `None` for those it does not show.
fn field_key(key: &str) -> Option<&'static str> {
    Some(match key {
        "text" => "text",
        "state" => "state",
        "owner_id" => "owner",
        "project_id" => "project",
        "due_on" => "dueOn",
        "decided_on" => "decidedOn",
        "name" => "name",
        "role" => "role",
        "description" => "description",
        "icon" => "icon",
        "color" => "color",
        "aliases" => "aliases",
        "merged_into_id" => "mergedInto",
        "replaced_by_id" => "replacedBy",
        "closed_by" => "closedBy",
        _ => return None,
    })
}

/// What an id in a field names: a project, a person or an item.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Named {
    Project,
    Person,
    Item,
}

/// What the id in `key` of a change about `kind` names, if it is one.
fn named_by(kind: TargetKind, key: &str) -> Option<Named> {
    match (kind, key) {
        (_, "owner_id") => Some(Named::Person),
        (_, "project_id") => Some(Named::Project),
        (TargetKind::Project, "merged_into_id") => Some(Named::Project),
        (TargetKind::Person, "merged_into_id") => Some(Named::Person),
        (_, "merged_into_id" | "replaced_by_id") => Some(Named::Item),
        _ => None,
    }
}

/// Everything the rows of a history read, in a fixed number of statements.
struct Records {
    directory: Directory,
    items: HashMap<Id, Item>,
    assignments: HashMap<Id, crate::storage::Assignment>,
    notes: HashMap<Id, crate::storage::CuratorNote>,
    evidence: HashMap<Id, Vec<crate::storage::Evidence>>,
    citations: Citations,
    curations: HashMap<Id, crate::storage::Curation>,
    sources: HashMap<Id, SourceRow>,
    /// The name of each source that caused a change with a reason.
    reasons: HashMap<Id, Option<String>>,
}

impl Records {
    fn read(library: &Library, changes: &[Change]) -> Result<Self> {
        let directory = Directory::read(library)?;
        let of_kind = |kind: TargetKind| -> Vec<Id> {
            changes
                .iter()
                .filter(|change| change.target_kind == kind)
                .map(|change| change.target_id)
                .collect()
        };
        let assignments = library.assignments_by_ids(&of_kind(TargetKind::Assignment))?;
        let notes = library.curator_notes_by_ids(&of_kind(TargetKind::CuratorNote))?;

        // The items the rows name: their subjects, the items notes are about, and the
        // ids in their fields.
        let mut items: HashSet<Id> = of_kind(TargetKind::Item).into_iter().collect();
        items.extend(
            notes
                .values()
                .filter(|note| note.target_kind == TargetKind::Item)
                .map(|note| note.target_id),
        );
        for change in changes {
            let before = change.before.iter().flat_map(|fields| fields.iter());
            for (key, value) in change.after.iter().chain(before) {
                if named_by(change.target_kind, key) == Some(Named::Item)
                    && let Some(id) = value.as_str().and_then(|text| Id::parse_str(text).ok())
                {
                    items.insert(id);
                }
            }
        }
        let items: Vec<Id> = items.into_iter().collect();
        let items = library
            .items_by_ids(&items)?
            .into_iter()
            .map(|item| (item.id, item))
            .collect();

        let ids: Vec<Id> = changes.iter().map(|change| change.id).collect();
        let evidence = library.changes_evidence(&ids)?;
        let mut citations = Citations::new();
        citations.read(library, evidence.values().flatten())?;
        let runs: Vec<Id> = changes
            .iter()
            .filter_map(|change| change.curation_id)
            .collect();
        let curations = library.curations_by_ids(&runs)?;
        citations.read_versions(library, curations.values().map(|run| run.version_id))?;

        // The sources the rows show: of their first quote, of the run, of the assignment.
        let mut source_ids: HashSet<Id> = assignments.values().map(|a| a.source_id).collect();
        source_ids.extend(
            evidence
                .values()
                .flatten()
                .filter_map(|quote| citations.source_of(quote.version_id)),
        );
        source_ids.extend(
            curations
                .values()
                .filter_map(|run| citations.source_of(run.version_id)),
        );
        let source_ids: Vec<Id> = source_ids.into_iter().collect();
        let sources = library
            .source_items(&source_ids)?
            .iter()
            .map(|item| (item.source.id, SourceRow::from(item)))
            .collect();

        // The sources that caused changes with a reason, read even in the trash: their
        // title, else the start of their current text.
        let caused: Vec<Id> = changes
            .iter()
            .filter(|change| change.reason.is_some())
            .filter_map(|change| change.source_id)
            .collect();
        let caused_sources = library.sources_by_ids(&caused)?;
        let untitled: Vec<Id> = caused_sources
            .values()
            .filter(|source| source.title.is_empty())
            .map(|source| source.id)
            .collect();
        let bodies = library.current_bodies(&untitled)?;
        let reasons = caused_sources
            .into_values()
            .map(|source| {
                let name = if source.title.is_empty() {
                    bodies.get(&source.id).and_then(|body| preview(body))
                } else {
                    Some(source.title)
                };
                (source.id, name)
            })
            .collect();

        Ok(Self {
            directory,
            items,
            assignments,
            notes,
            evidence,
            citations,
            curations,
            sources,
            reasons,
        })
    }

    /// A field value as text, or `None` when empty.
    fn value(&self, kind: TargetKind, key: &str, value: Option<&Value>) -> Option<String> {
        let value = value?;
        match value {
            Value::Null => None,
            Value::String(text) => match named_by(kind, key) {
                Some(named) => {
                    let id = Id::parse_str(text).ok()?;
                    match named {
                        Named::Project => self.directory.project(id).map(|p| p.name.clone()),
                        Named::Person => self.directory.person(id).map(|p| p.name.clone()),
                        Named::Item => self.items.get(&id).map(|item| item.text.clone()),
                    }
                }
                None if text.is_empty() => None,
                None => Some(text.clone()),
            },
            Value::Array(values) => {
                let names: Vec<&str> = values.iter().filter_map(Value::as_str).collect();
                (!names.is_empty()).then(|| names.join(", "))
            }
            other => Some(other.to_string()),
        }
    }

    fn fields_of(&self, change: &Change) -> Vec<HistoryField> {
        // A creation or a new note reads "added": the subject says what.
        if change.before.is_none() || change.operation == Operation::Note {
            return Vec::new();
        }
        let before = change.before.clone().unwrap_or_default();
        change
            .after
            .iter()
            .filter_map(|(key, after)| {
                let shown = field_key(key)?;
                Some(HistoryField {
                    key: shown,
                    before: self.value(change.target_kind, key, before.get(key)),
                    after: self.value(change.target_kind, key, Some(after)),
                })
            })
            .collect()
    }

    /// One row of the history.
    fn entry(&self, change: &Change) -> HistoryEntry {
        let mut item_kind = None;
        let mut about = None;
        let mut source_id: Option<Id> = None;
        let subject = match change.target_kind {
            TargetKind::Project => self
                .directory
                .project(change.target_id)
                .map(|project| project.name.clone())
                .unwrap_or_default(),
            TargetKind::Person => self
                .directory
                .person(change.target_id)
                .map(|person| person.name.clone())
                .unwrap_or_default(),
            TargetKind::Item => match self.items.get(&change.target_id) {
                Some(item) => {
                    item_kind = Some(kind_str(item.kind));
                    item.text.clone()
                }
                None => String::new(),
            },
            TargetKind::Assignment => {
                if let Some(assignment) = self.assignments.get(&change.target_id) {
                    source_id = Some(assignment.source_id);
                }
                String::new()
            }
            TargetKind::CuratorNote => match self.notes.get(&change.target_id) {
                Some(note) => {
                    if note.target_kind == TargetKind::Item
                        && let Some(item) = self.items.get(&note.target_id)
                    {
                        item_kind = Some(kind_str(item.kind));
                        about = Some(item.text.clone());
                    }
                    // An edit or a removal shows the text it changed; a new note, its text.
                    change
                        .after
                        .get("text")
                        .and_then(Value::as_str)
                        .map_or_else(|| note.text.clone(), str::to_owned)
                }
                None => String::new(),
            },
        };

        let citation = self
            .evidence
            .get(&change.id)
            .into_iter()
            .flatten()
            .find_map(|quote| self.citations.citation(quote));
        if let Some(citation) = &citation {
            source_id = Id::parse_str(&citation.source_id).ok();
        } else if source_id.is_none()
            && let Some(run) = change.curation_id
            && let Some(run) = self.curations.get(&run)
        {
            source_id = self.citations.source_of(run.version_id);
        }
        let source = source_id.and_then(|id| self.sources.get(&id).cloned());
        let subject = match (&source, change.target_kind) {
            (Some(source), TargetKind::Assignment) => {
                if source.title.is_empty() {
                    source.preview.clone().unwrap_or_default()
                } else {
                    source.title.clone()
                }
            }
            _ => subject,
        };

        let fields = self.fields_of(change);
        HistoryEntry {
            tag: tag(change.operation, change.target_kind, &fields),
            shown_fields: shown_fields(change.operation, &fields),
            id: change.id.to_string(),
            at: change.at,
            actor: change.actor.as_str(),
            operation: change.operation.as_str(),
            target_kind: target_kind_str(change.target_kind),
            target_id: change.target_id.to_string(),
            state: match change.state {
                ChangeState::Applied => "applied",
                ChangeState::Undone => "undone",
            },
            subject,
            item_kind,
            about,
            fields,
            // A citation to a source in the trash is not shown.
            citation: citation.filter(|_| source.is_some()),
            source,
            from_doubt: change.doubt_id.is_some(),
            reason: change.reason.map(reason_str),
            reason_source: change
                .reason
                .and(change.source_id)
                .and_then(|id| self.reasons.get(&id).cloned().flatten()),
        }
    }
}

/// The rows of these changes, in their order.
pub fn entries(library: &Library, changes: &[Change]) -> Result<Vec<HistoryEntry>> {
    let records = Records::read(library, changes)?;
    Ok(changes.iter().map(|change| records.entry(change)).collect())
}

/// The history of a project page, newest first. A merged project reads as the one it
/// went into.
pub fn project_history(library: &Library, id: Id) -> ViewResult<Vec<HistoryEntry>> {
    let project = live_project(library, id)?.ok_or(ViewError::ProjectNotFound)?;
    let changes = library.project_history(project.id)?;
    Ok(entries(library, &changes)?)
}

/// The history of a person page, newest first.
pub fn person_history(library: &Library, id: Id) -> ViewResult<Vec<HistoryEntry>> {
    let person = live_person(library, id)?.ok_or(ViewError::PersonNotFound)?;
    let changes = library.person_history(person.id)?;
    Ok(entries(library, &changes)?)
}
