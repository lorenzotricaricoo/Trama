//! Bridge between the core's knowledge (projects, people, items and their evidence) and
//! the frontend: the reads of the project pages, and the user's edits as changes that can
//! be undone (see `docs/architecture/data-model.md`, Phase 2: knowledge).
//!
//! Every edit returns the id of the change it made, so the interface can offer *Undo*.

use std::collections::{HashMap, HashSet};

use serde::Serialize;
use serde_json::{Value, json};
use tauri::State;
use trama_core::jobs::lock;
use trama_core::storage::{
    Actor, ChangeOutcome, CuratorNote, Evidence, Fields, Id, Item, ItemFilter, ItemKind, ItemState,
    Library, NewChange, Person, Project, ProjectColor, TargetKind, Timestamp,
};

use crate::jobs::Core;
use crate::notes::{SourcePayload, source_payload};

/// Longest project or person name kept, in characters.
const MAX_NAME_CHARS: usize = 80;

/// Longest Phosphor icon name accepted.
const MAX_ICON_CHARS: usize = 48;

/// How far a chain of merges is followed before giving up (a cycle is not possible, but
/// a corrupt library should not hang the interface).
const MAX_MERGE_DEPTH: usize = 32;

/// A project as the sidebar and the pages show it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectPayload {
    pub id: String,
    pub name: String,
    pub description: String,
    /// A Phosphor icon name, for example `globe-hemisphere-west`.
    pub icon: Option<String>,
    /// `pc1` … `pc6`.
    pub color: Option<&'static str>,
    pub aliases: Vec<String>,
    pub archived: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// A card of the Projects list: the project with its counts.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectRowPayload {
    #[serde(flatten)]
    pub project: ProjectPayload,
    /// Decisions in force.
    pub decisions: u32,
    pub open_actions: u32,
    pub sources: u32,
}

/// Where a statement was said: a quote, with the moment of a meeting or the passage of a
/// note.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CitationPayload {
    pub source_id: String,
    /// `opened`, `updated`, `closed` or `mentioned`.
    pub role: &'static str,
    /// For a meeting: where the quote is, from the start.
    pub at_ms: Option<i64>,
    pub quote: String,
    /// For a note: the stretch quoted, in characters of the version quoted.
    pub char_start: Option<u32>,
    pub char_end: Option<u32>,
}

/// A decision, an action, a requirement or an open question.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ItemPayload {
    pub id: String,
    /// `decision`, `action`, `requirement` or `openQuestion`.
    pub kind: &'static str,
    pub text: String,
    pub state: &'static str,
    pub project_id: Option<String>,
    /// For an action: who committed to it (merges followed).
    pub owner_id: Option<String>,
    pub due_on: Option<String>,
    pub decided_on: Option<String>,
    /// For a closed action: `curator` or `user`.
    pub closed_by: Option<&'static str>,
    pub created_at: Timestamp,
    /// Quotes from sources that are not in the trash, oldest first.
    pub citations: Vec<CitationPayload>,
}

/// A person, as lists show them.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PersonPayload {
    pub id: String,
    /// Empty only for the user before they give a name.
    pub name: String,
    pub role: String,
    pub is_me: bool,
    pub aliases: Vec<String>,
}

/// A note the user wrote to the curator.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CuratorNotePayload {
    pub id: String,
    pub text: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// Everything the project page shows.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectPagePayload {
    pub project: ProjectPayload,
    /// The project's sources and those its items quote, oldest first: a citation shows
    /// its source's position in this list.
    pub sources: Vec<SourcePayload>,
    /// Items in force and closed ones, oldest first.
    pub items: Vec<ItemPayload>,
    /// The people who own its actions or are mentioned in its sources; not the user.
    pub people: Vec<PersonPayload>,
    pub notes: Vec<CuratorNotePayload>,
    /// How many changes the page's history holds (the project and its items).
    pub history: u32,
}

