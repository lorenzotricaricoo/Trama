//! Asking in a kept conversation, and reading it back (#432): the *Ask* screen's core.
//!
//! [`ask_in_conversation`] gathers, asks the model of the `answers` task, and keeps the
//! question with its answer: a new conversation, or a follow-up at the end of one, which
//! sends the model the earlier turns. A question stopped by the user is not kept; one
//! nothing was found for is, with no model call, so the conversation says so after a
//! restart too.
//!
//! [`conversation_view`] reads a conversation back for the screen: each sentence with its
//! citations as the project page shows them (a meeting at the minute, a note at the
//! passage), the sources cited by each turn in the order they are first cited, and the
//! text said there, read from the source as it is now.

use std::collections::HashMap;

use serde::Serialize;

use super::gather::search_text;
use super::{AnswerView, EarlierTurn, Question, Scope, gather_with};
use crate::embed::Meaning;
use crate::jobs::{JobError, SharedLibrary, lock};
use crate::knowledge::views::{CitationView, SourceRow};
use crate::providers::TaskModelClient;
use crate::storage::{
    Conversation, Id, Library, NewTurn, NewTurnCitation, NewTurnSentence, Result, StorageError,
    Timestamp, Turn,
};

/// Characters of a meeting's transcript shown for a citation, from the minute cited.
const MEETING_EXCERPT_CHARS: usize = 280;

/// A kept conversation in the list.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ConversationRow {
    pub id: String,
    /// Its first question, cut.
    pub title: String,
    /// The project its questions are about; `None` for everything, or a project removed
    /// since.
    pub scope_project_id: Option<String>,
    pub scope_name: Option<String>,
    pub questions: u32,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// A sentence of a kept answer, with what it cites.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct TurnSentenceView {
    pub text: String,
    pub citations: Vec<CitationView>,
}

/// A question of a conversation and its answer.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct TurnView {
    pub id: String,
    pub question: String,
    /// Whether the sources answered it.
    pub answered: bool,
    /// The sentences still cited, in reading order. A sentence whose sources were all
    /// deleted for good is gone.
    pub sentences: Vec<TurnSentenceView>,
    /// The sources cited that are not in the trash, in the order they are first cited: a
    /// chip shows its source's position here.
    pub sources: Vec<SourceRow>,
    /// Sentences the model wrote that cited nothing it was given: left out.
    pub left_out: u32,
    /// Nothing was found for it, so no model was asked.
    pub nothing_found: bool,
    /// Whether its search went by meaning too, with the vectors, or by its words only.
    pub searched_by_meaning: bool,
    pub created_at: Timestamp,
}

/// A conversation with its turns, oldest first.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ConversationView {
    #[serde(flatten)]
    pub row: ConversationRow,
    pub turns: Vec<TurnView>,
}

/// The name of a project a conversation is about; `None` when it was removed or merged.
fn scope_name(library: &Library, project: Option<Id>) -> Option<String> {
    let project = library.project(project?).ok()?;
    (project.removed_at.is_none() && project.merged_into_id.is_none()).then_some(project.name)
}

fn row(library: &Library, conversation: &Conversation) -> ConversationRow {
    let scope_name = scope_name(library, conversation.scope_project_id);
    ConversationRow {
        id: conversation.id.to_string(),
        title: conversation.title.clone(),
        scope_project_id: scope_name
            .as_ref()
            .and(conversation.scope_project_id.map(|id| id.to_string())),
        scope_name,
        questions: conversation.questions,
        created_at: conversation.created_at,
        updated_at: conversation.updated_at,
    }
}

/// Every kept conversation, the one with the latest question first.
pub fn conversation_rows(library: &Library) -> Result<Vec<ConversationRow>> {
    Ok(library
        .conversations()?
        .iter()
        .map(|conversation| row(library, conversation))
        .collect())
}

/// The scope a conversation's questions are asked in: its project while it exists.
pub fn conversation_scope(library: &Library, conversation: &Conversation) -> Scope {
    match conversation.scope_project_id {
        Some(project) if scope_name(library, Some(project)).is_some() => Scope::Project(project),
        _ => Scope::Everything,
    }
}

