//! The page of a project or of a person, with the cited overview the page writer keeps
//! and its past versions (ADR 0009, "Pages").
//!
//! A statement cites items and quotes; a page shows them as citations it can open, each
//! item as the quotes it has (a meeting at the minute, a note at the passage).

use std::collections::{HashMap, HashSet};

use serde::Serialize;

use super::{
    CitationView, Citations, CuratorNoteView, Directory, ItemView, PersonView, ProjectView,
    SourceRow, ViewError, ViewResult, confident_items, item_view, push_once, sources_oldest_first,
};
use crate::curator::pages::{PERSON_SECTIONS, PROJECT_SECTIONS, parse_body};
use crate::knowledge::{live_person, live_project};
use crate::storage::{
    CuratorNote, Id, Item, ItemFilter, ItemKind, ItemState, ItemWithEvidence, Library, ModelTask,
    Page, PageCitation, PageSubject, PageVersion, Person, Project, Result, TargetKind, Timestamp,
    compare_names,
};

/// A statement of an overview with what backs it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct OverviewSentenceView {
    pub text: String,
    pub citations: Vec<CitationView>,
}

/// A section of an overview: `goal`, `state`, `role`, `work` or `actions`.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct OverviewSectionView {
    #[cfg_attr(feature = "specta", specta(type = super::unions::OverviewSectionKey))]
    pub key: String,
    pub sentences: Vec<OverviewSentenceView>,
}

/// A version of a page, as the overview slot shows it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct OverviewView {
    pub page_id: String,
    pub version_id: String,
    pub number: u32,
    /// How many versions the page has.
    pub versions: u32,
    pub written_at: Timestamp,
    pub language: String,
    pub model: String,
    /// Something changed since: a newer version is on its way.
    pub stale: bool,
    pub sections: Vec<OverviewSectionView>,
    /// Every statement, in reading order.
    pub sentences: Vec<OverviewSentenceView>,
}

/// The versions of a page that shows no overview: a page whose sources are gone keeps its
/// earlier versions, and this is how the frontend reaches them.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct OverviewVersionsView {
    pub page_id: String,
    /// The newest version, the one that has nothing left to say.
    pub version_id: String,
    /// How many versions the page has.
    pub versions: u32,
}

/// Why a page has no overview to show.
pub mod overview_status {
    /// A version exists.
    pub const READY: &str = "ready";
    /// No model is chosen for the `page_writing` task.
    pub const NO_MODEL: &str = "no_model";
    /// The page is stale and will be written soon.
    pub const WRITING: &str = "writing";
    /// Nothing to write yet: no item has a citation to give.
    pub const EMPTY: &str = "empty";
}

/// A row of the version list.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct PageVersionRow {
    pub id: String,
    pub number: u32,
    pub written_at: Timestamp,
    pub model: String,
    pub language: String,
    /// How many statements it has.
    pub sentences: u32,
}

/// A past version with the sources it cites, oldest first.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct PageVersionView {
    pub overview: OverviewView,
    pub sources: Vec<SourceRow>,
}

/// Everything the page of a person shows.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct PersonPage {
    pub person: PersonView,
    /// Projects of their actions and of the sources that mention them, by name.
    pub projects: Vec<ProjectView>,
    /// The actions they own, open and closed, oldest first.
    pub actions: Vec<ItemView>,
    /// How many of `actions` are open and less certain (#336): the header shows it beside
    /// the open actions it counts, when above zero.
    pub less_certain_open_actions: u32,
    /// How many of `actions` are less certain and closed (done or dropped): the tile of
    /// their actions counts these and the open ones, as its fold row does.
    pub less_certain_closed_actions: u32,
    /// Quotes that mention them, the most recent source first.
    pub mentions: Vec<CitationView>,
    /// The sources of the mentions and of the actions' citations, oldest first.
    pub sources: Vec<SourceRow>,
    /// Meetings among those sources: the meetings you had with them.
    pub meetings: u32,
    pub notes: Vec<CuratorNoteView>,
    /// How many changes the person's history holds.
    pub history: u32,
    /// The overview the page writer keeps (#86), absent until it writes one.
    pub overview: Option<OverviewView>,
    /// Why there is no overview: see [`overview_status`].
    #[cfg_attr(feature = "specta", specta(type = super::unions::OverviewStatus))]
    pub overview_status: &'static str,
    /// With no overview to show, the versions the page had: absent when it never had one.
    pub overview_versions: Option<OverviewVersionsView>,
}

