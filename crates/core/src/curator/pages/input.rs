//! What the page writer reads from the library for a page: the facts of each section.
//!
//! - **Project**, `goal`: its requirements and decisions in force. `state`: its decisions
//!   in force, open actions, the actions closed most recently and its open questions.
//! - **Person**, `role`: the quotes that mention them. `work`: the actions they own, with
//!   their project, and the latest quotes that mention them. `actions`: their open
//!   actions.
//!
//! Facts are listed oldest first, at most [`MAX_FACTS`] per section (the most recent), with
//! at most [`MAX_QUOTES`] quotes each. Quotes from sources in the trash are left out.
//!
//! An item that is not confident ([`crate::curator::confidence`]) is a fact marked
//! `uncertain`: the writer may say it only as something that was mentioned (ADR 0010).
//! When a section has more facts than it holds, its confident facts are kept first, and
//! the less certain ones fill the room left.

use std::collections::HashMap;

use super::{Fact, PageHeader, PageInput, Quote, SectionInput};
use crate::curator::prompt::one_line;
use crate::curator::{confidence, labels};
use crate::storage::{
    Evidence, Id, Item, ItemFilter, ItemKind, ItemState, ItemWithEvidence, Library, Page,
    PageCitation, PageSubject, Result, TargetKind, Timestamp, date_of,
};

/// Most facts in one section.
pub const MAX_FACTS: usize = 40;
/// Most quotes of one fact: the first and the latest.
pub const MAX_QUOTES: usize = 2;
/// Longest quote sent, in characters.
pub const MAX_QUOTE_CHARS: usize = 300;
/// Closed actions shown in the state of a project.
const RECENTLY_DONE: usize = 5;
/// Quotes that mention a person, in their role.
const ROLE_MENTIONS: usize = 12;
/// Quotes that mention a person, in their work.
const WORK_MENTIONS: usize = 6;

/// The input of a page, and the citation behind each of its ids.
#[derive(Debug, Clone, Default)]
pub struct BuiltInput {
    pub input: PageInput,
    pub citations: HashMap<String, PageCitation>,
}

/// Reads the input of a page. `None` when its subject is gone (removed, merged) or is the
/// user, whose page is not written. `utc_offset_minutes` is the offset of the user's time
/// zone at a time, for the dates.
pub fn build(
    library: &Library,
    page: &Page,
    utc_offset_minutes: fn(Timestamp) -> i32,
) -> Result<Option<BuiltInput>> {
    let mut reader = Reader {
        library,
        utc_offset_minutes,
        citations: HashMap::new(),
        sources: HashMap::new(),
        names: HashMap::new(),
        projects: HashMap::new(),
        me: library.me()?.id,
    };
    let input = match page.subject_kind {
        PageSubject::Project => reader.project(page.subject_id)?,
        PageSubject::Person => reader.person(page.subject_id)?,
    };
    Ok(input.map(|input| BuiltInput {
        input,
        citations: reader.citations,
    }))
}

struct Reader<'a> {
    library: &'a Library,
    utc_offset_minutes: fn(Timestamp) -> i32,
    citations: HashMap<String, PageCitation>,
    /// Version → "meeting 2026-11-12", or `None` when its source is in the trash.
    sources: HashMap<Id, Option<String>>,
    names: HashMap<Id, String>,
    projects: HashMap<Id, String>,
    me: Id,
}

fn short(text: &str) -> String {
    let text = one_line(text);
    match text.char_indices().nth(MAX_QUOTE_CHARS) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text,
    }
}

/// The most recent `max` of a list kept oldest first.
fn latest<T>(mut list: Vec<T>, max: usize) -> Vec<T> {
    if list.len() > max {
        list.drain(..list.len() - max);
    }
    list
}

/// At most `max` facts of a list kept oldest first: the most recent confident ones, then
/// the most recent less certain ones in the room left, still oldest first.
fn confident_first(facts: Vec<Fact>, max: usize) -> Vec<Fact> {
    if facts.len() <= max {
        return facts;
    }
    let confident = facts.iter().filter(|f| !f.uncertain).count();
    let mut sure_room = confident.min(max);
    let mut unsure_room = max - sure_room;
    let mut kept: Vec<Fact> = facts
        .into_iter()
        .rev()
        .filter(|fact| {
            let room = if fact.uncertain {
                &mut unsure_room
            } else {
                &mut sure_room
            };
            let keep = *room > 0;
            *room = room.saturating_sub(1);
            keep
        })
        .collect();
    kept.reverse();
    kept
}

