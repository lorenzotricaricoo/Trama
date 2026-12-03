//! Bridge between the core's knowledge (projects, people, items and their evidence) and
//! the frontend: the reads of the project pages, and the commands of the user's edits
//! (see `docs/architecture/data-model.md`, Phase 2: knowledge). The rules of the edits
//! are the core's (`trama_core::knowledge::edits`).
//!
//! Every edit returns the id of the change it made, so the interface can offer *Undo*.

use std::collections::{HashMap, HashSet};

use serde::Serialize;
use tauri::State;
use trama_core::curator::confidence;
use trama_core::jobs::lock;
use trama_core::knowledge::{
    self,
    edits::{self, EditError},
};
use trama_core::storage::{
    Actor, Change, CuratorNote, Evidence, Id, Item, ItemFilter, ItemKind, ItemState,
    ItemWithEvidence, Library, PageSubject, Person, Project, ProjectColor, TargetKind, Timestamp,
};

use crate::jobs::Core;
use crate::notes::{SourcePayload, source_payload};
use crate::pages::{OverviewPayload, OverviewVersionsPayload, keep_sources, overview_status};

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

/// A card of the Projects list: the project with its counts, of confident items only.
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
    /// Whether the item is confident (`trama_core::curator::confidence`): lists show the
    /// others folded, as less certain.
    pub confident: bool,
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
    /// What the note is about: `project`, `person` or `item`.
    pub target_kind: &'static str,
    pub target_id: String,
    pub text: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// A row of the People list: the person with their counts.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PersonRowPayload {
    #[serde(flatten)]
    pub person: PersonPayload,
    /// Their confident open actions.
    pub open_actions: u32,
    /// Quotes that mention them, in sources not in the trash.
    pub mentions: u32,
}

/// Everything the page of a person shows.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PersonPagePayload {
    pub person: PersonPayload,
    /// Projects of their actions and of the sources that mention them, by name.
    pub projects: Vec<ProjectPayload>,
    /// The actions they own, open and closed, oldest first.
    pub actions: Vec<ItemPayload>,
    /// Quotes that mention them, the most recent source first.
    pub mentions: Vec<CitationPayload>,
    /// The sources of the mentions and of the actions' citations, oldest first.
    pub sources: Vec<SourcePayload>,
    /// Meetings among those sources: the meetings you had with them.
    pub meetings: u32,
    pub notes: Vec<CuratorNotePayload>,
    /// How many changes the person's history holds.
    pub history: u32,
    /// The overview the page writer keeps (#86), absent until it writes one.
    pub overview: Option<OverviewPayload>,
    /// Why there is no overview: see `pages::overview_status`.
    pub overview_status: &'static str,
    /// With no overview to show, the versions the page had: absent when it never had one.
    pub overview_versions: Option<OverviewVersionsPayload>,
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
    /// The overview the page writer keeps (#86), absent until it writes one.
    pub overview: Option<OverviewPayload>,
    /// Why there is no overview: see `pages::overview_status`.
    pub overview_status: &'static str,
    /// With no overview to show, the versions the page had: absent when it never had one.
    pub overview_versions: Option<OverviewVersionsPayload>,
}

pub(crate) fn project_payload(project: &Project) -> ProjectPayload {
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

pub(crate) fn note_payload(note: &CuratorNote) -> CuratorNotePayload {
    CuratorNotePayload {
        id: note.id.to_string(),
        target_kind: note.target_kind.as_str(),
        target_id: note.target_id.to_string(),
        text: note.text.clone(),
        created_at: note.created_at,
        updated_at: note.updated_at,
    }
}

pub(crate) const fn kind_str(kind: ItemKind) -> &'static str {
    match kind {
        ItemKind::Decision => "decision",
        ItemKind::Action => "action",
        ItemKind::Requirement => "requirement",
        ItemKind::OpenQuestion => "openQuestion",
    }
}

pub(crate) fn parse_id(id: &str) -> Result<Id, String> {
    Id::parse_str(id).map_err(|_| "invalid_id".to_owned())
}

