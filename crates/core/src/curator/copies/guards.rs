//! The checks of the copies step (#235), one function each. The model proposes that an
//! item is a copy of another; a copy folds only when no check refuses it, and the first
//! check that does is recorded ([`Guard`]), so the evaluation can say what each one costs.
//!
//! The checks read the texts as words ([`Said`]): names, numbers, words of scope, of time
//! and of change, compared lower case and without accents, Italian and English. A list of
//! words cannot read meaning: a change said with a word outside these lists ("da remoto",
//! later "in ufficio") is not seen here, and only the model keeps it apart.

use std::collections::{BTreeSet, HashSet};

use super::super::fold::{self, Facts};
use super::super::{Owner, ProposedItem};
use crate::storage::ItemKind;

/// Least confidence of a group for its copies to fold. A fixed number, not the review
/// threshold of items, which measures another thing: provisional until a paid run
/// measures the groups' confidence by band (`docs/development/curator-eval.md`).
pub const COPIES_THRESHOLD: f64 = 0.9;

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
    /// A number of the copy is not one of the item that stays ([`numbers`]).
    Numbers,
    /// A name of the copy is not a word of the item that stays, or both list names and
    /// the lists differ ([`names`]).
    Names,
    /// The names and numbers they share come in another order ([`order`]).
    Order,
    /// A word of scope of the copy is not a word of the item that stays ([`scope`]).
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
/// not have says something else.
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

