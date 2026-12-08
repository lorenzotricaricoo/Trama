//! The knowledge tiles of Home (#85): the counts in the header, the curator's latest
//! changes with *Undo* and the page each opens (#387), what came out of the latest
//! meetings (#387), the active projects and the people seen most recently. Counts are of
//! confident items (ADR 0010). The latest meetings and notes come from the Sources list,
//! the doubts from the Doubts queue, the user's actions from the Actions read model.

use std::collections::{HashMap, HashSet};

use serde::Serialize;

use super::history::{HistoryEntry, entries};
use super::search::{ItemPlace, page_of};
use super::{
    CitationView, Citations, Directory, PersonView, ProjectView, SourceRow, confident_items,
};
use crate::storage::{
    Actor, Change, Id, Item, ItemFilter, ItemKind, ItemState, Library, Result, Source, SourceKind,
    TargetKind, Timestamp, compare_names,
};

/// Curator's changes Home lists, besides those about less certain items.
pub const HOME_CHANGES: usize = 6;
/// Curator's changes read at a time to find them: a long meeting records many less
/// certain items at once, so the reading goes on until the tile is full or the history
/// ends.
const HOME_CHANGES_READ: u32 = 100;
/// Changes about less certain items Home lists when they are open; they are all counted.
pub const HOME_UNCERTAIN_LISTED: usize = 100;
/// Active projects Home lists.
pub const HOME_PROJECTS: usize = 5;
/// People Home lists.
pub const HOME_PEOPLE: usize = 4;
/// Latest meetings whose outcome Home reads: the rows of its *Latest meetings* tile.
pub const HOME_MEETINGS: usize = 6;
/// Meetings read to count those of this week: more than anyone holds in a week.
const WEEK_MEETINGS_READ: u32 = 500;
/// How far back a project's changes count as news.
pub const NEWS_WINDOW_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// A project of the *Active projects* tile.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct HomeProject {
    #[serde(flatten)]
    pub project: ProjectView,
    /// The latest of its sources and of the changes to its page; `None` before either.
    pub last_activity: Option<Timestamp>,
    /// The curator's changes to its page in the last seven days that are in place, but
    /// those about less certain items.
    pub news: u32,
}

/// A change of the *Curator's changes* tile, with the page that opening it shows (#387).
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct HomeChange {
    #[serde(flatten)]
    pub entry: HistoryEntry,
    /// The page that shows what the change is about: for an item, the page that lists it
    /// ([`page_of`]: its project's, or its owner's), where it is highlighted; for a project
    /// or a person, their page. Never a source: the entry's `citation` and `source` say
    /// where the curator read it. `None` when no page shows it (an item removed, merged or
    /// listed nowhere, a note, an assignment).
    pub opens: Option<ItemPlace>,
}

/// What the curator found in one of the latest meetings (#387): the decisions and the
/// actions first said in it, in place (not removed or merged), whatever their state now.
/// Only meetings where it found some are listed.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct MeetingOutcome {
    pub source_id: String,
    /// The confident decisions (ADR 0010).
    pub decisions: u32,
    /// The confident actions.
    pub actions: u32,
    /// The decisions and actions that are not confident (#336), shown beside the others
    /// when above zero.
    pub less_certain: u32,
}

/// A person of the *Recent people* tile, with where they were last mentioned.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct HomePerson {
    #[serde(flatten)]
    pub person: PersonView,
    /// The first quote that mentions them in their most recent source.
    pub mention: CitationView,
    pub source: SourceRow,
}

/// What the knowledge tiles of Home show. Counts are of confident items (ADR 0010).
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct Home {
    /// Meetings that took place since the start of the week (local, sent by the window).
    pub meetings_this_week: u32,
    pub open_actions: u32,
    /// Open actions that are not confident (#336), shown beside `open_actions` when
    /// above zero.
    pub less_certain_open_actions: u32,
    /// The curator's latest changes in place, newest first, but those about an item that
    /// is not confident.
    pub changes: Vec<HomeChange>,
    /// The curator's changes about items that are not confident, made since the oldest
    /// of `changes` (since the start, when it has fewer than the tile lists), newest
    /// first, at most [`HOME_UNCERTAIN_LISTED`]: the tile folds them under the others.
    pub uncertain_changes: Vec<HomeChange>,
    /// How many there are, those not listed included.
    pub uncertain_count: u32,
    /// What came out of the latest [`HOME_MEETINGS`] meetings, newest first, those the
    /// curator found decisions or actions in.
    pub meetings: Vec<MeetingOutcome>,
    /// Projects not archived, the most recently active first.
    pub projects: Vec<HomeProject>,
    /// People other than the user, the most recently mentioned first.
    pub people: Vec<HomePerson>,
}

