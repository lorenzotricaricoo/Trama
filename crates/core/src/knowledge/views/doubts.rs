//! The cards of the Doubts screen (ADR 0009, "Doubts"): each doubt waiting, read from the
//! changes its proposal would make, with its quotes, its sources and what the picker of
//! another answer (#148) leaves out or starts with.
//!
//! [`cards`] reads every doubt waiting and what they need in a fixed number of
//! statements, whatever their number.

use std::collections::{HashMap, HashSet};

use serde::Serialize;
use serde_json::Value;

use super::{CitationView, Citations, Directory, SourceRow, kind_str};
use crate::storage::{
    Doubt, DoubtKind, DoubtOption, DoubtState, Evidence, Id, Item, Library, Operation,
    ProposedChange, Result, Timestamp, proposed_project_name,
};

/// A project as a doubt proposes it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ProposedProjectView {
    pub name: String,
    pub description: String,
    pub icon: Option<String>,
    #[cfg_attr(feature = "specta", specta(type = Option<super::unions::ProjectColor>))]
    pub color: Option<String>,
}

/// One of two projects that may be the same (`same_project`), with the quotes from its
/// sources.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ProjectSideView {
    pub id: String,
    #[serde(flatten)]
    pub project: ProposedProjectView,
    pub quotes: Vec<CitationView>,
}

/// What a doubt is about, read from the changes its proposal would make.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct DoubtSubjectView {
    /// The statement, the person or the action the question is about.
    pub text: Option<String>,
    /// The other side: the known item it updates or replaces, the new statement about an
    /// action, the known person they may be.
    pub other: Option<String>,
    /// `decision`, `action`, `requirement` or `openQuestion`.
    #[cfg_attr(feature = "specta", specta(type = Option<super::unions::ItemKind>))]
    pub item_kind: Option<&'static str>,
    /// For an item: the proposal updates a known item rather than adding one.
    pub updates: bool,
    /// For a new project, or the project of an assignment.
    pub project: Option<ProposedProjectView>,
    /// For two projects that may be the same: the one that would be merged, then the one
    /// it would be merged into.
    pub projects: Vec<ProjectSideView>,
    /// For an action: the maintenance pass asks because nobody mentions it any more (is it
    /// still open?), rather than because a source says it is done.
    pub stale: bool,
    /// For a stale action: when the newest source quoting it happened.
    pub quiet_since: Option<Timestamp>,
    /// For a stale action: whole days since then, at least one, when the cards were read.
    pub quiet_days: Option<u32>,
    /// The people or projects the picker of another answer (#148) leaves out: those the
    /// question is about, and the projects the source already belongs to.
    pub excluded: Vec<String>,
    /// The projects the picker starts with ticked: for an assignment, the proposed one, so
    /// "it belongs to both" is one more tick.
    pub preselected: Vec<String>,
}

/// One answer on a card.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct DoubtOptionView {
    /// `yes`, `no`, `person:<id>`, `project:<id>`, or for a stale action `open`, `done`
    /// and `dropped`.
    pub key: String,
    /// For `person:<id>`: their name.
    pub person: Option<String>,
    /// For `project:<id>`: its name.
    pub project: Option<String>,
}

/// A card of the Doubts screen.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct DoubtCardView {
    pub id: String,
    /// `newProject`, `assignment`, `samePerson`, `sameProject`, `item`, `closeAction` or
    /// `replaceDecision`.
    #[cfg_attr(feature = "specta", specta(type = super::unions::DoubtKind))]
    pub kind: &'static str,
    /// `open` or `skipped`.
    #[cfg_attr(feature = "specta", specta(type = super::unions::DoubtState))]
    pub state: &'static str,
    pub created_at: Timestamp,
    pub confidence: Option<f64>,
    pub source: Option<SourceRow>,
    /// Why the curator has a doubt: the quotes, with their moment or passage.
    pub quotes: Vec<CitationView>,
    /// The sources of the quotes, which may be several for a doubt of the maintenance
    /// pass.
    pub sources: Vec<SourceRow>,
    /// The key of the option the curator proposes.
    pub proposal: String,
    pub options: Vec<DoubtOptionView>,
    pub subject: DoubtSubjectView,
    /// The other waiting doubts an answer to this one answers too (`new_project` doubts
    /// proposing the same project for other sources), so the screen can set them aside
    /// while the answer is on its way.
    pub together: Vec<String>,
}

