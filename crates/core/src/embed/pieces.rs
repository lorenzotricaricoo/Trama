//! How the text of a source or an item is cut into pieces (decision N2), and the text of a
//! piece read back. No model is called here.
//!
//! - A **transcript** is cut into stretches of whole segments of about [`PIECE_CHARS`],
//!   each starting with the last segment of the one before, so a line said across two
//!   stretches is read with what came before and after it. A transcription still being
//!   written is not cut: its version is marked again when it is sealed.
//! - A **note** or a **document** is cut into stretches of about [`PIECE_CHARS`]
//!   characters at white space, [`OVERLAP_CHARS`] of them shared with the stretch before.
//!   The characters are those of the current version's text, as a citation counts them.
//! - A **summary** is its title, text and key points, cut the same way (it is usually
//!   one piece); a **note typed while recording** is one piece at its minute.
//! - An **item** is one piece: its kind and its text.
//!
//! The text is never stored: a piece keeps where it is and a hash of it. Reading a piece
//! back cuts its owner again and takes the piece with the same place and hash; one that
//! changed meanwhile is not found, and waits for the next pass.

use sha2::{Digest, Sha256};

use crate::storage::{
    Id, Library, NewPiece, Piece, PieceKind, PieceOwner, Result, SourceKind, StorageError,
};

/// About how many characters a piece holds: what [`crate::answer::gather`] gives the
/// model around a hit, so a piece found is a passage as it is.
pub const PIECE_CHARS: usize = 600;
/// Characters a stretch of a note shares with the one before.
pub const OVERLAP_CHARS: usize = 100;

/// A piece as it is cut, with its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CutPiece {
    pub piece: NewPiece,
    pub text: String,
}