fn project_payload(project: &Project) -> ProjectPayload {
    ProjectPayload {
        id: project.id.to_string(),
        name: project.name.clone(),
        description: project.description.clone(),
        icon: project.icon.clone(),
        color: project.color.map(ProjectColor::as_str),
        aliases: project.aliases.clone(),
        archived: project.archived_at.is_some(),
        created_at: project.created_at,
        updated_at: project.updated_at,
    }
}

pub(crate) fn person_payload(person: &Person) -> PersonPayload {
    PersonPayload {
        id: person.id.to_string(),
        name: person.name.clone(),
        role: person.role.clone(),
        is_me: person.is_me,
        aliases: person.aliases.clone(),
    }
}

fn note_payload(note: &CuratorNote) -> CuratorNotePayload {
    CuratorNotePayload {
        id: note.id.to_string(),
        text: note.text.clone(),
        created_at: note.created_at,
        updated_at: note.updated_at,
    }
}

const fn kind_str(kind: ItemKind) -> &'static str {
    match kind {
        ItemKind::Decision => "decision",
        ItemKind::Action => "action",
        ItemKind::Requirement => "requirement",
        ItemKind::OpenQuestion => "openQuestion",
    }
}

fn parse_id(id: &str) -> Result<Id, String> {
    Id::parse_str(id).map_err(|_| "invalid_id".to_owned())
}

fn storage_error(err: impl std::fmt::Display) -> String {
    err.to_string()
}

/// A name as the user typed it, on one line, without surrounding spaces, at most
/// [`MAX_NAME_CHARS`] long.
pub fn clean_name(name: &str) -> String {
    let line = name.split_whitespace().collect::<Vec<_>>().join(" ");
    line.chars().take(MAX_NAME_CHARS).collect()
}