/// The name of a doubt's kind in the payloads.
pub const fn kind_name(kind: DoubtKind) -> &'static str {
    match kind {
        DoubtKind::NewProject => "newProject",
        DoubtKind::Assignment => "assignment",
        DoubtKind::SamePerson => "samePerson",
        DoubtKind::SameProject => "sameProject",
        DoubtKind::Item => "item",
        DoubtKind::CloseAction => "closeAction",
        DoubtKind::ReplaceDecision => "replaceDecision",
    }
}

fn text_of(change: &ProposedChange, key: &str) -> Option<String> {
    change
        .after
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_owned)
}

fn id_of(change: &ProposedChange, key: &str) -> Option<Id> {
    text_of(change, key).and_then(|id| Id::parse_str(&id).ok())
}

fn item_kind_of(change: &ProposedChange) -> Option<&'static str> {
    match text_of(change, "kind")?.as_str() {
        "decision" => Some("decision"),
        "action" => Some("action"),
        "requirement" => Some("requirement"),
        "open_question" | "openQuestion" => Some("openQuestion"),
        _ => None,
    }
}

/// The first change of an option.
fn first<'a>(doubt: &'a Doubt, key: &str) -> Option<&'a ProposedChange> {
    doubt
        .question
        .options
        .iter()
        .find(|option| option.key == key)?
        .changes
        .first()
}

fn proposal(doubt: &Doubt) -> Option<&ProposedChange> {
    first(doubt, &doubt.question.proposal)
}

/// A doubt's quotes as the citations read them.
fn quotes_of(doubt: &Doubt) -> Vec<Evidence> {
    doubt
        .evidence
        .iter()
        .map(|quote| Evidence {
            id: Id::nil(),
            item_id: None,
            person_id: None,
            change_id: None,
            role: quote.role,
            version_id: quote.version_id,
            segment_id: quote.segment_id,
            recording_note_id: quote.recording_note_id,
            char_start: quote.char_start,
            char_end: quote.char_end,
            quote: quote.quote.clone(),
            created_at: doubt.created_at,
        })
        .collect()
}

/// The ids of the items the doubts' options name: those they update, and those that
/// replace a decision.
fn item_ids(doubts: &[Doubt]) -> Vec<Id> {
    let mut ids = HashSet::new();
    for doubt in doubts {
        let Some(change) = proposal(doubt) else {
            continue;
        };
        ids.extend(change.target_id);
        ids.extend(id_of(change, "replaced_by_id"));
    }
    ids.into_iter().collect()
}

/// What every card needs, read in bulk.
struct Read {
    directory: Directory,
    citations: Citations,
    items: HashMap<Id, Item>,
    /// Source → its list row, unless it is in the trash.
    sources: HashMap<Id, SourceRow>,
    /// Source → the projects it belongs to (merges followed), oldest assignment first.
    projects: HashMap<Id, Vec<Id>>,
    now: Timestamp,
}

/// A day, in milliseconds.
const DAY_MS: i64 = 86_400_000;

/// Whole days from `at` to `now`, at least one.
fn days_since(at: Timestamp, now: Timestamp) -> u32 {
    u32::try_from(((now - at) / DAY_MS).max(1)).unwrap_or(u32::MAX)
}

impl Read {
    fn project_preview(&self, id: Id) -> Option<ProposedProjectView> {
        let project = self.directory.live_project(id)?;
        Some(ProposedProjectView {
            name: project.name.clone(),
            description: project.description.clone(),
            icon: project.icon.clone(),
            color: project.color.map(|c| c.as_str().to_owned()),
        })
    }

