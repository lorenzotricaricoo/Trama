//! Folding the copies a long source produces across its parts (#235, ADR 0009).
//!
//! Each part of a long source is extracted on its own, so what a meeting says twice is
//! extracted twice: a recap said in a later part ("so, to sum up…"), a rewording of the
//! same exchange, the same fact recorded as two kinds. The merge of the parts
//! ([`super::merge_items`]) catches only the copies in the overlap between two parts.
//! After the filter, [`fold`] compares the items it kept across the whole source, from
//! their words, quotes, owners and dates, with no model call. Two items are the same fact
//! ([`same_fact`]) when:
//!
//! - **of the same kind**, the later one (by where its quote starts) says nothing the
//!   earlier one does not: at least [`SAME_FACT`] of its words are words of the earlier
//!   one, and at least [`MIN_SHARED`] of them. A recap restates with fewer details; a
//!   later item with words of its own (a revision, an exception) is another item;
//! - **of two kinds**, they quote the same stretch of the source and their texts share
//!   most of their words ([`SAME_STRETCH`], over the words of both). Never an action and a
//!   decision: a decision and the action that carries it out are two items.
//!
//! Words are compared folded: lower case, without accents, without the commonest Italian
//! and English words, numbers written as digits, cut to their first
//! [`STEM`] letters so that "fattura" and "fatture" are one word. Both items stay, however
//! alike their words, when:
//!
//! - they are actions of two owners (a name and a shorter form of it are one owner), or
//!   one has an owner and the other none, or one is done and the other open, or they have
//!   two deadlines;
//! - they are about two projects;
//! - the later one has a number the earlier one does not (a moved date, a changed amount);
//!   of two kinds, any number differs;
//! - one is negated and the other is not ("non", "mai", "senza", "not", "never"…).
//!
//! Of the copies of a fact, the item that stays is the one of the highest kind (action,
//! requirement, decision, open question: the evidence is in ADR 0009), then the most
//! confident, then the one said first. It takes the quote said first, where the fact was
//! first said, and the deadline, project, reason and earlier decision of a copy of its
//! kind when it has none. Items the filter rejected are left as they are, and are not
//! compared.

use std::collections::{BTreeSet, HashSet};
use std::ops::Range;

use super::{ItemKind, ItemState, ProposedItem, fold_name};

/// Share of the words of the later item that must be words of the earlier one.
const SAME_FACT: f64 = 0.8;
/// Least number of words two copies share.
const MIN_SHARED: usize = 2;
/// Items of two kinds on the same stretch: the share of words in common, Dice's
/// coefficient (twice the common words over the words of both).
const SAME_STRETCH: f64 = 0.65;
/// Letters a word is cut to.
const STEM: usize = 5;

/// Words left out: articles, prepositions and the like, Italian and English, and the
/// remains of elided articles ("dell'", "l'").
const COMMON: &[&str] = &[
    "a", "ad", "al", "alla", "alle", "allo", "agli", "ai", "anche", "ancora", "che", "chi", "ci",
    "col", "come", "con", "cosa", "cui", "da", "dal", "dalla", "dalle", "dallo", "dagli", "dai",
    "de", "dei", "del", "della", "delle", "dello", "degli", "di", "e", "ed", "era", "essere", "fa",
    "fra", "gli", "ha", "hanno", "ho", "i", "il", "in", "io", "la", "le", "lei", "li", "lo",
    "loro", "lui", "ma", "mi", "ne", "nei", "nel", "nella", "nelle", "nello", "negli", "noi", "o",
    "per", "perche", "piu", "poi", "quale", "quando", "quella", "quelle", "quello", "questa",
    "queste", "questo", "quindi", "se", "si", "sia", "siamo", "sono", "su", "sua", "sue", "sui",
    "sul", "sulla", "sulle", "suo", "suoi", "ti", "tra", "tu", "tutti", "tutto", "vi", "voi",
    "gia", "deve", "devono", "va", "vanno", "viene", "stato", "stata", "sara", "solo", "ogni",
    "dopo", "prima", "entro", "dell", "all", "dall", "nell", "sull", "coll", "quell", "quest",
    "po", "the", "of", "to", "and", "or", "for", "on", "at", "by", "with", "from", "is", "are",
    "be", "was", "were", "will", "must", "should", "can", "an", "as", "that", "this", "these",
    "those", "it", "its", "we", "you", "they", "our", "your", "their",
];

