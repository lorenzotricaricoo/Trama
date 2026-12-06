//! The checks of the copies step (#235), one function each. The model proposes that an
//! item is a copy of another; a copy folds only when no check refuses it, and the first
//! check that does is recorded ([`Guard`]), so the evaluation can say what each one costs.
//!
//! The checks read the texts as words ([`Said`]): names, numbers and their units, words of
//! scope, of time and of change, compared lower case and without accents, Italian and
//! English. They catch a difference in the specifics two items say. They cannot read
//! meaning: two items about different objects said with common nouns ("inviare il
//! preventivo del pilota" and "inviare la bozza del contratto di pilota"), or a change
//! said with words outside these lists ("da remoto", later "in ufficio"), pass every
//! check, and only the model keeps them apart.

use std::collections::{BTreeSet, HashSet};

use super::super::fold::{self, Facts};
use super::super::{Owner, ProposedItem};
use crate::storage::ItemKind;

/// Least confidence of a group for its copies to fold. A fixed number, not the review
/// threshold of items, which measures another thing. 0.8 since the replay of the run of 6
/// December 2026 (#235): read by hand, the band 0.8–0.9 held no two facts, the band below
/// it did. Provisional until a paid run measures it again (`docs/development/curator-eval.md`).
pub const COPIES_THRESHOLD: f64 = 0.8;

/// The check that refused a copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Guard {
    /// The group's confidence is below [`COPIES_THRESHOLD`].
    Confidence,
    /// The copy is an item an earlier read recorded (or the user undid), and the item that
    /// stays is not that item.
    Pin,
    /// The item that stays is an earlier item, and the copy is of its kind and more
    /// detailed.
    MoreDetailed,
    /// Two kinds that never fold ([`kinds`]).
    Kinds,
    /// Something tells them apart ([`conflict`]), with the item that stays or a copy
    /// already accepted in the group.
    Conflict,
    /// An item either of them stands for (folded before) is told apart from the other
    /// side ([`chain`]).
    Chain,
    /// The copy says a deadline, project, owner (or, into an earlier item, a reason) the
    /// item that stays does not ([`says_more`]).
    SaysMore,
    /// They do not say the same numbers ([`numbers`]).
    Numbers,
    /// A name of the copy is not a word of the item that stays, or both list names and
    /// the lists differ ([`names`]).
    Names,
    /// What they share comes in another order ([`order`]).
    Order,
    /// They do not say the same scope ([`scope`]).
    Scope,
    /// The copy says when, and not as the item that stays does ([`time`]).
    Time,
    /// They do not say the same change ([`change_words`]).
    ChangeWords,
    /// A copy the model was sure of would become an unsure item of another kind.
    Lowers,
}

impl Guard {
    pub const ALL: [Guard; 14] = [
        Guard::Confidence,
        Guard::Pin,
        Guard::MoreDetailed,
        Guard::Kinds,
        Guard::Conflict,
        Guard::Chain,
        Guard::SaysMore,
        Guard::Numbers,
        Guard::Names,
        Guard::Order,
        Guard::Scope,
        Guard::Time,
        Guard::ChangeWords,
        Guard::Lowers,
    ];

    /// The name the evaluation's lines and table use.
    pub fn as_str(self) -> &'static str {
        match self {
            Guard::Confidence => "confidence",
            Guard::Pin => "pin",
            Guard::MoreDetailed => "more_detailed",
            Guard::Kinds => "kinds",
            Guard::Conflict => "conflict",
            Guard::Chain => "chain",
            Guard::SaysMore => "says_more",
            Guard::Numbers => "numbers",
            Guard::Names => "names",
            Guard::Order => "order",
            Guard::Scope => "scope",
            Guard::Time => "time",
            Guard::ChangeWords => "change_words",
            Guard::Lowers => "lowers",
        }
    }
}

/// Words that set the scope of a fact, plain: a copy with one the item that stays does
/// not have says something else, and two items that both have some say them in the same
/// order ("più personale e meno consulenti" is not "meno personale e più consulenti").
const SCOPE: &[&str] = &[
    "solo",
    "soltanto",
    "unicamente",
    "anche",
    "pure",
    "tutti",
    "tutte",
    "tutto",
    "ogni",
    "ciascuno",
    "ciascuna",
    "entrambi",
    "entrambe",
    "sempre",
    "prima",
    "dopo",
    "almeno",
    "massimo",
    "minimo",
    "piu",
    "meno",
    "only",
    "also",
    "all",
    "every",
    "each",
    "both",
    "always",
    "before",
    "after",
    "least",
    "most",
    "more",
    "less",
];

