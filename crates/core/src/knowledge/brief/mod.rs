//! The project brief (ADR 0011, "The brief is built in the core"): what an assistant is
//! told about a project, as data. The desktop app renders it in the user's language ("Copy
//! brief for Claude"); [`render_markdown`] renders it in English for an agent.
//!
//! The brief is the project page ([`project_page`]) told in a fixed order: the overview
//! (or the description, without one), the aliases, the confident items in force by list
//! (decisions, requirements, actions, open questions), the less certain ones apart (ADR
//! 0010), the people, then the sources the citations are numbered against. What the page
//! leaves out it leaves out too: replaced decisions, dropped requirements, answered
//! questions, removed items and sources in the trash.

pub(crate) mod markdown;

use std::collections::{HashMap, HashSet};

use serde::Serialize;

pub use markdown::{plain_markdown, render_markdown, render_markdown_with_offset};

use super::views::pages::{ConfidenceSplit, OverviewView, ProjectPage, project_page};
use super::views::{CitationView, ItemView, PersonView, SourceRow, ViewError, ViewResult};
use crate::storage::{Id, Library, Timestamp};

/// What the data model does not record, that a brief for an assistant would have: the
/// brief names it rather than make it up.
pub mod not_recorded {
    /// The reason of a decision, as its own field: it is only in the decision's text and
    /// its quotes.
    pub const DECISION_REASON: &str = "decisionReason";
    /// A glossary of the project's terms.
    pub const GLOSSARY: &str = "glossary";
}

/// The values of the text fields of the brief, as unions for the TypeScript bindings.
#[cfg(feature = "specta")]
pub mod unions {
    crate::ts_union! {
        /// What the data model does not record ([`super::not_recorded`]).
        pub NotRecorded { DecisionReason = "decisionReason", Glossary = "glossary" }
    }
}

/// A citation of the brief: the number of its source in [`ProjectBrief::sources`], from 1.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct BriefCitation {
    pub source: u32,
    /// For a meeting: where the quote is, from the start.
    pub at_ms: Option<i64>,
}

/// A statement of the overview with its citations.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct BriefStatement {
    pub text: String,
    pub citations: Vec<BriefCitation>,
}

/// An item of the brief.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct BriefEntry {
    pub id: String,
    /// `decision`, `action`, `requirement` or `openQuestion`.
    #[cfg_attr(feature = "specta", specta(type = crate::knowledge::views::unions::ItemKind))]
    pub kind: &'static str,
    pub text: String,
    /// An action is `open`, `done` or `dropped`; the other items are in force.
    #[cfg_attr(feature = "specta", specta(type = crate::knowledge::views::unions::ItemState))]
    pub state: &'static str,
    /// For a decision: the day it was taken, when the source says it. A decision without
    /// one is dated by `created_at`.
    pub decided_on: Option<String>,
    pub created_at: Timestamp,
    /// For an action: who committed to it, when they are among the brief's people (the
    /// user is not).
    pub owner: Option<PersonView>,
    pub due_on: Option<String>,
    /// One per source, the first quote said, numbered against the brief's sources.
    pub citations: Vec<BriefCitation>,
    /// False for an item the curator recorded with less confidence: it is said apart, as
    /// mentioned and not confirmed (ADR 0010).
    pub confident: bool,
}

/// A list of the brief: its confident items in force, oldest first.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct BriefSection {
    /// The kind of its items: `decision`, `requirement`, `action` or `openQuestion`.
    #[cfg_attr(feature = "specta", specta(type = crate::knowledge::views::unions::ItemKind))]
    pub kind: &'static str,
    pub entries: Vec<BriefEntry>,
}

/// The brief of a project, for an assistant such as Claude.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ProjectBrief {
    pub project_id: String,
    pub name: String,
    pub aliases: Vec<String>,
    /// The statements of the overview in reading order; without an overview, the project's
    /// description as one statement; empty when there is neither.
    pub overview: Vec<BriefStatement>,
    /// When the overview is the page writer's and something changed after it was written:
    /// since when (#380). The overview may then miss the latest changes; the lists are
    /// current. `None` for an overview up to date, or the description.
    pub overview_stale_since: Option<Timestamp>,
    /// Decisions, requirements, actions and open questions, in this order, each present
    /// even when empty.
    pub sections: Vec<BriefSection>,
    /// The less certain items in force, in the order of the sections.
    pub less_certain: Vec<BriefEntry>,
    /// The people who own its actions or are mentioned in its sources; not the user.
    pub people: Vec<PersonView>,
    /// The sources the citations point to, oldest first: a citation's `source` is a
    /// position in this list, from 1. Sources in the trash are not here.
    pub sources: Vec<SourceRow>,
    /// What the data model does not record: see [`not_recorded`].
    #[cfg_attr(feature = "specta", specta(type = Vec<unions::NotRecorded>))]
    pub not_recorded: Vec<&'static str>,
}