/// Words that negate what a text says.
const NEGATIONS: &[&str] = &[
    "non", "not", "no", "mai", "never", "senza", "without", "nessun", "nessuna", "nessuno",
    "niente", "nulla", "none",
];

/// Numbers written as words, as digits. "un", "una", "uno" and "primo" are a word like
/// any other for the numbers a text says ([`numbers`]), since they are mostly articles.
const NUMBERS: &[(&str, &str)] = &[
    ("un", "1"),
    ("uno", "1"),
    ("una", "1"),
    ("primo", "1"),
    ("due", "2"),
    ("tre", "3"),
    ("quattro", "4"),
    ("cinque", "5"),
    ("sei", "6"),
    ("sette", "7"),
    ("otto", "8"),
    ("nove", "9"),
    ("dieci", "10"),
    ("undici", "11"),
    ("dodici", "12"),
    ("tredici", "13"),
    ("quattordici", "14"),
    ("quindici", "15"),
    ("sedici", "16"),
    ("diciassette", "17"),
    ("diciotto", "18"),
    ("diciannove", "19"),
    ("venti", "20"),
    ("trenta", "30"),
    ("quaranta", "40"),
    ("cinquanta", "50"),
    ("sessanta", "60"),
    ("settanta", "70"),
    ("ottanta", "80"),
    ("novanta", "90"),
    ("cento", "100"),
    ("mille", "1000"),
    ("one", "1"),
    ("two", "2"),
    ("three", "3"),
    ("four", "4"),
    ("five", "5"),
    ("six", "6"),
    ("seven", "7"),
    ("eight", "8"),
    ("nine", "9"),
    ("ten", "10"),
    ("twenty", "20"),
    ("thirty", "30"),
    ("fifty", "50"),
    ("hundred", "100"),
];

/// What the fold took out of a curation: counts only, never content.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Folded {
    /// Copies of an item of the same kind.
    pub same_kind: usize,
    /// Copies recorded as another kind.
    pub other_kind: usize,
}

impl Folded {
    pub fn total(self) -> usize {
        self.same_kind + self.other_kind
    }
}

/// What [`same_fact`] compares of an item.
#[derive(Debug, Clone)]
pub(crate) struct Facts {
    kind: ItemKind,
    words: HashSet<String>,
    numbers: BTreeSet<String>,
    negated: bool,
    /// The owner's names (a person may have several), each as folded words.
    owner: Option<Vec<Vec<String>>>,
    due_on: Option<String>,
    done: bool,
    project: Option<String>,
    /// Where the quote is in the source, and the quote folded.
    span: Range<usize>,
    quote: String,
    /// The order the item came in: which one is said later when two quotes start at the
    /// same place.
    order: usize,
}

impl Facts {
    /// The facts of an item the curator proposes.
    pub(crate) fn of(item: &ProposedItem, order: usize) -> Self {
        let owner = item.owner.as_ref().map(|o| vec![name_words(o.as_prompt())]);
        Self::new(
            item.kind,
            &item.text,
            owner,
            item.due_on.clone(),
            item.state == ItemState::Done,
            item.project.clone(),
            item.evidence.span.clone(),
            &item.evidence.quote,
            order,
        )
    }

    /// The facts of an item from its parts: `owner` holds the owner's names.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        kind: ItemKind,
        text: &str,
        owner: Option<Vec<Vec<String>>>,
        due_on: Option<String>,
        done: bool,
        project: Option<String>,
        span: Range<usize>,
        quote: &str,
        order: usize,
    ) -> Self {
        let plain = plain_words(text);
        Self {
            kind,
            words: words(&plain),
            numbers: numbers(&plain),
            negated: plain.iter().any(|w| NEGATIONS.contains(&w.as_str())),
            owner,
            due_on,
            done,
            project,
            span,
            quote: fold_name(quote),
            order,
        }
    }

    /// Whether this item is said before `other`.
    fn before(&self, other: &Self) -> bool {
        (self.span.start, self.order) <= (other.span.start, other.order)
    }
}

/// The names of an owner as folded words: "Io" for the user.
pub(crate) fn name_words(name: &str) -> Vec<String> {
    plain_words(name)
}

