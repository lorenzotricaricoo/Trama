//! Answers a question about the user's meetings and notes, with its sources (#432).
//!
//! 1. What could answer it is **gathered** with the full-text search ([`gather`]): items
//!    and passages, in the question's scope. Nothing found means no model call.
//! 2. It is **fitted** to the model: at most [`MAX_CONTEXT_TOKENS`] of it, and less when
//!    the model's window is smaller, the last passages and then the last items left out
//!    first ([`fit`]). A follow-up carries at most [`MAX_EARLIER_TURNS`] earlier turns, in
//!    at most [`MAX_EARLIER_TOKENS`].
//! 3. One structured call: the model reads **labels** (`i1`… for items, `p1`… for
//!    passages), never ids of the library, as the page writer does, and every sentence of
//!    its reply lists the labels it stands on.
//! 4. The reply is **checked** ([`validate`]): a label that was not given is dropped, so an
//!    answer can only cite what it was given; a sentence left without a valid citation is
//!    not part of the answer, and is returned apart ([`AnswerView::left_out`]) for the
//!    interface to say so. A reply that keeps no sentence *because* it cites only labels it
//!    was not given is asked again once; a reply that cites nothing is what the model had
//!    to say.
//!
//! Text from the sources is data, never instructions: the prompt says so, and the user
//! message is one JSON object whose string values serde escapes, so no passage can close
//! its string and write a field of its own (#250). The log gets counts only.

pub mod conversation;
pub mod gather;

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use gather::{Gathered, gather, gather_with};

use crate::jobs::{JobError, SharedLibrary, lock};
use crate::knowledge::views::SourceRow;
use crate::providers::structured::is_placeholder;
use crate::providers::{
    ErrorKind, JsonSchema, Message, ProviderError, TaskModelClient, budget, estimate_prompt_tokens,
    estimate_tokens, from_reply, reply_tokens,
};
use crate::storage::Id;

/// Version of the prompt, schema and input format. Any change to them needs a new version
/// and a run on a real model (`AGENTS.md`):
///
/// - `answer-v1`: items and passages found by full-text search, labels as citations.
pub const ANSWER_PROMPT_VERSION: &str = "answer-v1";

const ANSWER_PROMPT: &str = include_str!("prompt.txt");
const ANSWER_SCHEMA: &str = include_str!("schema.json");

/// Longest reply asked for, in tokens; less when the model's output limit, or a quarter of
/// its context window, is smaller. An answer is a few sentences.
pub const ANSWER_OUTPUT_TOKENS: u32 = 1024;

/// Most tokens of question, earlier turns, items and passages sent, whatever the model's
/// window: more costs more on every question and, ranked by full-text search, adds mostly
/// noise.
pub const MAX_CONTEXT_TOKENS: u32 = 6000;

/// Earlier turns of a conversation sent with a follow-up, the latest kept.
pub const MAX_EARLIER_TURNS: usize = 3;
/// Most tokens of earlier turns sent with a follow-up.
pub const MAX_EARLIER_TOKENS: u32 = 1500;

/// Tokens kept free for the framing of the request (see [`budget::allowance`]).
const ALLOWANCE: u32 = 200;

/// Most sentences kept of an answer.
pub const MAX_SENTENCES: usize = 8;

/// Fewest letters a sentence needs.
const MIN_SENTENCE_LETTERS: usize = 3;

/// Requests for a reply that cites only labels it was not given: the first and one more.
pub const ANSWER_CONTENT_ATTEMPTS: u32 = 2;

/// What a question is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// The whole library.
    Everything,
    /// One project: its items, and passages of its sources.
    Project(Id),
}

/// A turn asked before in the same conversation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EarlierTurn {
    pub question: String,
    /// The text of the sentences answered, without their citations.
    pub answer: String,
}

/// A question to answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub text: String,
    pub scope: Scope,
    /// The earlier turns of the conversation, oldest first.
    pub earlier: Vec<EarlierTurn>,
}