/// Which of the items these changes are about are not confident, read in three
/// statements. An item that is gone is not folded: its change still reads as it did.
fn uncertain_items(library: &Library, changes: &[&Change]) -> Result<HashSet<Id>> {
    let ids: Vec<Id> = changes
        .iter()
        .filter(|change| change.target_kind == TargetKind::Item)
        .map(|change| change.target_id)
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let items = library.items_by_ids(&ids)?;
    let confident = confident_items(library, &items)?;
    Ok(items
        .iter()
        .map(|item| item.id)
        .filter(|id| !confident.contains(id))
        .collect())
}

fn is_about(uncertain: &HashSet<Id>, change: &Change) -> bool {
    change.target_kind == TargetKind::Item && uncertain.contains(&change.target_id)
}

/// The items these changes are about, read in one statement.
fn changed_items<'c>(
    library: &Library,
    changes: impl IntoIterator<Item = &'c Change>,
) -> Result<HashMap<Id, Item>> {
    let ids: Vec<Id> = changes
        .into_iter()
        .filter(|change| change.target_kind == TargetKind::Item)
        .map(|change| change.target_id)
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    Ok(library
        .items_by_ids(&ids)?
        .into_iter()
        .map(|item| (item.id, item))
        .collect())
}

/// The changes as Home lists them, each with the page it opens; `items` holds the items
/// they are about ([`changed_items`]).
fn home_changes(
    library: &Library,
    directory: &Directory,
    items: &HashMap<Id, Item>,
    changes: &[Change],
) -> Result<Vec<HomeChange>> {
    let opens = |change: &Change| match change.target_kind {
        TargetKind::Item => items
            .get(&change.target_id)
            .filter(|item| item.removed_at.is_none() && item.merged_into_id.is_none())
            .and_then(|item| page_of(directory, item)),
        TargetKind::Project => {
            directory
                .live_project(change.target_id)
                .map(|project| ItemPlace::Project {
                    id: project.id.to_string(),
                })
        }
        TargetKind::Person => {
            directory
                .live_person(change.target_id)
                .map(|person| ItemPlace::Person {
                    id: person.id.to_string(),
                })
        }
        TargetKind::Assignment | TargetKind::CuratorNote => None,
    };
    Ok(changes
        .iter()
        .zip(entries(library, changes)?)
        .map(|(change, entry)| HomeChange {
            entry,
            opens: opens(change),
        })
        .collect())
}

/// What came out of each of these meetings, those with something, in their order; read in
/// the same few statements however many there are.
fn meeting_outcomes(library: &Library, meetings: &[Source]) -> Result<Vec<MeetingOutcome>> {
    let ids: Vec<Id> = meetings.iter().map(|meeting| meeting.id).collect();
    let found: Vec<(Id, Item)> = library
        .items_from_sources(&ids)?
        .into_iter()
        .filter(|(_, item)| matches!(item.kind, ItemKind::Decision | ItemKind::Action))
        .collect();
    let confident = confident_items(library, found.iter().map(|(_, item)| item))?;
    let mut outcomes = Vec::new();
    for meeting in meetings {
        let mut outcome = MeetingOutcome {
            source_id: meeting.id.to_string(),
            decisions: 0,
            actions: 0,
            less_certain: 0,
        };
        for (_, item) in found.iter().filter(|(source, _)| *source == meeting.id) {
            if !confident.contains(&item.id) {
                outcome.less_certain += 1;
            } else if item.kind == ItemKind::Decision {
                outcome.decisions += 1;
            } else {
                outcome.actions += 1;
            }
        }
        if outcome.decisions + outcome.actions + outcome.less_certain > 0 {
            outcomes.push(outcome);
        }
    }
    Ok(outcomes)
}

fn projects(library: &Library, directory: &Directory, now: Timestamp) -> Result<Vec<HomeProject>> {
    let latest_change = library.projects_latest_change()?;
    // `assigned_sources` is the most recent first: the first of each project is its latest.
    let mut latest_source: HashMap<Id, Timestamp> = HashMap::new();
    for assigned in library.assigned_sources()? {
        latest_source
            .entry(directory.project_root(assigned.project_id))
            .or_insert(assigned.occurred_at);
    }
    let recent = library.projects_changes_since(Actor::Curator, now - NEWS_WINDOW_MS)?;
    let changes: Vec<&Change> = recent.iter().map(|(_, change)| change).collect();
    let uncertain = uncertain_items(library, &changes)?;
    let mut news: HashMap<Id, u32> = HashMap::new();
    for (project, change) in &recent {
        if !is_about(&uncertain, change) {
            *news.entry(*project).or_default() += 1;
        }
    }

    let mut rows: Vec<HomeProject> = library
        .projects()?
        .iter()
        .filter(|project| project.archived_at.is_none())
        .map(|project| HomeProject {
            project: ProjectView::from(project),
            last_activity: latest_source
                .get(&project.id)
                .copied()
                .max(latest_change.get(&project.id).copied()),
            news: news.get(&project.id).copied().unwrap_or_default(),
        })
        .collect();
    rows.sort_by(|a, b| {
        b.last_activity
            .cmp(&a.last_activity)
            .then_with(|| compare_names(&a.project.name, &b.project.name))
            .then_with(|| a.project.id.cmp(&b.project.id))
    });
    rows.truncate(HOME_PROJECTS);
    Ok(rows)
}