/// Words that say when on their own, plain: days, months, parts of the day, "oggi",
/// "trimestre"…  "march" is also a verb: it is a month only next to a number or after a
/// word that introduces a date ([`MARCH_AFTER`]).
const WHEN: &[&str] = &[
    "oggi",
    "domani",
    "dopodomani",
    "ieri",
    "stasera",
    "stamattina",
    "stamani",
    "weekend",
    "mattina",
    "pomeriggio",
    "sera",
    "trimestre",
    "semestre",
    "entro",
    "gennaio",
    "febbraio",
    "marzo",
    "aprile",
    "maggio",
    "giugno",
    "luglio",
    "agosto",
    "settembre",
    "ottobre",
    "novembre",
    "dicembre",
    "lunedi",
    "martedi",
    "mercoledi",
    "giovedi",
    "venerdi",
    "sabato",
    "domenica",
    "today",
    "tomorrow",
    "yesterday",
    "tonight",
    "quarter",
    "morning",
    "afternoon",
    "evening",
    "january",
    "february",
    "april",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];

/// Units of time, plain, by the unit they name: "mesi" is "mese" (it does not stem to it),
/// "2 settimane" is not "2 mesi", "entro 2 giorni" is not "entro 2 ore". "ora" is a unit
/// only after a number ("un'ora", "1 ora"): otherwise it is "now".
const UNITS: &[(&str, &str)] = &[
    ("minuto", "minuto"),
    ("minuti", "minuto"),
    ("ora", "ora"),
    ("ore", "ora"),
    ("giorno", "giorno"),
    ("giorni", "giorno"),
    ("settimana", "settimana"),
    ("settimane", "settimana"),
    ("mese", "mese"),
    ("mesi", "mese"),
    ("anno", "anno"),
    ("anni", "anno"),
    ("minute", "minute"),
    ("minutes", "minute"),
    ("hour", "hour"),
    ("hours", "hour"),
    ("day", "day"),
    ("days", "day"),
    ("week", "week"),
    ("weeks", "week"),
    ("month", "month"),
    ("months", "month"),
    ("year", "year"),
    ("years", "year"),
];

/// Words that say when only next to a word of [`WHEN`], a unit or a number, within three
/// words: "venerdì prossimo", "a fine mese", "by Friday", "next week". Alone they say
/// something else: "il prossimo passo", "al fine di", "approved by Marco", "the last
/// item", "end users".
const RELATIVE: &[&str] = &[
    "prossimo", "prossima", "prossimi", "prossime", "scorso", "scorsa", "scorsi", "scorse", "fine",
    "inizio", "meta", "next", "last", "end", "start", "mid", "by", "until", "within",
];

/// The words after which "march" is the month.
const MARCH_AFTER: &[&str] = &[
    "in", "by", "of", "until", "since", "from", "early", "late", "mid", "end", "start",
];

/// A change two items say, by class: "slitta" and "spostato" are one change, "accettata"
/// and "respinta" two. Two items fold only when they say the same classes. Confirming,
/// including and adding are no class: a recap that says "restano confermate" or
/// "includendo" of what the item says is the same fact.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Change {
    Postpone,
    Advance,
    Cancel,
    Suspend,
    Approve,
    Reject,
    Increase,
    Decrease,
    Remove,
    Extend,
    Replace,
    Close,
}

/// How a word says a change: it starts so, or it is one of these words (where a start
/// would match unrelated words: "sale" but not "salvare", "taglio" but not "taglia").
enum Says {
    Start(&'static str),
    Words(&'static [&'static str]),
}

