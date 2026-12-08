//! Names spelled alike (#374): how the curator tells that a name it reads may be a known
//! person's written otherwise. The transcription writes a name as it hears it, so the
//! same person comes back as "Marko", "Bianki" or "Federica". The maintenance pass
//! ([`super::maintain`]) uses the same measure to pair people, and a run of the curator
//! uses it at reading time to ask, not to create a second person in silence.
//!
//! Every function takes words already folded ([`super::fold_name`]: lower case, no
//! punctuation); accents are left out here.

use crate::storage::Id;

/// How alike two words of different spelling are, from the least to the most sure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum WordLikeness {
    /// One is the initial of the other ("b" and "bianchi").
    Initial,
    /// Spelled alike: an edit distance of at most 30% of the longer word, written or
    /// heard, on words of at least 4 letters ("federica" and "federico").
    Spelling,
    /// The same sounds for a transcriber ("marko" and "marco", "bianki" and "bianchi",
    /// "anna" and "hanna", "simon" and "simone").
    Sound,
    /// The same word, accents aside.
    Same,
}

/// How sure a name read is a known person's spelled otherwise ([`spelled_alike`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Closeness {
    /// At the limit: a word only spelled alike or an initial, or a name of one word. Asked
    /// about only for a known person who shares a project with the source.
    Limit,
    /// Every word of two full names the same or sounding the same: asked about when they
    /// are the only person close.
    Sound,
}

/// Least share of the longer word that must stay the same for two words to be spelled
/// alike.
const SPELLING: f64 = 0.7;
/// Shortest word compared by spelling.
const SPELLING_LETTERS: usize = 4;
/// Shortest sound compared.
const SOUND_LETTERS: usize = 3;

/// A letter without its accent, for the accents of Italian and of the names it borrows.
fn plain(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'è' | 'é' | 'ê' | 'ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' => 'o',
        'ù' | 'ú' | 'û' | 'ü' => 'u',
        'ç' => 'c',
        'ñ' => 'n',
        'ý' | 'ÿ' => 'y',
        other => other,
    }
}

/// A word without its accents.
pub(crate) fn without_accents(word: &str) -> String {
    word.chars().map(plain).collect()
}

/// Edit distance of two words, in characters.
pub(crate) fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut previous = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let substitution = previous + usize::from(ca != *cb);
            previous = row[j + 1];
            row[j + 1] = substitution.min(previous + 1).min(row[j] + 1);
        }
    }
    row[b.len()]
}

/// How a word sounds to a transcriber of Italian and English: a hard `c`, `ch`, `ck`,
/// `q` and `k` are one sound, `y` and `j` are `i`, `w` is `v`, `ph` is `f`, `h` is
/// silent, and a double letter is one.
pub(crate) fn sound(word: &str) -> String {
    let letters: Vec<char> = without_accents(word).chars().collect();
    let mut key = String::with_capacity(letters.len());
    let mut i = 0;
    while i < letters.len() {
        let next = letters.get(i + 1).copied();
        let (c, skip) = match letters[i] {
            'c' if matches!(next, Some('h' | 'k')) => ('k', 1),
            'c' if matches!(next, Some('e' | 'i')) => ('c', 0),
            'c' | 'k' | 'q' => ('k', 0),
            'p' if next == Some('h') => ('f', 1),
            'y' | 'j' => ('i', 0),
            'w' => ('v', 0),
            'h' => {
                i += 1;
                continue;
            }
            other => (other, 0),
        };
        if !key.ends_with(c) {
            key.push(c);
        }
        i += 1 + skip;
    }
    key
}

fn is_vowel(c: char) -> bool {
    matches!(c, 'a' | 'e' | 'i' | 'o' | 'u')
}

/// Whether two sounds are the same, or one is the other with its final vowel dropped
/// ("simon" and "simone").
fn same_sound(a: &str, b: &str) -> bool {
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    if short.chars().count() < SOUND_LETTERS {
        return false;
    }
    short == long
        || (long.len() == short.len() + 1
            && long.starts_with(short)
            && long.chars().last().is_some_and(is_vowel)
            && !short.chars().last().is_some_and(is_vowel))
}

fn spelled(a: &str, b: &str) -> bool {
    let longest = a.chars().count().max(b.chars().count());
    longest > 0 && 1.0 - edit_distance(a, b) as f64 / longest as f64 >= SPELLING
}

