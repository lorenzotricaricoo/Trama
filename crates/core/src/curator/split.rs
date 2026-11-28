//! Splitting a source too long for the model into parts, on line boundaries.
//!
//! A meeting has one line per segment, so parts split between segments; a note splits
//! between lines. Each part repeats the meeting's header and the last lines of the part
//! before it (the overlap), so an item said across the cut is seen whole at least once;
//! the copies are merged afterwards. A line longer than a part on its own is cut between
//! words. Sizes use the summary's pessimistic [`Sizer`].

use super::source::{Line, Origin, SourceText};
use crate::summary::split::Sizer;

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
/// whole part was cut at the output limit. `None` when the body has a single line.
pub(crate) fn halves(lines: &[Line]) -> Option<(Vec<Line>, Vec<Line>)> {
    let header = lines
        .iter()
        .take_while(|l| l.origin == Origin::Header)
        .count();
    let body = &lines[header..];
    if body.len() < 2 {
        return None;
    }
    let middle = body.len() / 2;
    let mut first = lines[..header].to_vec();
    first.extend_from_slice(&body[..middle]);
    let mut second = lines[..header].to_vec();
    second.extend_from_slice(&body[middle..]);
    Some((first, second))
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
        assert!(halves(&meeting(1).lines).is_none());
    }
}
