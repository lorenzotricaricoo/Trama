//! Safe file names from titles: plain ASCII in lowercase, words joined by `-`, never a
//! name Windows reserves, never longer than [`MAX_STEM_CHARS`], and two records never
//! given the same name ([`FileNames`]).
//!
//! `Riunione di café / "Q1"` gives `riunione-di-cafe-q1`; a title with no Latin letter
//! left gives the fallback the caller passes. A name taken already, or reserved, gets a
//! short suffix from the record's id: the same id always gets the same one.

use std::collections::HashSet;

use crate::storage::Id;

/// Longest stem, in characters (all ASCII), before a suffix and the extension.
pub const MAX_STEM_CHARS: usize = 60;

/// Names Windows keeps for devices, whatever the extension: `con.md` can't be written.
const RESERVED: &[&str] = &[
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// A letter with a mark as the ASCII letters it is written with, `None` for a letter
/// with no such spelling (which ends a word).
fn fold(c: char) -> Option<&'static str> {
    Some(match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => "a",
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => "c",
        'ď' | 'đ' | 'ð' => "d",
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => "e",
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => "g",
        'ĥ' | 'ħ' => "h",
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => "i",
        'ĵ' => "j",
        'ķ' => "k",
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => "l",
        'ñ' | 'ń' | 'ņ' | 'ň' => "n",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => "o",
        'ŕ' | 'ŗ' | 'ř' => "r",
        'ś' | 'ŝ' | 'ş' | 'š' | 'ș' => "s",
        'ţ' | 'ť' | 'ŧ' | 'ț' => "t",
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => "u",
        'ŵ' => "w",
        'ý' | 'ÿ' | 'ŷ' => "y",
        'ź' | 'ż' | 'ž' => "z",
        'ß' => "ss",
        'æ' => "ae",
        'œ' => "oe",
        'þ' => "th",
        _ => return None,
    })
}

/// `text` as a file name stem: ASCII letters and digits in lowercase, the words joined by
/// `-`, at most [`MAX_STEM_CHARS`]; empty when nothing is left.
pub fn stem(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut gap = false;
    for c in text.chars().flat_map(char::to_lowercase) {
        let letters = if c.is_ascii_alphanumeric() {
            Some(c.encode_utf8(&mut [0; 4]).to_owned())
        } else {
            fold(c).map(str::to_owned)
        };
        match letters {
            Some(letters) => {
                if gap && !out.is_empty() {
                    out.push('-');
                }
                gap = false;
                out.push_str(&letters);
            }
            None => gap = true,
        }
    }
    if out.len() > MAX_STEM_CHARS {
        // At the last word that fits, unless that leaves too little.
        let cut = &out[..MAX_STEM_CHARS];
        out = match cut.rfind('-') {
            Some(at) if at >= MAX_STEM_CHARS / 2 => cut[..at].to_owned(),
            _ => cut.trim_end_matches('-').to_owned(),
        };
    }
    out
}

/// The stem of a record's file: [`stem`] of `title` after `prefix` (a date), or of
/// `fallback` when the title leaves nothing.
pub fn record_stem(prefix: Option<&str>, title: &str, fallback: &str) -> String {
    let mut name = stem(title);
    if name.is_empty() {
        name = stem(fallback);
    }
    if name.is_empty() {
        name = "untitled".to_owned();
    }
    match prefix {
        Some(prefix) => format!("{prefix}-{name}"),
        None => name,
    }
}

/// Whether Windows keeps `stem` for a device.
pub fn is_reserved(stem: &str) -> bool {
    RESERVED.contains(&stem.to_ascii_lowercase().as_str())
}

/// The short suffix of a record's id: its last six hex digits, the random ones of an id.
fn suffix(id: Id) -> String {
    let simple = id.simple().to_string();
    simple[simple.len() - 6..].to_owned()
}

/// The names given in one folder, so that no two records get the same one.
#[derive(Debug, Default)]
pub struct FileNames {
    taken: HashSet<String>,
}

impl FileNames {
    pub fn new() -> Self {
        Self::default()
    }

    /// The file name for the record `id` whose stem is `stem`, with `extension`: the stem
    /// itself when it is free and not reserved, else the stem and the id's suffix, else
    /// the stem and the whole id.
    pub fn claim(&mut self, stem: &str, id: Id, extension: &str) -> String {
        let candidates = [
            stem.to_owned(),
            format!("{stem}-{}", suffix(id)),
            format!("{stem}-{}", id.simple()),
        ];
        let mut chosen = candidates[2].clone();
        for candidate in candidates {
            if !is_reserved(&candidate) && !self.taken.contains(&candidate) {
                chosen = candidate;
                break;
            }
        }
        self.taken.insert(chosen.clone());
        format!("{chosen}.{extension}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accents_are_folded_and_the_rest_joins_words() {
        assert_eq!(stem("Riunione di café / \"Q1\""), "riunione-di-cafe-q1");
        assert_eq!(stem("Ærøskøbing Straße"), "aeroskobing-strasse");
        assert_eq!(stem("Łódź — piano 2027"), "lodz-piano-2027");
        assert_eq!(stem("  ../..\\etc/passwd  "), "etc-passwd");
        assert_eq!(stem("a:b*c?d|e<f>g"), "a-b-c-d-e-f-g");
        assert_eq!(stem("会议"), "");
        assert_eq!(stem(""), "");
    }

    #[test]
    fn a_long_title_is_cut_at_a_word() {
        let long = "word ".repeat(40);
        let name = stem(&long);
        assert!(name.len() <= MAX_STEM_CHARS, "{name}");
        assert!(name.ends_with("word"), "{name}");
        let one = "x".repeat(200);
        assert_eq!(stem(&one).len(), MAX_STEM_CHARS);
    }

    #[test]
    fn a_title_with_nothing_left_takes_the_fallback() {
        assert_eq!(record_stem(None, "会议", "Untitled note"), "untitled-note");
        assert_eq!(
            record_stem(Some("2027-01-15"), "", "meeting"),
            "2027-01-15-meeting"
        );
        assert_eq!(record_stem(None, "!!", "?"), "untitled");
    }

    #[test]
    fn reserved_names_and_duplicates_get_the_ids_suffix() {
        let a = Id::parse_str("018f0000-0000-7000-8000-00000000abcd").unwrap();
        let b = Id::parse_str("018f0000-0000-7000-8000-0000001234ef").unwrap();
        let c = Id::parse_str("018f0000-0000-7000-8000-0000001234ef").unwrap();
        let mut names = FileNames::new();
        assert_eq!(names.claim("con", a, "md"), "con-00abcd.md");
        assert_eq!(names.claim("LPT1", b, "md"), "LPT1-1234ef.md");
        assert_eq!(names.claim("atlas", a, "md"), "atlas.md");
        assert_eq!(names.claim("atlas", b, "md"), "atlas-1234ef.md");
        // The same suffix again: the whole id.
        assert_eq!(
            names.claim("atlas", c, "md"),
            "atlas-018f00000000700080000000001234ef.md"
        );
        assert!(is_reserved("Nul"));
        assert!(!is_reserved("nullable"));
    }
}
