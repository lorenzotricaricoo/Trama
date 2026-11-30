//! Finding an evidence quote in the source and mapping it to where it was said.
//!
//! Models copy quotes with small changes: spacing, punctuation, quotation marks, case, a
//! dropped line prefix, or an ellipsis where they skipped words. The quote and the text
//! are compared as sequences of words (letters and digits, lower case), so those changes
//! don't matter, while a quote with other words is not found and its item is dropped
//! (ADR 0009).

use std::ops::Range;

use super::source::{Line, Origin, SourceText};
use crate::storage::{EvidenceRole, Id, NewEvidence};

/// Where a quote was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchor {
    /// A transcript segment (`segment_id` of the evidence).
    Segment(i64),
    /// A note taken while recording (`recording_note_id`).
    RecordingNote(Id),
    /// A stretch of a note's text, in characters of the version (`char_start`,
    /// `char_end`).
    Text { char_start: u32, char_end: u32 },
}

/// A quote found in the source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evidence {
    /// The quote as the model returned it.
    pub quote: String,
    pub anchor: Anchor,
    /// Characters of the whole curator text the quote covers; used to tell apart items
    /// found twice in the overlap between parts.
    pub span: Range<usize>,
}

impl Evidence {
    /// The evidence to store with a change of the knowledge model.
    pub fn new_evidence(&self, role: EvidenceRole, version_id: Id) -> NewEvidence {
        let (segment_id, recording_note_id, char_start, char_end) = match self.anchor {
            Anchor::Segment(id) => (Some(id), None, None, None),
            Anchor::RecordingNote(id) => (None, Some(id), None, None),
            Anchor::Text {
                char_start,
                char_end,
            } => (None, None, Some(char_start), Some(char_end)),
        };
        NewEvidence {
            role,
            version_id,
            segment_id,
            recording_note_id,
            char_start,
            char_end,
            quote: self.quote.clone(),
        }
    }
}

/// Text reduced to its words: lower-case letters and digits, one space between words.
/// For each byte it keeps the character of the original text it comes from and its
/// position in characters of the folded text.
struct Folded {
    text: String,
    origin: Vec<usize>,
    position: Vec<usize>,
}

fn fold(text: &str) -> Folded {
    let mut folded = Folded {
        text: String::new(),
        origin: Vec::new(),
        position: Vec::new(),
    };
    let mut count = 0;
    let mut push = |folded: &mut Folded, c: char, index: usize| {
        folded.text.push(c);
        for _ in 0..c.len_utf8() {
            folded.origin.push(index);
            folded.position.push(count);
        }
        count += 1;
    };
    let mut gap = false;
    for (index, c) in text.chars().enumerate() {
        if c.is_alphanumeric() {
            if gap && !folded.text.is_empty() {
                push(&mut folded, ' ', index);
            }
            gap = false;
            for lower in c.to_lowercase() {
                push(&mut folded, lower, index);
            }
        } else {
            gap = true;
        }
    }
    folded
}

/// Longest stretch of text skipped by an ellipsis in a quote, in folded characters.
const MAX_ELLIPSIS_GAP: usize = 300;
/// Longest quote searched, in characters: evidence is a short passage, and the quote
/// comes from the model, so its size is bounded before any search.
const MAX_QUOTE_CHARS: usize = 2_000;
/// Most pieces an ellipsis can split a quote into.
const MAX_PIECES: usize = 8;

/// Pieces of a quote between ellipses, folded; empty pieces are dropped. `None` for a
/// quote too long or cut into too many pieces to be a passage of the source.
fn pieces(quote: &str) -> Option<Vec<String>> {
    if quote.chars().count() > MAX_QUOTE_CHARS {
        return None;
    }
    let pieces: Vec<String> = quote
        .replace('…', "...")
        .split("...")
        .map(|piece| fold(piece).text)
        .filter(|piece| !piece.is_empty())
        .collect();
    (pieces.len() <= MAX_PIECES).then_some(pieces)
}

/// Byte offsets of every occurrence of `needle` in `haystack`, overlapping ones
/// included, in order.
fn occurrences(haystack: &[u8], needle: &[u8]) -> Vec<usize> {
    let finder = memchr::memmem::Finder::new(needle);
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = haystack.get(from..).and_then(|rest| finder.find(rest)) {
        found.push(from + at);
        from += at + 1;
    }
    found
}

/// Characters of `text` covered by `quote`, if it is found.
///
/// Each piece is searched once over the whole text; a chain of occurrences, each
/// starting at most [`MAX_ELLIPSIS_GAP`] characters after the previous one ends, is then
/// followed with two pointers, so the time is linear in the text and the occurrences.
/// The match that starts first wins.
pub(crate) fn locate(text: &str, quote: &str) -> Option<Range<usize>> {
    let (folded, chains) = chains(text, quote)?;
    let &(start, end) = chains.first()?;
    Some(folded.origin[start]..folded.origin[end - 1] + 1)
}

