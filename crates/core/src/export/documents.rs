//! The read models of the files: what a meeting, a note, a project page and a person page
//! hold when they are saved, read from the views the app shows ([`source_knowledge`],
//! [`project_page`], [`person_page`]) so that a file says what the page says.

use std::collections::HashMap;

use serde::Serialize;

use crate::knowledge::brief::{
    BriefCitation, BriefEntry, BriefStatement, cite, entry_of, source_numbers,
};
use crate::knowledge::views::pages::{ConfidenceSplit, OverviewView, person_page, project_page};
use crate::knowledge::views::source::source_knowledge;
use crate::knowledge::views::{
    ItemView, PersonView, ProjectView, SourceRow, ViewError, ViewResult,
};
use crate::storage::{DocumentFile, Id, KeyPoint, Library, Role, SourceKind, Timestamp};

/// Who said a line of a transcript.
pub mod speaker {
    /// The microphone track.
    pub const ME: &str = "me";
    /// The system audio.
    pub const OTHERS: &str = "others";
    /// A note typed while recording.
    pub const NOTE: &str = "note";
}

/// A line of a transcript: a segment, or a note typed while recording.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptLine {
    /// `me`, `others` or `note` ([`speaker`]).
    pub speaker: &'static str,
    /// From the start of the meeting.
    pub at_ms: i64,
    /// Where a segment ends; `None` for a note.
    pub end_ms: Option<i64>,
    pub text: String,
}

/// The summary of a meeting's current version.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SummaryDoc {
    /// Markdown, written by a model or edited by the user.
    pub body: String,
    pub key_points: Vec<KeyPoint>,
    /// `user` once the user edited it, else the model that wrote it.
    pub model: String,
    pub language: String,
    pub created_at: Timestamp,
}

/// A quote of an item from the source it is saved with.
#[derive(Debug, Clone, PartialEq)]
pub struct QuoteDoc {
    pub text: String,
    /// For a meeting: where it is said.
    pub at_ms: Option<i64>,
    /// For a document with pages (a PDF): the page it is on, from 1.
    pub page: Option<u32>,
}

/// An item the curator took from a source, with its quotes from that source.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemDoc {
    pub kind: &'static str,
    pub text: String,
    pub state: &'static str,
    pub confident: bool,
    /// For an action: who committed to it.
    pub owner: Option<PersonView>,
    pub due_on: Option<String>,
    pub decided_on: Option<String>,
    pub quotes: Vec<QuoteDoc>,
}

/// A meeting, a note or a document, as its file holds it.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceDoc {
    /// The row the Sources list shows: title, kind, date, length.
    pub row: SourceRow,
    /// The projects it belongs to, by name.
    pub projects: Vec<ProjectView>,
    /// The people it mentions and the owners of its actions, by name; not the user.
    pub people: Vec<PersonView>,
    /// For a meeting: the summary of its current version, when it has one.
    pub summary: Option<SummaryDoc>,
    /// Items first said in it, oldest first: the confident ones and the less certain ones.
    pub items: Vec<ItemDoc>,
    /// For a meeting: the segments and the notes typed while recording, in time order.
    pub transcript: Vec<TranscriptLine>,
    /// For a note or a document: its current text.
    pub text: Option<String>,
    /// For a document: the facts of its file (#433).
    pub file: Option<DocumentFile>,
}

/// A section of an overview with its statements, numbered against the page's sources.
#[derive(Debug, Clone, PartialEq)]
pub struct OverviewDoc {
    /// `goal`, `state`, `role`, `work` or `actions`.
    pub key: String,
    pub statements: Vec<BriefStatement>,
}