/// Everything the project page shows.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ProjectPage {
    pub project: ProjectView,
    /// The project's sources and those its items quote, oldest first: a citation shows
    /// its source's position in this list.
    pub sources: Vec<SourceRow>,
    /// Items in force and closed ones, oldest first.
    pub items: Vec<ItemView>,
    /// The people who own its actions or are mentioned in its sources; not the user.
    pub people: Vec<PersonView>,
    pub notes: Vec<CuratorNoteView>,
    /// How many changes the page's history holds (the project and its items).
    pub history: u32,
    /// The overview the page writer keeps (#86), absent until it writes one.
    pub overview: Option<OverviewView>,
    /// Why there is no overview: see [`overview_status`].
    #[cfg_attr(feature = "specta", specta(type = super::unions::OverviewStatus))]
    pub overview_status: &'static str,
    /// With no overview to show, the versions the page had: absent when it never had one.
    pub overview_versions: Option<OverviewVersionsView>,
    /// The items in force in each list of the page (see [`in_force`]), as ids of `items`:
    /// what the page shows and what the brief for an assistant says.
    pub lists: ProjectLists,
    /// The counts the tiles of the page show: those of the confident items in force.
    pub counts: ProjectCounts,
}

/// The items of a list in force, the confident ones apart from the less certain ones
/// folded under them (ADR 0010), oldest first.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ConfidenceSplit {
    pub sure: Vec<String>,
    pub unsure: Vec<String>,
}

/// The lists of a project page.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ProjectLists {
    pub decisions: ConfidenceSplit,
    pub requirements: ConfidenceSplit,
    pub actions: ConfidenceSplit,
    pub questions: ConfidenceSplit,
}

/// The counts of a project page's tiles: confident items in force, and beside them the
/// less certain ones.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ProjectCounts {
    pub decisions: u32,
    pub requirements: u32,
    /// Actions still open, then those done or dropped.
    pub open_actions: u32,
    pub closed_actions: u32,
    pub questions: u32,
    /// The less certain items in force of each list (#336), counted with the same rules:
    /// the tiles show them beside the others when they are above zero.
    pub less_certain_decisions: u32,
    pub less_certain_requirements: u32,
    /// Open ones, as `open_actions`, and done or dropped ones, as `closed_actions`: the
    /// tile of the actions counts both, as its fold row does.
    pub less_certain_open_actions: u32,
    pub less_certain_closed_actions: u32,
    pub less_certain_questions: u32,
}

/// Whether an item is in force in its list: a decision not replaced, a requirement not
/// dropped, an open question not answered; every action, open or closed.
pub fn in_force(kind: ItemKind, state: ItemState) -> bool {
    match kind {
        ItemKind::Decision | ItemKind::Requirement => state == ItemState::Active,
        ItemKind::OpenQuestion => state == ItemState::Open,
        ItemKind::Action => true,
    }
}

/// The lists and the counts of a project page, from its items (oldest first).
fn project_lists(items: &[(&Item, bool)]) -> (ProjectLists, ProjectCounts) {
    let mut lists = ProjectLists::default();
    let mut counts = ProjectCounts::default();
    for (item, confident) in items {
        if !in_force(item.kind, item.state) {
            continue;
        }
        let split = match item.kind {
            ItemKind::Decision => &mut lists.decisions,
            ItemKind::Requirement => &mut lists.requirements,
            ItemKind::Action => &mut lists.actions,
            ItemKind::OpenQuestion => &mut lists.questions,
        };
        let id = item.id.to_string();
        if !confident {
            split.unsure.push(id);
            let count = match (item.kind, item.state) {
                (ItemKind::Decision, _) => &mut counts.less_certain_decisions,
                (ItemKind::Requirement, _) => &mut counts.less_certain_requirements,
                (ItemKind::Action, ItemState::Open) => &mut counts.less_certain_open_actions,
                (ItemKind::Action, _) => &mut counts.less_certain_closed_actions,
                (ItemKind::OpenQuestion, _) => &mut counts.less_certain_questions,
            };
            *count += 1;
            continue;
        }
        split.sure.push(id);
        let count = match (item.kind, item.state) {
            (ItemKind::Decision, _) => &mut counts.decisions,
            (ItemKind::Requirement, _) => &mut counts.requirements,
            (ItemKind::Action, ItemState::Open) => &mut counts.open_actions,
            (ItemKind::Action, _) => &mut counts.closed_actions,
            (ItemKind::OpenQuestion, _) => &mut counts.questions,
        };
        *count += 1;
    }
    (lists, counts)
}

