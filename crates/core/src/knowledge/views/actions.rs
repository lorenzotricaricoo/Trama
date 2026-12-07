//! The Actions screen (#377): the actions across projects, the user's or everyone's, with
//! what each row shows (its project, its owner, its quotes and their sources) read in a
//! fixed number of statements.
//!
//! The actions are the ones the project and person pages show, read the same way
//! ([`Library::items`], [`item_view`]): removed and merged items are never read, and an
//! item backed only by sources in the trash was removed when they went there
//! (`storage::source_changes`); quotes from sources in the trash are not cited.
//!
//! The view keeps the core's order, oldest first. The screen groups and orders them by
//! due date (overdue, this week, later, no date): "today" and "this week" are the user's,
//! in their zone and the first day of the week of their language, which the window knows
//! and the core does not.

use std::collections::HashSet;

use serde::Serialize;

use super::{
    Citations, Directory, ItemView, PersonView, ProjectView, SourceRow, ViewError, ViewResult,
    confident_items, item_view, push_once, sources_oldest_first,
};
use crate::knowledge::{live_person, live_project};
use crate::storage::{
    Id, ItemFilter, ItemKind, ItemState, ItemWithEvidence, Library, Person, Project, TargetKind,
    compare_names,
};

/// Whose actions the screen lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Whose {
    /// The user's: those the curator put in their name.
    Mine,
    /// Everyone's, those with no owner included.
    Everyone,
    /// One person's (and of the people merged into them).
    Person(Id),
}

/// Which actions [`actions`] lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActionsFilter {
    pub whose: Whose,
    /// The closed ones (done or dropped) rather than the open ones.
    pub closed: bool,
    /// Only those of this project (and of the projects merged into it).
    pub project_id: Option<Id>,
}

impl Default for ActionsFilter {
    /// The user's open actions, in every project.
    fn default() -> Self {
        Self {
            whose: Whose::Mine,
            closed: false,
            project_id: None,
        }
    }
}

/// What the Actions screen shows for a filter.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ActionsView {
    /// The user: "Mine" stands for them, and an empty name says they have not said who
    /// they are yet, so the curator can't recognise them in a meeting.
    pub me: PersonView,
    /// The actions asked for, open or closed, confident and less certain (each says),
    /// oldest first: the screen groups them by due date.
    pub actions: Vec<ItemView>,
    /// How many actions of the same owner and project are closed (done or dropped): the
    /// fold that loads them says how many before they are read.
    pub closed: u32,
    /// The projects of the actions, by name.
    pub projects: Vec<ProjectView>,
    /// The owners of the actions, by name, the user first.
    pub people: Vec<PersonView>,
    /// The sources the actions cite (none in the trash), oldest first.
    pub sources: Vec<SourceRow>,
    /// The actions with a note for the curator.
    pub noted: Vec<String>,
}

/// The actions of `filter`. An unknown or removed person is [`ViewError::PersonNotFound`],
/// a removed project [`ViewError::ProjectNotFound`]; merged ones read as the one they went
/// into.
pub fn actions(library: &Library, filter: &ActionsFilter) -> ViewResult<ActionsView> {
    let me = library.me()?;
    let owner = match filter.whose {
        Whose::Mine => Some(me.id),
        Whose::Everyone => None,
        Whose::Person(id) => Some(
            live_person(library, id)?
                .ok_or(ViewError::PersonNotFound)?
                .id,
        ),
    };
    let project = match filter.project_id {
        Some(id) => Some(
            live_project(library, id)?
                .ok_or(ViewError::ProjectNotFound)?
                .id,
        ),
        None => None,
    };
    let of = |state| ItemFilter {
        project_id: project,
        owner_id: owner,
        kind: Some(ItemKind::Action),
        state: Some(state),
    };
    let entries: Vec<ItemWithEvidence> = if filter.closed {
        let mut closed = library.items(&of(ItemState::Done))?;
        closed.extend(library.items(&of(ItemState::Dropped))?);
        closed.sort_by(|a, b| (a.item.created_at, a.item.id).cmp(&(b.item.created_at, b.item.id)));
        closed
    } else {
        library.items(&of(ItemState::Open))?
    };
    let closed = if filter.closed {
        entries.len() as u32
    } else {
        library.count_items(&of(ItemState::Done))? + library.count_items(&of(ItemState::Dropped))?
    };

    // The records the rows resolve: projects and owners, with those they were merged into.
    let mut project_ids: HashSet<Id> = HashSet::new();
    let mut person_ids: HashSet<Id> = HashSet::from([me.id]);
    for entry in &entries {
        project_ids.extend(entry.item.project_id);
        person_ids.extend(entry.item.owner_id);
    }
    let directory = Directory::read_for(
        library,
        &project_ids.into_iter().collect::<Vec<_>>(),
        &person_ids.into_iter().collect::<Vec<_>>(),
    )?;
    let mut citations = Citations::new();
    citations.read(
        library,
        entries.iter().flat_map(|entry| entry.evidence.iter()),
    )?;
    let confident = confident_items(library, entries.iter().map(|entry| &entry.item))?;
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

    // The sources quoted, read once; a citation of a source in the trash is dropped.
    let mut source_ids: Vec<Id> = Vec::new();
    let mut seen: HashSet<Id> = HashSet::new();
    for quote in entries.iter().flat_map(|entry| entry.evidence.iter()) {
        if let Some(source) = citations.source_of(quote.version_id)
            && seen.insert(source)
        {
            source_ids.push(source);
        }
    }
    let sources = sources_oldest_first(library, &source_ids)?;
    let live: HashSet<&str> = sources.iter().map(|source| source.id.as_str()).collect();
    for action in &mut actions {
        action
            .citations
            .retain(|citation| live.contains(citation.source_id.as_str()));
    }

    // The projects and the owners of the rows, by name; the user first among the owners.
    let mut projects: Vec<&Project> = Vec::new();
    let mut people: Vec<&Person> = Vec::new();
    for entry in &entries {
        if let Some(project) = entry
            .item
            .project_id
            .and_then(|id| directory.live_project(id))
        {
            push_once(&mut projects, project, |p| p.id);
        }
        if let Some(person) = entry.item.owner_id.and_then(|id| directory.live_person(id)) {
            push_once(&mut people, person, |p| p.id);
        }
    }
    projects.sort_by(|a, b| compare_names(&a.name, &b.name).then(a.id.cmp(&b.id)));
    people.sort_by(|a, b| {
        b.is_me
            .cmp(&a.is_me)
            .then_with(|| compare_names(&a.name, &b.name))
            .then(a.id.cmp(&b.id))
    });

    let ids: Vec<Id> = entries.iter().map(|entry| entry.item.id).collect();
    let mut noted: Vec<String> = library
        .curator_notes_about(TargetKind::Item, &ids)?
        .iter()
        .map(|note| note.target_id.to_string())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    noted.sort();

    Ok(ActionsView {
        me: PersonView::from(&me),
        actions,
        closed,
        projects: projects.into_iter().map(ProjectView::from).collect(),
        people: people.into_iter().map(PersonView::from).collect(),
        sources,
        noted,
    })
}