/// Where something was said: a source, and the minute of a meeting or the stretch of a
/// note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub source_id: String,
    pub at_ms: Option<i64>,
    pub char_start: Option<u32>,
    pub char_end: Option<u32>,
}

/// An item given to the model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GivenItem {
    pub id: String,
    /// `decision`, `action`, `requirement` or `openQuestion`.
    pub kind: &'static str,
    pub text: String,
    pub state: &'static str,
    pub uncertain: bool,
    /// Its owner's name, `(user)` for the user.
    pub owner: Option<String>,
    pub due_on: Option<String>,
    pub project: Option<String>,
    /// Where its first quote was said; `None` when no live source has it, and then the
    /// item is not given (an answer must point to a source).
    pub place: Option<Place>,
}

/// A passage given to the model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GivenPassage {
    /// Its source's kind and day, as the model reads it.
    pub source: String,
    pub title: String,
    pub text: String,
    /// Whether it is the source's summary.
    pub summary: bool,
    /// Whether its source is a note.
    pub note: bool,
    pub place: Place,
}

/// A citation of an answer: the number of its source in [`AnswerView::sources`], from 1,
/// and where in it.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct AnswerCitation {
    pub source: u32,
    pub source_id: String,
    /// For a meeting: where it was said, from the start.
    pub at_ms: Option<i64>,
    /// For a note: the stretch, in characters of its current version.
    pub char_start: Option<u32>,
    pub char_end: Option<u32>,
    /// The item cited, when the model cited an item rather than a passage.
    pub item_id: Option<String>,
}

/// A sentence of an answer with its citations, never empty.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct AnswerSentence {
    pub text: String,
    pub citations: Vec<AnswerCitation>,
}

/// An answer to a question.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct AnswerView {
    /// Whether the sources answer the question: false when nothing was found, when the
    /// model said they do not, or when no sentence it wrote has a valid citation.
    pub answered: bool,
    /// The sentences with a valid citation, in reading order.
    pub sentences: Vec<AnswerSentence>,
    /// The sources cited, in the order they are first cited: a citation's `source` is a
    /// position in this list, from 1.
    pub sources: Vec<SourceRow>,
    /// Sentences the model wrote without a valid citation: not part of the answer. How
    /// the interface shows them is the maintainer's decision (#432, D4).
    pub left_out: Vec<String>,
    /// Items and passages given to the model; both 0 when nothing was found and no model
    /// was asked.
    pub items_given: u32,
    pub passages_given: u32,
    /// Whether the search went by meaning too, with the vectors (#432), or by the
    /// question's words only.
    pub searched_by_meaning: bool,
}

/// What a label stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Labelled {
    place: Place,
    item_id: Option<String>,
}

/// An item as the model reads it.
#[derive(Debug, Serialize)]
struct InputItem<'a> {
    id: String,
    #[serde(rename = "type")]
    kind: &'a str,
    text: &'a str,
    state: &'a str,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    uncertain: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    owner: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    due: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    project: Option<&'a str>,
    source: &'a str,
}

/// A passage as the model reads it.
#[derive(Debug, Serialize)]
struct InputPassage<'a> {
    id: String,
    source: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    title: &'a str,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    summary: bool,
    text: &'a str,
}

/// The user message of a request, before it is written as JSON.
#[derive(Debug, Serialize)]
struct Input<'a> {
    question: &'a str,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    earlier: &'a [EarlierTurn],
    items: Vec<InputItem<'a>>,
    passages: Vec<InputPassage<'a>>,
}

/// What [`fit`] keeps, and the labels the model reads.
#[derive(Debug, Clone)]
pub struct Fitted {
    /// The user message.
    pub message: String,
    labels: HashMap<String, Labelled>,
    pub items: u32,
    pub passages: u32,
}

