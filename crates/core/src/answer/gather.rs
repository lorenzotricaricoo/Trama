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
//!
//! With the vectors of an embedding model ready (#432), the pieces nearest the question by
//! meaning ([`crate::embed::Meaning`]) are merged in ([`gather_with`]): each points to a
//! passage, as its words would give it, or to an item, and one ranking is made of both
//! with reciprocal rank fusion (decision N9). So a question in other words than the
//! meeting's still finds it.

use std::collections::{HashMap, HashSet};

use super::{EarlierTurn, GivenItem, GivenPassage, Place, Question, Scope};
use crate::curator::job::local_utc_offset_minutes;
use crate::knowledge::views::SourceRow;
use crate::knowledge::views::search::knowledge_hits;
use crate::storage::{
    HIGHLIGHT_END, HIGHLIGHT_START, HitTarget, Id, Library, NearPiece, Piece, PieceKind,
    PieceOwner, Result, Segment, SourceKind, Timestamp, date_of,
};

/// Most items given to the model.
pub const MAX_ITEMS: usize = 20;
/// Most passages given to the model.
pub const MAX_PASSAGES: usize = 12;
/// Characters a passage is widened to around its hit.
pub const PASSAGE_CHARS: usize = 600;
/// Results of each kind read from the searches, before the scope filters them.
const SEARCH_LIMIT: u32 = 30;
/// The most pieces the search by meaning gives a question (decision N9).
pub const MAX_NEAR: usize = 30;
/// The constant of reciprocal rank fusion (decision N9): a rank counts `1 / (k + rank)`.
pub const RRF_K: f64 = 60.0;

/// What was found for a question, before it is fitted to the model.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Gathered {
    pub items: Vec<GivenItem>,
    pub passages: Vec<GivenPassage>,
    /// Every source an item or a passage points to, by id.
    pub sources: HashMap<String, SourceRow>,
    /// Whether the search went by meaning too, or by the question's words only.
    pub by_meaning: bool,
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

/// Where a passage is in its source, to tell two passages of the same stretch apart: one
/// found by its words and one by its meaning are one passage.
#[derive(Debug, Clone, PartialEq)]
enum Span {
    /// Segments of a transcript, by id.
    Segments(Vec<i64>),
    /// Characters of a note or a document, the end excluded.
    Chars(u32, u32),
    /// The source's summary.
    Summary,
    /// A note typed while recording, at its minute.
    RecordingNote(Option<i64>),
    /// A stretch whose place is not known: it is never the same as another.
    Unknown,
}

impl Span {
    fn overlaps(&self, other: &Span) -> bool {
        match (self, other) {
            (Span::Segments(a), Span::Segments(b)) => a.iter().any(|id| b.contains(id)),
            (Span::Chars(a_start, a_end), Span::Chars(b_start, b_end)) => {
                a_start < b_end && b_start < a_end
            }
            (Span::Summary, Span::Summary) => true,
            (Span::RecordingNote(a), Span::RecordingNote(b)) => a == b,
            _ => false,
        }
    }
}

/// A passage that may be given, with where it is.
struct Candidate {
    passage: GivenPassage,
    source: Id,
    span: Span,
}

/// Reciprocal rank fusion (decision N9): each candidate scores `1 / (k + rank)` in each
/// ranking it is in, from rank 1, and the best scores come first. Ties keep the order of
/// the first ranking, then the second. `rankings` hold indexes of candidates.
fn fuse(rankings: &[Vec<usize>], count: usize) -> Vec<usize> {
    let mut score = vec![0.0_f64; count];
    let mut first_seen = vec![usize::MAX; count];
    let mut order = 0;
    for ranking in rankings {
        for (rank, &candidate) in ranking.iter().enumerate() {
            score[candidate] += 1.0 / (RRF_K + rank as f64 + 1.0);
            if first_seen[candidate] == usize::MAX {
                first_seen[candidate] = order;
                order += 1;
            }
        }
    }
    let mut ranked: Vec<usize> = (0..count)
        .filter(|&c| first_seen[c] != usize::MAX)
        .collect();
    ranked.sort_by(|&a, &b| {
        score[b]
            .partial_cmp(&score[a])
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(first_seen[a].cmp(&first_seen[b]))
    });
    ranked
}