const CHANGES: &[(Change, Says)] = &[
    (Change::Postpone, Says::Start("rimand")),
    (Change::Postpone, Says::Start("rinvi")),
    (Change::Postpone, Says::Start("posticip")),
    (Change::Postpone, Says::Start("slitt")),
    (Change::Postpone, Says::Start("spost")),
    (Change::Postpone, Says::Start("postpon")),
    (Change::Postpone, Says::Start("delay")),
    (Change::Postpone, Says::Start("defer")),
    (Change::Advance, Says::Start("anticip")),
    (Change::Cancel, Says::Start("annull")),
    (Change::Cancel, Says::Start("cancel")),
    (Change::Cancel, Says::Start("disdett")),
    (Change::Cancel, Says::Start("disdic")),
    (Change::Cancel, Says::Start("revoc")),
    (Change::Cancel, Says::Start("revok")),
    (
        Change::Cancel,
        Says::Words(&["scrap", "scrapped", "scrapping"]),
    ),
    (Change::Suspend, Says::Start("sospend")),
    (Change::Suspend, Says::Start("sospes")),
    (Change::Suspend, Says::Start("sospens")),
    (Change::Suspend, Says::Start("suspend")),
    (Change::Approve, Says::Start("approv")),
    (
        Change::Approve,
        Says::Words(&[
            "accetta",
            "accettare",
            "accettato",
            "accettata",
            "accettati",
            "accettate",
            "accettiamo",
            "accept",
            "accepted",
            "accepts",
            "approve",
        ]),
    ),
    (Change::Reject, Says::Start("bocci")),
    (Change::Reject, Says::Start("rifiut")),
    (Change::Reject, Says::Start("respint")),
    (Change::Reject, Says::Start("resping")),
    (Change::Reject, Says::Start("scart")),
    (Change::Reject, Says::Start("declin")),
    (Change::Reject, Says::Start("reject")),
    (Change::Increase, Says::Start("aument")),
    (Change::Increase, Says::Start("raddopp")),
    (Change::Increase, Says::Start("increas")),
    (
        Change::Increase,
        Says::Words(&[
            "sale", "salire", "salgono", "salito", "salita", "saliti", "salite",
        ]),
    ),
    (Change::Decrease, Says::Start("ridu")),
    (Change::Decrease, Says::Start("ridott")),
    (Change::Decrease, Says::Start("dimezz")),
    (Change::Decrease, Says::Start("abbass")),
    (Change::Decrease, Says::Start("reduc")),
    (Change::Decrease, Says::Start("decreas")),
    (
        Change::Decrease,
        Says::Words(&[
            "taglio", "tagli", "tagliare", "tagliato", "tagliata", "tagliati", "tagliate",
            "tagliamo", "scende", "scendere", "scendono", "sceso", "scesa", "scesi", "scese",
            "cut", "cuts", "cutting",
        ]),
    ),
    (Change::Remove, Says::Start("rimuov")),
    (Change::Remove, Says::Start("rimoss")),
    (Change::Remove, Says::Start("elimin")),
    (Change::Remove, Says::Start("esclu")),
    (Change::Remove, Says::Start("togl")),
    (Change::Remove, Says::Start("remov")),
    (
        Change::Remove,
        Says::Words(&[
            "tolto", "tolta", "tolti", "tolte", "drop", "drops", "dropped", "dropping",
        ]),
    ),
    (Change::Extend, Says::Start("prorog")),
    (Change::Extend, Says::Start("estend")),
    (Change::Extend, Says::Start("extend")),
    (Change::Replace, Says::Start("sostitu")),
    (Change::Replace, Says::Start("replac")),
    (Change::Close, Says::Start("chiud")),
    (Change::Close, Says::Start("chius")),
    (Change::Close, Says::Start("abbandon")),
    (Change::Close, Says::Start("abandon")),
];

/// Words a start of [`CHANGES`] would match that say no change: a supply, stationery, a
/// gate.
const NOT_CHANGES: &[&str] = &["approvv", "cancelleri", "cancello", "cancelli"];

/// Words that move something from one place, state or thing to another: with one of them
/// the words both items share must come in the same order ("dallo staging alla
/// produzione" is not "dalla produzione allo staging").
const MOVES_START: &[&str] = &[
    "spost", "migr", "trasfer", "transfer", "convert", "sostitu", "replac", "cambi", "switch",
];
const MOVES_WORDS: &[&str] = &[
    "passare",
    "passa",
    "passano",
    "passiamo",
    "passaggio",
    "move",
    "moves",
    "moved",
    "moving",
];

/// The change a plain word says, if any.
fn change_of(word: &str) -> Option<Change> {
    if NOT_CHANGES.iter().any(|not| word.starts_with(not)) {
        return None;
    }
    CHANGES.iter().find_map(|(change, says)| {
        let matches = match says {
            Says::Start(start) => word.starts_with(start),
            Says::Words(words) => words.contains(&word),
        };
        matches.then_some(*change)
    })
}

