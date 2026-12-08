//! The read models (#230): what the knowledge screens show, built from the library in a
//! fixed number of statements whatever its size (principle A1). The desktop shell, and
//! later the CLI and the MCP server, serialise them as they are: their fields are the
//! JSON the frontend reads.
//!
//! - [`lists`]: the Projects list and the People list.
//! - [`pages`]: the page of a project or a person, with its cited overview and versions.
//! - [`actions`]: the Actions screen, the actions across projects.
//! - [`history`]: the history drawer of a page.
//! - [`home`]: the knowledge tiles of Home.
//! - [`source`]: what the curator made of one source.
//! - [`search`]: what the command bar finds in the knowledge.
//! - [`trash`]: the sources in the trash, and the counts of the Sources filters.
//! - [`doubts`]: the cards of the Doubts screen.
//!
//! Each view reads its records in bulk ([`crate::storage`]'s `*_by_ids`, `items_evidence`,
//! `mentions`, …) and then builds the payload in memory with a [`Directory`] of every
//! project and person and the [`Citations`] of the quotes it shows.

pub mod actions;
pub mod doubts;
pub mod history;
pub mod home;
pub mod lists;
pub mod pages;
pub mod search;
pub mod source;
pub mod trash;

use std::collections::{HashMap, HashSet};

use serde::Serialize;

use crate::curator::confidence;
use crate::storage::{
    Actor, CuratorNote, Evidence, Id, Item, ItemKind, Library, MAX_MERGE_DEPTH, MeetingStatus,
    Person, Project, ProjectColor, Result, SourceListItem, StorageError, Timestamp,
};