fn hash(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn cut(kind: PieceKind, text: String) -> CutPiece {
    CutPiece {
        piece: NewPiece {
            kind,
            segments: None,
            chars: None,
            at_ms: None,
            text_hash: hash(&text),
        },
        text,
    }
}

/// The stretches of `text`, by characters, the end excluded: about [`PIECE_CHARS`] each,
/// cut at white space where there is some, sharing about [`OVERLAP_CHARS`] with the one
/// before. Blank stretches are left out.
pub fn text_windows(text: &str) -> Vec<(usize, usize)> {
    let chars: Vec<char> = text.chars().collect();
    let mut windows = Vec::new();
    let mut start = 0;
    while start < chars.len() {
        let mut end = (start + PIECE_CHARS).min(chars.len());
        if end < chars.len() {
            // Back to the last white space, unless that would leave half a piece.
            let mut at = end;
            while at > start + PIECE_CHARS / 2 && !chars[at - 1].is_whitespace() {
                at -= 1;
            }
            if at > start + PIECE_CHARS / 2 {
                end = at;
            }
        }
        if chars[start..end].iter().any(|c| !c.is_whitespace()) {
            windows.push((start, end));
        }
        if end == chars.len() {
            break;
        }
        // The next starts a little before, at the start of a word.
        let mut next = end.saturating_sub(OVERLAP_CHARS).max(start + 1);
        while next < end && next > start + 1 && !chars[next - 1].is_whitespace() {
            next += 1;
        }
        start = next;
    }
    windows
}

fn text_pieces(kind: PieceKind, text: &str) -> Vec<CutPiece> {
    let chars: Vec<char> = text.chars().collect();
    text_windows(text)
        .into_iter()
        .map(|(start, end)| {
            let stretch: String = chars[start..end].iter().collect();
            let mut piece = cut(kind, stretch);
            piece.piece.chars = Some((start as u32, end as u32));
            piece
        })
        .collect()
}

/// The stretches of a transcript of segments of `lengths` characters, as indexes of its
/// first and last segments: about [`PIECE_CHARS`] each, at least one segment, each but
/// the first starting with the last segment of the one before.
pub fn segment_windows(lengths: &[usize]) -> Vec<(usize, usize)> {
    let mut windows = Vec::new();
    let mut first = 0;
    // Whether `first` is the last segment of the window before.
    let mut shared = false;
    while first < lengths.len() {
        let mut last = first;
        let mut size = lengths[first];
        while last + 1 < lengths.len() && size + lengths[last + 1] <= PIECE_CHARS {
            last += 1;
            size += lengths[last];
        }
        if shared && last == first {
            // Nothing new fits beside the shared segment: start after it.
            first += 1;
            shared = false;
            continue;
        }
        windows.push((first, last));
        if last + 1 == lengths.len() {
            break;
        }
        shared = last > first;
        first = if shared { last } else { last + 1 };
    }
    windows
}

/// The pieces of a source as its text is now.
pub fn cut_source(library: &Library, source_id: Id) -> Result<Vec<CutPiece>> {
    let source = library.source(source_id)?;
    let mut pieces = Vec::new();
    if let Some(version) = library.current_version(source_id)? {
        match (source.kind, version.body.clone()) {
            (SourceKind::Meeting, _) => {
                if version.is_sealed() {
                    let segments = library.segments(version.id)?;
                    let lengths: Vec<usize> = segments
                        .iter()
                        .map(|segment| segment.text.chars().count())
                        .collect();
                    for (first, last) in segment_windows(&lengths) {
                        let window = &segments[first..=last];
                        let text = window
                            .iter()
                            .map(|segment| segment.text.trim())
                            .collect::<Vec<_>>()
                            .join(" ");
                        if text.trim().is_empty() {
                            continue;
                        }
                        let mut piece = cut(PieceKind::Transcript, text);
                        piece.piece.segments = Some((window[0].seq, window[window.len() - 1].seq));
                        piece.piece.at_ms = Some(window[0].start_ms);
                        pieces.push(piece);
                    }
                }
            }
            (SourceKind::Note, Some(body)) => pieces.extend(text_pieces(PieceKind::Note, &body)),
            (SourceKind::Document, Some(body)) => {
                pieces.extend(text_pieces(PieceKind::Document, &body))
            }
            _ => {}
        }
    }
    if let Some(summary) = library.latest_summary(source_id)? {
        pieces.extend(text_pieces(PieceKind::Summary, &summary_text(&summary)));
    }
    if source.kind == SourceKind::Meeting {
        for note in library.recording_notes(source_id)? {
            let text = note.text.trim();
            if text.is_empty() {
                continue;
            }
            let mut piece = cut(PieceKind::RecordingNote, text.to_owned());
            piece.piece.at_ms = Some(note.at_ms);
            pieces.push(piece);
        }
    }
    Ok(pieces)
}

/// A summary as it is embedded: its title, text and key points, one per line.
fn summary_text(summary: &crate::storage::Summary) -> String {
    let mut lines = vec![summary.title.trim(), summary.body.trim()];
    lines.extend(summary.key_points.iter().map(|point| point.text.trim()));
    lines.retain(|line| !line.is_empty());
    lines.join("\n")
}

/// The piece of an item as it is now: its kind and its text.
pub fn cut_item(library: &Library, item_id: Id) -> Result<Vec<CutPiece>> {
    let item = library.item(item_id)?.item;
    let kind = item.kind.as_str().replace('_', " ");
    Ok(vec![cut(
        PieceKind::Item,
        format!("{kind}: {}", item.text.trim()),
    )])
}

/// The pieces of `owner` as its text is now; none for one deleted meanwhile.
pub fn cut_owner(library: &Library, owner: PieceOwner) -> Result<Vec<CutPiece>> {
    let cut = match owner {
        PieceOwner::Source(id) => cut_source(library, id),
        PieceOwner::Item(id) => cut_item(library, id),
    };
    match cut {
        Err(StorageError::NotFound { .. }) => Ok(Vec::new()),
        other => other,
    }
}

/// The texts of `pieces`, in their order: `None` for a piece whose text changed since it
/// was cut (it waits for the next pass).
pub fn piece_texts(library: &Library, pieces: &[Piece]) -> Result<Vec<Option<String>>> {
    let mut cuts: Vec<(PieceOwner, Vec<CutPiece>)> = Vec::new();
    let mut texts = Vec::with_capacity(pieces.len());
    for piece in pieces {
        let index = match cuts.iter().position(|(owner, _)| *owner == piece.owner) {
            Some(index) => index,
            None => {
                cuts.push((piece.owner, cut_owner(library, piece.owner)?));
                cuts.len() - 1
            }
        };
        texts.push(
            cuts[index]
                .1
                .iter()
                .find(|cut| cut.piece == piece.piece)
                .map(|cut| cut.text.clone()),
        );
    }
    Ok(texts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_text_is_one_window() {
        assert_eq!(text_windows("The launch moves to May."), [(0, 24)]);
        assert!(text_windows("   ").is_empty());
        assert!(text_windows("").is_empty());
    }

    #[test]
    fn a_long_text_is_cut_at_white_space_with_some_overlap() {
        let text = "word ".repeat(400);
        let windows = text_windows(&text);
        let chars: Vec<char> = text.chars().collect();
        assert!(windows.len() > 2);
        for pair in windows.windows(2) {
            let ((start, end), (next, _)) = (pair[0], pair[1]);
            assert!(end - start <= PIECE_CHARS);
            assert!(next < end, "the next window starts before the end");
            assert!(end - next <= OVERLAP_CHARS + 5);
            assert!(chars[end - 1].is_whitespace(), "cut after a word");
            assert!(!chars[next].is_whitespace() && chars[next - 1].is_whitespace());
        }
        assert_eq!(windows.last().unwrap().1, chars.len());
    }

    #[test]
    fn a_text_with_no_white_space_is_still_cut() {
        let text = "x".repeat(PIECE_CHARS * 2 + 10);
        let windows = text_windows(&text);
        assert_eq!(windows[0], (0, PIECE_CHARS));
        assert_eq!(windows.last().unwrap().1, text.len());
    }

    #[test]
    fn windows_count_characters_not_bytes() {
        let text = "è ".repeat(400);
        let windows = text_windows(&text);
        assert_eq!(windows.last().unwrap().1, 800);
    }

    #[test]
    fn segments_are_grouped_with_the_last_one_shared() {
        assert_eq!(
            segment_windows(&[200, 200, 200, 200, 200]),
            [(0, 2), (2, 4)]
        );
        assert_eq!(segment_windows(&[100]), [(0, 0)]);
        assert!(segment_windows(&[]).is_empty());
        // A segment too long alone is a piece alone, and the next one starts after it.
        assert_eq!(segment_windows(&[900, 100, 900]), [(0, 0), (1, 1), (2, 2)]);
        // A shared segment with no room for the next is not a piece again.
        assert_eq!(segment_windows(&[300, 300, 700]), [(0, 1), (2, 2)]);
    }
}