fn people(library: &Library, directory: &Directory) -> Result<Vec<HomePerson>> {
    let quotes = library.mentions()?;
    let mut citations = Citations::new();
    citations.read(library, &quotes)?;
    let quoted: Vec<Id> = quotes
        .iter()
        .filter_map(|quote| citations.source_of(quote.version_id))
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    // The sources not in the trash, as list rows.
    let sources: HashMap<String, SourceRow> = library
        .source_items(&quoted)?
        .iter()
        .map(|item| (item.source.id.to_string(), SourceRow::from(item)))
        .collect();

    // The latest mention of each person, in the order the quotes were recorded.
    let mut latest: HashMap<Id, (CitationView, &SourceRow)> = HashMap::new();
    for quote in &quotes {
        let Some(person) = quote.person_id else {
            continue;
        };
        let Some(citation) = citations.citation(quote) else {
            continue;
        };
        let Some(source) = sources.get(&citation.source_id) else {
            continue;
        };
        let known = latest.get(&directory.person_root(person));
        let newer = known.is_none_or(|(known, row)| {
            // Ids grow with time: they order sources that took place together.
            (source.occurred_at, &source.id) > (row.occurred_at, &row.id)
                || (source.id == row.id && citation.at_ms < known.at_ms)
        });
        if newer {
            latest.insert(directory.person_root(person), (citation, source));
        }
    }

    let mut rows: Vec<HomePerson> = library
        .people()?
        .iter()
        .filter(|person| !person.is_me)
        .filter_map(|person| {
            let (mention, source) = latest.get(&person.id)?;
            Some(HomePerson {
                person: PersonView::from(person),
                mention: mention.clone(),
                source: (*source).clone(),
            })
        })
        .collect();
    rows.sort_by(|a, b| {
        (b.source.occurred_at, &b.source.id)
            .cmp(&(a.source.occurred_at, &a.source.id))
            .then_with(|| compare_names(&a.person.name, &b.person.name))
    });
    rows.truncate(HOME_PEOPLE);
    Ok(rows)
}

/// What the knowledge tiles of Home show, with the week starting at `week_start` and the
/// news counted back from `now`.
pub fn home(library: &Library, week_start: Timestamp, now: Timestamp) -> Result<Home> {
    let meetings = library.list_sources(Some(SourceKind::Meeting), None, WEEK_MEETINGS_READ)?;
    let meetings_this_week = meetings
        .iter()
        .take_while(|source| source.occurred_at >= week_start)
        .count() as u32;
    let open = library.items(&ItemFilter {
        kind: Some(ItemKind::Action),
        state: Some(ItemState::Open),
        ..ItemFilter::default()
    })?;
    let open_actions = confident_items(library, open.iter().map(|entry| &entry.item))?.len() as u32;
    let less_certain_open_actions = open.len() as u32 - open_actions;

    // Newest first: the confident changes up to the tile's length, read page after page
    // until there are enough or the history ends, and the changes about less certain
    // items made in the same stretch of time, all counted, the latest listed.
    let mut sure = Vec::new();
    let mut unsure = Vec::new();
    let mut unsure_count: u32 = 0;
    let mut offset = 0;
    'reading: loop {
        let page = library.recent_changes_from(Actor::Curator, offset, HOME_CHANGES_READ)?;
        let read = page.len() as u32;
        let uncertain = uncertain_items(library, &page.iter().collect::<Vec<_>>())?;
        for change in page {
            if is_about(&uncertain, &change) {
                unsure_count += 1;
                if unsure.len() < HOME_UNCERTAIN_LISTED {
                    unsure.push(change);
                }
            } else {
                sure.push(change);
                if sure.len() == HOME_CHANGES {
                    break 'reading;
                }
            }
        }
        if read < HOME_CHANGES_READ {
            break;
        }
        offset += read;
    }
    // One directory for every tile, and the items of every change listed.
    let directory = Directory::read(library)?;
    let items = changed_items(library, sure.iter().chain(&unsure))?;
    Ok(Home {
        meetings_this_week,
        open_actions,
        less_certain_open_actions,
        changes: home_changes(library, &directory, &items, &sure)?,
        uncertain_changes: home_changes(library, &directory, &items, &unsure)?,
        uncertain_count: unsure_count,
        meetings: meeting_outcomes(library, &meetings[..meetings.len().min(HOME_MEETINGS)])?,
        projects: projects(library, &directory, now)?,
        people: people(library, &directory)?,
    })
}