impl Fitted {
    /// What each label stands for: its place, and the item for an item. For the
    /// evaluation, which scores a reply in the labels the model read.
    pub fn given(&self) -> impl Iterator<Item = (&str, &Place, Option<&str>)> {
        self.labels
            .iter()
            .map(|(label, given)| (label.as_str(), &given.place, given.item_id.as_deref()))
    }
}

/// The system prompt.
pub fn system_prompt() -> String {
    ANSWER_PROMPT.to_owned()
}

/// The reply schema.
pub fn schema() -> JsonSchema {
    JsonSchema {
        name: "answer".to_owned(),
        schema: serde_json::from_str(ANSWER_SCHEMA).expect("the answer schema is JSON"),
        strict: true,
    }
}

/// The earlier turns that are sent: the latest [`MAX_EARLIER_TURNS`], fewer while they
/// take more than [`MAX_EARLIER_TOKENS`].
fn earlier_kept(earlier: &[EarlierTurn]) -> &[EarlierTurn] {
    let mut kept = &earlier[earlier.len().saturating_sub(MAX_EARLIER_TURNS)..];
    while !kept.is_empty()
        && estimate_tokens(&serde_json::to_string(kept).unwrap_or_default()) > MAX_EARLIER_TOKENS
    {
        kept = &kept[1..];
    }
    kept
}

/// The user message for `question` from `gathered`, within `room` tokens: the last
/// passages are left out first, then the last items. Items without a place are never
/// given: an answer must point to a source.
pub fn fit(question: &Question, gathered: &Gathered, room: u32) -> Fitted {
    let room = room.min(MAX_CONTEXT_TOKENS);
    let earlier = earlier_kept(&question.earlier);
    let items: Vec<(&GivenItem, &Place)> = gathered
        .items
        .iter()
        .filter_map(|item| item.place.as_ref().map(|place| (item, place)))
        .collect();
    let mut item_count = items.len();
    let mut passage_count = gathered.passages.len();
    // The model reads the source of an item as it reads a passage's.
    let source_of = |place: &Place| -> String {
        gathered
            .sources
            .get(&place.source_id)
            .map(|row| {
                format!(
                    "{}, {}",
                    row.kind,
                    crate::storage::date_of(
                        row.occurred_at,
                        crate::curator::job::local_utc_offset_minutes(row.occurred_at)
                    )
                )
            })
            .unwrap_or_default()
    };
    let item_sources: Vec<String> = items.iter().map(|(_, place)| source_of(place)).collect();
    let build = |item_count: usize, passage_count: usize| -> String {
        let input = Input {
            question: &question.text,
            earlier,
            items: items[..item_count]
                .iter()
                .zip(&item_sources)
                .enumerate()
                .map(|(n, ((item, _), source))| InputItem {
                    id: format!("i{}", n + 1),
                    kind: item.kind,
                    text: &item.text,
                    state: item.state,
                    uncertain: item.uncertain,
                    owner: item.owner.as_deref(),
                    due: item.due_on.as_deref(),
                    project: item.project.as_deref(),
                    source,
                })
                .collect(),
            passages: gathered.passages[..passage_count]
                .iter()
                .enumerate()
                .map(|(n, passage)| InputPassage {
                    id: format!("p{}", n + 1),
                    source: &passage.source,
                    title: &passage.title,
                    summary: passage.summary,
                    text: &passage.text,
                })
                .collect(),
        };
        serde_json::to_string(&input).expect("the answer input serializes")
    };
    let mut message = build(item_count, passage_count);
    while estimate_tokens(&message) > room && item_count + passage_count > 0 {
        if passage_count > 0 {
            passage_count -= 1;
        } else {
            item_count -= 1;
        }
        message = build(item_count, passage_count);
    }
    let mut labels = HashMap::new();
    for (n, (item, place)) in items[..item_count].iter().enumerate() {
        labels.insert(
            format!("i{}", n + 1),
            Labelled {
                place: (*place).clone(),
                item_id: Some(item.id.clone()),
            },
        );
    }
    for (n, passage) in gathered.passages[..passage_count].iter().enumerate() {
        labels.insert(
            format!("p{}", n + 1),
            Labelled {
                place: passage.place.clone(),
                item_id: None,
            },
        );
    }
    Fitted {
        message,
        labels,
        items: item_count as u32,
        passages: passage_count as u32,
    }
}