/// A project page, as its file holds it: what the brief says, and the overview by
/// section, the description and the archive.
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectDoc {
    pub project: ProjectView,
    pub overview: Vec<OverviewDoc>,
    /// Decisions, requirements, actions and open questions in force, confident.
    pub sections: Vec<(&'static str, Vec<BriefEntry>)>,
    /// The less certain items in force, in the order of the sections.
    pub less_certain: Vec<BriefEntry>,
    /// The people who own its actions or are mentioned in its sources; not the user.
    pub people: Vec<PersonView>,
    /// The sources the citations point to, oldest first, from 1.
    pub sources: Vec<SourceRow>,
}

/// A quote that mentions a person, with its source's number.
#[derive(Debug, Clone, PartialEq)]
pub struct MentionDoc {
    pub quote: String,
    pub citation: BriefCitation,
}

/// A person page, as its file holds it.
#[derive(Debug, Clone, PartialEq)]
pub struct PersonDoc {
    pub person: PersonView,
    pub projects: Vec<ProjectView>,
    pub overview: Vec<OverviewDoc>,
    /// The actions they own, confident, open and closed, oldest first.
    pub actions: Vec<BriefEntry>,
    /// The less certain ones.
    pub less_certain: Vec<BriefEntry>,
    /// Quotes that mention them, the most recent source first.
    pub mentions: Vec<MentionDoc>,
    pub sources: Vec<SourceRow>,
}

/// The overview of a page by section, its statements numbered by `numbers`.
fn overview_doc(overview: Option<&OverviewView>, numbers: &HashMap<&str, u32>) -> Vec<OverviewDoc> {
    overview
        .map(|overview| {
            overview
                .sections
                .iter()
                .map(|section| OverviewDoc {
                    key: section.key.clone(),
                    statements: section
                        .sentences
                        .iter()
                        .map(|sentence| BriefStatement {
                            text: sentence.text.clone(),
                            citations: cite(numbers, &sentence.citations),
                        })
                        .collect(),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A meeting or a note as its file holds it. One in the trash, or unknown, is
/// [`ViewError::SourceNotFound`].
pub fn source_doc(library: &Library, id: Id) -> ViewResult<SourceDoc> {
    let knowledge = source_knowledge(library, id)?;
    let source = library
        .live_source(id)
        .map_err(|_| ViewError::SourceNotFound)?;
    let row = library
        .source_items(&[id])?
        .first()
        .map(SourceRow::from)
        .ok_or(ViewError::SourceNotFound)?;
    let version = library.current_version(id)?;

    // The owners of its actions: the people it names, and the user.
    let me = library.me()?;
    let mut people: HashMap<String, PersonView> = knowledge
        .people
        .iter()
        .map(|person| (person.id.clone(), person.clone()))
        .collect();
    people.insert(me.id.to_string(), PersonView::from(&me));
    let items = knowledge
        .items
        .iter()
        .map(|item| item_doc(item, &people))
        .collect();

    let (mut transcript, mut summary, mut text) = (Vec::new(), None, None);
    match source.kind {
        SourceKind::Meeting => {
            if let Some(version) = &version {
                transcript.extend(library.segments(version.id)?.into_iter().map(|segment| {
                    TranscriptLine {
                        speaker: match segment.role {
                            Role::Me => speaker::ME,
                            Role::Others => speaker::OTHERS,
                        },
                        at_ms: segment.start_ms,
                        end_ms: Some(segment.end_ms),
                        text: segment.text,
                    }
                }));
            }
            transcript.extend(library.recording_notes(id)?.into_iter().map(|note| {
                TranscriptLine {
                    speaker: speaker::NOTE,
                    at_ms: note.at_ms,
                    end_ms: None,
                    text: note.text,
                }
            }));
            // A note goes after what was being said when it was taken, as on the page.
            transcript.sort_by_key(|line| (line.at_ms, line.speaker == speaker::NOTE));
            summary = library.latest_summary(id)?.map(|summary| SummaryDoc {
                body: summary.body,
                key_points: summary.key_points,
                model: summary.model,
                language: summary.language,
                created_at: summary.created_at,
            });
        }
        // A document's text is written as a note's; the bundle copies its file beside it
        // (#433).
        SourceKind::Note | SourceKind::Document => {
            text = Some(version.and_then(|version| version.body).unwrap_or_default());
        }
    }

    let file = match source.kind {
        SourceKind::Document => library.document_file(id)?,
        SourceKind::Meeting | SourceKind::Note => None,
    };

    Ok(SourceDoc {
        row,
        projects: knowledge
            .projects
            .into_iter()
            .map(|linked| linked.project)
            .collect(),
        people: knowledge.people,
        summary,
        items,
        transcript,
        text,
        file,
    })
}

fn item_doc(item: &ItemView, people: &HashMap<String, PersonView>) -> ItemDoc {
    ItemDoc {
        kind: item.kind,
        text: item.text.clone(),
        state: item.state,
        confident: item.confident,
        owner: item
            .owner_id
            .as_ref()
            .and_then(|owner| people.get(owner))
            .cloned(),
        due_on: item.due_on.clone(),
        decided_on: item.decided_on.clone(),
        quotes: item
            .citations
            .iter()
            .map(|citation| QuoteDoc {
                text: citation.quote.clone(),
                at_ms: citation.at_ms,
                page: citation.page,
            })
            .collect(),
    }
}

/// A project page as its file holds it. A merged project reads as the one it went into;
/// a removed one is [`ViewError::ProjectNotFound`].
pub fn project_doc(library: &Library, id: Id) -> ViewResult<ProjectDoc> {
    let page = project_page(library, id)?;
    let numbers = source_numbers(&page.sources);
    // The user owns actions too, though the page's people leave them out.
    let me = PersonView::from(&library.me()?);
    let mut people: HashMap<&str, &PersonView> = page
        .people
        .iter()
        .map(|person| (person.id.as_str(), person))
        .collect();
    people.insert(me.id.as_str(), &me);
    let items: HashMap<&str, &ItemView> = page
        .items
        .iter()
        .map(|item| (item.id.as_str(), item))
        .collect();
    let pick = |ids: &[String]| -> Vec<BriefEntry> {
        ids.iter()
            .filter_map(|id| items.get(id.as_str()))
            .map(|&item| entry_of(item, &numbers, &people))
            .collect()
    };
    let lists: [(&'static str, &ConfidenceSplit); 4] = [
        ("decision", &page.lists.decisions),
        ("requirement", &page.lists.requirements),
        ("action", &page.lists.actions),
        ("openQuestion", &page.lists.questions),
    ];
    Ok(ProjectDoc {
        overview: overview_doc(page.overview.as_ref(), &numbers),
        sections: lists
            .iter()
            .map(|(kind, split)| (*kind, pick(&split.sure)))
            .collect(),
        less_certain: lists
            .iter()
            .flat_map(|(_, split)| pick(&split.unsure))
            .collect(),
        project: page.project.clone(),
        people: page.people.clone(),
        sources: page.sources.clone(),
    })
}

/// A person page as its file holds it. A merged person reads as the one they went into;
/// a removed one is [`ViewError::PersonNotFound`].
pub fn person_doc(library: &Library, id: Id) -> ViewResult<PersonDoc> {
    let page = person_page(library, id)?;
    let numbers = source_numbers(&page.sources);
    // The owner of every action is the person: the file does not say it again.
    let nobody = HashMap::new();
    let (mut actions, mut less_certain) = (Vec::new(), Vec::new());
    for action in &page.actions {
        let entry = entry_of(action, &numbers, &nobody);
        if action.confident {
            actions.push(entry);
        } else {
            less_certain.push(entry);
        }
    }
    let mentions = page
        .mentions
        .iter()
        .filter_map(|citation| {
            numbers
                .get(citation.source_id.as_str())
                .map(|&source| MentionDoc {
                    quote: citation.quote.clone(),
                    citation: BriefCitation {
                        source,
                        at_ms: citation.at_ms,
                    },
                })
        })
        .collect();
    Ok(PersonDoc {
        overview: overview_doc(page.overview.as_ref(), &numbers),
        person: page.person.clone(),
        projects: page.projects.clone(),
        actions,
        less_certain,
        mentions,
        sources: page.sources.clone(),
    })
}