/// Whether `a` and `b` say the same fact (see the module documentation).
pub(crate) fn same_fact(a: &Facts, b: &Facts) -> bool {
    let two_projects = a.project.is_some() && b.project.is_some() && a.project != b.project;
    if a.negated != b.negated || two_projects {
        return false;
    }
    let shared = a.words.intersection(&b.words).count();
    if shared < MIN_SHARED {
        return false;
    }
    if a.kind == b.kind {
        let (earlier, later) = if a.before(b) { (a, b) } else { (b, a) };
        if a.kind == ItemKind::Action
            && (!same_owner(a.owner.as_deref(), b.owner.as_deref())
                || a.done != b.done
                || a.due_on.is_some() && b.due_on.is_some() && a.due_on != b.due_on)
        {
            return false;
        }
        return later.numbers.is_subset(&earlier.numbers)
            && shared as f64 >= SAME_FACT * later.words.len() as f64;
    }
    if matches!(
        (a.kind, b.kind),
        (ItemKind::Action, ItemKind::Decision) | (ItemKind::Decision, ItemKind::Action)
    ) {
        return false;
    }
    a.numbers == b.numbers
        && same_stretch(a, b)
        && 2.0 * shared as f64 >= SAME_STRETCH * (a.words.len() + b.words.len()) as f64
}

/// Whether two quotes are on the same stretch of the source: their places overlap, or
/// one holds the other.
fn same_stretch(a: &Facts, b: &Facts) -> bool {
    let overlap = a.span.start < b.span.end && b.span.start < a.span.end;
    overlap
        || !a.quote.is_empty()
            && !b.quote.is_empty()
            && (format!(" {} ", a.quote).contains(&format!(" {} ", b.quote))
                || format!(" {} ", b.quote).contains(&format!(" {} ", a.quote)))
}

/// Two owners are one when both are nobody, or a name of one holds a name of the other
/// as words ("Marco" and "Marco Ricci").
fn same_owner(a: Option<&[Vec<String>]>, b: Option<&[Vec<String>]>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => a.iter().any(|x| {
            b.iter().any(|y| {
                !x.is_empty()
                    && !y.is_empty()
                    && (x.iter().all(|w| y.contains(w)) || y.iter().all(|w| x.contains(w)))
            })
        }),
        _ => false,
    }
}

/// The rank of a kind when two kinds say the same fact: the higher stays.
fn rank(kind: ItemKind) -> u8 {
    match kind {
        ItemKind::Action => 3,
        ItemKind::Requirement => 2,
        ItemKind::Decision => 1,
        ItemKind::OpenQuestion => 0,
    }
}

/// The candidates without the copies of the items the filter kept, in their order, and
/// what was taken out (see the module documentation).
pub(crate) fn fold(candidates: Vec<ProposedItem>) -> (Vec<ProposedItem>, Folded) {
    let facts: Vec<Facts> = candidates
        .iter()
        .enumerate()
        .map(|(order, item)| Facts::of(item, order))
        .collect();
    // The most confident first, then the one said first: each item joins the first group
    // whose first item it is a copy of.
    let mut order: Vec<usize> = (0..candidates.len())
        .filter(|&i| candidates[i].kept())
        .collect();
    order.sort_by(|&a, &b| {
        candidates[b]
            .confidence
            .total_cmp(&candidates[a].confidence)
            .then(facts[a].span.start.cmp(&facts[b].span.start))
            .then(a.cmp(&b))
    });
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for index in order {
        match groups
            .iter_mut()
            .find(|group| same_fact(&facts[group[0]], &facts[index]))
        {
            Some(group) => group.push(index),
            None => groups.push(vec![index]),
        }
    }

    let mut folded = Folded::default();
    let mut dropped = vec![false; candidates.len()];
    let mut replaced: Vec<Option<ProposedItem>> = vec![None; candidates.len()];
    for group in groups.iter().filter(|g| g.len() > 1) {
        let &kept = group
            .iter()
            .max_by(|&&a, &&b| {
                rank(candidates[a].kind)
                    .cmp(&rank(candidates[b].kind))
                    .then(
                        candidates[a]
                            .confidence
                            .total_cmp(&candidates[b].confidence),
                    )
                    .then(facts[b].span.start.cmp(&facts[a].span.start))
                    .then(b.cmp(&a))
            })
            .expect("a group has items");
        let &first = group
            .iter()
            .min_by_key(|&&i| (facts[i].span.start, i))
            .expect("a group has items");
        let mut item = candidates[kept].clone();
        item.evidence = candidates[first].evidence.clone();
        item.part = candidates[first].part;
        for &copy in group.iter().filter(|&&i| i != kept) {
            dropped[copy] = true;
            let other = &candidates[copy];
            if other.kind != item.kind {
                folded.other_kind += 1;
                continue;
            }
            folded.same_kind += 1;
            item.due_on = item.due_on.take().or_else(|| other.due_on.clone());
            item.project = item.project.take().or_else(|| other.project.clone());
            item.reason = item.reason.take().or_else(|| other.reason.clone());
            item.supersedes = item.supersedes.take().or_else(|| other.supersedes.clone());
        }
        replaced[kept] = Some(item);
    }
    let items = candidates
        .into_iter()
        .zip(replaced)
        .zip(dropped)
        .filter(|(_, dropped)| !dropped)
        .map(|((item, replaced), _)| replaced.unwrap_or(item))
        .collect();
    (items, folded)
}

