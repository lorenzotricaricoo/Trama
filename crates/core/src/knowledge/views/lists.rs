//! The Projects list and the People list, with their counts of confident items (ADR
//! 0010), each read in a fixed number of statements.

use std::collections::{HashMap, HashSet};

use serde::Serialize;

use super::{Citations, Directory, PersonView, ProjectView, confident_items};
use crate::storage::{Id, ItemFilter, ItemKind, ItemState, Library, Result};

/// A card of the Projects list: the project with its counts of confident items, and
/// those of the less certain ones.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ProjectRow {
    #[serde(flatten)]
    pub project: ProjectView,
    /// Decisions in force.
    pub decisions: u32,
    pub open_actions: u32,
    /// Less certain decisions in force and open actions (#336): shown, quieter, beside
    /// the counts above when they are above zero.
    pub less_certain_decisions: u32,
    pub less_certain_open_actions: u32,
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
    /// Their open actions that are less certain (#336). As `open_actions`, no screen
    /// reads it (the People list shows no counts); the read-only API returns it.
    pub less_certain_open_actions: u32,
    /// Quotes that mention them, in sources not in the trash.
    pub mentions: u32,
}

/// How many confident items, and how many less certain ones, of `kind` in `state` each
/// project, or each owner, has: `key` says whose an item is.
fn counts_by_confidence(
    library: &Library,
    kind: ItemKind,
    state: ItemState,
    key: impl Fn(&crate::storage::Item) -> Option<Id>,
) -> Result<(HashMap<Id, u32>, HashMap<Id, u32>)> {
    let entries = library.items(&ItemFilter {
        kind: Some(kind),
        state: Some(state),
        ..ItemFilter::default()
    })?;
    let confident = confident_items(library, entries.iter().map(|entry| &entry.item))?;
    let mut sure: HashMap<Id, u32> = HashMap::new();
    let mut unsure: HashMap<Id, u32> = HashMap::new();
    for entry in &entries {
        if let Some(whose) = key(&entry.item) {
            let counts = if confident.contains(&entry.item.id) {
                &mut sure
            } else {
                &mut unsure
            };
            *counts.entry(whose).or_default() += 1;
        }
    }
    Ok((sure, unsure))
}

/// Projects that are neither removed nor merged, archived ones included, by name, with
/// their counts.
pub fn project_rows(library: &Library) -> Result<Vec<ProjectRow>> {
    let directory = Directory::read(library)?;
    let root = |item: &crate::storage::Item| item.project_id.map(|id| directory.project_root(id));
    let (decisions, less_decisions) =
        counts_by_confidence(library, ItemKind::Decision, ItemState::Active, root)?;
    let (actions, less_actions) =
        counts_by_confidence(library, ItemKind::Action, ItemState::Open, root)?;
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
            less_certain_decisions: less_decisions.get(&project.id).copied().unwrap_or_default(),
            less_certain_open_actions: less_actions.get(&project.id).copied().unwrap_or_default(),
            sources: sources.get(&project.id).map_or(0, |ids| ids.len() as u32),
        })
        .collect())
}

/// The people found in the sources, by name, with their counts. The user comes first,
/// like anyone else, once they have a name (Settings › Profile).
pub fn person_rows(library: &Library) -> Result<Vec<PersonRow>> {
    let directory = Directory::read(library)?;
    let (actions, less_actions) =
        counts_by_confidence(library, ItemKind::Action, ItemState::Open, |item| {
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
            less_certain_open_actions: less_actions.get(&person.id).copied().unwrap_or_default(),
            mentions: quoted.get(&person.id).map_or(0, |sources| {
                sources.iter().filter(|id| live.contains(id)).count() as u32
            }),
        })
        .collect())
}