/// The values of the text fields of the views, as unions for the TypeScript bindings of
/// the desktop app (`docs/development/bindings.md`). Each lists what the field it names
/// sends; the field itself stays text.
#[cfg(feature = "specta")]
pub mod unions {
    crate::ts_union! {
        /// One of the six project colours (`docs/design/tokens.css`).
        pub ProjectColor { Pc1 = "pc1", Pc2 = "pc2", Pc3 = "pc3", Pc4 = "pc4", Pc5 = "pc5", Pc6 = "pc6" }
    }
    crate::ts_union! {
        /// What a quote says about its item.
        pub CitationRole { Opened = "opened", Updated = "updated", Closed = "closed", Mentioned = "mentioned" }
    }
    crate::ts_union! {
        /// What an item is, as the views name it ([`super::kind_str`]).
        pub ItemKind {
            Decision = "decision",
            Action = "action",
            Requirement = "requirement",
            OpenQuestion = "openQuestion",
        }
    }
    crate::ts_union! {
        /// Where an item is in its life (its stored state).
        pub ItemState {
            Open = "open",
            Done = "done",
            Dropped = "dropped",
            Active = "active",
            Replaced = "replaced",
            Answered = "answered",
        }
    }
    crate::ts_union! {
        /// Who made a change, closed an action or linked a source.
        pub Actor { Curator = "curator", User = "user" }
    }
    crate::ts_union! {
        /// What a curator note is about.
        pub NoteTarget { Project = "project", Person = "person", Item = "item" }
    }
    crate::ts_union! {
        /// What a source is.
        pub SourceKind { Meeting = "meeting", Note = "note", Document = "document" }
    }
    crate::ts_union! {
        /// Where a meeting is in its life (its stored status).
        pub MeetingStatus { Recording = "recording", Processing = "processing", Ready = "ready", Failed = "failed" }
    }
    crate::ts_union! {
        /// Why a source can't go to the trash now ([`super::trash_blocked`]).
        pub TrashBlock { Recording = "recording", Transcribing = "transcribing" }
    }
    crate::ts_union! {
        /// A section of an overview, as the page writer keys it.
        pub OverviewSectionKey { Goal = "goal", State = "state", Role = "role", Work = "work", Actions = "actions" }
    }
    crate::ts_union! {
        /// Why a page has no overview to show ([`super::pages::overview_status`]).
        pub OverviewStatus { Ready = "ready", NoModel = "no_model", Writing = "writing", Empty = "empty" }
    }
    crate::ts_union! {
        /// What a change did (its stored operation).
        pub Operation {
            Create = "create",
            Update = "update",
            Remove = "remove",
            Merge = "merge",
            Assign = "assign",
            Unassign = "unassign",
            Close = "close",
            Note = "note",
        }
    }
    crate::ts_union! {
        /// What a change is about, as the history names it ([`super::history`]).
        pub HistoryTarget {
            Project = "project",
            Person = "person",
            Item = "item",
            Assignment = "assignment",
            CuratorNote = "curatorNote",
        }
    }
    crate::ts_union! {
        /// Whether the effect of a change is in place.
        pub ChangeState { Applied = "applied", Undone = "undone" }
    }
    crate::ts_union! {
        /// Why the curator made a change when a source changed state ([`super::history`]).
        pub HistoryReason {
            SourceTrashed = "sourceTrashed",
            SourceRestored = "sourceRestored",
            SourcePurged = "sourcePurged",
            SourceEdited = "sourceEdited",
        }
    }
    crate::ts_union! {
        /// A field the history shows, by the drawer's name ([`super::history`]).
        pub HistoryFieldKey {
            Text = "text",
            State = "state",
            Owner = "owner",
            Project = "project",
            DueOn = "dueOn",
            DecidedOn = "decidedOn",
            Name = "name",
            Role = "role",
            Description = "description",
            Icon = "icon",
            Color = "color",
            Aliases = "aliases",
            MergedInto = "mergedInto",
            ReplacedBy = "replacedBy",
            ClosedBy = "closedBy",
        }
    }
    crate::ts_union! {
        /// What a doubt is about ([`super::doubts`]).
        pub DoubtKind {
            NewProject = "newProject",
            Assignment = "assignment",
            SamePerson = "samePerson",
            SameProject = "sameProject",
            Item = "item",
            CloseAction = "closeAction",
            ReplaceDecision = "replaceDecision",
        }
    }
    crate::ts_union! {
        /// Whether a doubt waits for an answer or was skipped.
        pub DoubtState { Open = "open", Skipped = "skipped" }
    }
    crate::ts_union! {
        /// Where the curator stands on a source ([`super::source::curator_state`]).
        pub CuratorState {
            None = "none",
            Queued = "queued",
            Running = "running",
            WaitingModel = "waitingModel",
            Paused = "paused",
            Stale = "stale",
            Done = "done",
            Failed = "failed",
            Cancelled = "cancelled",
        }
    }
    crate::ts_union! {
        /// What matched in a search hit of a project or a person.
        pub HitField { Name = "name", Alias = "alias" }
    }
    crate::ts_union! {
        /// Whether the results of a search have every word typed, or only some of them
        /// because every word found nothing.
        pub SearchMatched { All = "all", Some = "some" }
    }
}