    fn person_name(&self, id: Id) -> Option<String> {
        self.directory
            .live_person(id)
            .map(|person| person.name.clone())
    }

    /// The known item a change is about.
    fn item_text(&self, id: Option<Id>) -> Option<(String, &'static str)> {
        let item = self.items.get(&id?)?;
        Some((item.text.clone(), kind_str(item.kind)))
    }

    /// The project at the end of the merges of a known project.
    fn project_root(&self, id: Id) -> Option<Id> {
        self.directory
            .project(id)
            .map(|_| self.directory.project_root(id))
    }

    /// The person at the end of the merges of a known person.
    fn person_root(&self, id: Id) -> Option<Id> {
        self.directory
            .person(id)
            .map(|_| self.directory.person_root(id))
    }

    /// The projects a source belongs to, merges followed.
    fn source_projects(&self, source_id: &str) -> &[Id] {
        Id::parse_str(source_id)
            .ok()
            .and_then(|id| self.projects.get(&id))
            .map_or(&[], Vec::as_slice)
    }

    /// The two projects of a `same_project` doubt, each with the quotes from its own
    /// sources.
    fn project_sides(
        &self,
        change: &ProposedChange,
        quotes: &[CitationView],
    ) -> Vec<ProjectSideView> {
        let (Some(merged), Some(into)) = (change.target_id, id_of(change, "merged_into_id")) else {
            return Vec::new();
        };
        let mut sides = Vec::new();
        for id in [merged, into] {
            let Some(project) = self.project_preview(id) else {
                return Vec::new();
            };
            sides.push(ProjectSideView {
                id: id.to_string(),
                project,
                quotes: Vec::new(),
            });
        }
        for quote in quotes {
            let projects = self.source_projects(&quote.source_id);
            if let Some(side) = [merged, into].iter().position(|id| projects.contains(id)) {
                sides[side].quotes.push(quote.clone());
            }
        }
        sides
    }

    fn subject(
        &self,
        doubt: &Doubt,
        quotes: &[CitationView],
        sources: &[SourceRow],
    ) -> DoubtSubjectView {
        let mut subject = DoubtSubjectView::default();
        let Some(change) = proposal(doubt) else {
            return subject;
        };
        match doubt.kind {
            DoubtKind::NewProject => {
                subject.project = Some(ProposedProjectView {
                    name: text_of(change, "name").unwrap_or_default(),
                    description: text_of(change, "description").unwrap_or_default(),
                    icon: text_of(change, "icon"),
                    color: text_of(change, "color"),
                });
            }
            DoubtKind::Assignment => {
                subject.project =
                    id_of(change, "project_id").and_then(|id| self.project_preview(id));
            }
            DoubtKind::SamePerson => {
                subject.text = change.target_id.and_then(|id| self.person_name(id));
                subject.other = id_of(change, "merged_into_id").and_then(|id| self.person_name(id));
            }
            DoubtKind::SameProject => {
                subject.projects = self.project_sides(change, quotes);
                subject.text = subject.projects.first().map(|p| p.project.name.clone());
                subject.other = subject.projects.get(1).map(|p| p.project.name.clone());
            }
            DoubtKind::Item => {
                if change.operation == Operation::Create {
                    subject.text = text_of(change, "text");
                    subject.item_kind = item_kind_of(change);
                } else {
                    subject.updates = true;
                    let known = self.item_text(change.target_id);
                    let own = first(doubt, "no");
                    subject.text = text_of(change, "text")
                        .or_else(|| own.and_then(|own| text_of(own, "text")))
                        .or_else(|| doubt.evidence.first().map(|e| e.quote.clone()));
                    subject.item_kind = known
                        .as_ref()
                        .map(|(_, kind)| *kind)
                        .or_else(|| own.and_then(item_kind_of));
                    subject.other = known.map(|(text, _)| text);
                }
            }
            DoubtKind::CloseAction => {
                let known = self.item_text(change.target_id);
                subject.item_kind = Some("action");
                subject.text = known.map(|(text, _)| text);
                subject.stale = doubt.curation_id.is_none();
                if subject.stale {
                    subject.quiet_since = sources.iter().map(|s| s.occurred_at).max();
                    subject.quiet_days = subject.quiet_since.map(|at| days_since(at, self.now));
                } else {
                    subject.other = first(doubt, "no").and_then(|own| text_of(own, "text"));
                }
            }
            DoubtKind::ReplaceDecision => {
                subject.item_kind = Some("decision");
                subject.other = self.item_text(change.target_id).map(|(text, _)| text);
                subject.text = self
                    .item_text(id_of(change, "replaced_by_id"))
                    .map(|(text, _)| text)
                    .or_else(|| doubt.evidence.first().map(|e| e.quote.clone()));
            }
        }
        subject
    }

