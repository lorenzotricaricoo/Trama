//! The Projects list and the People list, with their counts of confident items (ADR
//! 0010), each read in a fixed number of statements.

use std::collections::{HashMap, HashSet};

use serde::Serialize;

use super::{Citations, Directory, PersonView, ProjectView, confident_items};
use crate::storage::{Id, ItemFilter, ItemKind, ItemState, Library, Result};

/// A card of the Projects list: the project with its counts, of confident items only.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ProjectRow {
    #[serde(flatten)]
    pub project: ProjectView,
    /// Decisions in force.
    pub decisions: u32,
    pub open_actions: u32,
    pub sources: u32,
}

/// A row of the People list: the person with their counts.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct PersonRow {
    #[serde(flatten)]
    pub person: PersonView,
    /// Their confident open actions.
    pub open_actions: u32,
    /// Quotes that mention them, in sources not in the trash.
    pub mentions: u32,
}

/// How many confident items of `kind` in `state` each project, or each owner, has:
/// `key` says whose an item is.
fn confident_counts(
    library: &Library,
    kind: ItemKind,
    state: ItemState,
    key: impl Fn(&crate::storage::Item) -> Option<Id>,
) -> Result<HashMap<Id, u32>> {
    let entries = library.items(&ItemFilter {
        kind: Some(kind),
        state: Some(state),
        ..ItemFilter::default()
    })?;
    let confident = confident_items(library, entries.iter().map(|entry| &entry.item))?;
    let mut counts: HashMap<Id, u32> = HashMap::new();
    for entry in &entries {
        if confident.contains(&entry.item.id)
            && let Some(whose) = key(&entry.item)
        {
            *counts.entry(whose).or_default() += 1;
        }
    }
    Ok(counts)
}

/// Projects that are neither removed nor merged, archived ones included, by name, with
/// their counts.
pub fn project_rows(library: &Library) -> Result<Vec<ProjectRow>> {
    let directory = Directory::read(library)?;
    let root = |item: &crate::storage::Item| item.project_id.map(|id| directory.project_root(id));
    let decisions = confident_counts(library, ItemKind::Decision, ItemState::Active, root)?;
    let actions = confident_counts(library, ItemKind::Action, ItemState::Open, root)?;
    let mut sources: HashMap<Id, HashSet<Id>> = HashMap::new();
    for assigned in library.assigned_sources()? {
        sources
            .entry(directory.project_root(assigned.project_id))
            .or_default()
            .insert(assigned.source_id);
    }
    Ok(library
        .projects()?
        .iter()
        .map(|project| ProjectRow {
            project: ProjectView::from(project),
            decisions: decisions.get(&project.id).copied().unwrap_or_default(),
            open_actions: actions.get(&project.id).copied().unwrap_or_default(),
            sources: sources.get(&project.id).map_or(0, |ids| ids.len() as u32),
        })
        .collect())
}

/// The people found in the sources, by name, with their counts. The user comes first,
/// like anyone else, once they have a name (Settings › Profile).
pub fn person_rows(library: &Library) -> Result<Vec<PersonRow>> {
    let directory = Directory::read(library)?;
    let actions = confident_counts(library, ItemKind::Action, ItemState::Open, |item| {
        item.owner_id.map(|id| directory.person_root(id))
    })?;
    let quotes = library.mentions()?;
    let mut citations = Citations::new();
    citations.read_versions(library, quotes.iter().map(|quote| quote.version_id))?;
    // The source of each quote, by person; only the sources not in the trash count.
    let mut quoted: HashMap<Id, Vec<Id>> = HashMap::new();
    for quote in &quotes {
        if let Some(person) = quote.person_id
            && let Some(source) = citations.source_of(quote.version_id)
        {
            quoted
                .entry(directory.person_root(person))
                .or_default()
                .push(source);
        }
    }
    let all: Vec<Id> = quoted
        .values()
        .flatten()
        .copied()
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let live: HashSet<Id> = library
        .source_items(&all)?
        .iter()
        .map(|item| item.source.id)
        .collect();
    Ok(library
        .people()?
        .iter()
        .filter(|person| !(person.is_me && person.name.trim().is_empty()))
        .map(|person| PersonRow {
            person: PersonView::from(person),
            open_actions: actions.get(&person.id).copied().unwrap_or_default(),
            mentions: quoted.get(&person.id).map_or(0, |sources| {
                sources.iter().filter(|id| live.contains(id)).count() as u32
            }),
        })
        .collect())
}