/// How alike two folded words are; `None` when they are not.
pub(crate) fn word_likeness(a: &str, b: &str) -> Option<WordLikeness> {
    let (a, b) = (without_accents(a), without_accents(b));
    if a == b {
        return Some(WordLikeness::Same);
    }
    let (la, lb) = (a.chars().count(), b.chars().count());
    if (la == 1 && b.starts_with(&a)) || (lb == 1 && a.starts_with(&b)) {
        return Some(WordLikeness::Initial);
    }
    let (sound_a, sound_b) = (sound(&a), sound(&b));
    if same_sound(&sound_a, &sound_b) {
        return Some(WordLikeness::Sound);
    }
    if la >= SPELLING_LETTERS
        && lb >= SPELLING_LETTERS
        && (spelled(&a, &b) || spelled(&sound_a, &sound_b))
    {
        return Some(WordLikeness::Spelling);
    }
    None
}

/// Two words that may be the same: equal, an initial of the other, spelled or sounding
/// alike. What the maintenance pass compares names with.
pub(crate) fn words_close(a: &str, b: &str) -> bool {
    word_likeness(a, b).is_some()
}

/// Whether a name read (`read`) may be a known name (`known`) spelled otherwise, and how
/// sure: two names of as many words, each the same or alike in order, at least one of
/// them not the same and not every one an initial; or a name of one word alike, not the
/// same, to the first word of the other. `None` when they are the same words (a known
/// name, not a spelling) or not alike.
pub(crate) fn spelled_alike(read: &[String], known: &[String]) -> Option<Closeness> {
    if read.is_empty() || known.is_empty() {
        return None;
    }
    if read.len() != known.len() {
        let (one, other) = match (read, known) {
            ([one], other) | (other, [one]) => (one, other),
            _ => return None,
        };
        return match word_likeness(one, &other[0])? {
            WordLikeness::Sound | WordLikeness::Spelling => Some(Closeness::Limit),
            WordLikeness::Same | WordLikeness::Initial => None,
        };
    }
    let likeness: Vec<WordLikeness> = read
        .iter()
        .zip(known)
        .map(|(a, b)| word_likeness(a, b))
        .collect::<Option<_>>()?;
    if likeness.iter().all(|l| *l == WordLikeness::Same)
        || !likeness.iter().any(|l| *l > WordLikeness::Initial)
    {
        return None;
    }
    let sounds = likeness.iter().all(|l| *l >= WordLikeness::Sound);
    Some(if sounds && read.len() >= 2 {
        Closeness::Sound
    } else {
        Closeness::Limit
    })
}

/// A known person a name read is close to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Near {
    pub id: Id,
    pub closeness: Closeness,
    /// Whether they share a project with the source.
    pub shares_project: bool,
}