/// A text as folded words: lower case, accents left out, split at anything that is not a
/// letter or a digit.
fn plain_words(text: &str) -> Vec<String> {
    text.chars()
        .map(|c| plain(c.to_lowercase().next().unwrap_or(c)))
        .collect::<String>()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}

/// A letter without its accent, for the accented letters of the Latin alphabets.
fn plain(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ä' | 'ã' | 'å' => 'a',
        'è' | 'é' | 'ê' | 'ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        'ò' | 'ó' | 'ô' | 'ö' | 'õ' => 'o',
        'ù' | 'ú' | 'û' | 'ü' => 'u',
        'ç' => 'c',
        'ñ' => 'n',
        other => other,
    }
}

/// The words that carry meaning: numbers as digits, the common words left out, each cut
/// to [`STEM`] letters.
fn words(plain: &[String]) -> HashSet<String> {
    plain
        .iter()
        .filter_map(|w| {
            if let Some((_, digits)) = NUMBERS.iter().find(|(word, _)| word == w) {
                return Some((*digits).to_owned());
            }
            if let Some(number) = as_number(w) {
                return Some(number);
            }
            let common = COMMON.contains(&w.as_str()) || NEGATIONS.contains(&w.as_str());
            if common || w.chars().count() == 1 {
                return None;
            }
            Some(w.chars().take(STEM).collect())
        })
        .collect()
}

/// The numbers a text says, as digits; "un", "una", "uno" and "primo" are left out.
fn numbers(plain: &[String]) -> BTreeSet<String> {
    plain
        .iter()
        .filter_map(|w| {
            as_number(w).or_else(|| {
                NUMBERS
                    .iter()
                    .find(|(word, _)| word == w && !matches!(*word, "un" | "uno" | "una" | "primo"))
                    .map(|(_, digits)| (*digits).to_owned())
            })
        })
        .collect()
}

/// A word of digits, without its leading zeros.
fn as_number(word: &str) -> Option<String> {
    if word.is_empty() || !word.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let trimmed = word.trim_start_matches('0');
    Some(if trimmed.is_empty() { "0" } else { trimmed }.to_owned())
}

#[cfg(test)]
mod tests {
    use super::super::evidence::{Anchor, Evidence};
    use super::super::{Owner, Verdict};
    use super::*;

    fn item(kind: ItemKind, text: &str, span: Range<usize>, confidence: f64) -> ProposedItem {
        ProposedItem {
            kind,
            text: text.into(),
            state: kind.initial_state(),
            owner: None,
            due_on: None,
            decided_on: None,
            reason: None,
            supersedes: None,
            project: None,
            evidence: Evidence {
                quote: format!("{text} ({}..{})", span.start, span.end),
                anchor: Anchor::Segment(i64::try_from(span.start).unwrap()),
                span,
            },
            confidence,
            verdict: None,
            part: 0,
        }
    }

    fn action(text: &str, owner: &str, span: Range<usize>, confidence: f64) -> ProposedItem {
        ProposedItem {
            owner: Some(Owner::Named(owner.into())),
            ..item(ItemKind::Action, text, span, confidence)
        }
    }

    fn texts(items: &[ProposedItem]) -> Vec<&str> {
        items.iter().map(|i| i.text.as_str()).collect()
    }

    /// Folds `items` and checks that folding again takes nothing more out.
    fn fold_twice(items: Vec<ProposedItem>) -> (Vec<ProposedItem>, Folded) {
        let (items, folded) = fold(items);
        let (again, none) = fold(items.clone());
        assert_eq!(again, items, "a second fold changes nothing");
        assert_eq!(none, Folded::default());
        (items, folded)
    }