/// Whether `quote` is found more than once in the source (the header the curator wrote
/// aside): where it is said is then not known ([`find`] places it at the first match).
pub(crate) fn found_more_than_once(source: &SourceText, quote: &str) -> bool {
    let text: Vec<&str> = source
        .lines
        .iter()
        .filter(|line| !matches!(line.origin, Origin::Header))
        .map(|line| line.text.as_str())
        .collect();
    chains(&text.join("\n"), quote).is_some_and(|(_, chains)| chains.len() > 1)
}

/// The folded `text` and the matches of `quote` in it, in bytes of the folded text, the
/// first starting first.
fn chains(text: &str, quote: &str) -> Option<(Folded, Vec<(usize, usize)>)> {
    let pieces = pieces(quote)?;
    let first = pieces.first()?;
    let folded = fold(text);
    let haystack = folded.text.as_bytes();
    // Matches of the pieces so far: (start, end) in bytes, both nondecreasing.
    let mut chains: Vec<(usize, usize)> = occurrences(haystack, first.as_bytes())
        .into_iter()
        .map(|at| (at, at + first.len()))
        .collect();
    for piece in &pieces[1..] {
        if chains.is_empty() {
            return None;
        }
        let mut next = Vec::new();
        // `low..high`: the chains ending at or before `at`, within the gap.
        let (mut low, mut high) = (0, 0);
        for at in occurrences(haystack, piece.as_bytes()) {
            while high < chains.len() && chains[high].1 <= at {
                high += 1;
            }
            // A chain's end is one past its last byte; the gap is in characters.
            let gap = |end: usize| folded.position[at] - folded.position[end - 1] - 1;
            while low < high && gap(chains[low].1) > MAX_ELLIPSIS_GAP {
                low += 1;
            }
            if low < high {
                // Ends grow with starts, so the earliest chain in reach starts first.
                next.push((chains[low].0, at + piece.len()));
            }
        }
        chains = next;
    }
    Some((folded, chains))
}

/// Finds `quote` in the whole source; see [`find_in`].
pub(crate) fn find(source: &SourceText, quote: &str) -> Option<Evidence> {
    find_in(&source.lines, quote)
}