/// Why a view can't be read. The text of each variant is the code the interface
/// translates; a storage error keeps its own text.
#[derive(Debug, thiserror::Error)]
pub enum ViewError {
    /// The project is removed, or unknown to the page that reads it.
    #[error("project_not_found")]
    ProjectNotFound,
    /// The person is removed.
    #[error("person_not_found")]
    PersonNotFound,
    /// The source is unknown or in the trash.
    #[error("source_not_found")]
    SourceNotFound,
    /// The version of a page is unknown.
    #[error("page_version_not_found")]
    PageVersionNotFound,
    /// The overview of a page, or its versions, could not be read: the code `storage`,
    /// the storage error kept for the log.
    #[error("storage")]
    Page(#[source] StorageError),
    #[error(transparent)]
    Storage(#[from] StorageError),
}

/// What a view returns.
pub type ViewResult<T> = std::result::Result<T, ViewError>;

/// Longest preview shown for a source without a title, in characters.
pub const PREVIEW_CHARS: usize = 120;

/// The first line with text, without the Markdown marks that open it (`#`, `>`, `-`, …),
/// shortened to [`PREVIEW_CHARS`]. `None` for an empty text.
pub fn preview(body: &str) -> Option<String> {
    let line = body
        .lines()
        .map(|line| {
            line.trim_start_matches(|c: char| c.is_whitespace() || "#>-*+".contains(c))
                .trim()
        })
        .find(|line| !line.is_empty())?;
    let mut text: String = line.chars().take(PREVIEW_CHARS).collect();
    if line.chars().count() > PREVIEW_CHARS {
        text.push('…');
    }
    Some(text)
}

/// A project as the sidebar and the pages show it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ProjectView {
    pub id: String,
    pub name: String,
    pub description: String,
    /// A Phosphor icon name, for example `globe-hemisphere-west`.
    pub icon: Option<String>,
    /// `pc1` … `pc6`.
    #[cfg_attr(feature = "specta", specta(type = Option<unions::ProjectColor>))]
    pub color: Option<&'static str>,
    pub aliases: Vec<String>,
    pub archived: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl From<&Project> for ProjectView {
    fn from(project: &Project) -> Self {
        Self {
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
}

/// A person, as lists show them.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct PersonView {
    pub id: String,
    /// Empty only for the user before they give a name.
    pub name: String,
    pub role: String,
    pub is_me: bool,
    pub aliases: Vec<String>,
}

impl From<&Person> for PersonView {
    fn from(person: &Person) -> Self {
        Self {
            id: person.id.to_string(),
            name: person.name.clone(),
            role: person.role.clone(),
            is_me: person.is_me,
            aliases: person.aliases.clone(),
        }
    }
}

/// Where a statement was said: a quote, with the moment of a meeting or the passage of a
/// note.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct CitationView {
    pub source_id: String,
    /// `opened`, `updated`, `closed` or `mentioned`.
    #[cfg_attr(feature = "specta", specta(type = unions::CitationRole))]
    pub role: &'static str,
    /// For a meeting: where the quote is, from the start.
    pub at_ms: Option<i64>,
    pub quote: String,
    /// For a note: the stretch quoted, in characters of the version quoted.
    pub char_start: Option<u32>,
    pub char_end: Option<u32>,
    /// For a document with pages (a PDF): the page the stretch starts on, from 1.
    pub page: Option<u32>,
}

/// A decision, an action, a requirement or an open question.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ItemView {
    pub id: String,
    /// `decision`, `action`, `requirement` or `openQuestion`.
    #[cfg_attr(feature = "specta", specta(type = unions::ItemKind))]
    pub kind: &'static str,
    pub text: String,
    #[cfg_attr(feature = "specta", specta(type = unions::ItemState))]
    pub state: &'static str,
    pub project_id: Option<String>,
    /// For an action: who committed to it (merges followed).
    pub owner_id: Option<String>,
    pub due_on: Option<String>,
    pub decided_on: Option<String>,
    /// For a closed action: `curator` or `user`.
    #[cfg_attr(feature = "specta", specta(type = Option<unions::Actor>))]
    pub closed_by: Option<&'static str>,
    pub created_at: Timestamp,
    /// Quotes from sources that are not in the trash, oldest first.
    pub citations: Vec<CitationView>,
    /// Whether the item is confident ([`crate::curator::confidence`]): lists show the
    /// others folded, as less certain.
    pub confident: bool,
}

/// A note the user wrote to the curator.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct CuratorNoteView {
    pub id: String,
    /// What the note is about: `project`, `person` or `item`.
    #[cfg_attr(feature = "specta", specta(type = unions::NoteTarget))]
    pub target_kind: &'static str,
    pub target_id: String,
    pub text: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl From<&CuratorNote> for CuratorNoteView {
    fn from(note: &CuratorNote) -> Self {
        Self {
            id: note.id.to_string(),
            target_kind: note.target_kind.as_str(),
            target_id: note.target_id.to_string(),
            text: note.text.clone(),
            created_at: note.created_at,
            updated_at: note.updated_at,
        }
    }
}

/// A row of the Sources list.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct SourceRow {
    pub id: String,
    /// `meeting`, `note` or `document`.
    #[cfg_attr(feature = "specta", specta(type = unions::SourceKind))]
    pub kind: &'static str,
    /// Empty until a summary or the user gives one.
    pub title: String,
    pub occurred_at: Timestamp,
    pub updated_at: Timestamp,
    /// For a note: the first line of its text, shown while it has no title.
    pub preview: Option<String>,
    /// For a meeting: `recording`, `processing`, `ready` or `failed`.
    #[cfg_attr(feature = "specta", specta(type = Option<unions::MeetingStatus>))]
    pub status: Option<&'static str>,
    /// For a meeting: its length, once known.
    pub duration_ms: Option<i64>,
    /// The projects the source belongs to, by name; only in the Sources list and its
    /// search results.
    #[serde(skip_serializing_if = "Option::is_none")]
    // Left out rather than `null`: TypeScript sees `projectIds?: string[]`.
    #[cfg_attr(feature = "specta", specta(type = Vec<String>))]
    pub project_ids: Option<Vec<String>>,
    /// Why it can't go to the trash now: see [`trash_blocked`].
    #[cfg_attr(feature = "specta", specta(type = Option<unions::TrashBlock>))]
    pub trash_blocked: Option<&'static str>,
}

