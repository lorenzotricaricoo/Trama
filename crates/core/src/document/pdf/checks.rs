//! The reader's own checks, where the spike found the library's judgement wrong.
//!
//! - **A whole file.** A PDF ends with `startxref`, the offset of its cross-reference, and
//!   `%%EOF`. A file cut short has neither, and the library rebuilt one into pages of
//!   glyph codes without an error. A file whose last cross-reference is not where it says
//!   is damaged too: being strict here may refuse a few files other readers repair, which
//!   real files will tell.
//! - **Text that reads as text.** A font with no map from its glyphs to letters gives
//!   codes, not words. The thresholds below were chosen on the spike's generated samples,
//!   where every real page passes with a wide margin and the garbage fails; they need real
//!   files to be confirmed.

use memchr::memmem;

/// How far from the end of the file `startxref` and `%%EOF` are looked for. Some writers
/// add a few bytes after `%%EOF`; a kilobyte covers them.
const TAIL: usize = 1024;

/// How far from the start the header `%PDF-` is looked for (the specification allows bytes
/// before it, and some writers put them there).
const HEAD: usize = 1024;

/// Fewer letters than this on a page is a page with no text: a page number alone, or a
/// stray mark.
const MIN_LETTERS: usize = 3;

/// More than this share, in percent, of the visible characters being control,
/// replacement or private-use characters is not text.
const MAX_ODD_PERCENT: usize = 5;

/// Less than this share, in percent, of the visible characters in word-like tokens is not
/// text. On the samples, real pages are above 90%.
const MIN_WORDLIKE_PERCENT: usize = 60;

/// Characters that may sit inside a word-like token: apostrophes (`l'offerta`), hyphens,
/// and the punctuation of numbers, dates and abbreviations (`48.500,00`, `17/2026`).
const INSIDE_WORD: &[char] = &['\'', '’', '-', '‐', '.', ',', '/', ':'];

/// Longest word-like token, in characters.
const MAX_WORD: usize = 40;

/// Whether the bytes look like a whole PDF: a header, then at the end `startxref` with an
/// offset where a cross-reference table (`xref`) or stream (`<n> <g> obj`) starts, then
/// `%%EOF`.
pub(super) fn structure_is_whole(bytes: &[u8]) -> bool {
    if memmem::find(&bytes[..bytes.len().min(HEAD)], b"%PDF-").is_none() {
        return false;
    }
    let tail_start = bytes.len().saturating_sub(TAIL);
    let tail = &bytes[tail_start..];
    let Some(eof) = memmem::rfind(tail, b"%%EOF") else {
        return false;
    };
    let Some(startxref) = memmem::rfind(&tail[..eof], b"startxref") else {
        return false;
    };
    let after = &tail[startxref + b"startxref".len()..eof];
    let Some(offset) = std::str::from_utf8(after)
        .ok()
        .and_then(|text| text.trim().parse::<usize>().ok())
    else {
        return false;
    };
    let Some(at) = bytes.get(offset..) else {
        return false;
    };
    let at = trim_start(at);
    at.starts_with(b"xref") || starts_with_object(at)
}

/// Whether `bytes` start with `<number> <number> obj`.
fn starts_with_object(bytes: &[u8]) -> bool {
    let (rest, number) = digits(bytes);
    if !number {
        return false;
    }
    let (rest, generation) = digits(trim_start(rest));
    generation && trim_start(rest).starts_with(b"obj")
}

fn digits(bytes: &[u8]) -> (&[u8], bool) {
    let count = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
    (&bytes[count..], count > 0)
}

fn trim_start(bytes: &[u8]) -> &[u8] {
    let count = bytes
        .iter()
        .take_while(|b| b.is_ascii_whitespace() || **b == 0)
        .count();
    &bytes[count..]
}