/// Words that say when, plain: days, months, and times said from now ("venerdì
/// prossimo", "a fine mese", "next week"). Compared as [`fold::word`] does, so
/// "prossimo" and "prossima" are one word.
const TIME: &[&str] = &[
    "oggi",
    "domani",
    "dopodomani",
    "ieri",
    "stasera",
    "stamattina",
    "stamani",
    "prossimo",
    "prossima",
    "scorso",
    "scorsa",
    "settimana",
    "mese",
    "anno",
    "fine",
    "inizio",
    "meta",
    "trimestre",
    "semestre",
    "weekend",
    "mattina",
    "pomeriggio",
    "sera",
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
    "next",
    "last",
    "week",
    "month",
    "year",
    "quarter",
    "end",
    "start",
    "mid",
    "morning",
    "afternoon",
    "evening",
    "by",
    "until",
    "within",
    "january",
    "february",
    "march",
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

/// Words that say a change, plain: the start of a word ([`Change::Start`]), or a whole
/// word where a start would match unrelated words ("sale" but not "salvare", "taglio" but
/// not "taglia", the size). Two items fold only when they say the same ones: "approvato"
/// and "bocciato", "rimandato" and nothing, are two facts.
const CHANGE: &[Change] = &[
    Change::Start("rimand"),
    Change::Start("rinvi"),
    Change::Start("posticip"),
    Change::Start("anticip"),
    Change::Start("slitt"),
    Change::Start("spost"),
    Change::Start("annull"),
    Change::Start("cancel"),
    Change::Start("sospend"),
    Change::Start("sospes"),
    Change::Start("disdett"),
    Change::Start("disdic"),
    Change::Start("bocci"),
    Change::Start("rifiut"),
    Change::Start("approv"),
    Change::Start("conferm"),
    Change::Start("confirm"),
    Change::Start("aument"),
    Change::Start("ridu"),
    Change::Start("ridott"),
    Change::Start("raddopp"),
    Change::Start("dimezz"),
    Change::Start("aggiung"),
    Change::Start("aggiunt"),
    Change::Start("togl"),
    Change::Start("rimuov"),
    Change::Start("rimoss"),
    Change::Start("esclu"),
    Change::Start("inclu"),
    Change::Start("postpon"),
    Change::Start("delay"),
    Change::Start("reject"),
    Change::Start("increas"),
    Change::Start("reduc"),
    Change::Start("remov"),
    Change::Words(
        "taglio",
        &[
            "taglio", "tagli", "tagliare", "tagliato", "tagliata", "tagliati", "tagliate",
            "tagliamo",
        ],
    ),
    Change::Words("tolto", &["tolto", "tolta", "tolti", "tolte"]),
    Change::Words(
        "sale",
        &[
            "sale", "salire", "salgono", "salito", "salita", "saliti", "salite",
        ],
    ),
    Change::Words(
        "scende",
        &[
            "scende", "scendere", "scendono", "sceso", "scesa", "scesi", "scese",
        ],
    ),
    Change::Words("cut", &["cut", "cuts", "cutting"]),
    Change::Words("add", &["add", "adds", "added", "adding"]),
    Change::Words("drop", &["drop", "drops", "dropped", "dropping"]),
];

/// A word of [`CHANGE`].
enum Change {
    /// Every word that starts so.
    Start(&'static str),
    /// These words, named by the first.
    Words(&'static str, &'static [&'static str]),
}

impl Change {
    /// The change a plain word says, by the name of its entry.
    fn of(word: &str) -> Option<&'static str> {
        CHANGE.iter().find_map(|change| match change {
            // "approvvigionamento" is a supply, not an approval.
            Change::Start(start) => {
                (word.starts_with(start) && !word.starts_with("approvv")).then_some(*start)
            }
            Change::Words(name, words) => words.contains(&word).then_some(*name),
        })
    }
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
            for (at, token) in raw_tokens(text).iter().enumerate() {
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
/// separator ("1.500", "2,5") kept whole.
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
        } else if !current.is_empty() {
            out.push(std::mem::take(&mut current));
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
    /// Numbers ([`number`]), each once.
    numbers: BTreeSet<String>,
    /// Names and numbers in the order the text says them, each once.
    keys: Vec<String>,
    /// Words of [`SCOPE`], plain.
    scope: BTreeSet<String>,
    /// Words of [`TIME`], compared.
    time: BTreeSet<String>,
    /// The changes it says ([`CHANGE`]).
    change: BTreeSet<&'static str>,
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
        let time_words: HashSet<String> = TIME.iter().filter_map(|w| fold::word(w)).collect();
        let mut said = Self::default();
        for (at, token) in raw_tokens(text).iter().enumerate() {
            let lower = token.to_lowercase();
            let plain = fold::plain(&lower);
            let compared = fold::word(&lower);
            said.vocabulary.insert(plain.clone());
            said.vocabulary.extend(compared.clone());
            if let Some(n) = number(&lower) {
                said.numbers.insert(n.clone());
                if !said.keys.contains(&n) {
                    said.keys.push(n);
                }
                continue;
            }
            let capital = token.chars().next().is_some_and(char::is_uppercase);
            if let Some(word) = &compared {
                if capital && (at > 0 || names.contains(word)) {
                    said.names.insert(word.clone());
                    if !said.keys.contains(word) {
                        said.keys.push(word.clone());
                    }
                }
                if time_words.contains(word) {
                    said.time.insert(word.clone());
                }
            } else if TIME.contains(&plain.as_str()) {
                // "entro", "by": common words, but they say when.
                said.time.insert(plain.clone());
            }
            if SCOPE.contains(&plain.as_str()) {
                said.scope.insert(plain.clone());
            }
            if let Some(change) = Change::of(&plain) {
                said.change.insert(change);
            }
        }
        said
    }
}

/// Two kinds may fold: the same kind, or a requirement with a decision or an action.
pub(crate) fn kinds(stays: ItemKind, copy: ItemKind) -> bool {
    fold::kinds_may_fold(stays, copy)
}

/// Nothing tells them apart, by the rules of the fold ([`fold::compatible`]): the same
/// negation and negated word; no two projects; done and open; for two actions, the same
/// owner and no two deadlines.
pub(crate) fn conflict(stays: &Facts, copy: &Facts) -> bool {
    !fold::compatible(stays, copy)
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
/// lose: a deadline, an owner, a project on one side only; into an earlier item (`pinned`,
/// which a new read does not rewrite), a reason or an earlier decision too.
pub(crate) fn says_more(stays: &ProposedItem, copy: &ProposedItem, pinned: bool) -> bool {
    copy.due_on.is_some() && stays.due_on.is_none()
        || copy.owner.is_some() && stays.owner.is_none()
        || copy.project.is_some() != stays.project.is_some()
        || pinned
            && (copy.reason.is_some() && stays.reason.is_none()
                || copy.supersedes.is_some() && stays.supersedes.is_none())
}

/// Every number of the copy is a number of the item that stays.
pub(crate) fn numbers(stays: &Said, copy: &Said) -> bool {
    copy.numbers.is_subset(&stays.numbers)
}

/// Every name of the copy is a word of the item that stays; and when both list names (two
/// or more each), the lists are the same: "con Acme e Beta" is not "con Acme, Beta e
/// Gamma".
pub(crate) fn names(stays: &Said, copy: &Said) -> bool {
    let lists = stays.names.len() >= 2 && copy.names.len() >= 2;
    copy.names.is_subset(&stays.vocabulary) && !(lists && stays.names != copy.names)
}

/// The names and numbers both say come in the same order: "da Postgres a MySQL" is not
/// "da MySQL a Postgres", "Marco sostituisce Luca" is not "Luca sostituisce Marco".
pub(crate) fn order(stays: &Said, copy: &Said) -> bool {
    let shared = |of: &Said, other: &Said| -> Vec<String> {
        of.keys
            .iter()
            .filter(|k| other.keys.contains(k))
            .cloned()
            .collect()
    };
    shared(stays, copy) == shared(copy, stays)
}

/// Every word of scope of the copy is a word of the item that stays.
pub(crate) fn scope(stays: &Said, copy: &Said) -> bool {
    copy.scope.is_subset(&stays.vocabulary)
}

/// A copy that says when says it as the item that stays: the same words of time. A copy
/// that says no time may drop it.
pub(crate) fn time(stays: &Said, copy: &Said) -> bool {
    copy.time.is_empty() || copy.time == stays.time
}

/// Both say the same changes (none, or the same words): as for a negation, a change on
/// one side only, or two changes, are two facts.
pub(crate) fn change_words(stays: &Said, copy: &Said) -> bool {
    stays.change == copy.change
}

/// The words of a text as the checks read them, for the tests.
#[cfg(test)]
pub(crate) fn said(text: &str, names: &NameWords) -> Said {
    Said::of_text(text, names)
}

#[cfg(test)]
mod tests;