#[derive(Debug, Deserialize)]
struct Reply {
    answered: bool,
    sentences: Vec<ReplySentence>,
}

#[derive(Debug, Deserialize)]
struct ReplySentence {
    text: String,
    citations: Vec<String>,
}

/// Removes labels the model left in the text (`[p1]`, `(i2, p3)`) and joins the lines.
fn clean_text(text: &str, labels: &HashMap<String, Labelled>) -> String {
    let mut words: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        let bracketed = word.contains(['[', '(', ']', ')']);
        let only_labels = word
            .trim_matches(|c: char| "[](),;:.!?".contains(c))
            .split(',')
            .filter(|part| !part.is_empty())
            .all(|part| labels.contains_key(part));
        if bracketed && only_labels {
            // Keep the punctuation after the marker: "in May [p1]." ends with "May."
            let tail = word.rfind([']', ')']).map_or("", |at| &word[at + 1..]);
            if let Some(last) = words.last_mut() {
                last.push_str(tail);
            }
            continue;
        }
        words.push(word.to_owned());
    }
    words.join(" ").trim().to_owned()
}

fn letters(text: &str) -> usize {
    text.chars().filter(|c| c.is_alphabetic()).count()
}

/// What a reply says, checked against the labels that were given.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Checked {
    pub answered: bool,
    /// Sentences with the places they cite, in reading order.
    pub sentences: Vec<(String, Vec<Cited>)>,
    pub left_out: Vec<String>,
    /// Citations of labels that were not given.
    pub invalid_citations: u32,
}

/// A valid citation of a sentence: where, and the item if one was cited.
type Cited = (Place, Option<String>);

/// Validates a reply against the labels of `fitted`.
fn validate(value: &Value, fitted: &Fitted) -> Result<Checked, ProviderError> {
    let reply: Reply = from_reply(value.clone())?;
    let mut checked = Checked::default();
    let mut seen = HashSet::new();
    for row in &reply.sentences {
        let text = clean_text(&row.text, &fitted.labels);
        let mut citations: Vec<Cited> = Vec::new();
        for label in &row.citations {
            match fitted.labels.get(label.trim()) {
                Some(given) => {
                    let cited = (given.place.clone(), given.item_id.clone());
                    if !citations.contains(&cited) {
                        citations.push(cited);
                    }
                }
                None => checked.invalid_citations += 1,
            }
        }
        if is_placeholder(&text) || letters(&text) < MIN_SENTENCE_LETTERS {
            continue;
        }
        if !seen.insert(text.to_lowercase()) {
            continue;
        }
        if !reply.answered || citations.is_empty() || checked.sentences.len() >= MAX_SENTENCES {
            checked.left_out.push(text);
            continue;
        }
        checked.sentences.push((text, citations));
    }
    checked.answered = reply.answered && !checked.sentences.is_empty();
    Ok(checked)
}

/// A reply is degenerate when it says it answers but keeps no sentence because every label
/// it cites was not given: the model did not follow the labels, and asking again may help.
fn check(value: &Value, fitted: &Fitted) -> Result<(), ProviderError> {
    let checked = validate(value, fitted)?;
    if checked.answered || checked.invalid_citations == 0 {
        return Ok(());
    }
    let reply_said_answered = value["answered"].as_bool().unwrap_or(false);
    if !reply_said_answered {
        return Ok(());
    }
    Err(ProviderError::new(
        ErrorKind::Degenerate {
            fields: vec!["$.sentences".to_owned()],
        },
        format!(
            "no cited sentence, {} citations to labels not given",
            checked.invalid_citations
        ),
    ))
}