/// The item given to the model for a hit of the knowledge search, unless it is out of the
/// project asked about.
fn given_item(
    library: &Library,
    hit: crate::knowledge::views::search::ItemHit,
    project_id: Option<&String>,
    wanted_rows: &mut Vec<Id>,
) -> Option<GivenItem> {
    let item = hit.item;
    if project_id.is_some() && item.project_id.as_ref() != project_id {
        return None;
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
    Some(GivenItem {
        id: item.id,
        kind: item.kind,
        text: item.text,
        state: item.state,
        uncertain: !item.confident,
        owner,
        due_on: item.due_on,
        project: hit.project.map(|project| project.name),
        place,
    })
}

/// The items and passages for `question` in its scope, at most [`MAX_ITEMS`] and
/// [`MAX_PASSAGES`], best first, found by their words only.
pub fn gather(library: &Library, question: &Question) -> Result<Gathered> {
    gather_with(library, question, None)
}

/// As [`gather`], and, when `near` is given (the pieces nearest the question by meaning,
/// nearest first, at most [`MAX_NEAR`]), merged with what they point to in one ranking:
/// reciprocal rank fusion with k = [`RRF_K`] (decision N9). A passage found both ways is
/// given once, as its words found it.
pub fn gather_with(
    library: &Library,
    question: &Question,
    near: Option<&[NearPiece]>,
) -> Result<Gathered> {
    let text = search_text(&question.text, &question.earlier);
    let in_scope: Option<HashSet<Id>> = match question.scope {
        Scope::Everything => None,
        Scope::Project(project) => Some(library.project_sources(project)?.into_iter().collect()),
    };
    let project_id = match question.scope {
        Scope::Everything => None,
        Scope::Project(project) => Some(project.to_string()),
    };
    let mut gathered = Gathered {
        by_meaning: near.is_some(),
        ..Gathered::default()
    };
    let mut wanted_rows: Vec<Id> = Vec::new();

    // Items by their words.
    let hits = knowledge_hits(library, &library.find_knowledge(&text, SEARCH_LIMIT)?)?;
    let mut items: Vec<GivenItem> = Vec::new();
    for hit in hits.items {
        if items.len() == MAX_ITEMS {
            break;
        }
        if let Some(item) = given_item(library, hit, project_id.as_ref(), &mut wanted_rows) {
            items.push(item);
        }
    }

    // Passages by their words.
    let found = library.find_sources(&text, None, SEARCH_LIMIT)?;
    let mut segments_of: HashMap<Id, Vec<Segment>> = HashMap::new();
    let mut candidates: Vec<Candidate> = Vec::new();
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
            if candidates.len() == MAX_PASSAGES {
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
                                Span::Segments(window.iter().map(|segment| segment.id).collect()),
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
                        if known {
                            Span::Chars(char_start, char_end)
                        } else {
                            Span::Unknown
                        },
                    ))
                }
                HitTarget::Summary { .. } => {
                    // The summary is short: once per source, whole.
                    let already = candidates
                        .iter()
                        .any(|given| given.source == source.id && given.span == Span::Summary);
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
                            Span::Summary,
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
                    Span::RecordingNote(hit.at_ms),
                )),
            };
            let Some((text, place, span)) = passage else {
                continue;
            };
            if text.trim().is_empty() {
                continue;
            }
            candidates.push(Candidate {
                passage: GivenPassage {
                    source: label.clone(),
                    title: row.title.clone(),
                    text,
                    summary: span == Span::Summary,
                    note: source.kind == SourceKind::Note,
                    place,
                },
                source: source.id,
                span,
            });
        }
        gathered.sources.insert(row.id.clone(), row);
    }

    match near {
        None => {
            gathered.items = items;
            gathered.passages = candidates.into_iter().map(|c| c.passage).collect();
        }
        Some(near) => {
            let by_words: Vec<usize> = (0..candidates.len()).collect();
            let mut by_meaning: Vec<usize> = Vec::new();
            let mut item_ids: Vec<Id> = Vec::new();
            let ids: Vec<_> = near.iter().take(MAX_NEAR).map(|near| near.piece).collect();
            for piece in library.pieces(&ids)? {
                let source_id = match piece.owner {
                    PieceOwner::Item(id) => {
                        item_ids.push(id);
                        continue;
                    }
                    PieceOwner::Source(id) => id,
                };
                if in_scope
                    .as_ref()
                    .is_some_and(|scope| !scope.contains(&source_id))
                {
                    continue;
                }
                let Some((text, place, span)) =
                    piece_passage(library, source_id, &piece, &mut segments_of)?
                else {
                    continue;
                };
                // A summary or a note typed while recording left empty gives the model nothing.
                if text.trim().is_empty() {
                    continue;
                }
                let same = candidates
                    .iter()
                    .position(|c| c.source == source_id && c.span.overlaps(&span));
                let index = match same {
                    Some(index) => index,
                    None => {
                        let key = source_id.to_string();
                        if !gathered.sources.contains_key(&key) {
                            let Some(item) = library.source_items(&[source_id])?.pop() else {
                                continue;
                            };
                            gathered.sources.insert(key.clone(), SourceRow::from(&item));
                        }
                        let row = &gathered.sources[&key];
                        candidates.push(Candidate {
                            passage: GivenPassage {
                                source: source_label(row),
                                title: row.title.clone(),
                                text,
                                summary: span == Span::Summary,
                                note: row.kind == SourceKind::Note.as_str(),
                                place,
                            },
                            source: source_id,
                            span,
                        });
                        candidates.len() - 1
                    }
                };
                if !by_meaning.contains(&index) {
                    by_meaning.push(index);
                }
            }
            let mut ranked = fuse(&[by_words, by_meaning], candidates.len());
            ranked.truncate(MAX_PASSAGES);
            let mut slots: Vec<Option<Candidate>> = candidates.into_iter().map(Some).collect();
            gathered.passages = ranked
                .into_iter()
                .filter_map(|index| slots[index].take().map(|c| c.passage))
                .collect();

            // Items found by meaning, as the knowledge search shows them.
            let mut records = Vec::new();
            for id in item_ids {
                if let Ok(found) = library.item(id) {
                    records.push(crate::storage::KnowledgeMatch {
                        record: found.item,
                        field: crate::storage::MatchedField::Text,
                        excerpt: String::new(),
                    });
                }
            }
            let near_hits = knowledge_hits(
                library,
                &crate::storage::KnowledgeResults {
                    projects: Vec::new(),
                    people: Vec::new(),
                    items: records,
                    matched: Default::default(),
                },
            )?;
            let mut all: Vec<GivenItem> = items;
            let by_words: Vec<usize> = (0..all.len()).collect();
            let mut by_meaning: Vec<usize> = Vec::new();
            for hit in near_hits.items {
                let Some(item) = given_item(library, hit, project_id.as_ref(), &mut wanted_rows)
                else {
                    continue;
                };
                let index = match all.iter().position(|known| known.id == item.id) {
                    Some(index) => index,
                    None => {
                        all.push(item);
                        all.len() - 1
                    }
                };
                by_meaning.push(index);
            }
            let mut ranked = fuse(&[by_words, by_meaning], all.len());
            ranked.truncate(MAX_ITEMS);
            let mut slots: Vec<Option<GivenItem>> = all.into_iter().map(Some).collect();
            gathered.items = ranked
                .into_iter()
                .filter_map(|index| slots[index].take())
                .collect();
        }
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

/// The passage a piece of a source points to, as its words would give it: the segments of
/// a transcript as lines, the stretch of a note or a document, the summary, the note typed
/// while recording. `None` when its text changed since it was cut.
fn piece_passage(
    library: &Library,
    source_id: Id,
    piece: &Piece,
    segments_of: &mut HashMap<Id, Vec<Segment>>,
) -> Result<Option<(String, Place, Span)>> {
    let place = |at_ms, chars: Option<(u32, u32)>| Place {
        source_id: source_id.to_string(),
        at_ms,
        char_start: chars.map(|(start, _)| start),
        char_end: chars.map(|(_, end)| end),
    };
    let shape = &piece.piece;
    Ok(match shape.kind {
        PieceKind::Transcript => {
            let Some((from, to)) = shape.segments else {
                return Ok(None);
            };
            let Some(version) = library.current_version(source_id)? else {
                return Ok(None);
            };
            if let std::collections::hash_map::Entry::Vacant(entry) = segments_of.entry(version.id)
            {
                entry.insert(library.segments(version.id)?);
            }
            let window: Vec<Segment> = segments_of[&version.id]
                .iter()
                .filter(|segment| (from..=to).contains(&segment.seq))
                .cloned()
                .collect();
            let Some(first) = window.first() else {
                return Ok(None);
            };
            Some((
                transcript_lines(&window),
                place(Some(first.start_ms), None),
                Span::Segments(window.iter().map(|segment| segment.id).collect()),
            ))
        }
        PieceKind::Note | PieceKind::Document => {
            let Some((start, end)) = shape.chars else {
                return Ok(None);
            };
            let body = library
                .current_version(source_id)?
                .and_then(|version| version.body)
                .unwrap_or_default();
            let text: String = body
                .chars()
                .skip(start as usize)
                .take((end - start) as usize)
                .collect();
            let text = text.trim().to_owned();
            (!text.is_empty()).then(|| {
                (
                    text,
                    place(None, Some((start, end))),
                    Span::Chars(start, end),
                )
            })
        }
        PieceKind::Summary => library.latest_summary(source_id)?.map(|summary| {
            let text: String = summary.body.chars().take(PASSAGE_CHARS * 2).collect();
            (text, place(None, None), Span::Summary)
        }),
        PieceKind::RecordingNote => library
            .recording_notes(source_id)?
            .into_iter()
            .find(|note| Some(note.at_ms) == shape.at_ms)
            .map(|note| {
                (
                    note.text.trim().to_owned(),
                    place(shape.at_ms, None),
                    Span::RecordingNote(shape.at_ms),
                )
            }),
        PieceKind::Item => None,
    })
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
    fn a_fusion_ranks_what_both_rankings_found_first() {
        // 0 is first by words and third by meaning, 2 first by meaning only, 1 second by
        // words only: 0 scores 1/61 + 1/63, more than 2's 1/61 and 1's 1/62.
        assert_eq!(fuse(&[vec![0, 1], vec![2, 3, 0]], 5), [0, 2, 1, 3]);
        // A tie keeps the order the candidates were first seen in.
        assert_eq!(fuse(&[vec![1], vec![0]], 2), [1, 0]);
        assert!(fuse(&[vec![], vec![]], 3).is_empty());
    }

    #[test]
    fn spans_overlap_only_in_the_same_stretch() {
        assert!(Span::Segments(vec![1, 2]).overlaps(&Span::Segments(vec![2, 3])));
        assert!(!Span::Segments(vec![1]).overlaps(&Span::Segments(vec![2])));
        assert!(Span::Chars(0, 10).overlaps(&Span::Chars(9, 20)));
        assert!(!Span::Chars(0, 10).overlaps(&Span::Chars(10, 20)));
        assert!(Span::Summary.overlaps(&Span::Summary));
        assert!(!Span::Unknown.overlaps(&Span::Unknown));
        assert!(!Span::Summary.overlaps(&Span::Chars(0, 10)));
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