/// The one known person to ask about, of those a name read is close to: the only one, or
/// else the only one who shares a project with the source; never one at the limit who
/// shares none. `None` when there is nobody to ask about: the name is a new person, as
/// before, since asking too much is worse than a duplicate the maintenance pass may find.
pub(crate) fn whom_to_ask(near: &[Near]) -> Option<Near> {
    let one = match near {
        [] => return None,
        [one] => *one,
        several => {
            let mut sharing = several.iter().filter(|n| n.shares_project);
            match (sharing.next(), sharing.next()) {
                (Some(one), None) => *one,
                _ => return None,
            }
        }
    };
    (one.closeness == Closeness::Sound || one.shares_project).then_some(one)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(name: &str) -> Vec<String> {
        super::super::fold_name(name)
            .split(' ')
            .filter(|w| !w.is_empty())
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn sounds_are_those_a_transcriber_confuses() {
        for (a, b) in [
            ("marco", "marko"),
            ("bianchi", "bianki"),
            ("chiara", "kiara"),
            ("nicola", "nikola"),
            ("anna", "hanna"),
            ("tommaso", "tomaso"),
            ("villa", "vila"),
            ("yuri", "iuri"),
            ("jacopo", "iacopo"),
            ("walter", "valter"),
            ("stephen", "stefen"),
            ("kathy", "cathi"),
            ("nicolò", "nicolo"),
            ("ugo", "hugo"),
        ] {
            assert_eq!(sound(a), sound(b), "{a} and {b}");
        }
        for (a, b) in [
            ("marco", "marta"),
            ("luca", "lucia"),
            ("cecilia", "kekilia"),
            ("federica", "federico"),
        ] {
            assert_ne!(sound(a), sound(b), "{a} and {b}");
        }
    }

    #[test]
    fn words_are_alike_by_sound_spelling_or_initial() {
        use WordLikeness::*;
        for (a, b, likeness) in [
            ("rossi", "rossi", Some(Same)),
            ("niccolò", "niccolo", Some(Same)),
            ("b", "bianchi", Some(Initial)),
            ("marko", "marco", Some(Sound)),
            ("bianki", "bianchi", Some(Sound)),
            ("simon", "simone", Some(Sound)),
            ("michele", "michel", Some(Sound)),
            ("anna", "hanna", Some(Sound)),
            ("federica", "federico", Some(Spelling)),
            ("galli", "gallo", Some(Spelling)),
            ("riva", "rita", Some(Spelling)),
            ("marina", "martina", Some(Spelling)),
            ("mario", "maria", Some(Spelling)),
            ("marco", "marta", None),
            ("luca", "lucio", None),
            ("ugo", "ada", None),
            ("eva", "ivo", None),
            ("b", "conti", None),
            ("anna", "anne", Some(Spelling)),
            ("rossi", "russo", None),
        ] {
            assert_eq!(word_likeness(a, b), likeness, "{a} and {b}");
            assert_eq!(word_likeness(b, a), likeness, "{b} and {a}");
        }
    }

    #[test]
    fn names_read_are_close_to_known_ones() {
        use Closeness::*;
        for (read, known, closeness) in [
            // Full names heard otherwise: every word the same or sounding the same.
            ("Marko Bellini", "Marco Bellini", Some(Sound)),
            ("Giulia Bianki", "Giulia Bianchi", Some(Sound)),
            ("Tomaso Rinaldi", "Tommaso Rinaldi", Some(Sound)),
            ("Chiara Vila", "Chiara Villa", Some(Sound)),
            ("Kevin Walsh", "Kevin Welsh", Some(Limit)),
            ("Hanna Weber", "Anna Weber", Some(Sound)),
            ("Hanna", "Anna", Some(Limit)),
            // A word only spelled alike, or an initial: at the limit.
            ("Federica Neri", "Federico Neri", Some(Limit)),
            ("Luca Gallo", "Luca Galli", Some(Limit)),
            ("Valentina Rita", "Valentina Riva", Some(Limit)),
            ("Luca B.", "Luca Bianchi", Some(Limit)),
            ("Marina Rosetti", "Martina Rosati", Some(Limit)),
            // A first name alone and a full name.
            ("Federica", "Federico Neri", Some(Limit)),
            ("Marko", "Marco", Some(Limit)),
            ("Marco Rossi", "Marko", Some(Limit)),
            // Not a spelling: the same name, one inside the other, or other people.
            ("Marco Rossi", "Marco Rossi", None),
            ("Marco", "Marco Rossi", None),
            ("Marco Rossi", "Marta Rossi", None),
            ("Luca B.", "Luca C.", None),
            ("Luca Galli", "Matteo Gallo", None),
            ("Giulia Conti", "Giulia Ferri", None),
            ("Silvia Testa", "Ilaria Testa", None),
            ("M. B.", "Marco Bellini", None),
            ("Anna Maria Rossi", "Anna Rossi", None),
        ] {
            assert_eq!(
                spelled_alike(&w(read), &w(known)),
                closeness,
                "{read} / {known}"
            );
        }
    }

    #[test]
    fn only_one_person_close_is_asked_about() {
        let (a, b) = (crate::storage::new_id(), crate::storage::new_id());
        let near = |id, closeness, shares_project| Near {
            id,
            closeness,
            shares_project,
        };
        use Closeness::*;
        let cases = [
            (vec![], None),
            (vec![near(a, Sound, false)], Some(a)),
            (vec![near(a, Limit, true)], Some(a)),
            // At the limit and no project in common: not asked.
            (vec![near(a, Limit, false)], None),
            // Several close: the only one of the source's projects, or nobody.
            (vec![near(a, Sound, false), near(b, Sound, false)], None),
            (vec![near(a, Limit, true), near(b, Sound, false)], Some(a)),
            (vec![near(a, Limit, true), near(b, Limit, true)], None),
        ];
        for (near, asked) in cases {
            assert_eq!(whom_to_ask(&near).map(|n| n.id), asked, "{near:?}");
        }
    }

    #[test]
    fn edit_distance_counts_characters() {
        assert_eq!(edit_distance("bianchi", "bianki"), 2);
        assert_eq!(edit_distance("", "abc"), 3);
        assert_eq!(edit_distance("città", "citta"), 1);
    }
}