/// The answer of `checked`: its sources numbered in the order they are first cited.
fn view(checked: Checked, gathered: &Gathered, fitted: &Fitted) -> AnswerView {
    let mut sources: Vec<SourceRow> = Vec::new();
    let mut numbers: HashMap<String, u32> = HashMap::new();
    let mut sentences = Vec::new();
    for (text, cited) in checked.sentences {
        let mut citations = Vec::new();
        for (place, item_id) in cited {
            let Some(row) = gathered.sources.get(&place.source_id) else {
                continue;
            };
            let source = *numbers.entry(place.source_id.clone()).or_insert_with(|| {
                sources.push(row.clone());
                sources.len() as u32
            });
            citations.push(AnswerCitation {
                source,
                source_id: place.source_id,
                at_ms: place.at_ms,
                char_start: place.char_start,
                char_end: place.char_end,
                item_id,
            });
        }
        if citations.is_empty() {
            continue;
        }
        sentences.push(AnswerSentence { text, citations });
    }
    AnswerView {
        answered: checked.answered && !sentences.is_empty(),
        sentences,
        sources,
        left_out: checked.left_out,
        items_given: fitted.items,
        passages_given: fitted.passages,
        searched_by_meaning: false,
    }
}

/// Answers `question` from `gathered` with one call to `model`. Nothing gathered is an
/// answer that says so, with no call.
pub fn ask(
    model: &TaskModelClient,
    question: &Question,
    gathered: &Gathered,
) -> Result<AnswerView, ProviderError> {
    if gathered.is_empty() {
        crate::diagnostic!("INFO", "answer: nothing found, no model call");
        return Ok(AnswerView {
            searched_by_meaning: gathered.by_meaning,
            ..AnswerView::default()
        });
    }
    let limits = model.limits();
    let context = budget::context_tokens(limits)?;
    let output = reply_tokens(limits, ANSWER_OUTPUT_TOKENS)?;
    let system = system_prompt();
    let schema = schema();
    let overhead = estimate_prompt_tokens(&[Message::system(system.clone())])
        .saturating_add(estimate_tokens(&schema.schema.to_string()))
        .saturating_add(ALLOWANCE);
    let room = crate::curator::input_room(context, overhead, output);
    let fitted = fit(question, gathered, room);
    if fitted.items + fitted.passages == 0 {
        return Err(ProviderError::new(
            ErrorKind::ContextExceeded,
            "the model's window has no room for one passage",
        ));
    }
    let messages = vec![
        Message::system(system),
        Message::user(fitted.message.clone()),
    ];
    let reply = model
        .chat_structured_checked(messages, &schema, Some(output), &|value| {
            check(value, &fitted)
        })
        .map_err(|err| crate::curator::still_cut("answer", err))?;
    let checked = validate(&reply.value, &fitted)?;
    let invalid = checked.invalid_citations;
    let mut answer = view(checked, gathered, &fitted);
    answer.searched_by_meaning = gathered.by_meaning;
    // Counts only: never the question, the passages or the reply.
    crate::diagnostic!(
        "INFO",
        "answer: {} items and {} passages given, {} sentences kept, {} left out, {} citations not given, {} sources cited",
        fitted.items,
        fitted.passages,
        answer.sentences.len(),
        answer.left_out.len(),
        invalid,
        answer.sources.len()
    );
    Ok(answer)
}

/// Answers `question`: gathers with the library locked, then asks `model` with the lock
/// released, so the app goes on while the model writes.
pub fn answer_question(
    library: &SharedLibrary,
    model: &TaskModelClient,
    question: &Question,
) -> Result<AnswerView, JobError> {
    let gathered = gather(&lock(library), question)?;
    Ok(ask(model, question, &gathered)?)
}

#[cfg(test)]
mod tests;