/// Finds `quote` in some lines of a source (a part, or all of them) and maps it to the
/// line where most of it is. `None` when the quote is not there, or only in the header
/// the curator wrote.
pub(crate) fn find_in(lines: &[Line], quote: &str) -> Option<Evidence> {
    // The lines as one text, with where each one starts in it.
    let mut text = String::new();
    let mut starts = Vec::with_capacity(lines.len());
    let mut position = 0;
    for (index, line) in lines.iter().enumerate() {
        if index > 0 {
            text.push('\n');
            position += 1;
        }
        starts.push(position);
        text.push_str(&line.text);
        position += line.text.chars().count();
    }
    let span = locate(&text, quote)?;
    let local = |index: usize| starts[index]..starts[index] + lines[index].text.chars().count();
    // Span ends are letters or digits, so each is inside a line.
    let holding = |offset: usize| (0..lines.len()).find(|&i| local(i).contains(&offset));
    let first = holding(span.start)?;
    let last = holding(span.end - 1)?;
    let best = (first..=last).max_by_key(|&i| {
        let range = local(i);
        // On a tie the first line wins.
        (
            range
                .end
                .min(span.end)
                .saturating_sub(range.start.max(span.start)),
            std::cmp::Reverse(i),
        )
    })?;
    let offset_in = |index: usize, offset: usize| offset - starts[index];
    let anchor = match lines[best].origin {
        Origin::Header => return None,
        Origin::Segment(id) => Anchor::Segment(id),
        Origin::RecordingNote(id) => Anchor::RecordingNote(id),
        Origin::Body(_) => {
            let body = |index: usize, offset: usize| match lines[index].origin {
                Origin::Body(start) => u32::try_from(start + offset_in(index, offset)).ok(),
                _ => None,
            };
            Anchor::Text {
                char_start: body(first, span.start)?,
                char_end: body(last, span.end - 1)? + 1,
            }
        }
    };
    // In the source's characters; a piece's repeated prefix ([`Line::repeated`]) is not
    // where it is in the source, so an end in it is placed just after it.
    let at = |index: usize, offset: usize| {
        lines[index].start + offset_in(index, offset).max(lines[index].repeated)
    };
    let start = at(first, span.start);
    let global = start..(at(last, span.end - 1) + 1).max(start + 1);
    Some(Evidence {
        quote: quote.trim().to_owned(),
        anchor,
        span: global,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curator::source::SourceType;

    const MEETING: &str = "Meeting · 2026-09-21 14:00 · 2 min\n\
        Tracce: Io (microfono) · Altri\n\
        \n\
        [00:00:02] Io: Ciao Elena, ciao Marco. Partiamo dalle cose aperte.\n\
        [00:00:07] Altri: Fatta, l'ho mandata giovedì. Sono circa otto settimane.\n\
        [00:01:12] Io: Marco, il magic link lo implementi tu?";

    fn meeting() -> SourceText {
        SourceText::from_text(SourceType::Meeting, "2026-09-21", "it", MEETING)
    }

    #[test]
    fn quotes_are_found_despite_spacing_punctuation_and_case() {
        let source = meeting();
        for quote in [
            "Fatta, l'ho mandata giovedì.",
            "  fatta l ho   mandata GIOVEDÌ ",
            "«Fatta, l’ho mandata giovedì»",
            "Altri: Fatta, l'ho mandata giovedì",
        ] {
            let evidence = find(&source, quote).unwrap_or_else(|| panic!("{quote}"));
            assert_eq!(evidence.anchor, Anchor::Segment(2), "{quote}");
        }
        assert!(find(&source, "l'ho spedita giovedì").is_none());
        assert!(find(&source, "").is_none());
        assert!(find(&source, "...").is_none());
    }

    #[test]
    fn quotes_in_the_header_are_not_evidence() {
        assert!(find(&meeting(), "Tracce: Io (microfono)").is_none());
    }

    #[test]
    fn ellipses_skip_words() {
        let source = meeting();
        let evidence = find(&source, "Fatta… otto settimane").unwrap();
        assert_eq!(evidence.anchor, Anchor::Segment(2));
        let text = source.text();
        let covered: String = text
            .chars()
            .skip(evidence.span.start)
            .take(evidence.span.len())
            .collect();
        assert_eq!(
            covered,
            "Fatta, l'ho mandata giovedì. Sono circa otto settimane"
        );
        // The pieces must come in order.
        assert!(find(&source, "otto settimane ... Fatta").is_none());
    }

    #[test]
    fn ellipses_skip_at_most_the_gap() {
        let filler = "parola ".repeat(MAX_ELLIPSIS_GAP / 7);
        let near = format!("inizio {filler}fine");
        assert!(locate(&near, "inizio ... fine").is_some());
        let far = format!("inizio {filler}{filler}fine");
        assert!(locate(&far, "inizio ... fine").is_none());
    }

    #[test]
    fn adversarial_quotes_on_a_long_text_finish_fast() {
        // Every word is a candidate start, and the last piece is missing: a search that
        // tries each start against the rest of the text is quadratic here.
        let text = "a ".repeat(200_000);
        let started = std::time::Instant::now();
        assert!(locate(&text, "a ... a ... a ... a ... a ... a ... a zz").is_none());
        let found = format!("{text}fine del discorso");
        let span = locate(&found, "a … fine del discorso").unwrap();
        assert_eq!(span.end, found.chars().count());
        // The earliest start within the gap.
        let tail = "fine del discorso".len();
        assert!(span.len() >= MAX_ELLIPSIS_GAP + tail, "{span:?}");
        assert!(span.len() <= MAX_ELLIPSIS_GAP + 1 + tail, "{span:?}");
        assert!(
            started.elapsed() < std::time::Duration::from_secs(2),
            "{:?}",
            started.elapsed()
        );
        // Quotes too long or cut too many times are not searched at all.
        assert!(locate(&text, &"a ".repeat(MAX_QUOTE_CHARS)).is_none());
        assert!(locate(&text, &["a"; MAX_PIECES + 1].join("...")).is_none());
        assert!(locate(&text, &["a"; MAX_PIECES].join("...")).is_some());
    }

    #[test]
    fn a_quote_over_two_lines_maps_to_the_line_with_most_of_it() {
        let evidence = find(
            &meeting(),
            "cose aperte. [00:00:07] Altri: Fatta, l'ho mandata giovedì",
        )
        .unwrap();
        assert_eq!(evidence.anchor, Anchor::Segment(2));
    }

    #[test]
    fn note_quotes_map_to_characters_of_the_body() {
        let body = "# Piano\n\nServe l'export in CSV entro marzo.\nPoi vediamo.";
        let source = SourceText::from_text(SourceType::Note, "2026-10-01", "it", body);
        let evidence = find(&source, "l'export in csv, entro marzo").unwrap();
        let Anchor::Text {
            char_start,
            char_end,
        } = evidence.anchor
        else {
            panic!("{evidence:?}");
        };
        let quoted: String = body
            .chars()
            .skip(char_start as usize)
            .take((char_end - char_start) as usize)
            .collect();
        assert_eq!(quoted, "l'export in CSV entro marzo");

        let across = find(&source, "entro marzo. Poi vediamo").unwrap();
        let Anchor::Text {
            char_start,
            char_end,
        } = across.anchor
        else {
            panic!("{across:?}");
        };
        let quoted: String = body
            .chars()
            .skip(char_start as usize)
            .take((char_end - char_start) as usize)
            .collect();
        assert_eq!(quoted, "entro marzo.\nPoi vediamo");
    }

    #[test]
    fn evidence_becomes_the_storage_shape() {
        let evidence = find(&meeting(), "il magic link lo implementi tu").unwrap();
        let stored = evidence.new_evidence(EvidenceRole::Opened, Id::nil());
        assert_eq!(stored.segment_id, Some(3));
        assert_eq!(stored.char_start, None);
        assert_eq!(stored.quote, "il magic link lo implementi tu");
    }
}