/// The brief of a project. A merged project reads as the one it went into; a removed one
/// is [`super::views::ViewError::ProjectNotFound`].
pub fn project_brief(library: &Library, id: Id) -> ViewResult<ProjectBrief> {
    let page = project_page(library, id)?;
    let stale_since = overview_stale_since(library, page.overview.as_ref())?;
    let mut brief = ProjectBrief::from(page);
    brief.overview_stale_since = stale_since;
    Ok(brief)
}

/// Since when the page of `overview` is stale, when it is: something it is written from
/// changed after it was written ([`crate::storage::Page::stale_since`]).
pub(crate) fn overview_stale_since(
    library: &Library,
    overview: Option<&OverviewView>,
) -> ViewResult<Option<Timestamp>> {
    let Some(page) = overview
        .filter(|overview| overview.stale && !overview.sentences.is_empty())
        .and_then(|overview| Id::parse_str(&overview.page_id).ok())
    else {
        return Ok(None);
    };
    Ok(library.page(page).map_err(ViewError::Page)?.stale_since)
}

/// The statements of the page writer's `overview`, their citations numbered by `numbers`.
pub(crate) fn overview_statements(
    overview: Option<&OverviewView>,
    numbers: &HashMap<&str, u32>,
) -> Vec<BriefStatement> {
    overview
        .map(|overview| overview.sentences.as_slice())
        .unwrap_or_default()
        .iter()
        .map(|sentence| BriefStatement {
            text: sentence.text.clone(),
            citations: cite(numbers, &sentence.citations),
        })
        .collect()
}

/// The citations of `citations` the brief gives: one per source, the first said, and only
/// those whose source is in the brief's list.
pub(crate) fn cite(numbers: &HashMap<&str, u32>, citations: &[CitationView]) -> Vec<BriefCitation> {
    let mut seen: HashSet<&str> = HashSet::new();
    citations
        .iter()
        .filter(|citation| seen.insert(citation.source_id.as_str()))
        .filter_map(|citation| {
            numbers
                .get(citation.source_id.as_str())
                .map(|&source| BriefCitation {
                    source,
                    at_ms: citation.at_ms,
                })
        })
        .collect()
}

/// The number of each source of `sources` by its id: its position, from 1.
pub(crate) fn source_numbers(sources: &[SourceRow]) -> HashMap<&str, u32> {
    sources
        .iter()
        .enumerate()
        .map(|(index, source)| (source.id.as_str(), index as u32 + 1))
        .collect()
}

/// `item` as an entry, its citations numbered by `numbers` and its owner said when they
/// are among `people`.
pub(crate) fn entry_of(
    item: &ItemView,
    numbers: &HashMap<&str, u32>,
    people: &HashMap<&str, &PersonView>,
) -> BriefEntry {
    BriefEntry {
        id: item.id.clone(),
        kind: item.kind,
        text: item.text.clone(),
        state: item.state,
        decided_on: item.decided_on.clone(),
        created_at: item.created_at,
        owner: item
            .owner_id
            .as_deref()
            .and_then(|id| people.get(id))
            .map(|&person| person.clone()),
        due_on: item.due_on.clone(),
        citations: cite(numbers, &item.citations),
        confident: item.confident,
    }
}

impl From<ProjectPage> for ProjectBrief {
    fn from(page: ProjectPage) -> Self {
        let numbers = source_numbers(&page.sources);
        let people: HashMap<&str, &PersonView> = page
            .people
            .iter()
            .map(|person| (person.id.as_str(), person))
            .collect();
        let items: HashMap<&str, &ItemView> = page
            .items
            .iter()
            .map(|item| (item.id.as_str(), item))
            .collect();
        let entry = |item: &ItemView| entry_of(item, &numbers, &people);
        let pick = |ids: &[String]| -> Vec<BriefEntry> {
            ids.iter()
                .filter_map(|id| items.get(id.as_str()))
                .map(|&item| entry(item))
                .collect()
        };

        let lists: [(&'static str, &ConfidenceSplit); 4] = [
            ("decision", &page.lists.decisions),
            ("requirement", &page.lists.requirements),
            ("action", &page.lists.actions),
            ("openQuestion", &page.lists.questions),
        ];
        let sections = lists
            .iter()
            .map(|(kind, split)| BriefSection {
                kind,
                entries: pick(&split.sure),
            })
            .collect();
        let less_certain = lists
            .iter()
            .flat_map(|(_, split)| pick(&split.unsure))
            .collect();

        let statements = overview_statements(page.overview.as_ref(), &numbers);
        let overview = if !statements.is_empty() {
            statements
        } else if !page.project.description.trim().is_empty() {
            vec![BriefStatement {
                text: page.project.description.clone(),
                citations: Vec::new(),
            }]
        } else {
            Vec::new()
        };

        ProjectBrief {
            project_id: page.project.id.clone(),
            name: page.project.name.clone(),
            aliases: page.project.aliases.clone(),
            overview,
            // Read from the page by `project_brief`: the read model says only that it is.
            overview_stale_since: None,
            sections,
            less_certain,
            people: page.people.clone(),
            sources: page.sources.clone(),
            not_recorded: vec![not_recorded::DECISION_REASON, not_recorded::GLOSSARY],
        }
    }
}

#[cfg(test)]
mod tests;