/// What is said at a citation, read from the source as it is now: the transcript from
/// the minute cited, the stretch of a note. Empty when it can't be found.
fn said_at(
    library: &Library,
    citation: &crate::storage::TurnCitation,
    segments: &mut HashMap<Id, Vec<crate::storage::Segment>>,
) -> Result<String> {
    let Some(version) = library.current_version(citation.source_id)? else {
        return Ok(String::new());
    };
    if let (Some(start), Some(end)) = (citation.char_start, citation.char_end) {
        let body = version.body.unwrap_or_default();
        return Ok(body
            .chars()
            .skip(start as usize)
            .take(end.saturating_sub(start) as usize)
            .collect::<String>()
            .trim()
            .to_owned());
    }
    let Some(at) = citation.at_ms else {
        return Ok(String::new());
    };
    if let std::collections::hash_map::Entry::Vacant(entry) = segments.entry(version.id) {
        entry.insert(library.segments(version.id)?);
    }
    let mut text = String::new();
    for segment in segments[&version.id]
        .iter()
        .filter(|segment| segment.end_ms > at)
    {
        if text.chars().count() >= MEETING_EXCERPT_CHARS {
            break;
        }
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(segment.text.trim());
    }
    if text.chars().count() > MEETING_EXCERPT_CHARS {
        text = text.chars().take(MEETING_EXCERPT_CHARS).collect();
        text.push('…');
    }
    Ok(text)
}

/// The page a citation's stretch starts on, for a document with pages (a PDF), as its
/// source is now.
fn page_of(library: &Library, citation: &crate::storage::TurnCitation) -> Result<Option<u32>> {
    let Some(start) = citation.char_start else {
        return Ok(None);
    };
    let Some(version) = library.current_version(citation.source_id)? else {
        return Ok(None);
    };
    let starts = library.document_pages(version.id)?;
    Ok(crate::storage::page_at(&starts, start))
}

fn turn_view(library: &Library, turn: Turn) -> Result<TurnView> {
    let mut order: Vec<Id> = Vec::new();
    for citation in turn.sentences.iter().flat_map(|s| &s.citations) {
        if !order.contains(&citation.source_id) {
            order.push(citation.source_id);
        }
    }
    // In the trash or gone: not listed, and its chips not shown.
    let rows: HashMap<String, SourceRow> = library
        .source_items(&order)?
        .iter()
        .map(|item| {
            let row = SourceRow::from(item);
            (row.id.clone(), row)
        })
        .collect();
    let sources: Vec<SourceRow> = order
        .iter()
        .filter_map(|id| rows.get(&id.to_string()).cloned())
        .collect();
    let mut segments = HashMap::new();
    let mut sentences = Vec::with_capacity(turn.sentences.len());
    for sentence in turn.sentences {
        let mut citations = Vec::with_capacity(sentence.citations.len());
        for citation in &sentence.citations {
            if !rows.contains_key(&citation.source_id.to_string()) {
                continue;
            }
            citations.push(CitationView {
                source_id: citation.source_id.to_string(),
                role: "mentioned",
                at_ms: citation.at_ms,
                quote: said_at(library, citation, &mut segments)?,
                char_start: citation.char_start,
                char_end: citation.char_end,
                page: page_of(library, citation)?,
            });
        }
        sentences.push(TurnSentenceView {
            text: sentence.text,
            citations,
        });
    }
    Ok(TurnView {
        id: turn.id.to_string(),
        question: turn.question,
        answered: turn.answered,
        sentences,
        sources,
        left_out: turn.left_out,
        nothing_found: turn.items_given == 0 && turn.passages_given == 0,
        searched_by_meaning: turn.searched_by_meaning,
        created_at: turn.created_at,
    })
}

/// A conversation with its turns; `None` when there is none with that id.
pub fn conversation_view(library: &Library, id: Id) -> Result<Option<ConversationView>> {
    let Some(conversation) = library.conversation(id)? else {
        return Ok(None);
    };
    let turns = library
        .turns(id)?
        .into_iter()
        .map(|turn| turn_view(library, turn))
        .collect::<Result<_>>()?;
    Ok(Some(ConversationView {
        row: row(library, &conversation),
        turns,
    }))
}