    #[test]
    fn a_recap_is_folded_into_the_item_said_first() {
        let first = action("Tommaso ordina i sei portatili", "Tommaso", 100..140, 0.9);
        let mut recap = action("Ordinare i sei portatili", "Tommaso", 900..925, 0.8);
        recap.due_on = Some("2026-12-11".into());
        recap.part = 3;
        let other = item(ItemKind::Decision, "Lancio a maggio", 300..320, 0.9);
        let (items, folded) = fold_twice(vec![first.clone(), other, recap]);
        assert_eq!(
            texts(&items),
            ["Tommaso ordina i sei portatili", "Lancio a maggio"]
        );
        assert_eq!(
            folded,
            Folded {
                same_kind: 1,
                other_kind: 0
            }
        );
        // The deadline only the recap said is kept.
        assert_eq!(items[0].due_on.as_deref(), Some("2026-12-11"));
        assert_eq!(items[0].evidence, first.evidence);
        assert_eq!(items[0].confidence, 0.9);
    }

    #[test]
    fn the_most_confident_copy_stays_with_the_quote_said_first() {
        let first = action("Tommaso ordina i sei portatili", "Tommaso", 100..140, 0.7);
        let mut recap = action("Ordinare i sei portatili", "Tommaso", 900..925, 0.95);
        recap.part = 3;
        let (items, folded) = fold_twice(vec![first.clone(), recap]);
        assert_eq!(texts(&items), ["Ordinare i sei portatili"]);
        assert_eq!(folded.total(), 1);
        assert_eq!(items[0].confidence, 0.95);
        assert_eq!(items[0].evidence, first.evidence);
        assert_eq!(items[0].part, 0);
    }

    #[test]
    fn a_rewording_is_folded_but_a_later_item_with_words_of_its_own_is_not() {
        let first = item(
            ItemKind::Decision,
            "Il pilota parte con gli ingressi di gennaio",
            50..90,
            0.9,
        );
        let rewording = item(
            ItemKind::Decision,
            "Pilota con gli ingressi di gennaio",
            800..830,
            0.85,
        );
        let exception = item(
            ItemKind::Decision,
            "Pilota con gli ingressi di gennaio solo per Milano e Roma",
            1200..1250,
            0.9,
        );
        let (items, folded) = fold_twice(vec![first, rewording, exception]);
        assert_eq!(
            texts(&items),
            [
                "Il pilota parte con gli ingressi di gennaio",
                "Pilota con gli ingressi di gennaio solo per Milano e Roma"
            ]
        );
        assert_eq!(folded.same_kind, 1);
    }