/// Why a source can't go to the trash now, as the interface names it: `recording` while a
/// meeting records, `transcribing` while it is processed; `None` when it can. The trash
/// itself refuses a meeting being processed only while its transcription is queued or
/// running ([`Library::trash`]); the menus offer it once that is over.
pub fn trash_blocked(status: Option<MeetingStatus>) -> Option<&'static str> {
    match status? {
        MeetingStatus::Recording => Some("recording"),
        MeetingStatus::Processing => Some("transcribing"),
        _ => None,
    }
}

/// Whether a meeting can be transcribed again from its audio: some is still on disk, it
/// was not deleted by the audio retention, and the last failure was not that it was
/// missing ([`crate::transcription::error_code::AUDIO_MISSING`]). A failed transcription
/// job is retried instead; the interface knows the jobs.
pub fn can_retranscribe(error_code: Option<&str>, audio_deleted: bool, has_audio: bool) -> bool {
    error_code != Some(crate::transcription::error_code::AUDIO_MISSING)
        && !audio_deleted
        && has_audio
}

/// The name of a note as lists show it: its title, else its first line of text without
/// the Markdown marks that open it; `None` for a note with neither ("Untitled note").
pub fn note_name(title: &str, body: &str) -> Option<String> {
    let title = title.trim();
    if !title.is_empty() {
        return Some(title.to_owned());
    }
    body.split('\n')
        .map(|line| {
            line.trim_start_matches(|c: char| c.is_whitespace() || "#>*+-".contains(c))
                .trim()
        })
        .find(|line| !line.is_empty())
        .map(str::to_owned)
}

impl From<&SourceListItem> for SourceRow {
    fn from(item: &SourceListItem) -> Self {
        let source = &item.source;
        Self {
            id: source.id.to_string(),
            kind: source.kind.as_str(),
            title: source.title.clone(),
            occurred_at: source.occurred_at,
            updated_at: source.updated_at,
            preview: item.text_start.as_deref().and_then(preview),
            status: item.meeting.map(|meeting| meeting.status.as_str()),
            duration_ms: item.meeting.and_then(|meeting| meeting.duration_ms),
            project_ids: None,
            trash_blocked: trash_blocked(item.meeting.map(|meeting| meeting.status)),
        }
    }
}

/// The name of an item's kind in the payloads.
pub const fn kind_str(kind: ItemKind) -> &'static str {
    match kind {
        ItemKind::Decision => "decision",
        ItemKind::Action => "action",
        ItemKind::Requirement => "requirement",
        ItemKind::OpenQuestion => "openQuestion",
    }
}

/// Every project and every person, whatever their state, read in four statements: where
/// a merged one lives now, and the names of those a history mentions.
pub struct Directory {
    projects: HashMap<Id, Project>,
    people: HashMap<Id, Person>,
}

impl Directory {
    pub fn read(library: &Library) -> Result<Self> {
        Ok(Self {
            projects: library
                .all_projects()?
                .into_iter()
                .map(|project| (project.id, project))
                .collect(),
            people: library
                .all_people()?
                .into_iter()
                .map(|person| (person.id, person))
                .collect(),
        })
    }