    /// The proposed project of an assignment, as the picker starts with it ticked.
    fn preselected(&self, doubt: &Doubt) -> Vec<String> {
        if doubt.kind != DoubtKind::Assignment {
            return Vec::new();
        }
        proposal(doubt)
            .and_then(|change| id_of(change, "project_id"))
            .and_then(|id| self.project_root(id))
            .map(|id| vec![id.to_string()])
            .unwrap_or_default()
    }

    /// What the picker of another answer leaves out (#148): the people or projects the
    /// options name (merges followed), and for an assignment or a new project the projects
    /// the source already belongs to.
    fn excluded(&self, doubt: &Doubt, source_id: Option<&str>) -> Vec<String> {
        let mut ids: Vec<Id> = Vec::new();
        let mut add = |id: Id| {
            if !ids.contains(&id) {
                ids.push(id);
            }
        };
        for change in doubt.question.options.iter().flat_map(|o| &o.changes) {
            let named = [change.target_id, id_of(change, "merged_into_id")];
            match doubt.kind {
                DoubtKind::SamePerson => {
                    for id in named.into_iter().flatten() {
                        self.person_root(id).into_iter().for_each(&mut add);
                    }
                }
                DoubtKind::SameProject => {
                    for id in named.into_iter().flatten() {
                        self.project_root(id).into_iter().for_each(&mut add);
                    }
                }
                _ => {}
            }
        }
        if matches!(doubt.kind, DoubtKind::Assignment | DoubtKind::NewProject)
            && let Some(source) = source_id
        {
            self.source_projects(source)
                .iter()
                .copied()
                .for_each(&mut add);
        }
        ids.iter().map(Id::to_string).collect()
    }

    fn option(&self, option: &DoubtOption) -> DoubtOptionView {
        let person = option
            .key
            .strip_prefix("person:")
            .and_then(|id| Id::parse_str(id).ok())
            .and_then(|id| self.person_name(id));
        let project = option
            .key
            .strip_prefix("project:")
            .and_then(|id| Id::parse_str(id).ok())
            .and_then(|id| self.project_preview(id))
            .map(|project| project.name);
        DoubtOptionView {
            key: option.key.clone(),
            person,
            project,
        }
    }

    /// The source a doubt is about: the one its first quote comes from, or the one the
    /// curator was reading when it asked (`version` of its run).
    fn card(&self, doubt: &Doubt, run_version: Option<Id>) -> DoubtCardView {
        let evidence = quotes_of(doubt);
        let quotes: Vec<CitationView> = evidence
            .iter()
            .filter_map(|quote| self.citations.citation(quote))
            .collect();
        let version = doubt.evidence.first().map(|e| e.version_id).or(run_version);
        let source = version
            .and_then(|version| self.citations.source_of(version))
            .and_then(|id| self.sources.get(&id))
            .cloned();
        let mut ids: Vec<Id> = Vec::new();
        for quote in &quotes {
            if let Ok(id) = Id::parse_str(&quote.source_id)
                && !ids.contains(&id)
            {
                ids.push(id);
            }
        }
        let sources: Vec<SourceRow> = ids
            .iter()
            .filter_map(|id| self.sources.get(id))
            .cloned()
            .collect();
        let mut subject = self.subject(doubt, &quotes, &sources);
        subject.excluded = self.excluded(doubt, source.as_ref().map(|s| s.id.as_str()));
        subject.preselected = self.preselected(doubt);
        DoubtCardView {
            id: doubt.id.to_string(),
            kind: kind_name(doubt.kind),
            state: if doubt.state == DoubtState::Skipped {
                "skipped"
            } else {
                "open"
            },
            created_at: doubt.created_at,
            confidence: doubt.question.confidence,
            source,
            quotes,
            sources,
            proposal: doubt.question.proposal.clone(),
            options: doubt
                .question
                .options
                .iter()
                .map(|option| self.option(option))
                .collect(),
            subject,
            together: Vec::new(),
        }
    }
}