/// Whether a plain word moves something ([`MOVES_START`]).
fn moves(word: &str) -> bool {
    MOVES_START.iter().any(|start| word.starts_with(start)) || MOVES_WORDS.contains(&word)
}

/// Ordinal words, as the number they say with a mark: "seconda fase" is not "terza fase".
const ORDINALS: &[(&str, &str)] = &[
    ("secondo", "2nd"),
    ("seconda", "2nd"),
    ("secondi", "2nd"),
    ("seconde", "2nd"),
    ("terzo", "3rd"),
    ("terza", "3rd"),
    ("quarto", "4th"),
    ("quarta", "4th"),
    ("quinto", "5th"),
    ("quinta", "5th"),
    ("sesto", "6th"),
    ("sesta", "6th"),
    ("settimo", "7th"),
    ("settima", "7th"),
    ("ottavo", "8th"),
    ("ottava", "8th"),
    ("nono", "9th"),
    ("nona", "9th"),
    ("decimo", "10th"),
    ("decima", "10th"),
    ("second", "2nd"),
    ("third", "3rd"),
    ("fourth", "4th"),
    ("fifth", "5th"),
    ("sixth", "6th"),
    ("tenth", "10th"),
];

/// Number words the fold does not read ([`fold::NUMBERS`] has the others).
const MORE_NUMBERS: &[(&str, &str)] = &[
    ("forty", "40"),
    ("sixty", "60"),
    ("seventy", "70"),
    ("eighty", "80"),
    ("ninety", "90"),
    ("thousand", "1000"),
    ("million", "1000000"),
    ("milione", "1000000"),
    ("milioni", "1000000"),
];

/// Units a number is said in, plain, by the unit they name: "20%" is not "20 euro", "€20"
/// is not "$20", "€20" is "20 euro".
const NUMBER_UNITS: &[(&str, &str)] = &[
    ("%", "%"),
    ("percento", "%"),
    ("percent", "%"),
    ("€", "eur"),
    ("euro", "eur"),
    ("eur", "eur"),
    ("$", "usd"),
    ("dollari", "usd"),
    ("dollaro", "usd"),
    ("dollars", "usd"),
    ("dollar", "usd"),
    ("usd", "usd"),
];

fn number_unit(token: &str) -> Option<&'static str> {
    NUMBER_UNITS
        .iter()
        .find(|(word, _)| *word == token)
        .map(|(_, unit)| *unit)
}

/// A number a word says, written one way: digits with their thousands separator dropped
/// and a decimal comma read as a point ("1.500" and "1500", "2,5" and "2.5"), the letters
/// after them kept ("40k"); a number word ("quaranta", "quarantamila", "forty"); an
/// ordinal ("terza" is "3rd"). "un", "una", "uno" and "primo" are left out: they are
/// mostly articles.
pub(crate) fn number(word: &str) -> Option<String> {
    let word = fold::plain(&word.to_lowercase());
    if word.starts_with(|c: char| c.is_ascii_digit()) {
        let digits_end = word
            .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == ','))
            .unwrap_or(word.len());
        let (digits, rest) = word.split_at(digits_end);
        let digits = digits.trim_end_matches(['.', ',']);
        let parts: Vec<&str> = digits.split(['.', ',']).collect();
        // A separator followed by three digits groups thousands; any other is a decimal
        // point.
        let mut out = parts[0].to_owned();
        for part in parts.iter().skip(1) {
            if part.len() != 3 {
                out.push('.');
            }
            out.push_str(part);
        }
        let trimmed = out.trim_start_matches('0');
        let out = if trimmed.is_empty() || trimmed.starts_with('.') {
            format!("0{trimmed}")
        } else {
            trimmed.to_owned()
        };
        return Some(format!("{out}{rest}"));
    }
    let simple = |w: &str| {
        fold::NUMBERS
            .iter()
            .chain(MORE_NUMBERS)
            .find(|(name, _)| *name == w && !matches!(*name, "un" | "uno" | "una" | "primo"))
            .map(|(_, digits)| (*digits).to_owned())
    };
    if let Some(n) = simple(&word) {
        return Some(n);
    }
    if let Some((_, ordinal)) = ORDINALS.iter().find(|(name, _)| *name == word) {
        return Some((*ordinal).to_owned());
    }
    // "quarantamila", "duemila", "centomila": a number of thousands.
    let thousands = word.strip_suffix("mila")?;
    let n: u64 = simple(thousands)?.parse().ok()?;
    Some((n * 1000).to_string())
}