    /// A directory with only these projects and people (and the ones they were merged
    /// into): the records a view will look up. The result is the same as [`Directory::read`]
    /// on those records, and a view that only resolves ids in `projects`/`people` reads
    /// the same payload from either.
    pub fn read_for(library: &Library, projects: &[Id], people: &[Id]) -> Result<Self> {
        Ok(Self {
            projects: library
                .projects_by_ids(projects)?
                .into_iter()
                .map(|project| (project.id, project))
                .collect(),
            people: library
                .people_by_ids(people)?
                .into_iter()
                .map(|person| (person.id, person))
                .collect(),
        })
    }

    /// A project, whatever its state.
    pub fn project(&self, id: Id) -> Option<&Project> {
        self.projects.get(&id)
    }

    /// A person, whatever their state.
    pub fn person(&self, id: Id) -> Option<&Person> {
        self.people.get(&id)
    }

    /// The project a merged one now lives in, as [`super::live_project`]: `None` when it,
    /// or the one it went into, was removed, or when it is unknown.
    pub fn live_project(&self, id: Id) -> Option<&Project> {
        live(&self.projects, id, |p| {
            (p.removed_at.is_some(), p.merged_into_id)
        })
    }

    /// The person a merged one now is, as [`super::live_person`].
    pub fn live_person(&self, id: Id) -> Option<&Person> {
        live(&self.people, id, |p| {
            (p.removed_at.is_some(), p.merged_into_id)
        })
    }

    /// The project at the end of the merges of `id`, removed or not: a project is in the
    /// family of the one its merges end in, as the storage's `merged_family` reads it.
    pub fn project_root(&self, id: Id) -> Id {
        root(&self.projects, id, |p| p.merged_into_id)
    }

    /// The person at the end of the merges of `id`.
    pub fn person_root(&self, id: Id) -> Id {
        root(&self.people, id, |p| p.merged_into_id)
    }
}

fn live<T>(
    records: &HashMap<Id, T>,
    id: Id,
    state: impl Fn(&T) -> (bool, Option<Id>),
) -> Option<&T> {
    let mut record = records.get(&id)?;
    for _ in 0..MAX_MERGE_DEPTH {
        match state(record) {
            (true, _) => return None,
            (false, Some(into)) => record = records.get(&into)?,
            (false, None) => return Some(record),
        }
    }
    None
}

fn root<T>(records: &HashMap<Id, T>, mut id: Id, merged_into: impl Fn(&T) -> Option<Id>) -> Id {
    for _ in 0..MAX_MERGE_DEPTH {
        match records.get(&id).and_then(&merged_into) {
            Some(into) => id = into,
            None => return id,
        }
    }
    id
}

/// Turns quotes into citations: the source of each quote, the moment of a meeting's
/// segment or recording note. [`Citations::read`] reads what a set of quotes needs in
/// three statements; a quote not read first has no citation.
#[derive(Debug, Default)]
pub struct Citations {
    /// Version → its source.
    sources: HashMap<Id, Id>,
    /// Segment → its version and start.
    segments: HashMap<i64, (Id, i64)>,
    /// Recording note → its meeting and moment.
    notes: HashMap<Id, (Id, i64)>,
    /// Version of a document with pages → where each page starts.
    pages: HashMap<Id, Vec<usize>>,
}

impl Citations {
    pub fn new() -> Self {
        Self::default()
    }

