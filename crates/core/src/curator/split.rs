//! Splitting a source too long for the model into parts, on line boundaries.
//!
//! A meeting has one line per segment, so parts split between segments; a note splits
//! between lines. Each part repeats the meeting's header and the last lines of the part
//! before it (the overlap), so an item said across the cut is seen whole at least once;
//! the copies are merged afterwards. A line longer than a part on its own is cut between
//! words. Sizes use the pessimistic [`Sizer`] of the summary. A part whose reply is cut
//! at the output limit is halved between lines, or inside its only line ([`halves`]).

use super::source::{Line, Origin, SourceText};
use crate::providers::Sizer;

/// Share of a part, in percent, repeated at the start of the next one.
const OVERLAP_PERCENT: usize = 10;

/// Tokens a line costs: its words, the dense `[HH:MM:SS] Speaker:` prefix and the newline.
pub(crate) fn line_tokens(line: &Line, sizer: Sizer) -> usize {
    let prefix = if line.text.starts_with('[') { 6 } else { 0 };
    sizer.words(&line.text) + prefix + 1
}

pub(crate) fn lines_tokens(lines: &[Line], sizer: Sizer) -> usize {
    lines.iter().map(|l| line_tokens(l, sizer)).sum()
}

/// The parts of `source`, each with at most `max_tokens` tokens of text (header
/// included). One part, the whole text, when it fits.
pub(crate) fn parts(source: &SourceText, max_tokens: usize, sizer: Sizer) -> Vec<Vec<Line>> {
    if lines_tokens(&source.lines, sizer) <= max_tokens {
        return vec![source.lines.clone()];
    }
    let header = source.header();
    let room = max_tokens
        .saturating_sub(lines_tokens(header, sizer))
        .max(1);
    let overlap = room * OVERLAP_PERCENT / 100;
    let body: Vec<Line> = source.lines[header.len()..]
        .iter()
        .flat_map(|line| cut(line, room, sizer))
        .collect();

    let mut parts = Vec::new();
    let mut start = 0;
    while start < body.len() {
        let mut end = start;
        let mut used = 0;
        while end < body.len() && (end == start || used + line_tokens(&body[end], sizer) <= room) {
            used += line_tokens(&body[end], sizer);
            end += 1;
        }
        let mut part = header.to_vec();
        part.extend_from_slice(&body[start..end]);
        parts.push(part);
        if end >= body.len() {
            break;
        }
        // The next part starts with the last lines of this one, within the overlap, and
        // always moves forward.
        let mut next = end;
        let mut repeated = 0;
        while next > start + 1 && repeated + line_tokens(&body[next - 1], sizer) <= overlap {
            repeated += line_tokens(&body[next - 1], sizer);
            next -= 1;
        }
        start = next;
    }
    parts
}

/// The two halves of a part's body, each with the header: used when a reply on the
/// whole part was cut at the output limit. A body of a single line (a note of one long
/// paragraph) is cut inside the line ([`halve_line`]). `None` when the body has a single
/// line too short to cut.
pub(crate) fn halves(lines: &[Line]) -> Option<(Vec<Line>, Vec<Line>)> {
    let header = lines
        .iter()
        .take_while(|l| l.origin == Origin::Header)
        .count();
    let body = &lines[header..];
    let (head, tail) = match body {
        [] => return None,
        [line] => {
            let (head, tail) = halve_line(line)?;
            (vec![head], vec![tail])
        }
        _ => {
            let middle = body.len() / 2;
            (body[..middle].to_vec(), body[middle..].to_vec())
        }
    };
    let mut first = lines[..header].to_vec();
    first.extend(head);
    let mut second = lines[..header].to_vec();
    second.extend(tail);
    Some((first, second))
}

/// A line cut in two near its middle (X-10): after the end of a sentence in its middle
/// half, or else between words, or else between two characters, never between a
/// character and the marks that go with it. A meeting's line is cut after its
/// `[HH:MM:SS] Speaker: ` prefix, which the second piece repeats, so the model still
/// knows when and who. Both pieces keep their origin, and offsets that map the quotes
/// found in them to the source as before: the second piece starts its offsets so that
/// its text after the prefix keeps its own. `None` for a line of fewer than two
/// characters after its prefix.
fn halve_line(line: &Line) -> Option<(Line, Line)> {
    let whole: Vec<char> = line.text.chars().collect();
    let prefix = match line.origin {
        Origin::Segment(_) | Origin::RecordingNote(_) => speaker_prefix(&whole),
        _ => 0,
    };
    let chars = &whole[prefix..];
    let len = chars.len();
    if len < 2 {
        return None;
    }
    let middle = len / 2;
    // Where the second piece may start: its first character, in the middle half.
    let nearest = |fits: &dyn Fn(usize) -> bool| {
        (len / 4..=len - len / 4)
            .filter(|&at| at > 0 && at < len && fits(at))
            .min_by_key(|&at| at.abs_diff(middle))
    };
    let word = |at: usize| chars[at - 1].is_whitespace() && !chars[at].is_whitespace();
    let sentence = |at: usize| {
        word(at)
            && chars[..at - 1]
                .iter()
                .rev()
                .find(|c| !c.is_whitespace())
                .is_some_and(|c| matches!(c, '.' | '!' | '?' | '…' | ';'))
    };
    let at = nearest(&sentence)
        .or_else(|| nearest(&word))
        .or_else(|| nearest(&|at| !joined(chars[at - 1], chars[at])))
        .unwrap_or(middle);
    let head = Line {
        text: whole[..prefix + at].iter().collect(),
        origin: line.origin,
        start: line.start,
        repeated: line.repeated,
    };
    // The prefix, then the rest: a character of the rest at `prefix + j` of the piece is
    // at `prefix + at + j` of the line. A quote that starts in the repeated prefix is
    // placed at the start of the rest.
    let tail = Line {
        text: whole[..prefix].iter().chain(&chars[at..]).collect(),
        origin: match line.origin {
            Origin::Body(start) => Origin::Body(start + at),
            other => other,
        },
        start: line.start + at,
        repeated: prefix,
    };
    Some((head, tail))
}