/// What the source's items say that tells a name: the names of its people and owners,
/// the words written with a capital letter after the first word of any of its items, and
/// the names of its projects, all as [`fold::word`] compares them. A capitalised first
/// word is a name only when it is one of these.
#[derive(Debug, Clone, Default)]
pub(crate) struct NameWords(HashSet<String>);

impl NameWords {
    pub(crate) fn of(
        people: impl IntoIterator<Item = impl AsRef<str>>,
        texts: impl IntoIterator<Item = impl AsRef<str>>,
        projects: impl IntoIterator<Item = impl AsRef<str>>,
    ) -> Self {
        let mut words = HashSet::new();
        let mut add = |text: &str, from: usize| {
            let tokens: Vec<String> = raw_tokens(text)
                .into_iter()
                .filter(|t| t.chars().any(char::is_alphanumeric))
                .collect();
            for (at, token) in tokens.iter().enumerate() {
                let capital = token.chars().next().is_some_and(char::is_uppercase);
                if at >= from
                    && (capital || from == 0)
                    && let Some(w) = fold::word(&token.to_lowercase())
                {
                    words.insert(w);
                }
            }
        };
        for name in people {
            add(name.as_ref(), 0);
        }
        for name in projects {
            add(name.as_ref(), 0);
        }
        for text in texts {
            add(text.as_ref(), 1);
        }
        Self(words)
    }

    fn contains(&self, word: &str) -> bool {
        self.0.contains(word)
    }
}