pub(crate) fn storage_error(err: impl std::fmt::Display) -> String {
    err.to_string()
}

/// An edit the core refused, as the code the interface translates (see
/// `trama_core::knowledge::edits::EditError`).
pub(crate) fn edit_error(err: EditError) -> String {
    err.to_string()
}

/// The change an edit made, the one *Undo* undoes.
pub(crate) fn change_id(change: Change) -> String {
    change.id.to_string()
}

/// The change an edit made, or `None` when the values were already in place.
pub(crate) fn undo_id(change: Option<Change>) -> Option<String> {
    change.map(change_id)
}

/// The project a merged one now lives in, or `None` if it was removed.
pub(crate) fn live_project(library: &Library, id: Id) -> Result<Option<Project>, String> {
    knowledge::live_project(library, id).map_err(storage_error)
}

/// The person a merged one now is, or `None` if they were removed.
pub(crate) fn live_person(library: &Library, id: Id) -> Result<Option<Person>, String> {
    knowledge::live_person(library, id).map_err(storage_error)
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
        confident: is_confident(library, item)?,
    })
}

/// Whether an item is confident: the core's rule (ADR 0010), the one the lists and the
/// counts read.
pub(crate) fn is_confident(library: &Library, item: &Item) -> Result<bool, String> {
    confidence::item_is_confident(library, item).map_err(storage_error)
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
            let count = |kind: ItemKind, state: ItemState| -> Result<u32, String> {
                let mut n = 0;
                for entry in &items {
                    if entry.item.kind == kind
                        && entry.item.state == state
                        && is_confident(library, &entry.item)?
                    {
                        n += 1;
                    }
                }
                Ok(n)
            };
            let sources = library.project_sources(project.id).map_err(storage_error)?;
            Ok(ProjectRowPayload {
                project: project_payload(project),
                decisions: count(ItemKind::Decision, ItemState::Active)?,
                open_actions: count(ItemKind::Action, ItemState::Open)?,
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
    let (mut overview, mut overview_status) =
        crate::pages::overview(library, &mut citations, PageSubject::Project, project.id)?;
    keep_sources(&mut overview, &mut overview_status, &live);
    let overview_versions = if overview_status == overview_status::EMPTY {
        crate::pages::overview_versions(library, PageSubject::Project, project.id)?
    } else {
        None
    };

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

    let history = library
        .project_history(project.id)
        .map_err(storage_error)?
        .len();
    let notes = page_notes(library, TargetKind::Project, project.id, &entries)?;

    Ok(ProjectPagePayload {
        project: project_payload(&project),
        sources,
        items,
        people: people.iter().map(person_payload).collect(),
        notes: notes.iter().map(note_payload).collect(),
        history: history as u32,
        overview,
        overview_status,
        overview_versions,
    })
}

/// The notes about a page and about its items, oldest first.
fn page_notes(
    library: &Library,
    kind: TargetKind,
    id: Id,
    entries: &[ItemWithEvidence],
) -> Result<Vec<CuratorNote>, String> {
    let mut notes = library.curator_notes(kind, id).map_err(storage_error)?;
    for entry in entries {
        notes.extend(
            library
                .curator_notes(TargetKind::Item, entry.item.id)
                .map_err(storage_error)?,
        );
    }
    notes.sort_by(|a, b| a.created_at.cmp(&b.created_at).then(a.id.cmp(&b.id)));
    Ok(notes)
}

/// The people found in the sources, by name, with their counts. The user comes first,
/// like anyone else, once they have a name (Settings › Profile).
pub fn person_rows(library: &Library) -> Result<Vec<PersonRowPayload>, String> {
    let mut citations = Citations::new(library);
    let mut rows = Vec::new();
    for person in library.people().map_err(storage_error)? {
        if person.is_me && person.name.trim().is_empty() {
            continue;
        }
        let mut open_actions = 0;
        for entry in library
            .items(&ItemFilter {
                owner_id: Some(person.id),
                kind: Some(ItemKind::Action),
                state: Some(ItemState::Open),
                ..ItemFilter::default()
            })
            .map_err(storage_error)?
        {
            if is_confident(library, &entry.item)? {
                open_actions += 1;
            }
        }
        let quoted: Vec<Id> = library
            .person_evidence(person.id)
            .map_err(storage_error)?
            .iter()
            .filter_map(|quote| citations.source_of(quote.version_id))
            .collect();
        // Only the quotes from sources that are not in the trash.
        let live: HashSet<Id> = library
            .source_items(&quoted)
            .map_err(storage_error)?
            .iter()
            .map(|item| item.source.id)
            .collect();
        let mentions = quoted.iter().filter(|id| live.contains(id)).count() as u32;
        rows.push(PersonRowPayload {
            person: person_payload(&person),
            open_actions,
            mentions,
        });
    }
    Ok(rows)
}

/// Everything the page of a person shows. A person merged into another one reads as that
/// one.
pub fn person_page(library: &Library, id: Id) -> Result<PersonPagePayload, String> {
    let person = live_person(library, id)?.ok_or_else(|| "person_not_found".to_owned())?;
    let mut citations = Citations::new(library);

    let entries = library
        .items(&ItemFilter {
            owner_id: Some(person.id),
            kind: Some(ItemKind::Action),
            ..ItemFilter::default()
        })
        .map_err(storage_error)?;
    let mut actions = Vec::with_capacity(entries.len());
    for entry in &entries {
        actions.push(item_payload(
            library,
            &mut citations,
            &entry.item,
            &entry.evidence,
        )?);
    }
    let mut mentions: Vec<CitationPayload> = library
        .person_evidence(person.id)
        .map_err(storage_error)?
        .iter()
        .filter_map(|quote| citations.citation(quote))
        .collect();

    // The sources quoted, read once; citations to sources in the trash are dropped.
    let mut source_ids: Vec<Id> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for citation in mentions
        .iter()
        .chain(actions.iter().flat_map(|action| action.citations.iter()))
    {
        if seen.insert(citation.source_id.clone()) {
            source_ids.push(parse_id(&citation.source_id)?);
        }
    }
    let sources = sources_oldest_first(library, &source_ids)?;
    let order: HashMap<&str, usize> = sources
        .iter()
        .enumerate()
        .map(|(index, source)| (source.id.as_str(), index))
        .collect();
    mentions.retain(|citation| order.contains_key(citation.source_id.as_str()));
    let (mut overview, mut overview_status) =
        crate::pages::overview(library, &mut citations, PageSubject::Person, person.id)?;
    let live: HashSet<&str> = order.keys().copied().collect();
    keep_sources(&mut overview, &mut overview_status, &live);
    let overview_versions = if overview_status == overview_status::EMPTY {
        crate::pages::overview_versions(library, PageSubject::Person, person.id)?
    } else {
        None
    };
    for action in &mut actions {
        action
            .citations
            .retain(|citation| order.contains_key(citation.source_id.as_str()));
    }
    // The most recent source first, and within a meeting in the order said.
    mentions.sort_by(|a, b| {
        order[b.source_id.as_str()]
            .cmp(&order[a.source_id.as_str()])
            .then(a.at_ms.cmp(&b.at_ms))
    });
    let meetings = sources
        .iter()
        .filter(|source| source.kind == "meeting")
        .count() as u32;

    // The projects: those of their actions, then those of the sources that mention them.
    let mut projects: Vec<Project> = Vec::new();
    let mut add = |project: Option<Project>| {
        if let Some(project) = project
            && !projects.iter().any(|p| p.id == project.id)
        {
            projects.push(project);
        }
    };
    for entry in &entries {
        if let Some(project) = entry.item.project_id {
            add(live_project(library, project)?);
        }
    }
    let mentioned: HashSet<&str> = mentions
        .iter()
        .map(|citation| citation.source_id.as_str())
        .collect();
    for source in &sources {
        if !mentioned.contains(source.id.as_str()) {
            continue;
        }
        for assignment in library
            .assignments(parse_id(&source.id)?)
            .map_err(storage_error)?
        {
            add(live_project(library, assignment.project_id)?);
        }
    }
    projects.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then(a.id.cmp(&b.id))
    });

    let history = library
        .person_history(person.id)
        .map_err(storage_error)?
        .len();
    let notes = page_notes(library, TargetKind::Person, person.id, &entries)?;

    Ok(PersonPagePayload {
        person: person_payload(&person),
        projects: projects.iter().map(project_payload).collect(),
        actions,
        mentions,
        sources,
        meetings,
        notes: notes.iter().map(note_payload).collect(),
        history: history as u32,
        overview,
        overview_status,
        overview_versions,
    })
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
    let id = parse_id(&id)?;
    let edit = edits::update_project(
        &mut lock(&core.library),
        id,
        name.as_deref(),
        icon.as_deref(),
        color.as_deref(),
    );
    edit.map(undo_id).map_err(edit_error)
}