    /// Reads the sources and the moments these quotes need, but those already read.
    pub fn read<'e>(
        &mut self,
        library: &Library,
        quotes: impl IntoIterator<Item = &'e Evidence>,
    ) -> Result<()> {
        let mut versions = HashSet::new();
        let mut segments = HashSet::new();
        let mut notes = HashSet::new();
        for quote in quotes {
            if !self.sources.contains_key(&quote.version_id) {
                versions.insert(quote.version_id);
            }
            if let Some(segment) = quote.segment_id
                && !self.segments.contains_key(&segment)
            {
                segments.insert(segment);
            }
            if let Some(note) = quote.recording_note_id
                && !self.notes.contains_key(&note)
            {
                notes.insert(note);
            }
        }
        self.read_versions(library, versions)?;
        let segments: Vec<i64> = segments.into_iter().collect();
        self.segments.extend(library.segment_starts(&segments)?);
        let notes: Vec<Id> = notes.into_iter().collect();
        self.notes.extend(library.recording_note_moments(&notes)?);
        Ok(())
    }

    /// Reads the sources of these versions, and their pages, but those already read.
    pub fn read_versions(
        &mut self,
        library: &Library,
        versions: impl IntoIterator<Item = Id>,
    ) -> Result<()> {
        let missing: Vec<Id> = versions
            .into_iter()
            .filter(|version| !self.sources.contains_key(version))
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        self.sources.extend(library.version_sources(&missing)?);
        self.pages.extend(library.version_pages(&missing)?);
        Ok(())
    }

    /// The source a version belongs to.
    pub fn source_of(&self, version_id: Id) -> Option<Id> {
        self.sources.get(&version_id).copied()
    }

    /// A quote as a citation, or `None` when its version is gone.
    pub fn citation(&self, evidence: &Evidence) -> Option<CitationView> {
        let source_id = self.source_of(evidence.version_id)?;
        let at_ms = if let Some(segment) = evidence.segment_id {
            self.segments
                .get(&segment)
                .filter(|(version, _)| *version == evidence.version_id)
                .map(|(_, start)| *start)
        } else if let Some(note) = evidence.recording_note_id {
            self.notes
                .get(&note)
                .filter(|(meeting, _)| *meeting == source_id)
                .map(|(_, at)| *at)
        } else {
            None
        };
        Some(CitationView {
            source_id: source_id.to_string(),
            role: evidence.role.as_str(),
            at_ms,
            quote: evidence.quote.clone(),
            char_start: evidence.char_start,
            char_end: evidence.char_end,
            page: evidence.char_start.and_then(|start| {
                let starts = self.pages.get(&evidence.version_id)?;
                crate::storage::page_at(starts, start)
            }),
        })
    }
}

/// Which of these items are confident ([`confidence::is_confident`]), read in two
/// statements.
pub fn confident_items<'i>(
    library: &Library,
    items: impl IntoIterator<Item = &'i Item>,
) -> Result<HashSet<Id>> {
    let items: Vec<&Item> = items.into_iter().collect();
    let ids: Vec<Id> = items.iter().map(|item| item.id).collect();
    let origins = library.item_origins(&ids)?;
    Ok(items
        .into_iter()
        .filter(|item| {
            origins
                .get(&item.id)
                .is_none_or(|origin| confidence::is_confident(origin, item.kind))
        })
        .map(|item| item.id)
        .collect())
}

/// An item as the pages show it, with the citations of `evidence` (read first) and the
/// owner and project it has now (merges followed).
pub fn item_view(
    directory: &Directory,
    citations: &Citations,
    confident: &HashSet<Id>,
    item: &Item,
    evidence: &[Evidence],
) -> ItemView {
    ItemView {
        id: item.id.to_string(),
        kind: kind_str(item.kind),
        text: item.text.clone(),
        state: item.state.as_str(),
        project_id: item
            .project_id
            .and_then(|id| directory.live_project(id))
            .map(|project| project.id.to_string()),
        owner_id: item
            .owner_id
            .and_then(|id| directory.live_person(id))
            .map(|person| person.id.to_string()),
        due_on: item.due_on.clone(),
        decided_on: item.decided_on.clone(),
        closed_by: item.closed_by.map(Actor::as_str),
        created_at: item.created_at,
        citations: evidence
            .iter()
            .filter_map(|quote| citations.citation(quote))
            .collect(),
        confident: confident.contains(&item.id),
    }
}

/// Adds `record` to `list` unless a record with its id is there.
fn push_once<'a, T>(list: &mut Vec<&'a T>, record: &'a T, id: impl Fn(&T) -> Id) {
    if !list.iter().any(|known| id(known) == id(record)) {
        list.push(record);
    }
}

/// The sources among `ids` that are not in the trash, oldest first, as list rows: one
/// statement.
pub fn sources_oldest_first(library: &Library, ids: &[Id]) -> Result<Vec<SourceRow>> {
    let mut rows: Vec<SourceRow> = library
        .source_items(ids)?
        .iter()
        .map(SourceRow::from)
        .collect();
    rows.sort_by(|a, b| a.occurred_at.cmp(&b.occurred_at).then(a.id.cmp(&b.id)));
    Ok(rows)
}

#[cfg(test)]
mod tests;