/// The citations of every statement of `body`: the quotes of the items it cites and the
/// quotes it cites, read in four statements.
struct Cited {
    items: HashMap<Id, Vec<crate::storage::Evidence>>,
    quotes: HashMap<Id, crate::storage::Evidence>,
}

impl Cited {
    fn read(
        library: &Library,
        citations: &mut Citations,
        cited: impl IntoIterator<Item = PageCitation>,
    ) -> Result<Self> {
        let (mut items, mut quotes) = (Vec::new(), Vec::new());
        for citation in cited {
            match citation {
                PageCitation::Item(id) => items.push(id),
                PageCitation::Evidence(id) => quotes.push(id),
            }
        }
        // An item that is gone cites nothing.
        let known: HashSet<Id> = library
            .items_by_ids(&items)?
            .iter()
            .map(|item| item.id)
            .collect();
        let mut evidence = library.items_evidence(&items)?;
        let items = known
            .into_iter()
            .map(|id| (id, evidence.remove(&id).unwrap_or_default()))
            .collect::<HashMap<_, _>>();
        let quotes = library.visible_quotes(&quotes)?;
        citations.read(library, items.values().flatten().chain(quotes.values()))?;
        Ok(Self { items, quotes })
    }

    /// The citations a statement points to: the quotes of an item, or one quote.
    fn of(&self, citations: &Citations, cited: &[PageCitation]) -> Vec<CitationView> {
        let mut out = Vec::new();
        for citation in cited {
            match *citation {
                PageCitation::Item(id) => {
                    if let Some(quotes) = self.items.get(&id) {
                        out.extend(quotes.iter().filter_map(|q| citations.citation(q)));
                    }
                }
                PageCitation::Evidence(id) => {
                    if let Some(quote) = self.quotes.get(&id) {
                        out.extend(citations.citation(quote));
                    }
                }
            }
        }
        out
    }
}

/// A version as the frontend shows it, its sections in the page's order.
fn version_view(
    library: &Library,
    citations: &mut Citations,
    page: &Page,
    version: &PageVersion,
    versions: u32,
) -> Result<OverviewView> {
    let order = match page.subject_kind {
        PageSubject::Project => PROJECT_SECTIONS,
        PageSubject::Person => PERSON_SECTIONS,
    };
    let mut body = parse_body(&version.body);
    body.sort_by_key(|s| {
        order
            .iter()
            .position(|k| *k == s.key)
            .unwrap_or(order.len())
    });
    let cited = Cited::read(
        library,
        citations,
        body.iter()
            .flat_map(|s| s.sentences.iter())
            .flat_map(|s| s.citations.iter().copied()),
    )?;
    let mut sections = Vec::new();
    for section in body {
        let mut sentences = Vec::new();
        for sentence in section.sentences {
            let shown = cited.of(citations, &sentence.citations);
            // A statement whose every source went to the trash is not shown.
            if !shown.is_empty() {
                sentences.push(OverviewSentenceView {
                    text: sentence.text,
                    citations: shown,
                });
            }
        }
        if !sentences.is_empty() {
            sections.push(OverviewSectionView {
                key: section.key,
                sentences,
            });
        }
    }
    Ok(OverviewView {
        page_id: page.id.to_string(),
        version_id: version.id.to_string(),
        number: version.number,
        versions,
        written_at: version.created_at,
        language: version.language.clone(),
        model: version.model.clone(),
        stale: page.stale_since.is_some(),
        sentences: sections.iter().flat_map(|s| s.sentences.clone()).collect(),
        sections,
    })
}

/// The current overview of a subject and its status (see [`overview_status`]).
pub fn overview(
    library: &Library,
    citations: &mut Citations,
    kind: PageSubject,
    subject_id: Id,
) -> Result<(Option<OverviewView>, &'static str)> {
    let page = library.page_for(kind, subject_id)?;
    if let Some(page) = &page {
        let versions = library.page_versions(page.id)?;
        if let Some(latest) = versions.first() {
            let view = version_view(library, citations, page, latest, versions.len() as u32)?;
            if !view.sentences.is_empty() {
                return Ok((Some(view), overview_status::READY));
            }
        }
    }
    let writer = library.task_model(ModelTask::PageWriting)?;
    let status = if writer.is_none() {
        overview_status::NO_MODEL
    } else if page.is_some_and(|p| p.stale_since.is_some()) {
        overview_status::WRITING
    } else {
        overview_status::EMPTY
    };
    Ok((None, status))
}