/// Merges a project into another one; returns the change to undo.
#[tauri::command]
pub fn merge_projects(core: State<'_, Core>, id: String, into: String) -> Result<String, String> {
    let (id, into) = (parse_id(&id)?, parse_id(&into)?);
    edits::merge_project(&mut lock(&core.library), id, into)
        .map(change_id)
        .map_err(edit_error)
}

/// Undoes a change made by the user (from the *Undo* of a notice).
#[tauri::command]
pub fn undo_change(core: State<'_, Core>, change_id: String) -> Result<(), String> {
    let id = parse_id(&change_id)?;
    lock(&core.library)
        .undo_change(id)
        .map(|_| ())
        .map_err(storage_error)
}

/// People for the People list.
#[tauri::command]
pub fn list_people(core: State<'_, Core>) -> Result<Vec<PersonRowPayload>, String> {
    person_rows(&lock(&core.library))
}

/// The page of a person.
#[tauri::command]
pub fn get_person_page(core: State<'_, Core>, id: String) -> Result<PersonPagePayload, String> {
    person_page(&lock(&core.library), parse_id(&id)?)
}

/// Renames a person or changes their role; returns the change to undo.
#[tauri::command]
pub fn update_person_details(
    core: State<'_, Core>,
    id: String,
    name: Option<String>,
    role: Option<String>,
) -> Result<Option<String>, String> {
    let id = parse_id(&id)?;
    edits::update_person(
        &mut lock(&core.library),
        id,
        name.as_deref(),
        role.as_deref(),
    )
    .map(undo_id)
    .map_err(edit_error)
}