/// The doubts waiting, open or skipped, oldest first, as cards. A storage error fails the
/// whole read: a card that could not be read is not shown as one without quotes.
pub fn cards(library: &Library) -> Result<Vec<DoubtCardView>> {
    let doubts = library.pending_doubts()?;
    let directory = Directory::read(library)?;
    let evidence: Vec<Evidence> = doubts.iter().flat_map(quotes_of).collect();
    let mut citations = Citations::new();
    citations.read(library, &evidence)?;

    // The run each doubt without quotes was asked in, for the version it was reading.
    let runs: Vec<Id> = doubts
        .iter()
        .filter(|doubt| doubt.evidence.is_empty())
        .filter_map(|doubt| doubt.curation_id)
        .collect();
    let runs = library.curations_by_ids(&runs)?;
    let run_version = |doubt: &Doubt| {
        doubt
            .curation_id
            .and_then(|id| runs.get(&id))
            .map(|run| run.version_id)
    };
    citations.read_versions(library, doubts.iter().filter_map(run_version))?;

    let items: HashMap<Id, Item> = library
        .items_by_ids(&item_ids(&doubts))?
        .into_iter()
        .map(|item| (item.id, item))
        .collect();

    // Every source a card shows: the doubt's own, and those of its quotes.
    let mut source_ids: Vec<Id> = evidence
        .iter()
        .filter_map(|quote| citations.source_of(quote.version_id))
        .collect();
    for doubt in &doubts {
        let version = doubt
            .evidence
            .first()
            .map(|e| e.version_id)
            .or_else(|| run_version(doubt));
        source_ids.extend(version.and_then(|version| citations.source_of(version)));
    }
    let source_ids: Vec<Id> = source_ids
        .into_iter()
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let sources: HashMap<Id, SourceRow> = library
        .source_items(&source_ids)?
        .iter()
        .map(|item| (item.source.id, SourceRow::from(item)))
        .collect();
    let mut projects: HashMap<Id, Vec<Id>> = HashMap::new();
    for assignment in library.assignments_of(&source_ids)? {
        projects
            .entry(assignment.source_id)
            .or_default()
            .push(directory.project_root(assignment.project_id));
    }

    let read = Read {
        directory,
        citations,
        items,
        sources,
        projects,
        now: library.now(),
    };
    // The doubts answered together: `new_project` doubts proposing the same name, as
    // `Library::answer_doubt` picks them among the waiting ones.
    let names: Vec<Option<String>> = doubts
        .iter()
        .map(|doubt| {
            (doubt.kind == DoubtKind::NewProject)
                .then(|| proposed_project_name(&doubt.question))
                .flatten()
        })
        .collect();
    Ok(doubts
        .iter()
        .zip(&names)
        .map(|(doubt, name)| {
            let mut card = read.card(doubt, run_version(doubt));
            if let Some(name) = name {
                card.together = doubts
                    .iter()
                    .zip(&names)
                    .filter(|(other, other_name)| {
                        other.id != doubt.id && other_name.as_ref() == Some(name)
                    })
                    .map(|(other, _)| other.id.to_string())
                    .collect();
            }
            card
        })
        .collect())
}