/// The words of a text, case kept: split as [`fold::tokens`] splits them, a number with a
/// separator ("1.500", "2,5") kept whole, and the signs of a unit ("%", "€", "$") as words
/// of their own.
fn raw_tokens(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut current = String::new();
    for (at, &c) in chars.iter().enumerate() {
        let separator = matches!(c, '.' | ',')
            && at > 0
            && chars[at - 1].is_ascii_digit()
            && chars.get(at + 1).is_some_and(char::is_ascii_digit);
        if c.is_alphanumeric() || separator {
            current.push(c);
            continue;
        }
        if !current.is_empty() {
            out.push(std::mem::take(&mut current));
        }
        if matches!(c, '%' | '€' | '$') {
            out.push(c.to_string());
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

/// What the checks read of an item's text.
#[derive(Debug, Clone, Default)]
pub(crate) struct Said {
    /// Names, as [`fold::word`] compares them, each once.
    names: BTreeSet<String>,
    /// Numbers ([`number`]) with their unit, each once.
    numbers: BTreeSet<String>,
    /// Names and numbers in the order the text says them, each once.
    keys: Vec<String>,
    /// Words of [`SCOPE`], plain: each once, and every time the text says one, in order.
    scope: BTreeSet<String>,
    scope_said: Vec<String>,
    /// Each word of scope with the first word that carries meaning after it: what it is
    /// said of ("prima" the deploy, "dopo" the tests).
    scope_of: Vec<(String, String)>,
    /// Words of time, compared ([`WHEN`], [`UNITS`], [`RELATIVE`]).
    time: BTreeSet<String>,
    /// Words of [`RELATIVE`] said with no time near them ("al prossimo sprint", "in the
    /// last release"): compared only with those of the other side.
    relative: BTreeSet<String>,
    /// The changes it says ([`CHANGES`]).
    change: BTreeSet<Change>,
    /// Whether it moves something ([`MOVES_START`]).
    moves: bool,
    /// The words that carry meaning ([`fold::word`]) but numbers and words of change or
    /// movement, each once, in the order the text first says them.
    content: Vec<String>,
    /// Every word of the text and of its owner, plain and compared: what a copy's names
    /// and words of scope are looked for in.
    vocabulary: BTreeSet<String>,
}

impl Said {
    pub(crate) fn of(item: &ProposedItem, names: &NameWords) -> Self {
        let mut said = Self::of_text(&item.text, names);
        if let Some(Owner::Named(owner)) = &item.owner {
            for token in fold::tokens(owner) {
                said.vocabulary.insert(fold::plain(&token));
                said.vocabulary.extend(fold::word(&token));
            }
        }
        said
    }

    fn of_text(text: &str, names: &NameWords) -> Self {
        let raw = raw_tokens(text);
        let lower: Vec<String> = raw.iter().map(|t| fold::plain(&t.to_lowercase())).collect();
        let mut numbers: Vec<Option<String>> = lower.iter().map(|t| number(t)).collect();
        // "20 per cento": "cento" is the unit of the 20, not a number of its own.
        for at in 2..lower.len() {
            if lower[at] == "cento" && lower[at - 1] == "per" && numbers[at - 2].is_some() {
                numbers[at] = None;
            }
        }
        let numbers = numbers;
        // A number said before "ora" makes it an hour: "1 ora", "un'ora".
        let number_before = |at: usize| {
            at > 0 && (numbers[at - 1].is_some() || matches!(lower[at - 1].as_str(), "un" | "una"))
        };
        let unit = |at: usize| -> Option<&'static str> {
            let (_, unit) = UNITS.iter().find(|(w, _)| *w == lower[at])?;
            (lower[at] != "ora" || number_before(at)).then_some(*unit)
        };
        let march = |at: usize| {
            lower[at] == "march"
                && (at > 0 && MARCH_AFTER.contains(&lower[at - 1].as_str())
                    || (at.saturating_sub(2)..(at + 3).min(lower.len()))
                        .any(|i| i != at && numbers[i].is_some()))
        };
        let when =
            |at: usize| WHEN.contains(&lower[at].as_str()) || unit(at).is_some() || march(at);
        let anchored = |at: usize| {
            (at.saturating_sub(3)..(at + 4).min(lower.len()))
                .any(|i| i != at && (when(i) || numbers[i].is_some()))
        };

        let mut said = Self::default();
        let mut at_word = 0;
        let mut skip_unit = false;
        let mut waiting: Vec<String> = Vec::new();
        for (at, token) in raw.iter().enumerate() {
            let plain = &lower[at];
            if !token.chars().any(char::is_alphanumeric) {
                // A sign of a unit, read with its number.
                continue;
            }
            let position = at_word;
            at_word += 1;
            let compared = fold::word(&token.to_lowercase());
            said.vocabulary.insert(plain.clone());
            said.vocabulary.extend(compared.clone());
            if skip_unit {
                skip_unit = false;
                if number_unit(plain).is_some() {
                    continue;
                }
            }
            if let Some(n) = &numbers[at] {
                // Its unit: a sign or word after it, "per cento" after it, or a sign before.
                let after = lower.get(at + 1).and_then(|t| number_unit(t));
                let per_cento = lower.get(at + 1).is_some_and(|t| t == "per")
                    && lower.get(at + 2).is_some_and(|t| t == "cento");
                let before = at.checked_sub(1).and_then(|i| number_unit(&lower[i]));
                let unit = after.or(per_cento.then_some("%")).or(before).unwrap_or("");
                skip_unit = after.is_some();
                let key = format!("{n}{unit}");
                said.numbers.insert(key.clone());
                if !said.keys.contains(&key) {
                    said.keys.push(key);
                }
                continue;
            }
            let capital = token.chars().next().is_some_and(char::is_uppercase);
            if let Some(word) = &compared
                && capital
                && (position > 0 || names.contains(word))
            {
                said.names.insert(word.clone());
                if !said.keys.contains(word) {
                    said.keys.push(word.clone());
                }
            }
            if let Some(unit) = unit(at) {
                said.time.insert(unit.to_owned());
            } else if when(at) || RELATIVE.contains(&plain.as_str()) && anchored(at) {
                said.time
                    .insert(compared.clone().unwrap_or_else(|| plain.clone()));
            } else if RELATIVE.contains(&plain.as_str()) {
                said.relative
                    .insert(compared.clone().unwrap_or_else(|| plain.clone()));
            }
            if SCOPE.contains(&plain.as_str()) {
                said.scope.insert(plain.clone());
                said.scope_said.push(plain.clone());
                waiting.push(plain.clone());
            } else if let Some(word) = &compared {
                for scope in waiting.drain(..) {
                    said.scope_of.push((scope, word.clone()));
                }
            }
            let change = change_of(plain);
            let moving = moves(plain);
            if let Some(change) = change {
                said.change.insert(change);
            }
            said.moves |= moving;
            if let Some(word) = compared
                && change.is_none()
                && !moving
                && !said.content.contains(&word)
            {
                said.content.push(word);
            }
        }
        said
    }
}

/// Two kinds may fold: the same kind, or a requirement with a decision or an action.
pub(crate) fn kinds(stays: ItemKind, copy: ItemKind) -> bool {
    fold::kinds_may_fold(stays, copy)
}

/// Something tells them apart, by the rules of the fold read with negative concord
/// ([`fold::compatible_in_concord`]): a negation or negated word of one side only, two
/// projects, done and open, for two actions two owners or two deadlines. A negation said
/// only by the side that stays, in a clause of its own the copy says no word of, is that
/// side's detail and tells nothing apart ([`fold::compatible_keeping`], #235).
pub(crate) fn conflict(stays: &Facts, copy: &Facts) -> bool {
    !fold::compatible_keeping(stays, copy)
}

/// Whether an item either side stands for (the side and the items folded into it before)
/// is told apart from one of the other side ([`conflict`]), or is about a project the
/// other is not about: so "Aggiornare la documentazione" of Alpha, folded by the fold into
/// an item of no project, never brings in an item of Beta.
pub(crate) fn chain(stays: &[(&ProposedItem, Facts)], copy: &[(&ProposedItem, Facts)]) -> bool {
    stays.iter().any(|(a, fa)| {
        copy.iter().any(|(b, fb)| {
            conflict(fa, fb) || a.project.is_some() && b.project.is_some() && a.project != b.project
        })
    })
}

/// Whether the copy says something the item that stays does not hold, which folding would
/// lose: a deadline, an owner or a project only the copy has; into an earlier item
/// (`pinned`, which a new read does not rewrite), a reason or an earlier decision too. What
/// only the item that stays has is kept: no loss.
pub(crate) fn says_more(stays: &ProposedItem, copy: &ProposedItem, pinned: bool) -> bool {
    copy.due_on.is_some() && stays.due_on.is_none()
        || copy.owner.is_some() && stays.owner.is_none()
        || copy.project.is_some() && stays.project.is_none()
        || pinned
            && (copy.reason.is_some() && stays.reason.is_none()
                || copy.supersedes.is_some() && stays.supersedes.is_none())
}

/// They say the same numbers, units included, when both say some ("il 12/11" is not "il
/// 12/12", "30.000 per il 2027" is not "40.000 per il 2027 e 30.000 per il 2026"); a copy
/// that says none folds, one that says some into an item that says none does not.
pub(crate) fn numbers(stays: &Said, copy: &Said) -> bool {
    if stays.numbers.is_empty() || copy.numbers.is_empty() {
        copy.numbers.is_empty()
    } else {
        stays.numbers == copy.numbers
    }
}

/// Every name of the copy is a word of the item that stays; and when both list names (two
/// or more each), the lists are the same: "con Acme e Beta" is not "con Acme, Beta e
/// Gamma".
pub(crate) fn names(stays: &Said, copy: &Said) -> bool {
    let lists = stays.names.len() >= 2 && copy.names.len() >= 2;
    copy.names.is_subset(&stays.vocabulary) && !(lists && stays.names != copy.names)
}

/// What both say comes in the same order: the names and numbers ("da Postgres a MySQL" is
/// not "da MySQL a Postgres", "Marco sostituisce Luca" is not "Luca sostituisce Marco"),
/// and, when either moves something, the words that carry meaning ("dallo staging alla
/// produzione" is not "dalla produzione allo staging").
pub(crate) fn order(stays: &Said, copy: &Said) -> bool {
    fn shared(of: &[String], other: &[String]) -> Vec<String> {
        of.iter().filter(|k| other.contains(k)).cloned().collect()
    }
    let keys = shared(&stays.keys, &copy.keys) == shared(&copy.keys, &stays.keys);
    let moved = !(stays.moves || copy.moves)
        || shared(&stays.content, &copy.content) == shared(&copy.content, &stays.content);
    keys && moved
}

/// Every word of scope of the copy is a word of the item that stays, or one of its words
/// in another gender or number ("testo minimo" of "dimensione minima"); when both say
/// some, they say the same ones, in the same order of first saying ("prima il deploy, dopo
/// i test" is not "prima i test, dopo il deploy"), none more often in the copy (the item
/// that stays may say one again of a detail it keeps: "un punto ogni due euro invece di
/// uno per ogni euro" holds "un punto ogni due euro"; a copy that says "solo" again says it
/// of something the item does not hold: "solo a chi ha dato il consenso, quindi la
/// campagna arriva solo agli iscritti" is not "solo con il consenso"), and none said of what
/// the other says another of but where both say the two of it ("almeno ogni ora" and
/// "almeno ogni ora").
pub(crate) fn scope(stays: &Said, copy: &Said) -> bool {
    if !stays.scope_said.is_empty() && !copy.scope_said.is_empty() {
        let swapped = copy.scope_of.iter().any(|(w, of)| {
            !stays
                .scope_of
                .iter()
                .any(|(v, other)| v == w && other == of)
                && stays
                    .scope_of
                    .iter()
                    .any(|(v, other)| w != v && of == other)
        });
        let times = |of: &Said, w: &String| of.scope_said.iter().filter(|v| *v == w).count();
        let more_often = copy
            .scope_said
            .iter()
            .any(|w| times(copy, w) > times(stays, w));
        return once(&stays.scope_said) == once(&copy.scope_said) && !more_often && !swapped;
    }
    copy.scope.iter().all(|w| {
        stays.vocabulary.contains(w)
            || fold::word(w).is_some_and(|stem| stays.vocabulary.contains(&stem))
    })
}

/// The words in the order first said, each once.
fn once(words: &[String]) -> Vec<&String> {
    let mut out: Vec<&String> = Vec::new();
    for w in words {
        if !out.contains(&w) {
            out.push(w);
        }
    }
    out
}

/// [`scope`] as the copies step read it before #235's tuning, every word as said: what a
/// later read's match through a copy's quote keeps ([`same_specifics`]), so the tuning of
/// the step does not widen it.
fn scope_as_said(stays: &Said, copy: &Said) -> bool {
    if !stays.scope_said.is_empty() && !copy.scope_said.is_empty() {
        // The same words, and none said of what the other says another of.
        let swapped = copy.scope_of.iter().any(|(w, of)| {
            stays
                .scope_of
                .iter()
                .any(|(v, other)| w != v && of == other)
        });
        return stays.scope_said == copy.scope_said && !swapped;
    }
    copy.scope.is_subset(&stays.vocabulary)
}

/// A copy that says when says it as the item that stays: the same words of time. A copy
/// that says no time may drop it. Words that say a time only near one, said with none
/// near them on both sides, are the same too ("al prossimo sprint" is not "allo scorso
/// sprint", "a fine sprint" is not "a inizio sprint"); on one side only they may say
/// something else ("approvato by Marco").
pub(crate) fn time(stays: &Said, copy: &Said) -> bool {
    let relative =
        stays.relative.is_empty() || copy.relative.is_empty() || stays.relative == copy.relative;
    (copy.time.is_empty() || copy.time == stays.time) && relative
}

/// Both say the same changes, by class (none, or the same): as for a negation, a change on
/// one side only, or two changes, are two facts.
pub(crate) fn change_words(stays: &Said, copy: &Said) -> bool {
    stays.change == copy.change
}

/// Whether `copy` says no specifics `stays` does not, as the checks of the step read them:
/// numbers, names (the owner's included, `owner`), words of time, scope and change, in
/// the same order. What a match through a copy's quote needs on a later read
/// (`apply`): "Mandare il preventivo entro lunedì" is not the item "… entro venerdì" that
/// carries the quote "Marco manda il preventivo".
pub(crate) fn same_specifics(stays: &str, copy: &str, owner: Option<&str>) -> bool {
    let words = NameWords::of(owner, [stays, copy], Vec::<String>::new());
    let mut x = Said::of_text(stays, &words);
    let y = Said::of_text(copy, &words);
    if let Some(owner) = owner {
        for token in fold::tokens(owner) {
            x.vocabulary.insert(fold::plain(&token));
            x.vocabulary.extend(fold::word(&token));
        }
    }
    numbers(&x, &y)
        && names(&x, &y)
        && order(&x, &y)
        && scope_as_said(&x, &y)
        && time(&x, &y)
        && change_words(&x, &y)
}

/// The words of a text as the checks read them, for the tests.
#[cfg(test)]
pub(crate) fn said(text: &str, names: &NameWords) -> Said {
    Said::of_text(text, names)
}

#[cfg(test)]
mod tests;
