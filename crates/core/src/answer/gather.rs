//! What a question is answered from: the items and the passages the full-text search finds
//! for it, in its scope. No model is called here.
//!
//! - **Items** come from [`Library::find_knowledge`]: decisions, actions, requirements and
//!   open questions whose text has the question's words, each with its state, confidence,
//!   owner, due date, project and the place of its first quote. The curator already took
//!   them from the sources, so they are the shortest answer to "who", "what was decided",
//!   "is it done".
//! - **Passages** come from [`Library::find_sources`]: a hit in a transcript is widened to
//!   the segments around it, up to [`PASSAGE_CHARS`], so the model reads what was said
//!   around a line; a hit in a note is widened the same way in its text; a hit in a summary
//!   is the summary's text; a note typed while recording is its excerpt. Titles are not
//!   passages: they name the sources.
//!
//! Both searches need every word of the question and, when that finds nothing, take any of
//! its words (#369). A follow-up also searches the words of the previous question, so "and
//! who owns it?" still finds what "it" was about.

use std::collections::{HashMap, HashSet};

use super::{EarlierTurn, GivenItem, GivenPassage, Place, Question, Scope};
use crate::curator::job::local_utc_offset_minutes;
use crate::knowledge::views::SourceRow;
use crate::knowledge::views::search::knowledge_hits;
use crate::storage::{
    HIGHLIGHT_END, HIGHLIGHT_START, HitTarget, Id, Library, Result, Segment, SourceKind, Timestamp,
    date_of,
};

/// Most items given to the model.
pub const MAX_ITEMS: usize = 20;
/// Most passages given to the model.
pub const MAX_PASSAGES: usize = 12;
/// Characters a passage is widened to around its hit.
pub const PASSAGE_CHARS: usize = 600;
/// Results of each kind read from the searches, before the scope filters them.
const SEARCH_LIMIT: u32 = 30;

/// What was found for a question, before it is fitted to the model.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Gathered {
    pub items: Vec<GivenItem>,
    pub passages: Vec<GivenPassage>,
    /// Every source an item or a passage points to, by id.
    pub sources: HashMap<String, SourceRow>,
}

impl Gathered {
    /// Nothing to answer from: no model call is worth making.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty() && self.passages.is_empty()
    }
}

fn day(at: Timestamp) -> String {
    date_of(at, local_utc_offset_minutes(at))
}

/// How a source is named to the model: its kind and day ("meeting, 2026-11-12").
fn source_label(row: &SourceRow) -> String {
    format!("{}, {}", row.kind, day(row.occurred_at))
}

/// The text the search looks for: the question, and for a follow-up the previous
/// question too.
pub fn search_text(question: &str, earlier: &[EarlierTurn]) -> String {
    match earlier.last() {
        Some(turn) => format!("{question} {}", turn.question),
        None => question.to_owned(),
    }
}

/// An excerpt without its match marks and the ellipses the index puts at its ends.
fn excerpt_core(excerpt: &str) -> String {
    excerpt
        .replace([HIGHLIGHT_START, HIGHLIGHT_END], "")
        .trim_matches(|c: char| c == '…' || c.is_whitespace())
        .to_owned()
}

/// The segments around `index`, the hit first, then alternately one before and one after,
/// until [`PASSAGE_CHARS`] of text: the first and the last kept.
fn segment_window(segments: &[Segment], index: usize) -> (usize, usize) {
    let (mut first, mut last) = (index, index);
    let mut size = segments[index].text.chars().count();
    loop {
        let mut grown = false;
        if first > 0 {
            let len = segments[first - 1].text.chars().count();
            if size + len <= PASSAGE_CHARS {
                first -= 1;
                size += len;
                grown = true;
            }
        }
        if last + 1 < segments.len() {
            let len = segments[last + 1].text.chars().count();
            if size + len <= PASSAGE_CHARS {
                last += 1;
                size += len;
                grown = true;
            }
        }
        if !grown {
            return (first, last);
        }
    }
}