impl Reader<'_> {
    /// `YYYY-MM-DD` of a time in the user's time zone.
    fn date_of(&self, at: Timestamp) -> String {
        date_of(at, (self.utc_offset_minutes)(at))
    }

    fn source(&mut self, version_id: Id) -> Result<Option<String>> {
        if let Some(label) = self.sources.get(&version_id) {
            return Ok(label.clone());
        }
        let version = self.library.version(version_id)?;
        let source = self.library.source(version.source_id)?;
        let label = source.deleted_at.is_none().then(|| {
            format!(
                "{} {}",
                source.kind.as_str(),
                self.date_of(source.occurred_at)
            )
        });
        self.sources.insert(version_id, label.clone());
        Ok(label)
    }

    fn quote(&mut self, evidence: &Evidence) -> Result<Option<Quote>> {
        let Some(source) = self.source(evidence.version_id)? else {
            return Ok(None);
        };
        let id = evidence.id.to_string();
        self.citations
            .insert(id.clone(), PageCitation::Evidence(evidence.id));
        Ok(Some(Quote {
            id,
            text: short(&evidence.quote),
            source,
        }))
    }

    fn person_name(&mut self, id: Id) -> Result<String> {
        if id == self.me {
            return Ok(labels::PAGE_USER_OWNER.to_owned());
        }
        if let Some(name) = self.names.get(&id) {
            return Ok(name.clone());
        }
        let name = self.library.person(id)?.name;
        self.names.insert(id, name.clone());
        Ok(name)
    }

    fn project_name(&mut self, id: Id) -> Result<String> {
        if let Some(name) = self.projects.get(&id) {
            return Ok(name.clone());
        }
        let name = self.library.project(id)?.name;
        self.projects.insert(id, name.clone());
        Ok(name)
    }

    /// An item as a fact, with its first and latest quotes. `None` when every quote is in
    /// the trash.
    fn item(&mut self, entry: &ItemWithEvidence, with_project: bool) -> Result<Option<Fact>> {
        let item: &Item = &entry.item;
        let mut quotes = Vec::new();
        for evidence in &entry.evidence {
            if let Some(quote) = self.quote(evidence)? {
                quotes.push(quote);
            }
        }
        if quotes.is_empty() && !entry.evidence.is_empty() {
            return Ok(None);
        }
        let date = match &item.decided_on {
            Some(date) => Some(date.clone()),
            None => quotes
                .first()
                .and_then(|q| q.source.rsplit(' ').next().map(str::to_owned))
                .or_else(|| Some(self.date_of(item.created_at))),
        };
        if quotes.len() > MAX_QUOTES {
            let last = quotes.pop();
            quotes.truncate(MAX_QUOTES - 1);
            quotes.extend(last);
        }
        let owner = match item.owner_id {
            Some(owner) => Some(self.person_name(owner)?),
            None => None,
        };
        let project = match item.project_id {
            Some(project) if with_project => Some(self.project_name(project)?),
            _ => None,
        };
        let id = item.id.to_string();
        self.citations
            .insert(id.clone(), PageCitation::Item(item.id));
        Ok(Some(Fact {
            id,
            kind: item.kind.as_str().to_owned(),
            text: item.text.trim().to_owned(),
            state: Some(item.state.as_str().to_owned()),
            date,
            due: item.due_on.clone(),
            owner,
            project,
            source: String::new(),
            quotes,
            uncertain: !confidence::item_is_confident(self.library, item)?,
        }))
    }

    fn items(
        &mut self,
        entries: &[&ItemWithEvidence],
        with_project: bool,
        max: usize,
    ) -> Result<Vec<Fact>> {
        let mut facts = Vec::new();
        for entry in entries {
            if let Some(fact) = self.item(entry, with_project)? {
                facts.push(fact);
            }
        }
        Ok(confident_first(facts, max))
    }

    fn mentions(&mut self, evidence: &[Evidence], max: usize) -> Result<Vec<Fact>> {
        let mut facts = Vec::new();
        for evidence in evidence {
            if let Some(quote) = self.quote(evidence)? {
                facts.push(Fact {
                    id: quote.id,
                    kind: "mention".to_owned(),
                    text: quote.text,
                    source: quote.source,
                    ..Fact::default()
                });
            }
        }
        Ok(latest(facts, max))
    }

    fn notes(&self, kind: TargetKind, id: Id) -> Result<Vec<String>> {
        Ok(self
            .library
            .curator_notes(kind, id)?
            .into_iter()
            .map(|note| one_line(&note.text))
            .collect())
    }

    fn project(&mut self, id: Id) -> Result<Option<PageInput>> {
        let project = self.library.project(id)?;
        if project.removed_at.is_some() || project.merged_into_id.is_some() {
            return Ok(None);
        }
        let entries = self.library.items(&ItemFilter {
            project_id: Some(id),
            ..ItemFilter::default()
        })?;
        let of = |kind: ItemKind, state: ItemState| -> Vec<&ItemWithEvidence> {
            entries
                .iter()
                .filter(|e| e.item.kind == kind && e.item.state == state)
                .collect()
        };
        let mut goal: Vec<&ItemWithEvidence> = of(ItemKind::Requirement, ItemState::Active);
        goal.extend(of(ItemKind::Decision, ItemState::Active));
        goal.sort_by_key(|e| (e.item.created_at, e.item.id));

        // The latest closed actions, the confident ones first (#213), like every section.
        let mut done = Vec::new();
        for entry in of(ItemKind::Action, ItemState::Done) {
            let confident = confidence::item_is_confident(self.library, &entry.item)?;
            done.push((confident, entry));
        }
        done.sort_by_key(|(confident, e)| (*confident, e.item.updated_at, e.item.id));
        let done = latest(done, RECENTLY_DONE).into_iter().map(|(_, e)| e);
        let mut state: Vec<&ItemWithEvidence> = of(ItemKind::Decision, ItemState::Active);
        state.extend(of(ItemKind::Action, ItemState::Open));
        state.extend(done);
        state.extend(of(ItemKind::OpenQuestion, ItemState::Open));
        state.sort_by_key(|e| (e.item.created_at, e.item.id));

        let goal = self.items(&goal, false, MAX_FACTS)?;
        let state = self.items(&state, false, MAX_FACTS)?;
        Ok(Some(PageInput {
            page: PageHeader {
                kind: "project".to_owned(),
                name: project.name.trim().to_owned(),
                aliases: project.aliases.clone(),
                description: project.description.trim().to_owned(),
                notes: self.notes(TargetKind::Project, id)?,
            },
            sections: vec![
                SectionInput {
                    key: "goal".to_owned(),
                    facts: goal,
                },
                SectionInput {
                    key: "state".to_owned(),
                    facts: state,
                },
            ],
        }))
    }

    fn person(&mut self, id: Id) -> Result<Option<PageInput>> {
        let person = self.library.person(id)?;
        if person.is_me || person.removed_at.is_some() || person.merged_into_id.is_some() {
            return Ok(None);
        }
        let entries = self.library.items(&ItemFilter {
            owner_id: Some(id),
            kind: Some(ItemKind::Action),
            ..ItemFilter::default()
        })?;
        let all: Vec<&ItemWithEvidence> = entries.iter().collect();
        let open: Vec<&ItemWithEvidence> = entries
            .iter()
            .filter(|e| e.item.state == ItemState::Open)
            .collect();
        let mentions = self.library.person_evidence(id)?;

        let role = self.mentions(&mentions, ROLE_MENTIONS)?;
        let mut work = self.items(&all, true, MAX_FACTS - WORK_MENTIONS)?;
        work.extend(self.mentions(&mentions, WORK_MENTIONS)?);
        let actions = self.items(&open, true, MAX_FACTS)?;
        Ok(Some(PageInput {
            page: PageHeader {
                kind: "person".to_owned(),
                name: person.name.trim().to_owned(),
                aliases: person.aliases.clone(),
                description: person.role.trim().to_owned(),
                notes: self.notes(TargetKind::Person, id)?,
            },
            sections: vec![
                SectionInput {
                    key: "role".to_owned(),
                    facts: role,
                },
                SectionInput {
                    key: "work".to_owned(),
                    facts: work,
                },
                SectionInput {
                    key: "actions".to_owned(),
                    facts: actions,
                },
            ],
        }))
    }
}