/// The versions of a page with no overview to show, `None` when it never had one.
pub fn overview_versions(
    library: &Library,
    kind: PageSubject,
    subject_id: Id,
) -> Result<Option<OverviewVersionsView>> {
    let Some(page) = library.page_for(kind, subject_id)? else {
        return Ok(None);
    };
    let versions = library.page_versions(page.id)?;
    Ok(versions.first().map(|latest| OverviewVersionsView {
        page_id: page.id.to_string(),
        version_id: latest.id.to_string(),
        versions: versions.len() as u32,
    }))
}

/// Keeps the citations to the page's sources (those not in the trash), and the statements
/// that still have one.
pub fn keep_sources(
    overview: &mut Option<OverviewView>,
    status: &mut &'static str,
    live: &HashSet<&str>,
) {
    let Some(view) = overview else {
        return;
    };
    for section in &mut view.sections {
        for sentence in &mut section.sentences {
            sentence
                .citations
                .retain(|c| live.contains(c.source_id.as_str()));
        }
        section.sentences.retain(|s| !s.citations.is_empty());
    }
    view.sections.retain(|s| !s.sentences.is_empty());
    view.sentences = view
        .sections
        .iter()
        .flat_map(|s| s.sentences.clone())
        .collect();
    if view.sentences.is_empty() {
        *overview = None;
        // Nothing is left to cite until the page is written again.
        *status = overview_status::EMPTY;
    }
}

/// The overview of a page kept to `live` sources, its status, and its versions when it
/// shows none. A read that fails is [`ViewError::Page`], as for the page's versions.
fn page_overview(
    library: &Library,
    citations: &mut Citations,
    kind: PageSubject,
    id: Id,
    live: &HashSet<&str>,
) -> ViewResult<(
    Option<OverviewView>,
    &'static str,
    Option<OverviewVersionsView>,
)> {
    let (mut overview, mut status) =
        overview(library, citations, kind, id).map_err(ViewError::Page)?;
    keep_sources(&mut overview, &mut status, live);
    let versions = if status == overview_status::EMPTY {
        overview_versions(library, kind, id).map_err(ViewError::Page)?
    } else {
        None
    };
    Ok((overview, status, versions))
}

/// The versions of a page, the newest first.
pub fn page_versions(library: &Library, page_id: Id) -> Result<Vec<PageVersionRow>> {
    Ok(library
        .page_versions(page_id)?
        .into_iter()
        .map(|version| PageVersionRow {
            id: version.id.to_string(),
            number: version.number,
            written_at: version.created_at,
            sentences: parse_body(&version.body)
                .iter()
                .map(|s| s.sentences.len() as u32)
                .sum(),
            model: version.model,
            language: version.language,
        })
        .collect())
}

/// One version of a page, with the sources it cites; an unknown version is
/// [`ViewError::PageVersionNotFound`].
pub fn page_version(library: &Library, version_id: Id) -> ViewResult<PageVersionView> {
    let version = library
        .page_version(version_id)
        .map_err(|_| ViewError::PageVersionNotFound)?;
    let page = library.page(version.page_id)?;
    let versions = library.page_versions(page.id)?.len() as u32;
    let mut citations = Citations::new();
    let overview = version_view(library, &mut citations, &page, &version, versions)?;
    let mut seen = HashSet::new();
    let mut ids = Vec::new();
    for citation in overview.sentences.iter().flat_map(|s| &s.citations) {
        if seen.insert(citation.source_id.clone())
            && let Ok(id) = Id::parse_str(&citation.source_id)
        {
            ids.push(id);
        }
    }
    let sources = sources_oldest_first(library, &ids)?;
    let live: HashSet<&str> = sources.iter().map(|s| s.id.as_str()).collect();
    let mut shown = Some(overview.clone());
    let mut status = overview_status::READY;
    keep_sources(&mut shown, &mut status, &live);
    let overview = shown.unwrap_or_else(|| {
        // Every source it cited is in the trash: an empty version.
        let mut empty = overview;
        empty.sections.clear();
        empty.sentences.clear();
        empty
    });
    Ok(PageVersionView { overview, sources })
}

/// The notes about a page and about its items, oldest first: two statements.
fn page_notes(
    library: &Library,
    kind: TargetKind,
    id: Id,
    entries: &[ItemWithEvidence],
) -> Result<Vec<CuratorNote>> {
    let mut notes = library.curator_notes(kind, id)?;
    let items: Vec<Id> = entries.iter().map(|entry| entry.item.id).collect();
    notes.extend(library.curator_notes_about(TargetKind::Item, &items)?);
    notes.sort_by(|a, b| a.created_at.cmp(&b.created_at).then(a.id.cmp(&b.id)));
    Ok(notes)
}

