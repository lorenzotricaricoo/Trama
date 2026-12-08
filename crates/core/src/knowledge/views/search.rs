//! What the command bar finds in the knowledge: projects, people and items whose names or
//! text contain what is typed, each with what a click opens (see
//! `docs/design/information-architecture.md`, the command bar).

use std::collections::HashMap;

use serde::Serialize;

use super::{
    CitationView, Citations, Directory, ItemView, PersonView, ProjectView, SourceRow,
    confident_items, item_view,
};
use crate::storage::{
    Id, Item, ItemKind, ItemState, KnowledgeResults, Library, Matched, MatchedField, Result,
};

/// A project found by its name or another name.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ProjectHit {
    pub project: ProjectView,
    /// `name` or `alias`: what matched.
    #[cfg_attr(feature = "specta", specta(type = super::unions::HitField))]
    pub field: &'static str,
    /// The name or other name that matched; each match is between U+0002 and U+0003.
    pub excerpt: String,
}

/// A person found by their name or another name.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct PersonHit {
    pub person: PersonView,
    /// `name` or `alias`: what matched.
    #[cfg_attr(feature = "specta", specta(type = super::unions::HitField))]
    pub field: &'static str,
    pub excerpt: String,
}

/// Where an item found by a search is shown.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "page", rename_all = "camelCase")]
pub enum ItemPlace {
    /// The page of its project, which lists it.
    Project { id: String },
    /// The page of the person who owns the action, for an action without a project.
    Person { id: String },
    /// The source it was found in, at the quote: no page lists it (a replaced decision,
    /// an answered question, an item without a project).
    Source {
        source: Box<SourceRow>,
        citation: Box<CitationView>,
    },
}

/// A decision, an action, a requirement or an open question found by its text.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ItemHit {
    pub item: ItemView,
    /// The text around the match; each match is between U+0002 and U+0003.
    pub excerpt: String,
    /// Its project, to show next to it.
    pub project: Option<ProjectView>,
    /// What opening it shows.
    pub opens: ItemPlace,
}

/// What the knowledge search found, best first in each kind.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeHits {
    pub projects: Vec<ProjectHit>,
    pub people: Vec<PersonHit>,
    pub items: Vec<ItemHit>,
    /// `all` when they have every word typed; `some` when every word found nothing and
    /// they have only some of the words (the interface says so).
    #[cfg_attr(feature = "specta", specta(type = super::unions::SearchMatched))]
    pub matched: &'static str,
}

/// How a search's `matched` is sent: `all` or `some`.
pub const fn matched_str(matched: Matched) -> &'static str {
    match matched {
        Matched::AllWords => "all",
        Matched::SomeWords => "some",
    }
}

const fn field_str(field: MatchedField) -> &'static str {
    match field {
        MatchedField::Name => "name",
        MatchedField::Alias => "alias",
        MatchedField::Text => "text",
    }
}

/// Whether the page of an item's project lists it: every action, and the decisions,
/// requirements and questions still in force.
fn listed_on_project_page(item: &Item) -> bool {
    match item.kind {
        ItemKind::Action => true,
        ItemKind::Decision | ItemKind::Requirement => item.state == ItemState::Active,
        ItemKind::OpenQuestion => item.state == ItemState::Open,
    }
}

/// The page that lists an item: its project's, or for an action no project page lists,
/// its owner's; `None` when no page does. The command bar and Home's changes (#387) open
/// it there, highlighted.
pub fn page_of(directory: &Directory, item: &Item) -> Option<ItemPlace> {
    let project = item.project_id.and_then(|id| directory.live_project(id));
    let owner = item.owner_id.and_then(|id| directory.live_person(id));
    match (project, owner) {
        (Some(project), _) if listed_on_project_page(item) => Some(ItemPlace::Project {
            id: project.id.to_string(),
        }),
        (_, Some(owner)) if item.kind == ItemKind::Action => Some(ItemPlace::Person {
            id: owner.id.to_string(),
        }),
        _ => None,
    }
}

/// The hits of what the core found. Items that nothing can show (no page lists them and
/// their sources are in the trash) are left out.
pub fn knowledge_hits(library: &Library, results: &KnowledgeResults) -> Result<KnowledgeHits> {
    let directory = Directory::read(library)?;
    let found: Vec<&Item> = results.items.iter().map(|found| &found.record).collect();
    let ids: Vec<Id> = found.iter().map(|item| item.id).collect();
    let evidence = library.items_evidence(&ids)?;
    let mut citations = Citations::new();
    citations.read(library, evidence.values().flatten())?;
    let confident = confident_items(library, found.iter().copied())?;
    // The sources the quotes are in, those not in the trash.
    let quoted: Vec<Id> = evidence
        .values()
        .flatten()
        .filter_map(|quote| citations.source_of(quote.version_id))
        .collect::<std::collections::HashSet<_>>()
        .into_iter()
        .collect();
    let sources: HashMap<String, SourceRow> = library
        .source_items(&quoted)?
        .iter()
        .map(|item| (item.source.id.to_string(), SourceRow::from(item)))
        .collect();

    let mut items = Vec::new();
    for found in &results.items {
        let item = &found.record;
        let quotes = evidence.get(&item.id).map_or(&[][..], Vec::as_slice);
        let view = item_view(&directory, &citations, &confident, item, quotes);
        let project = item.project_id.and_then(|id| directory.live_project(id));
        let opens = match page_of(&directory, item) {
            Some(page) => page,
            None => {
                // The first quote whose source is not in the trash.
                let place = view.citations.iter().find_map(|citation| {
                    let source = sources.get(&citation.source_id)?;
                    Some(ItemPlace::Source {
                        source: Box::new(source.clone()),
                        citation: Box::new(citation.clone()),
                    })
                });
                match place {
                    Some(place) => place,
                    None => continue,
                }
            }
        };
        items.push(ItemHit {
            item: view,
            excerpt: found.excerpt.clone(),
            project: project.map(ProjectView::from),
            opens,
        });
    }
    Ok(KnowledgeHits {
        projects: results
            .projects
            .iter()
            .map(|found| ProjectHit {
                project: ProjectView::from(&found.record),
                field: field_str(found.field),
                excerpt: found.excerpt.clone(),
            })
            .collect(),
        people: results
            .people
            .iter()
            .map(|found| PersonHit {
                person: PersonView::from(&found.record),
                field: field_str(found.field),
                excerpt: found.excerpt.clone(),
            })
            .collect(),
        items,
        matched: matched_str(results.matched),
    })
}