    #[test]
    fn copies_in_the_overlap_of_two_parts_are_folded() {
        let first = item(
            ItemKind::Requirement,
            "Il contratto va firmato in digitale",
            400..440,
            0.8,
        );
        let mut second = item(
            ItemKind::Requirement,
            "Il contratto va firmato in digitale",
            405..440,
            0.9,
        );
        second.part = 1;
        let (items, folded) = fold_twice(vec![first.clone(), second]);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].confidence, 0.9);
        assert_eq!(items[0].evidence, first.evidence);
        assert_eq!(folded.same_kind, 1);
    }

    #[test]
    fn the_same_fact_as_two_kinds_keeps_the_higher_kind() {
        // A requirement over a decision, even a more confident one.
        let decision = item(
            ItemKind::Decision,
            "Il portatile arriva a casa tre giorni lavorativi prima",
            200..260,
            0.95,
        );
        let requirement = item(
            ItemKind::Requirement,
            "Il portatile deve arrivare a casa tre giorni lavorativi prima",
            200..260,
            0.8,
        );
        // An action over an open question.
        let question = item(
            ItemKind::OpenQuestion,
            "Chi paga viaggio e albergo dei neoassunti",
            500..560,
            0.9,
        );
        let ask = action(
            "Chiedere chi paga viaggio e albergo dei neoassunti",
            "Sara",
            510..560,
            0.8,
        );
        let (items, folded) = fold_twice(vec![decision, requirement, question, ask]);
        let kinds: Vec<ItemKind> = items.iter().map(|i| i.kind).collect();
        assert_eq!(kinds, [ItemKind::Requirement, ItemKind::Action]);
        assert_eq!(items[1].evidence.span, 500..560, "the quote said first");
        assert_eq!(
            folded,
            Folded {
                same_kind: 0,
                other_kind: 2
            }
        );
    }

    #[test]
    fn two_kinds_on_other_stretches_or_with_other_numbers_stay() {
        let requirement = item(
            ItemKind::Requirement,
            "Il portatile deve arrivare tre giorni prima",
            200..250,
            0.8,
        );
        let far = item(
            ItemKind::Decision,
            "Il portatile arriva tre giorni prima",
            900..950,
            0.8,
        );
        let other_number = item(
            ItemKind::Decision,
            "Il portatile arriva cinque giorni prima",
            200..250,
            0.8,
        );
        let (items, folded) = fold_twice(vec![requirement, far, other_number]);
        assert_eq!(items.len(), 3);
        assert_eq!(folded.total(), 0);
    }

    #[test]
    fn an_action_and_its_decision_are_two_items() {
        let decision = item(
            ItemKind::Decision,
            "Si ordinano i sei portatili",
            100..140,
            0.9,
        );
        let action = action("Ordinare i sei portatili", "Tommaso", 100..140, 0.9);
        let (items, folded) = fold_twice(vec![decision, action]);
        assert_eq!(items.len(), 2);
        assert_eq!(folded.total(), 0);
    }

    #[test]
    fn actions_of_two_owners_deadlines_or_states_stay() {
        let federico = action("Mandare il preventivo", "Federico", 100..130, 0.9);
        let sara = action("Mandare il preventivo", "Sara", 600..630, 0.9);
        let nobody = item(ItemKind::Action, "Mandare il preventivo", 700..730, 0.9);
        let (items, _) = fold_twice(vec![federico.clone(), sara, nobody]);
        assert_eq!(items.len(), 3, "two owners, or an owner and none");

        let mut monday = federico.clone();
        monday.due_on = Some("2026-12-07".into());
        let mut friday = action("Mandare il preventivo", "Federico", 600..630, 0.9);
        friday.due_on = Some("2026-12-11".into());
        let (items, _) = fold_twice(vec![monday, friday]);
        assert_eq!(items.len(), 2, "two deadlines");

        let mut done = action("Mandare il preventivo", "Federico", 600..630, 0.9);
        done.state = ItemState::Done;
        let (items, _) = fold_twice(vec![federico.clone(), done]);
        assert_eq!(items.len(), 2, "one done, one open");

        // A shorter form of a name is the same owner.
        let full = action("Mandare il preventivo", "Federico Galli", 600..630, 0.8);
        let (items, folded) = fold_twice(vec![federico, full]);
        assert_eq!(items.len(), 1);
        assert_eq!(folded.same_kind, 1);
    }

    #[test]
    fn a_new_number_a_negation_or_another_project_is_another_item() {
        let budget = item(
            ItemKind::Decision,
            "Il kit di benvenuto costa al massimo 80 euro a persona",
            100..160,
            0.9,
        );
        let revised = item(
            ItemKind::Decision,
            "Kit di benvenuto da 100 euro a persona",
            800..840,
            0.9,
        );
        let (items, _) = fold_twice(vec![budget, revised]);
        assert_eq!(items.len(), 2, "a changed amount");

        let starts = item(
            ItemKind::Decision,
            "Il pilota parte a gennaio",
            100..130,
            0.9,
        );
        let does_not = item(
            ItemKind::Decision,
            "Il pilota non parte a gennaio",
            800..830,
            0.9,
        );
        let (items, _) = fold_twice(vec![starts, does_not]);
        assert_eq!(items.len(), 2, "a negation");

        let mut one = item(
            ItemKind::Decision,
            "Il pilota parte a gennaio",
            100..130,
            0.9,
        );
        one.project = Some("p1".into());
        let mut two = item(
            ItemKind::Decision,
            "Il pilota parte a gennaio",
            800..830,
            0.9,
        );
        two.project = Some("p2".into());
        let (items, _) = fold_twice(vec![one, two]);
        assert_eq!(items.len(), 2, "two projects");
    }

    #[test]
    fn items_the_filter_rejected_are_left_as_they_are() {
        let kept = action("Mandare il preventivo", "Federico", 100..130, 0.9);
        let mut rejected = action("Mandare il preventivo", "Federico", 600..630, 0.95);
        rejected.verdict = Some(Verdict {
            keep: false,
            reason: "a wish".into(),
            confidence: 0.9,
        });
        let (items, folded) = fold_twice(vec![kept, rejected.clone()]);
        assert_eq!(items.len(), 2);
        assert_eq!(items[1], rejected);
        assert_eq!(folded.total(), 0);
    }
}