/// Everything the page of a project shows. A project merged into another one reads as
/// that one; a removed one is [`ViewError::ProjectNotFound`].
pub fn project_page(library: &Library, id: Id) -> ViewResult<ProjectPage> {
    let project = live_project(library, id)?.ok_or(ViewError::ProjectNotFound)?;
    let entries = library.items(&ItemFilter {
        project_id: Some(project.id),
        ..ItemFilter::default()
    })?;
    let mentions = library.mentions()?;
    // The records this page resolves: the project, its items' projects and owners, and
    // every person its sources mention (`Directory::read_for` adds those they merged into).
    let mut project_ids: HashSet<Id> = HashSet::from([project.id]);
    let mut person_ids: HashSet<Id> = HashSet::new();
    for entry in &entries {
        if let Some(project_id) = entry.item.project_id {
            project_ids.insert(project_id);
        }
        if let Some(owner) = entry.item.owner_id {
            person_ids.insert(owner);
        }
    }
    for quote in &mentions {
        if let Some(person) = quote.person_id {
            person_ids.insert(person);
        }
    }
    let directory = Directory::read_for(
        library,
        &project_ids.into_iter().collect::<Vec<_>>(),
        &person_ids.into_iter().collect::<Vec<_>>(),
    )?;
    let mut citations = Citations::new();
    citations.read(
        library,
        entries
            .iter()
            .flat_map(|entry| entry.evidence.iter())
            .chain(mentions.iter()),
    )?;
    let confident = confident_items(library, entries.iter().map(|entry| &entry.item))?;
    let mut items: Vec<ItemView> = entries
        .iter()
        .map(|entry| {
            item_view(
                &directory,
                &citations,
                &confident,
                &entry.item,
                &entry.evidence,
            )
        })
        .collect();

    // The project's sources, and any other source its items quote.
    let mut source_ids = library.project_sources(project.id)?;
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
    let (overview, overview_status, overview_versions) = page_overview(
        library,
        &mut citations,
        PageSubject::Project,
        project.id,
        &live,
    )?;

    // The people of the project: owners of its actions, then anyone its sources mention,
    // in the order of the People list.
    let mut people: Vec<&Person> = Vec::new();
    for entry in &entries {
        if let Some(owner) = entry.item.owner_id
            && let Some(person) = directory.live_person(owner)
            && !person.is_me
        {
            push_once(&mut people, person, |p| p.id);
        }
    }
    let project_sources: HashSet<Id> = source_ids.iter().copied().collect();
    let mentioned: HashSet<Id> = mentions
        .iter()
        .filter(|quote| {
            citations
                .source_of(quote.version_id)
                .is_some_and(|source| project_sources.contains(&source))
        })
        .filter_map(|quote| quote.person_id)
        .map(|person| directory.person_root(person))
        .collect();
    let listed = library.people()?;
    for person in &listed {
        if mentioned.contains(&person.id) && !person.is_me {
            push_once(&mut people, person, |p| p.id);
        }
    }

    let history = library.project_history(project.id)?.len();
    let notes = page_notes(library, TargetKind::Project, project.id, &entries)?;
    let (lists, counts) = project_lists(
        &entries
            .iter()
            .map(|entry| (&entry.item, confident.contains(&entry.item.id)))
            .collect::<Vec<_>>(),
    );

    Ok(ProjectPage {
        project: ProjectView::from(&project),
        sources,
        items,
        people: people.into_iter().map(PersonView::from).collect(),
        notes: notes.iter().map(CuratorNoteView::from).collect(),
        history: history as u32,
        overview,
        overview_status,
        overview_versions,
        lists,
        counts,
    })
}