/// The earlier turns of a conversation as the model reads them: each question, and the
/// sentences answered without their citations.
fn earlier_turns(turns: &[Turn]) -> Vec<EarlierTurn> {
    turns
        .iter()
        .map(|turn| EarlierTurn {
            question: turn.question.clone(),
            answer: turn
                .sentences
                .iter()
                .map(|sentence| sentence.text.as_str())
                .collect::<Vec<_>>()
                .join(" "),
        })
        .collect()
}

/// The turn to keep for `answer`.
fn new_turn(question: &str, answer: &AnswerView, model: &TaskModelClient) -> Result<NewTurn> {
    let asked = answer.items_given + answer.passages_given > 0;
    let parse = |id: &str| {
        Id::parse_str(id).map_err(|_| StorageError::Invalid("a citation names no source"))
    };
    let mut sentences = Vec::with_capacity(answer.sentences.len());
    for sentence in &answer.sentences {
        let mut citations = Vec::with_capacity(sentence.citations.len());
        for citation in &sentence.citations {
            citations.push(NewTurnCitation {
                source_id: parse(&citation.source_id)?,
                at_ms: citation.at_ms,
                char_start: citation.char_start,
                char_end: citation.char_end,
                item_id: citation.item_id.as_deref().map(parse).transpose()?,
            });
        }
        sentences.push(NewTurnSentence {
            text: sentence.text.clone(),
            citations,
        });
    }
    Ok(NewTurn {
        question: question.trim().to_owned(),
        answered: answer.answered,
        sentences,
        left_out: u32::try_from(answer.left_out.len()).unwrap_or(u32::MAX),
        items_given: answer.items_given,
        passages_given: answer.passages_given,
        searched_by_meaning: answer.searched_by_meaning,
        provider_id: asked.then_some(model.provider.id),
        model_id: asked.then(|| model.model.model_id.clone()),
        prompt_version: asked.then(|| super::ANSWER_PROMPT_VERSION.to_owned()),
    })
}

/// Asks `text` with `model` and keeps it with its answer: at the end of `conversation`, or
/// in a new conversation about `scope`. A follow-up is asked in its conversation's scope,
/// whatever `scope` says. Returns the conversation's id.
///
/// With `meaning`, the question is searched by meaning too when the vectors are ready
/// ([`crate::embed::Meaning`]); otherwise, or when that fails, by its words only.
///
/// The library is locked to read and to keep, never during the call. When `should_stop`
/// says so after the call, the answer is dropped and the error is `stopped`: the call
/// already made is paid for, but nothing is kept.
pub fn ask_in_conversation(
    library: &SharedLibrary,
    model: &TaskModelClient,
    meaning: Option<&Meaning>,
    conversation: Option<Id>,
    scope: Scope,
    text: &str,
    should_stop: &dyn Fn() -> bool,
) -> std::result::Result<Id, JobError> {
    if text.trim().is_empty() {
        return Err(JobError::permanent("empty_text", "a question is empty"));
    }
    let question = {
        let library = lock(library);
        let (scope, earlier) = match conversation {
            Some(id) => {
                let found = library.conversation(id)?.ok_or(StorageError::NotFound {
                    kind: "conversation",
                    id: id.to_string(),
                })?;
                (
                    conversation_scope(&library, &found),
                    earlier_turns(&library.turns(id)?),
                )
            }
            None => (scope, Vec::new()),
        };
        Question {
            text: text.trim().to_owned(),
            scope,
            earlier,
        }
    };
    // The question embedded with the library unlocked.
    let near = meaning
        .and_then(|meaning| meaning.near(library, &search_text(&question.text, &question.earlier)));
    if should_stop() {
        return Err(JobError::stopped());
    }
    let gathered = gather_with(&lock(library), &question, near.as_deref())?;
    let answer = super::ask(model, &question, &gathered)?;
    if should_stop() {
        return Err(JobError::stopped());
    }
    let turn = new_turn(text, &answer, model)?;
    let mut library = lock(library);
    match conversation {
        Some(id) => {
            library.add_turn(id, &turn)?;
            Ok(id)
        }
        None => {
            let project = match question.scope {
                Scope::Everything => None,
                Scope::Project(project) => Some(project),
            };
            Ok(library.start_conversation(project, &turn)?.0.id)
        }
    }
}