/// `[mm:ss] speaker: text` for each segment, one per line.
fn transcript_lines(segments: &[Segment]) -> String {
    segments
        .iter()
        .map(|segment| {
            format!(
                "[{}] {}: {}",
                crate::knowledge::brief::markdown::clock(segment.start_ms),
                segment.role.as_str(),
                segment.text
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The stretch of `body` around `excerpt`, about [`PASSAGE_CHARS`] long and cut at white
/// space, with its place in characters; `None` when the excerpt is not in the body.
fn note_window(body: &str, excerpt: &str) -> Option<(String, u32, u32)> {
    let at = body.find(excerpt)?;
    let chars: Vec<char> = body.chars().collect();
    let start = body[..at].chars().count();
    let end = start + excerpt.chars().count();
    let spare = PASSAGE_CHARS.saturating_sub(end - start) / 2;
    let mut from = start.saturating_sub(spare);
    let mut to = (end + spare).min(chars.len());
    // Cut at white space, so no word is halved.
    while from > 0 && from < start && !chars[from - 1].is_whitespace() {
        from += 1;
    }
    while to < chars.len() && to > end && !chars[to].is_whitespace() {
        to -= 1;
    }
    let text: String = chars[from..to].iter().collect();
    Some((text.trim().to_owned(), from as u32, to as u32))
}

/// The items and passages for `question` in its scope, at most [`MAX_ITEMS`] and
/// [`MAX_PASSAGES`], best first.
pub fn gather(library: &Library, question: &Question) -> Result<Gathered> {
    let text = search_text(&question.text, &question.earlier);
    let in_scope: Option<HashSet<Id>> = match question.scope {
        Scope::Everything => None,
        Scope::Project(project) => Some(library.project_sources(project)?.into_iter().collect()),
    };
    let project_id = match question.scope {
        Scope::Everything => None,
        Scope::Project(project) => Some(project.to_string()),
    };
    let mut gathered = Gathered::default();
    let mut wanted_rows: Vec<Id> = Vec::new();

    // Items.
    let hits = knowledge_hits(library, &library.find_knowledge(&text, SEARCH_LIMIT)?)?;
    for hit in hits.items {
        if gathered.items.len() == MAX_ITEMS {
            break;
        }
        let item = hit.item;
        if project_id.is_some() && item.project_id != project_id {
            continue;
        }
        let owner = match item.owner_id.as_deref().map(Id::parse_str) {
            Some(Ok(id)) => library.person(id).ok().map(|person| {
                if person.is_me {
                    "(user)".to_owned()
                } else {
                    person.name
                }
            }),
            _ => None,
        };
        let place = item.citations.first().map(|citation| Place {
            source_id: citation.source_id.clone(),
            at_ms: citation.at_ms,
            char_start: citation.char_start,
            char_end: citation.char_end,
        });
        if let Some(place) = &place
            && let Ok(id) = Id::parse_str(&place.source_id)
        {
            wanted_rows.push(id);
        }
        gathered.items.push(GivenItem {
            id: item.id,
            kind: item.kind,
            text: item.text,
            state: item.state,
            uncertain: !item.confident,
            owner,
            due_on: item.due_on,
            project: hit.project.map(|project| project.name),
            place,
        });
    }

    // Passages.
    let found = library.find_sources(&text, None, SEARCH_LIMIT)?;
    let mut segments_of: HashMap<Id, Vec<Segment>> = HashMap::new();
    // The segments already in a passage, so overlapping windows of a meeting give one.
    let mut covered: HashSet<i64> = HashSet::new();
    'sources: for result in &found.results {
        let source = &result.item.source;
        if in_scope
            .as_ref()
            .is_some_and(|scope| !scope.contains(&source.id))
        {
            continue;
        }
        let row = SourceRow::from(&result.item);
        let label = source_label(&row);
        for hit in &result.hits {
            if gathered.passages.len() == MAX_PASSAGES {
                break 'sources;
            }
            let passage = match hit.target {
                HitTarget::Title => None,
                HitTarget::Segment {
                    version_id,
                    segment_id,
                } => {
                    if covered.contains(&segment_id) {
                        continue;
                    }
                    if let std::collections::hash_map::Entry::Vacant(entry) =
                        segments_of.entry(version_id)
                    {
                        entry.insert(library.segments(version_id)?);
                    }
                    let segments = &segments_of[&version_id];
                    segments
                        .iter()
                        .position(|segment| segment.id == segment_id)
                        .map(|index| {
                            let (first, last) = segment_window(segments, index);
                            let window = &segments[first..=last];
                            covered.extend(window.iter().map(|segment| segment.id));
                            (
                                transcript_lines(window),
                                Place {
                                    source_id: source.id.to_string(),
                                    at_ms: Some(segments[index].start_ms),
                                    char_start: None,
                                    char_end: None,
                                },
                            )
                        })
                }
                HitTarget::Note { version_id } => {
                    let excerpt = excerpt_core(&hit.excerpt);
                    let body = library
                        .current_version(source.id)?
                        .filter(|version| version.id == version_id)
                        .and_then(|version| version.body)
                        .unwrap_or_default();
                    let (text, char_start, char_end) =
                        note_window(&body, &excerpt).unwrap_or_else(|| (excerpt.clone(), 0, 0));
                    let known = char_end > char_start;
                    Some((
                        text,
                        Place {
                            source_id: source.id.to_string(),
                            at_ms: None,
                            char_start: known.then_some(char_start),
                            char_end: known.then_some(char_end),
                        },
                    ))
                }
                HitTarget::Summary { .. } => {
                    // The summary is short: once per source, whole.
                    let already = gathered.passages.iter().any(|given| {
                        given.place.source_id == source.id.to_string() && given.summary
                    });
                    if already {
                        continue;
                    }
                    library.latest_summary(source.id)?.map(|summary| {
                        let text: String = summary.body.chars().take(PASSAGE_CHARS * 2).collect();
                        (
                            text,
                            Place {
                                source_id: source.id.to_string(),
                                at_ms: hit.at_ms,
                                char_start: None,
                                char_end: None,
                            },
                        )
                    })
                }
                HitTarget::RecordingNote { .. } => Some((
                    excerpt_core(&hit.excerpt),
                    Place {
                        source_id: source.id.to_string(),
                        at_ms: hit.at_ms,
                        char_start: None,
                        char_end: None,
                    },
                )),
            };
            let Some((text, place)) = passage else {
                continue;
            };
            if text.trim().is_empty() {
                continue;
            }
            gathered.passages.push(GivenPassage {
                source: label.clone(),
                title: row.title.clone(),
                text,
                summary: matches!(hit.target, HitTarget::Summary { .. }),
                note: source.kind == SourceKind::Note,
                place,
            });
        }
        gathered.sources.insert(row.id.clone(), row);
    }

    // The sources the items point to that no passage brought.
    wanted_rows.retain(|id| !gathered.sources.contains_key(&id.to_string()));
    wanted_rows.sort_unstable();
    wanted_rows.dedup();
    for item in library.source_items(&wanted_rows)? {
        let row = SourceRow::from(&item);
        gathered.sources.insert(row.id.clone(), row);
    }
    // An item whose source is in the trash or unknown keeps no place.
    for item in &mut gathered.items {
        if item
            .place
            .as_ref()
            .is_some_and(|place| !gathered.sources.contains_key(&place.source_id))
        {
            item.place = None;
        }
    }
    Ok(gathered)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::Role;

    fn segment(id: i64, text: &str) -> Segment {
        Segment {
            id,
            version_id: Id::nil(),
            seq: id as u32,
            role: Role::Others,
            start_ms: id * 60_000,
            end_ms: id * 60_000 + 900,
            text: text.to_owned(),
        }
    }

    #[test]
    fn a_window_grows_on_both_sides_up_to_its_size() {
        let segments: Vec<Segment> = (0..10).map(|i| segment(i, &"x".repeat(100))).collect();
        // 600 characters: the hit and five neighbours, alternately before and after.
        assert_eq!(segment_window(&segments, 5), (2, 7));
        assert_eq!(segment_window(&segments, 0), (0, 5));
        assert_eq!(segment_window(&segments, 9), (4, 9));
    }

    #[test]
    fn a_long_segment_is_a_window_alone() {
        let segments = vec![
            segment(0, "before"),
            segment(1, &"y".repeat(PASSAGE_CHARS + 10)),
            segment(2, "after"),
        ];
        assert_eq!(segment_window(&segments, 1), (1, 1));
    }

    #[test]
    fn a_note_window_is_cut_at_white_space_around_the_excerpt() {
        let body = format!(
            "{} the budget is ten {}",
            "word ".repeat(200),
            "more ".repeat(200)
        );
        let (text, start, end) = note_window(&body, "the budget is ten").unwrap();
        assert!(text.contains("the budget is ten"));
        assert!(text.chars().count() <= PASSAGE_CHARS);
        assert!(text.starts_with("word") && text.ends_with("more"), "{text}");
        assert!(start < end);
        assert_eq!(note_window(&body, "not there"), None);
    }

    #[test]
    fn an_excerpt_loses_its_marks_and_ellipses() {
        let excerpt = format!("…the {HIGHLIGHT_START}budget{HIGHLIGHT_END} is ten…");
        assert_eq!(excerpt_core(&excerpt), "the budget is ten");
    }

    #[test]
    fn a_follow_up_searches_the_previous_question_too() {
        let earlier = vec![EarlierTurn {
            question: "Who owns the launch?".into(),
            answer: String::new(),
        }];
        assert_eq!(search_text("And when?", &[]), "And when?");
        assert_eq!(
            search_text("And when?", &earlier),
            "And when? Who owns the launch?"
        );
    }
}