/// Everything the page of a person shows. A person merged into another one reads as that
/// one; a removed one is [`ViewError::PersonNotFound`].
pub fn person_page(library: &Library, id: Id) -> ViewResult<PersonPage> {
    let person = live_person(library, id)?.ok_or(ViewError::PersonNotFound)?;
    let entries = library.items(&ItemFilter {
        owner_id: Some(person.id),
        kind: Some(ItemKind::Action),
        ..ItemFilter::default()
    })?;
    let quotes = library.person_evidence(person.id)?;
    let mut citations = Citations::new();
    citations.read(
        library,
        entries
            .iter()
            .flat_map(|entry| entry.evidence.iter())
            .chain(quotes.iter()),
    )?;
    let confident = confident_items(library, entries.iter().map(|entry| &entry.item))?;
    // The person's quotes, as citations: the mentions of the page.
    let mut mentions: Vec<CitationView> = quotes
        .iter()
        .filter_map(|quote| citations.citation(quote))
        .collect();

    // The sources quoted, read once; citations to sources in the trash are dropped. The
    // action citations are exactly those `item_view` will build, so this matches what the
    // actions will cite.
    let mut source_ids: Vec<Id> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let action_citations: Vec<CitationView> = entries
        .iter()
        .flat_map(|entry| {
            entry
                .evidence
                .iter()
                .filter_map(|quote| citations.citation(quote))
        })
        .collect();
    for citation in mentions.iter().chain(action_citations.iter()) {
        if seen.insert(citation.source_id.clone())
            && let Ok(id) = Id::parse_str(&citation.source_id)
        {
            source_ids.push(id);
        }
    }
    let sources = sources_oldest_first(library, &source_ids)?;
    let order: HashMap<&str, usize> = sources
        .iter()
        .enumerate()
        .map(|(index, source)| (source.id.as_str(), index))
        .collect();
    mentions.retain(|citation| order.contains_key(citation.source_id.as_str()));
    let live: HashSet<&str> = order.keys().copied().collect();
    let (overview, overview_status, overview_versions) = page_overview(
        library,
        &mut citations,
        PageSubject::Person,
        person.id,
        &live,
    )?;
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

    // The projects of the page: those of the actions and of the sources that mention
    // the person, whose records (with their merges) the directory must carry.
    let mentioned: HashSet<&str> = mentions
        .iter()
        .map(|citation| citation.source_id.as_str())
        .collect();
    let mentioning: Vec<Id> = sources
        .iter()
        .filter(|source| mentioned.contains(source.id.as_str()))
        .filter_map(|source| Id::parse_str(&source.id).ok())
        .collect();
    let assignments = library.assignments_of(&mentioning)?;
    let mut project_ids: HashSet<Id> = HashSet::new();
    for entry in &entries {
        if let Some(project_id) = entry.item.project_id {
            project_ids.insert(project_id);
        }
    }
    for assignment in &assignments {
        project_ids.insert(assignment.project_id);
    }
    let mut person_ids: HashSet<Id> = HashSet::from([person.id]);
    for entry in &entries {
        if let Some(owner) = entry.item.owner_id {
            person_ids.insert(owner);
        }
    }
    let directory = Directory::read_for(
        library,
        &project_ids.into_iter().collect::<Vec<_>>(),
        &person_ids.into_iter().collect::<Vec<_>>(),
    )?;

    let mut actions: Vec<ItemView> = entries
        .iter()
        .map(|entry| {
            item_view(
                &directory,
                &citations,
                &confident,
                &entry.item,
                &entry.evidence,
            )
        })
        .collect();
    for action in &mut actions {
        action
            .citations
            .retain(|citation| order.contains_key(citation.source_id.as_str()));
    }

    // The projects: those of their actions, then those of the sources that mention them.
    let mut projects: Vec<&Project> = Vec::new();
    for entry in &entries {
        if let Some(project) = entry
            .item
            .project_id
            .and_then(|id| directory.live_project(id))
        {
            push_once(&mut projects, project, |p| p.id);
        }
    }
    for assignment in &assignments {
        if let Some(project) = directory.live_project(assignment.project_id) {
            push_once(&mut projects, project, |p| p.id);
        }
    }
    projects.sort_by(|a, b| compare_names(&a.name, &b.name).then(a.id.cmp(&b.id)));

    let history = library.person_history(person.id)?.len();
    let notes = page_notes(library, TargetKind::Person, person.id, &entries)?;

    let less_certain_open_actions = actions
        .iter()
        .filter(|action| !action.confident && action.state == "open")
        .count() as u32;
    let less_certain_closed_actions = actions
        .iter()
        .filter(|action| !action.confident && action.state != "open")
        .count() as u32;
    Ok(PersonPage {
        person: PersonView::from(&person),
        projects: projects.into_iter().map(ProjectView::from).collect(),
        actions,
        less_certain_open_actions,
        less_certain_closed_actions,
        mentions,
        sources,
        meetings,
        notes: notes.iter().map(CuratorNoteView::from).collect(),
        history: history as u32,
        overview,
        overview_status,
        overview_versions,
    })
}