/// Characters of the `[HH:MM:SS] Speaker: ` prefix at the start of a meeting's line; 0
/// when it has none.
fn speaker_prefix(chars: &[char]) -> usize {
    let timed = chars.len() > 11
        && chars[0] == '['
        && chars[9] == ']'
        && chars[10] == ' '
        && chars[1..9].iter().enumerate().all(|(i, c)| {
            if i == 2 || i == 5 {
                *c == ':'
            } else {
                c.is_ascii_digit()
            }
        });
    if !timed {
        return 0;
    }
    chars[11..]
        .windows(2)
        .position(|pair| pair == [':', ' '])
        .map_or(0, |at| 11 + at + 2)
}

/// Whether `next` belongs with `previous` in one character as the reader sees it: a
/// combining mark (the general blocks, enough for the Latin, Greek and Cyrillic scripts),
/// a joiner, a variation selector or a skin tone after a character, or anything after a
/// zero-width joiner. Only the last resort of [`halve_line`] needs it, for a line with no
/// space in its middle half.
fn joined(previous: char, next: char) -> bool {
    previous == '\u{200D}'
        || matches!(next,
            '\u{0300}'..='\u{036F}' | '\u{1AB0}'..='\u{1AFF}' | '\u{1DC0}'..='\u{1DFF}'
            | '\u{20D0}'..='\u{20FF}' | '\u{FE20}'..='\u{FE2F}'
            | '\u{200C}' | '\u{200D}' | '\u{FE00}'..='\u{FE0F}' | '\u{1F3FB}'..='\u{1F3FF}'
            | '\u{E0020}'..='\u{E007F}' | '\u{E0100}'..='\u{E01EF}')
}