/// Whether the text of a page reads as text: enough letters, few characters that never
/// occur in text, and most of it in tokens shaped like words.
pub(super) fn plausible(text: &str) -> bool {
    let mut visible = 0usize;
    let mut letters = 0usize;
    let mut odd = 0usize;
    for c in text.chars().filter(|c| !c.is_whitespace()) {
        visible += 1;
        if c.is_alphabetic() {
            letters += 1;
        }
        if is_odd(c) {
            odd += 1;
        }
    }
    if letters < MIN_LETTERS || odd * 100 > visible * MAX_ODD_PERCENT {
        return false;
    }
    let wordlike: usize = text
        .split_whitespace()
        .filter(|token| is_wordlike(token))
        .map(|token| token.chars().count())
        .sum();
    wordlike * 100 >= visible * MIN_WORDLIKE_PERCENT
}

fn is_odd(c: char) -> bool {
    c.is_control() || c == '\u{FFFD}' || ('\u{E000}'..='\u{F8FF}').contains(&c)
}

/// A token is word-like when, without the punctuation around it, it is letters and digits
/// with at most the joining characters of [`INSIDE_WORD`] inside.
fn is_wordlike(token: &str) -> bool {
    let core = token.trim_matches(|c: char| !c.is_alphanumeric());
    !core.is_empty()
        && core.chars().count() <= MAX_WORD
        && core
            .chars()
            .all(|c| c.is_alphanumeric() || INSIDE_WORD.contains(&c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_text_is_plausible() {
        for text in [
            "Verbale della riunione del 4 novembre\nPresenti: Marta Ferlini, Ugo Bastiani.",
            "Il corrispettivo è fissato in € 48.500,00 (quarantottomilacinquecento euro).",
            "Rata | Scadenza | Importo\nPrima | 15 marzo | € 16.000,00",
            "Così com’è, la città dà già un’idea: «perfino i più scettici».",
            "The contract invoice draft analysis, approved on 17/2026.",
        ] {
            assert!(plausible(text), "{text}");
        }
    }

    #[test]
    fn glyph_codes_and_near_empty_pages_are_not() {
        for text in [
            // From the spike: a truncated file rebuilt by the library.
            "\u{8c}L\u{8c}À]Á]vÀ}]u]o\u{90}\u{9a}}v\u{89}\u{89}\u{8c}}Àoo]À\u{8c}Ço]À",
            // From the spike: a font with no map to letters, read by another library.
            "sooo]v]}vov}u\nWvWD&o]v]UhP}v]UoD}vP}UW]}^oo]UE]KooXv\nP].}Wd}]tv.oX",
            "\u{E001}\u{E002}\u{E003}\u{E004} abc",
            "12",
            "",
            "  \n ",
        ] {
            assert!(!plausible(text), "{text:?}");
        }
    }

    /// A minimal whole PDF, with its cross-reference where `startxref` says.
    fn whole() -> Vec<u8> {
        let mut pdf = b"%PDF-1.7\n1 0 obj\n<< /Type /Catalog >>\nendobj\n".to_vec();
        let xref = pdf.len();
        pdf.extend_from_slice(b"xref\n0 2\n0000000000 65535 f \n0000000009 00000 n \n");
        pdf.extend_from_slice(
            format!("trailer\n<< /Size 2 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").as_bytes(),
        );
        pdf
    }

    #[test]
    fn a_whole_file_passes_and_a_cut_one_does_not() {
        let pdf = whole();
        assert!(structure_is_whole(&pdf));
        assert!(!structure_is_whole(&pdf[..pdf.len() * 6 / 10]));
        assert!(!structure_is_whole(&pdf[..pdf.len() - 7]));
        assert!(!structure_is_whole(b"not a pdf at all"));
        assert!(!structure_is_whole(b""));
    }

    #[test]
    fn startxref_must_point_at_a_cross_reference() {
        let pdf = String::from_utf8(whole()).unwrap();
        let wrong = pdf.replace("startxref\n4", "startxref\n3");
        assert!(!structure_is_whole(wrong.as_bytes()));
        let outside = pdf.replace("startxref\n4", "startxref\n94");
        assert!(!structure_is_whole(outside.as_bytes()));
        // A cross-reference stream: the offset points at an object.
        let stream = pdf.replace("xref\n0 2", "7 0 obj\n<< /Type /XRef >>");
        assert!(structure_is_whole(stream.as_bytes()));
    }
}