/// Adds another name of a person; returns the change to undo.
#[tauri::command]
pub fn add_person_name(
    core: State<'_, Core>,
    id: String,
    alias: String,
) -> Result<Option<String>, String> {
    let id = parse_id(&id)?;
    edits::add_person_alias(&mut lock(&core.library), id, &alias)
        .map(undo_id)
        .map_err(edit_error)
}

/// Merges a person into another one; returns the change to undo.
#[tauri::command]
pub fn merge_people(core: State<'_, Core>, id: String, into: String) -> Result<String, String> {
    let (id, into) = (parse_id(&id)?, parse_id(&into)?);
    edits::merge_person(&mut lock(&core.library), id, into)
        .map(change_id)
        .map_err(edit_error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use trama_core::storage::{
        EvidenceRole, Fields, NewChange, NewEvidence, NewSegment, Role, SourceKind, Version,
    };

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

    /// A person created by the curator with a quote that mentions them.
    fn mentioned(library: &mut Library, name: &str, quote: NewEvidence) -> Id {
        library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Person,
                    fields(json!({ "name": name })),
                )
                .with_evidence(vec![quote]),
            )
            .unwrap()
            .applied()
            .unwrap()
            .target_id
    }

    /// One more quote that mentions a person.
    fn mention(library: &mut Library, person: Id, quote: NewEvidence) {
        library
            .apply_change(
                NewChange::update(
                    Actor::Curator,
                    TargetKind::Person,
                    person,
                    fields(json!({ "role": "Acme" })),
                )
                .with_evidence(vec![quote]),
            )
            .unwrap();
    }

    #[test]
    fn a_person_mentioned_in_two_projects_shows_both() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut library = Library::open(dir.path()).unwrap();
        let atlas = create(&mut library, TargetKind::Project, json!({"name": "Atlas"}));
        let hosting = create(
            &mut library,
            TargetKind::Project,
            json!({"name": "Hosting move"}),
        );
        let (kickoff, v1) = meeting(&mut library, &["Hi", "Giulia has the keys"]);
        assign(&mut library, kickoff, atlas);
        let (review, v2) = meeting(&mut library, &["Giulia moves the servers"]);
        assign(&mut library, review, hosting);

        let quote = said(&library, &v1, 1, EvidenceRole::Mentioned);
        let giulia = mentioned(&mut library, "Giulia Rossi", quote);
        let quote = said(&library, &v2, 0, EvidenceRole::Mentioned);
        mention(&mut library, giulia, quote);

        let page = person_page(&library, giulia).unwrap();
        let projects: Vec<_> = page.projects.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(projects, ["Atlas", "Hosting move"]);
        assert_eq!(page.mentions.len(), 2);
        // The most recent meeting first, each at its minute.
        assert_eq!(page.mentions[0].source_id, review.to_string());
        assert_eq!(page.mentions[0].at_ms, Some(60_000));
        assert_eq!(page.mentions[1].source_id, kickoff.to_string());
        assert_eq!(page.mentions[1].at_ms, Some(120_000));
        assert_eq!(page.meetings, 2);
        assert_eq!(page.sources.len(), 2);

        let rows = person_rows(&library).unwrap();
        assert_eq!(rows.len(), 1, "the user is not listed without a name");
        assert_eq!(rows[0].person.name, "Giulia Rossi");
        assert_eq!(rows[0].mentions, 2);

        // With a name (Settings › Profile) the user is listed first, like anyone else.
        let me = library.me().unwrap().id;
        edits::update_person(&mut library, me, Some("Sara Conti"), None).unwrap();
        let rows = person_rows(&library).unwrap();
        let names: Vec<_> = rows.iter().map(|r| r.person.name.as_str()).collect();
        assert_eq!(names, ["Sara Conti", "Giulia Rossi"]);
        assert!(rows[0].person.is_me);
    }

    #[test]
    fn the_page_of_a_person_lists_their_actions_with_their_project() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut library = Library::open(dir.path()).unwrap();
        let atlas = create(&mut library, TargetKind::Project, json!({"name": "Atlas"}));
        let (call, version) = meeting(&mut library, &["Marco sends the spec"]);
        assign(&mut library, call, atlas);
        let marco = create(&mut library, TargetKind::Person, json!({"name": "Marco"}));
        library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Item,
                    fields(json!({"kind": "action", "text": "Send the spec",
                                  "project_id": atlas.to_string(),
                                  "owner_id": marco.to_string()})),
                )
                .with_evidence(vec![said(
                    &library,
                    &version,
                    0,
                    EvidenceRole::Opened,
                )]),
            )
            .unwrap();

        let page = person_page(&library, marco).unwrap();
        assert_eq!(page.actions.len(), 1);
        assert_eq!(page.actions[0].project_id, Some(atlas.to_string()));
        assert_eq!(page.actions[0].citations[0].at_ms, Some(60_000));
        assert_eq!(page.projects[0].name, "Atlas");
        assert!(page.mentions.is_empty());
        assert_eq!(page.meetings, 1);
        assert_eq!(person_rows(&library).unwrap()[0].open_actions, 1);
        assert!(person_page(&library, Id::now_v7()).is_err());
    }

    /// ADR 0010: the curator records every item, most of them below the threshold. The
    /// pages mark those, and the counts leave them out.
    #[test]
    fn less_certain_items_are_marked_and_left_out_of_the_counts() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut library = Library::open(dir.path()).unwrap();
        let atlas = create(&mut library, TargetKind::Project, json!({"name": "Atlas"}));
        let (call, version) = meeting(&mut library, &["Marco sends the spec"]);
        assign(&mut library, call, atlas);
        let marco = create(&mut library, TargetKind::Person, json!({"name": "Marco"}));
        let run = library
            .start_curation(version.id, None, "claude-haiku-5-5", "test")
            .unwrap()
            .id;
        let mut item = |kind: &str, text: &str, confidence: f64| {
            let mut values = json!({"kind": kind, "text": text, "project_id": atlas.to_string()});
            if kind == "action" {
                values["owner_id"] = json!(marco.to_string());
            }
            library
                .apply_change(
                    NewChange::create(Actor::Curator, TargetKind::Item, fields(values))
                        .from_curation(run, confidence),
                )
                .unwrap()
                .applied()
                .unwrap()
                .target_id
        };
        let sure = item("action", "Send the spec", 0.9);
        let unsure = item("action", "Maybe call the vendor", 0.5);
        item("decision", "Perhaps move the launch", 0.3);

        let page = project_page(&library, atlas).unwrap();
        let confident = |id: Id| {
            page.items
                .iter()
                .find(|i| i.id == id.to_string())
                .unwrap()
                .confident
        };
        assert!(confident(sure));
        assert!(!confident(unsure));
        let row = &project_rows(&library).unwrap()[0];
        assert_eq!((row.decisions, row.open_actions), (0, 1));

        let person = person_page(&library, marco).unwrap();
        assert_eq!(person.actions.iter().filter(|a| a.confident).count(), 1);
        let marco_row = person_rows(&library)
            .unwrap()
            .into_iter()
            .find(|r| r.person.id == marco.to_string())
            .unwrap();
        assert_eq!(marco_row.open_actions, 1);
    }

    /// The merge rules are the core's (`crates/core/tests/edits.rs`); here, how the pages
    /// and the list read a merged project.
    #[test]
    fn a_merged_project_reads_as_the_one_it_went_into() {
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
        let (kickoff, _) = meeting(&mut library, &["Hello"]);
        assign(&mut library, kickoff, sso);
        create(
            &mut library,
            TargetKind::Item,
            json!({"kind": "requirement", "text": "Company SSO only", "project_id": sso.to_string()}),
        );

        let merge = edits::merge_project(&mut library, sso, atlas).unwrap();
        let page = project_page(&library, sso).unwrap();
        assert_eq!(page.project.id, atlas.to_string());
        assert_eq!(page.project.aliases, ["Login", "Portal", "SSO login"]);
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.sources.len(), 1);
        assert_eq!(page.sources[0].id, kickoff.to_string());
        let rows = project_rows(&library).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].project.id, atlas.to_string());
        assert_eq!(rows[0].sources, 1);

        library.undo_change(merge.id).unwrap();
        assert_eq!(project_rows(&library).unwrap().len(), 2);
        assert_eq!(
            project_page(&library, sso).unwrap().project.id,
            sso.to_string()
        );
    }

    /// The same for a merged person.
    #[test]
    fn a_merged_person_reads_as_the_one_they_went_into() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut library = Library::open(dir.path()).unwrap();
        let (call, version) = meeting(&mut library, &["Giulia agrees", "G. Rossi objects"]);
        let quote = said(&library, &version, 0, EvidenceRole::Mentioned);
        let giulia = mentioned(&mut library, "Giulia Rossi", quote);
        let quote = said(&library, &version, 1, EvidenceRole::Mentioned);
        let short = mentioned(&mut library, "G. Rossi", quote);

        let merge = edits::merge_person(&mut library, short, giulia).unwrap();
        let page = person_page(&library, short).unwrap();
        assert_eq!(page.person.id, giulia.to_string());
        assert_eq!(page.person.aliases, ["G. Rossi"]);
        assert_eq!(page.mentions.len(), 2);
        assert_eq!(page.sources.len(), 1);
        assert_eq!(page.sources[0].id, call.to_string());
        let rows = person_rows(&library).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].person.id, giulia.to_string());
        assert_eq!(rows[0].mentions, 2);

        library.undo_change(merge.id).unwrap();
        assert_eq!(person_rows(&library).unwrap().len(), 2);
        assert_eq!(person_page(&library, giulia).unwrap().mentions.len(), 1);
    }
}