/// A line cut between words into pieces of at most `room` tokens (inside a word only if
/// the word alone is longer). Each piece keeps its origin and its offsets.
fn cut(line: &Line, room: usize, sizer: Sizer) -> Vec<Line> {
    if line_tokens(line, sizer) <= room {
        return vec![line.clone()];
    }
    let chars: Vec<char> = line.text.chars().collect();
    let width = room
        .saturating_sub(7)
        .saturating_mul(sizer.chars_per_token.clamp(1, 3))
        .max(1);
    let mut pieces = Vec::new();
    let mut from = 0;
    while from < chars.len() {
        let mut to = (from + width).min(chars.len());
        if to < chars.len()
            && let Some(space) = chars[from..to].iter().rposition(|c| c.is_whitespace())
            && space > 0
        {
            to = from + space + 1;
        }
        let origin = match line.origin {
            Origin::Body(start) => Origin::Body(start + from),
            other => other,
        };
        pieces.push(Line {
            text: chars[from..to].iter().collect(),
            origin,
            start: line.start + from,
            repeated: if from == 0 { line.repeated } else { 0 },
        });
        from = to;
    }
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curator::source::SourceType;

    const LATIN: Sizer = Sizer { chars_per_token: 3 };

    fn meeting(lines: usize) -> SourceText {
        let mut text = String::from("Meeting · 2026-11-04 10:00 · 36 min\nTracce: Io · Altri\n\n");
        for i in 0..lines {
            text.push_str(&format!(
                "[00:{:02}:{:02}] Altri: frase numero {i} della riunione sul progetto.\n",
                i / 60,
                i % 60
            ));
        }
        SourceText::from_text(SourceType::Meeting, "2026-11-04", "it", &text)
    }

    #[test]
    fn a_source_that_fits_is_one_part() {
        let source = meeting(5);
        assert_eq!(parts(&source, 10_000, LATIN), vec![source.lines.clone()]);
    }

    #[test]
    fn long_sources_split_between_segments_with_overlap() {
        let source = meeting(200);
        let parts = parts(&source, 600, LATIN);
        assert!(parts.len() > 5, "{}", parts.len());
        let header = source.header().len();
        for part in &parts {
            assert!(lines_tokens(part, LATIN) <= 600);
            // Every part repeats the header.
            assert_eq!(&part[..header], source.header());
        }
        // Every segment is in some part, and consecutive parts share some lines.
        for line in &source.lines[header..] {
            assert!(parts.iter().any(|p| p.contains(line)), "{}", line.text);
        }
        for pair in parts.windows(2) {
            let first_of_next = &pair[1][header];
            assert!(pair[0].contains(first_of_next), "no overlap");
        }
    }

    #[test]
    fn a_line_longer_than_a_part_is_cut_between_words() {
        let body = (0..400)
            .map(|i| format!("parola{i}"))
            .collect::<Vec<_>>()
            .join(" ");
        let source = SourceText::from_text(SourceType::Note, "2026-11-04", "it", &body);
        let parts = parts(&source, 200, LATIN);
        assert!(parts.len() > 3);
        // Pieces keep their offsets in the body.
        for part in &parts {
            for line in part {
                let Origin::Body(start) = line.origin else {
                    panic!()
                };
                let expected: String = body
                    .chars()
                    .skip(start)
                    .take(line.text.chars().count())
                    .collect();
                assert_eq!(expected, line.text);
            }
        }
    }

    #[test]
    fn halves_keep_the_header() {
        let source = meeting(5);
        let (first, second) = halves(&source.lines).unwrap();
        let header = source.header().len();
        assert_eq!(first.len(), header + 2);
        assert_eq!(second.len(), header + 3);
        assert_eq!(&second[..header], source.header());
        let tiny = SourceText::from_text(SourceType::Note, "2026-11-04", "it", "a");
        assert!(halves(&tiny.lines).is_none());
    }

    /// One segment is cut inside its text; the second piece repeats when and who, and
    /// its quotes map to the source as in the whole line.
    #[test]
    fn a_halved_segment_repeats_its_time_and_speaker() {
        let one = meeting(1);
        let header = one.header().len();
        let (first, second) = halves(&one.lines).unwrap();
        assert_eq!((first.len(), second.len()), (header + 1, header + 1));
        let (head, tail) = (&first[header].text, &second[header].text);
        let prefix = "[00:00:00] Altri: ";
        assert!(head.starts_with(prefix), "{head}");
        assert!(tail.starts_with(prefix), "{tail}");
        assert_eq!(
            format!("{head}{}", &tail[prefix.len()..]),
            one.lines[header].text
        );
        assert_eq!(second[header].origin, one.lines[header].origin);
        let quote = "sul progetto";
        let whole = crate::curator::evidence::find_in(&one.lines, quote).unwrap();
        let halved = crate::curator::evidence::find_in(&second, quote).unwrap();
        assert_eq!(halved, whole);
        // A quote that starts in the repeated prefix is placed where the rest starts.
        let rest = &tail[prefix.len()..];
        let word = rest.split_whitespace().next().unwrap();
        let from_prefix =
            crate::curator::evidence::find_in(&second, &format!("Altri: {word}")).unwrap();
        let only_word = crate::curator::evidence::find_in(&second, word).unwrap();
        assert_eq!(from_prefix.span, only_word.span);
        assert_eq!(
            only_word.span.start,
            one.lines[header].start + head.chars().count()
        );
        // A segment whose text is a single character is not cut.
        let short = SourceText::from_text(
            SourceType::Meeting,
            "2026-11-04",
            "it",
            "Meeting\n\n[00:00:01] Io: a",
        );
        assert!(halves(&short.lines).is_none());
    }

    /// The two pieces of a note of one line, checked against the body.
    fn halved_note(body: &str) -> (String, String) {
        let source = SourceText::from_text(SourceType::Note, "2026-11-04", "it", body);
        let (first, second) = halves(&source.lines).unwrap();
        let (first, second) = (first.last().unwrap(), second.last().unwrap());
        for piece in [first, second] {
            let Origin::Body(start) = piece.origin else {
                panic!()
            };
            let expected: String = body
                .chars()
                .skip(start)
                .take(piece.text.chars().count())
                .collect();
            assert_eq!(expected, piece.text);
        }
        (first.text.clone(), second.text.clone())
    }

    #[test]
    fn one_line_is_halved_by_sentence_then_by_word_then_by_character() {
        // The end of a sentence nearest the middle.
        let (first, second) =
            halved_note("Prima frase lunga del testo. Seconda frase. Terza frase del testo qui.");
        assert_eq!(first, "Prima frase lunga del testo. ");
        assert_eq!(second, "Seconda frase. Terza frase del testo qui.");
        // No sentence ends in the middle half: between words.
        let (first, second) = halved_note("uno due tre quattro cinque sei sette otto");
        assert_eq!(first, "uno due tre quattro ");
        assert_eq!(second, "cinque sei sette otto");
        // No space at all: between characters, not inside one with its accent.
        let body = "e\u{301}".repeat(6);
        let (first, second) = halved_note(&body);
        assert_eq!(first, "e\u{301}".repeat(3));
        assert_eq!(second, "e\u{301}".repeat(3));
    }
}