/// A Phosphor icon name: lowercase words joined by hyphens.
fn valid_icon(icon: &str) -> bool {
    !icon.is_empty()
        && icon.len() <= MAX_ICON_CHARS
        && icon.split('-').all(|word| {
            !word.is_empty()
                && word
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

/// The project a merged one now lives in, or `None` if it was removed.
pub(crate) fn live_project(library: &Library, id: Id) -> Result<Option<Project>, String> {
    let mut project = library.project(id).map_err(storage_error)?;
    for _ in 0..MAX_MERGE_DEPTH {
        if project.removed_at.is_some() {
            return Ok(None);
        }
        match project.merged_into_id {
            Some(into) => project = library.project(into).map_err(storage_error)?,
            None => return Ok(Some(project)),
        }
    }
    Ok(None)
}

/// The person a merged one now is, or `None` if they were removed.
pub(crate) fn live_person(library: &Library, id: Id) -> Result<Option<Person>, String> {
    let mut person = library.person(id).map_err(storage_error)?;
    for _ in 0..MAX_MERGE_DEPTH {
        if person.removed_at.is_some() {
            return Ok(None);
        }
        match person.merged_into_id {
            Some(into) => person = library.person(into).map_err(storage_error)?,
            None => return Ok(Some(person)),
        }
    }
    Ok(None)
}

/// A project the user can still edit: neither removed nor merged.
fn editable_project(library: &Library, id: Id) -> Result<Project, String> {
    let project = library.project(id).map_err(storage_error)?;
    if project.removed_at.is_some() || project.merged_into_id.is_some() {
        return Err("project_not_found".to_owned());
    }
    Ok(project)
}

/// Turns the evidence of the core into citations, reading each source, segment and
/// recording note once.
pub(crate) struct Citations<'a> {
    library: &'a Library,
    /// Version → its source, or `None` when the version is gone.
    sources: HashMap<Id, Option<Id>>,
    /// Version → start of each segment.
    segments: HashMap<Id, HashMap<i64, i64>>,
    /// Meeting → moment of each recording note.
    notes: HashMap<Id, HashMap<Id, i64>>,
}

impl<'a> Citations<'a> {
    pub(crate) fn new(library: &'a Library) -> Self {
        Self {
            library,
            sources: HashMap::new(),
            segments: HashMap::new(),
            notes: HashMap::new(),
        }
    }

    /// The source a version belongs to.
    pub(crate) fn source_of(&mut self, version_id: Id) -> Option<Id> {
        let library = self.library;
        *self
            .sources
            .entry(version_id)
            .or_insert_with(|| library.version(version_id).ok().map(|v| v.source_id))
    }

    pub(crate) fn citation(&mut self, evidence: &Evidence) -> Option<CitationPayload> {
        let library = self.library;
        let source_id = self.source_of(evidence.version_id)?;
        let at_ms = if let Some(segment) = evidence.segment_id {
            self.segments
                .entry(evidence.version_id)
                .or_insert_with(|| {
                    library
                        .segments(evidence.version_id)
                        .unwrap_or_default()
                        .into_iter()
                        .map(|s| (s.id, s.start_ms))
                        .collect()
                })
                .get(&segment)
                .copied()
        } else if let Some(note) = evidence.recording_note_id {
            self.notes
                .entry(source_id)
                .or_insert_with(|| {
                    library
                        .recording_notes(source_id)
                        .unwrap_or_default()
                        .into_iter()
                        .map(|n| (n.id, n.at_ms))
                        .collect()
                })
                .get(&note)
                .copied()
        } else {
            None
        };
        Some(CitationPayload {
            source_id: source_id.to_string(),
            role: evidence.role.as_str(),
            at_ms,
            quote: evidence.quote.clone(),
            char_start: evidence.char_start,
            char_end: evidence.char_end,
        })
    }
}

pub(crate) fn item_payload(
    library: &Library,
    citations: &mut Citations<'_>,
    item: &Item,
    evidence: &[Evidence],
) -> Result<ItemPayload, String> {
    let owner = match item.owner_id {
        Some(owner) => live_person(library, owner)?.map(|person| person.id.to_string()),
        None => None,
    };
    let project = match item.project_id {
        Some(project) => live_project(library, project)?.map(|project| project.id.to_string()),
        None => None,
    };
    Ok(ItemPayload {
        id: item.id.to_string(),
        kind: kind_str(item.kind),
        text: item.text.clone(),
        state: item.state.as_str(),
        project_id: project,
        owner_id: owner,
        due_on: item.due_on.clone(),
        decided_on: item.decided_on.clone(),
        closed_by: item.closed_by.map(Actor::as_str),
        created_at: item.created_at,
        citations: evidence
            .iter()
            .filter_map(|quote| citations.citation(quote))
            .collect(),
    })
}

/// The live sources among `ids`, oldest first, as list rows.
pub(crate) fn sources_oldest_first(
    library: &Library,
    ids: &[Id],
) -> Result<Vec<SourcePayload>, String> {
    let mut rows: Vec<SourcePayload> = library
        .source_items(ids)
        .map_err(storage_error)?
        .iter()
        .map(source_payload)
        .collect();
    rows.sort_by(|a, b| a.occurred_at.cmp(&b.occurred_at).then(a.id.cmp(&b.id)));
    Ok(rows)
}

/// Projects that are neither removed nor merged, archived ones included, by name, with
/// their counts.
pub fn project_rows(library: &Library) -> Result<Vec<ProjectRowPayload>, String> {
    library
        .projects()
        .map_err(storage_error)?
        .iter()
        .map(|project| {
            let items = library
                .items(&ItemFilter {
                    project_id: Some(project.id),
                    ..ItemFilter::default()
                })
                .map_err(storage_error)?;
            let count = |kind: ItemKind, state: ItemState| {
                items
                    .iter()
                    .filter(|entry| entry.item.kind == kind && entry.item.state == state)
                    .count() as u32
            };
            let sources = library.project_sources(project.id).map_err(storage_error)?;
            Ok(ProjectRowPayload {
                project: project_payload(project),
                decisions: count(ItemKind::Decision, ItemState::Active),
                open_actions: count(ItemKind::Action, ItemState::Open),
                sources: sources.len() as u32,
            })
        })
        .collect()
}

/// Everything the page of a project shows. A project merged into another one reads as
/// that one.
pub fn project_page(library: &Library, id: Id) -> Result<ProjectPagePayload, String> {
    let project = live_project(library, id)?.ok_or_else(|| "project_not_found".to_owned())?;
    let entries = library
        .items(&ItemFilter {
            project_id: Some(project.id),
            ..ItemFilter::default()
        })
        .map_err(storage_error)?;
    let mut citations = Citations::new(library);
    let mut items = Vec::with_capacity(entries.len());
    for entry in &entries {
        items.push(item_payload(
            library,
            &mut citations,
            &entry.item,
            &entry.evidence,
        )?);
    }

    // The project's sources, and any other source its items quote.
    let mut source_ids = library.project_sources(project.id).map_err(storage_error)?;
    let mut seen: HashSet<Id> = source_ids.iter().copied().collect();
    for entry in &entries {
        for quote in &entry.evidence {
            if let Some(source) = citations.source_of(quote.version_id)
                && seen.insert(source)
            {
                source_ids.push(source);
            }
        }
    }
    let sources = sources_oldest_first(library, &source_ids)?;
    let live: HashSet<&str> = sources.iter().map(|source| source.id.as_str()).collect();
    for item in &mut items {
        item.citations
            .retain(|citation| live.contains(citation.source_id.as_str()));
    }

    // The people of the project: owners of its actions, then anyone its sources mention.
    let mut people: Vec<Person> = Vec::new();
    let add = |person: Person, people: &mut Vec<Person>| {
        if !person.is_me && !people.iter().any(|p| p.id == person.id) {
            people.push(person);
        }
    };
    for entry in &entries {
        if let Some(owner) = entry.item.owner_id
            && let Some(person) = live_person(library, owner)?
        {
            add(person, &mut people);
        }
    }
    let project_sources: HashSet<Id> = source_ids.iter().copied().collect();
    for person in library.people().map_err(storage_error)? {
        let mentioned = library
            .person_evidence(person.id)
            .map_err(storage_error)?
            .iter()
            .any(|quote| {
                citations
                    .source_of(quote.version_id)
                    .is_some_and(|source| project_sources.contains(&source))
            });
        if mentioned {
            add(person, &mut people);
        }
    }

    let mut history = library
        .history(TargetKind::Project, project.id)
        .map_err(storage_error)?
        .len();
    for entry in &entries {
        history += library
            .history(TargetKind::Item, entry.item.id)
            .map_err(storage_error)?
            .len();
    }
    let notes = library
        .curator_notes(TargetKind::Project, project.id)
        .map_err(storage_error)?;

    Ok(ProjectPagePayload {
        project: project_payload(&project),
        sources,
        items,
        people: people.iter().map(person_payload).collect(),
        notes: notes.iter().map(note_payload).collect(),
        history: history as u32,
    })
}

/// The id of the change applied, or `None` when nothing changed.
fn applied_id(outcome: ChangeOutcome) -> Option<String> {
    outcome.applied().map(|change| change.id.to_string())
}

/// Renames a project, or changes its icon or colour. Returns the change to undo, or
/// `None` when the values were already in place.
pub fn update_project(
    library: &mut Library,
    id: Id,
    name: Option<&str>,
    icon: Option<&str>,
    color: Option<&str>,
) -> Result<Option<String>, String> {
    editable_project(library, id)?;
    let mut fields = Fields::new();
    if let Some(name) = name {
        let name = clean_name(name);
        if name.is_empty() {
            return Err("empty_name".to_owned());
        }
        fields.insert("name".into(), name.into());
    }
    if let Some(icon) = icon {
        if !valid_icon(icon) {
            return Err("invalid_icon".to_owned());
        }
        fields.insert("icon".into(), icon.into());
    }
    if let Some(color) = color {
        let color: ProjectColor = color.parse().map_err(|_| "invalid_color".to_owned())?;
        fields.insert("color".into(), color.as_str().into());
    }
    if fields.is_empty() {
        return Ok(None);
    }
    let outcome = library
        .apply_change(NewChange::update(
            Actor::User,
            TargetKind::Project,
            id,
            fields,
        ))
        .map_err(storage_error)?;
    Ok(applied_id(outcome))
}

/// The aliases of `into` with the name and aliases of `merged` added, as the list a
/// change writes.
fn merged_aliases(into: &[String], merged_name: &str, merged: &[String]) -> Value {
    let mut names: Vec<String> = into.to_vec();
    names.push(merged_name.to_owned());
    names.extend(merged.iter().cloned());
    json!(names)
}

/// Merges a project into another one: its items and sources are read as the other's, and
/// its name becomes an alias of the other. Undoing the merge undoes the alias too.
/// Returns the merge, the change to undo.
pub fn merge_project(library: &mut Library, id: Id, into: Id) -> Result<String, String> {
    if id == into {
        return Err("same_project".to_owned());
    }
    let merged = editable_project(library, id)?;
    let target = editable_project(library, into)?;
    let merge = library
        .apply_change(NewChange::merge(Actor::User, TargetKind::Project, id, into))
        .map_err(storage_error)?
        .applied()
        .ok_or_else(|| "nothing_to_merge".to_owned())?;
    let mut aliases = Fields::new();
    aliases.insert(
        "aliases".into(),
        merged_aliases(&target.aliases, &merged.name, &merged.aliases),
    );
    library
        .apply_change(
            NewChange::update(Actor::User, TargetKind::Project, into, aliases)
                .depending_on(merge.id),
        )
        .map_err(storage_error)?;
    Ok(merge.id.to_string())
}

/// Undoes a change and those that depend on it.
pub fn undo(library: &mut Library, change_id: Id) -> Result<(), String> {
    library
        .undo_change(change_id)
        .map(|_| ())
        .map_err(storage_error)
}

/// Projects for the sidebar and the Projects list.
#[tauri::command]
pub fn list_projects(core: State<'_, Core>) -> Result<Vec<ProjectRowPayload>, String> {
    project_rows(&lock(&core.library))
}

/// The page of a project.
#[tauri::command]
pub fn get_project_page(core: State<'_, Core>, id: String) -> Result<ProjectPagePayload, String> {
    project_page(&lock(&core.library), parse_id(&id)?)
}

/// Renames a project or changes its icon or colour; returns the change to undo.
#[tauri::command]
pub fn update_project_details(
    core: State<'_, Core>,
    id: String,
    name: Option<String>,
    icon: Option<String>,
    color: Option<String>,
) -> Result<Option<String>, String> {
    update_project(
        &mut lock(&core.library),
        parse_id(&id)?,
        name.as_deref(),
        icon.as_deref(),
        color.as_deref(),
    )
}

/// Merges a project into another one; returns the change to undo.
#[tauri::command]
pub fn merge_projects(core: State<'_, Core>, id: String, into: String) -> Result<String, String> {
    merge_project(&mut lock(&core.library), parse_id(&id)?, parse_id(&into)?)
}

/// Undoes a change made by the user (from the *Undo* of a notice).
#[tauri::command]
pub fn undo_change(core: State<'_, Core>, change_id: String) -> Result<(), String> {
    undo(&mut lock(&core.library), parse_id(&change_id)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use trama_core::storage::{EvidenceRole, NewEvidence, NewSegment, Role, SourceKind, Version};

    fn is_meeting(library: &Library, id: Id) -> bool {
        library
            .source(id)
            .is_ok_and(|s| s.kind == SourceKind::Meeting)
    }

    fn fields(value: Value) -> Fields {
        match value {
            Value::Object(map) => map,
            _ => panic!("fields are an object"),
        }
    }

    fn create(library: &mut Library, kind: TargetKind, values: Value) -> Id {
        library
            .apply_change(NewChange::create(Actor::User, kind, fields(values)))
            .unwrap()
            .applied()
            .unwrap()
            .target_id
    }

    /// A meeting transcribed into the given lines, one second apart, with its version.
    fn meeting(library: &mut Library, lines: &[&str]) -> (Id, Version) {
        let source = library.create_meeting("en", 1_000).unwrap();
        let segments: Vec<NewSegment> = lines
            .iter()
            .enumerate()
            .map(|(i, text)| NewSegment {
                role: Role::Others,
                start_ms: 60_000 * (i as i64 + 1),
                end_ms: 60_000 * (i as i64 + 1) + 900,
                text: (*text).to_owned(),
            })
            .collect();
        let version = library
            .complete_transcription(source.id, "test", &segments)
            .unwrap();
        (source.id, version)
    }

    fn said(library: &Library, version: &Version, line: usize, role: EvidenceRole) -> NewEvidence {
        let segment = &library.segments(version.id).unwrap()[line];
        NewEvidence {
            role,
            version_id: version.id,
            segment_id: Some(segment.id),
            recording_note_id: None,
            char_start: None,
            char_end: None,
            quote: segment.text.clone(),
        }
    }

    fn assign(library: &mut Library, source: Id, project: Id) {
        library
            .apply_change(NewChange::assign(Actor::User, source, project, None))
            .unwrap();
    }

    #[test]
    fn a_citation_opens_the_meeting_at_the_minute() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut library = Library::open(dir.path()).unwrap();
        let atlas = create(
            &mut library,
            TargetKind::Project,
            json!({"name": "Atlas", "icon": "globe-hemisphere-west", "color": "pc1"}),
        );
        let (kickoff, version) = meeting(&mut library, &["Hello", "We go with OAuth"]);
        assign(&mut library, kickoff, atlas);
        let evidence = said(&library, &version, 1, EvidenceRole::Opened);
        library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Item,
                    fields(json!({"kind": "decision", "text": "OAuth for the SSO",
                                  "project_id": atlas.to_string()})),
                )
                .with_evidence(vec![evidence]),
            )
            .unwrap();

        let page = project_page(&library, atlas).unwrap();
        assert_eq!(page.project.name, "Atlas");
        assert_eq!(page.project.color, Some("pc1"));
        assert_eq!(page.sources.len(), 1);
        assert!(is_meeting(&library, kickoff));
        let decision = &page.items[0];
        assert_eq!(decision.kind, "decision");
        assert_eq!(decision.state, "active");
        assert_eq!(decision.citations.len(), 1);
        assert_eq!(decision.citations[0].source_id, kickoff.to_string());
        assert_eq!(decision.citations[0].at_ms, Some(120_000));
        assert_eq!(decision.citations[0].quote, "We go with OAuth");

        let rows = project_rows(&library).unwrap();
        assert_eq!(rows[0].decisions, 1);
        assert_eq!(rows[0].sources, 1);
        assert_eq!(rows[0].open_actions, 0);
    }

    #[test]
    fn the_people_of_a_project_own_its_actions_or_are_mentioned() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut library = Library::open(dir.path()).unwrap();
        let atlas = create(&mut library, TargetKind::Project, json!({"name": "Atlas"}));
        let (call, version) = meeting(&mut library, &["Giulia sends the keys", "Marco joins"]);
        assign(&mut library, call, atlas);
        let giulia = create(
            &mut library,
            TargetKind::Person,
            json!({"name": "Giulia Rossi", "role": "Acme"}),
        );
        let marco = library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Person,
                    fields(json!({"name": "Marco Bassi"})),
                )
                .with_evidence(vec![said(
                    &library,
                    &version,
                    1,
                    EvidenceRole::Mentioned,
                )]),
            )
            .unwrap()
            .applied()
            .unwrap()
            .target_id;
        create(
            &mut library,
            TargetKind::Person,
            json!({"name": "Unrelated"}),
        );
        library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Item,
                    fields(json!({"kind": "action", "text": "Send the keys",
                                  "project_id": atlas.to_string(),
                                  "owner_id": giulia.to_string()})),
                )
                .with_evidence(vec![said(
                    &library,
                    &version,
                    0,
                    EvidenceRole::Opened,
                )]),
            )
            .unwrap();

        let page = project_page(&library, atlas).unwrap();
        let names: Vec<_> = page.people.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Giulia Rossi", "Marco Bassi"]);
        assert_eq!(page.items[0].owner_id, Some(giulia.to_string()));
        assert_eq!(page.people[1].id, marco.to_string());
        assert_eq!(project_rows(&library).unwrap()[0].open_actions, 1);
    }

    #[test]
    fn renaming_and_restyling_a_project_can_be_undone() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut library = Library::open(dir.path()).unwrap();
        let atlas = create(&mut library, TargetKind::Project, json!({"name": "Atlas"}));

        let change = update_project(&mut library, atlas, Some("  Atlas \n portal "), None, None)
            .unwrap()
            .expect("a change");
        assert_eq!(library.project(atlas).unwrap().name, "Atlas portal");
        undo(&mut library, parse_id(&change).unwrap()).unwrap();
        assert_eq!(library.project(atlas).unwrap().name, "Atlas");

        update_project(
            &mut library,
            atlas,
            None,
            Some("rocket-launch"),
            Some("pc4"),
        )
        .unwrap();
        let project = library.project(atlas).unwrap();
        assert_eq!(project.icon.as_deref(), Some("rocket-launch"));
        assert_eq!(project.color, Some(ProjectColor::Pc4));
        // The same values again change nothing.
        assert_eq!(
            update_project(&mut library, atlas, None, Some("rocket-launch"), None).unwrap(),
            None
        );

        for (name, icon, color, code) in [
            (Some("   "), None, None, "empty_name"),
            (None, Some("Rocket"), None, "invalid_icon"),
            (None, Some("../x"), None, "invalid_icon"),
            (None, None, Some("red"), "invalid_color"),
        ] {
            assert_eq!(
                update_project(&mut library, atlas, name, icon, color).unwrap_err(),
                code
            );
        }
    }

    #[test]
    fn merging_projects_moves_items_and_aliases_and_can_be_undone() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut library = Library::open(dir.path()).unwrap();
        let atlas = create(
            &mut library,
            TargetKind::Project,
            json!({"name": "Atlas", "aliases": ["Portal"]}),
        );
        let sso = create(
            &mut library,
            TargetKind::Project,
            json!({"name": "SSO login", "aliases": ["Login"]}),
        );
        create(
            &mut library,
            TargetKind::Item,
            json!({"kind": "requirement", "text": "Company SSO only", "project_id": sso.to_string()}),
        );

        assert_eq!(
            merge_project(&mut library, atlas, atlas).unwrap_err(),
            "same_project"
        );
        let merge = merge_project(&mut library, sso, atlas).unwrap();
        let page = project_page(&library, atlas).unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.project.aliases, ["Login", "Portal", "SSO login"]);
        // The merged project reads as the other one, and leaves the list.
        assert_eq!(
            project_page(&library, sso).unwrap().project.id,
            atlas.to_string()
        );
        assert_eq!(project_rows(&library).unwrap().len(), 1);
        assert!(update_project(&mut library, sso, Some("Again"), None, None).is_err());

        undo(&mut library, parse_id(&merge).unwrap()).unwrap();
        assert_eq!(project_rows(&library).unwrap().len(), 2);
        assert_eq!(project_page(&library, atlas).unwrap().items.len(), 0);
        assert_eq!(library.project(atlas).unwrap().aliases, ["Portal"]);
        assert_eq!(project_page(&library, sso).unwrap().items.len(), 1);
    }

    #[test]
    fn names_are_kept_on_one_short_line() {
        assert_eq!(clean_name("  Migrazione\n hosting "), "Migrazione hosting");
        assert_eq!(clean_name(&"à".repeat(200)).chars().count(), MAX_NAME_CHARS);
        assert!(valid_icon("globe-hemisphere-west"));
        assert!(!valid_icon("globe--west"));
        assert!(!valid_icon(""));
    }
}
