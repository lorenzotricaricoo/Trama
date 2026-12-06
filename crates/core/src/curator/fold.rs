//! Folding the copies a long source produces across its parts (#235, ADR 0009).
//!
//! Each part of a long source is extracted on its own, so what a meeting says twice is
//! extracted twice: a recap said in a later part ("so, to sum up…"), the same fact
//! recorded as two kinds. The merge of the parts ([`super::merge_items`]) catches only
//! the copies in the overlap between two parts. After the filter, [`fold`] compares the
//! items it kept across the whole source, from their words, quotes, owners and dates,
//! with no model call. It runs only on a source read in more than one part: a source
//! read whole is left exactly as the model gave it.
//!
//! Dropping a true item is worse than keeping a copy, so the rule folds only what it is
//! sure of. Two items are the same fact ([`same_fact`]) when:
//!
//! - **of the same kind**, every word of the one said later (by where its quote starts)
//!   is a word of the earlier one, in the same order ("da Postgres a MySQL" is not "da
//!   MySQL a Postgres", "Marco sostituisce Luca" is not "Luca sostituisce Marco"), and
//!   they share at least [`MIN_SHARED`]. A recap
//!   restates with fewer details; a later item with a word of its own (another platform,
//!   another day, "firmato") is another item;
//! - **of two kinds**, a requirement with a decision or with an action: they quote the
//!   same stretch of the source, say the same numbers, and the words of one are all words
//!   of the other, in the same order. Never an action and a decision (a decision and the action that carries
//!   it out are two items), and never an open question (the answer is another item).
//!
//! Words are compared lower case, without accents, without the commonest Italian and
//! English words, numbers as written ("2.1", "1.500") or as digits ("tre" is "3"), with
//! the last vowel of an Italian word and the ending of an infinitive left out
//! ("contratti" and "contratto", "ordina" and "ordinare" are one word; "contratto" and
//! "contrasto", "fattura" and "fatturato", "porta" and "porto" are two). Both items stay,
//! however alike their words, when:
//!
//! - they are actions of two owners (a name and a longer form of it are one owner, unless
//!   the short name could be two people of the source), or one has an owner and the other
//!   none, or one is done and the other open, or they have two deadlines;
//! - they are about two projects;
//! - one is negated and the other is not ("non", "né", "neanche", "not", "won't",
//!   "cannot", "nobody"…), or they negate two words ("non Postgres" and "non MySQL").
//!
//! The copies of one fact are a group in which every item is the same fact as every
//! other. The item that stays is of the highest kind (action, requirement, decision), with
//! the most detailed text of that kind, the highest confidence of the copies of that kind
//! (a copy of another kind never lifts it), the quote said first, and the deadline, reason
//! and earlier decision of a copy of its kind when it has none; its project stays its own.
//! Two kinds are not folded when a copy is at or above the review threshold of its kind
//! and no copy of the kind that stays is: a fact the model was sure of never becomes an
//! uncertain item.
//! Items the filter rejected are left as they are, and are not compared. The fold is
//! repeated until it folds nothing; an item that stands for copies takes in another only
//! when every copy of both is the same fact as every other, so a repeat never chains two
//! items that are not.

use std::collections::BTreeSet;
use std::ops::Range;

use super::{ItemKind, ItemState, ProposedItem, fold_name};

/// Least number of words two copies share.
const MIN_SHARED: usize = 2;

/// Words left out: articles, prepositions and the like, Italian and English. Words that
/// mean something in the other language ("it", "come", "era") are not among them, nor are
/// words that change the scope of a fact ("solo", "prima", "dopo", "ogni", "tutti").
const COMMON: &[&str] = &[
    "a", "ad", "al", "alla", "alle", "allo", "agli", "ai", "anche", "che", "chi", "ci", "col",
    "con", "cui", "da", "dal", "dalla", "dalle", "dallo", "dagli", "dai", "de", "dei", "del",
    "della", "delle", "dello", "degli", "di", "e", "ed", "essere", "fra", "gli", "ha", "hanno",
    "ho", "i", "il", "in", "io", "la", "le", "lei", "li", "lo", "loro", "lui", "ma", "mi", "ne",
    "nei", "nel", "nella", "nelle", "nello", "negli", "noi", "o", "per", "perche", "poi", "quale",
    "quella", "quelle", "quello", "questa", "queste", "questo", "quindi", "se", "si", "sia",
    "siamo", "sono", "su", "sua", "sue", "sui", "sul", "sulla", "sulle", "suo", "suoi", "ti",
    "tra", "tu", "vi", "voi", "deve", "devono", "va", "vanno", "viene", "entro", "dell", "all",
    "dall", "nell", "sull", "coll", "quell", "quest", "po", "the", "of", "to", "and", "or", "for",
    "on", "at", "by", "with", "from", "is", "are", "be", "was", "were", "an", "as", "that", "this",
    "these", "those", "its", "we", "you", "they", "our", "your", "their",
];

/// Words that negate what a text says, accents kept ("né" is not "ne"). "n't" is read as
/// "not" before the words are split.
const NEGATIONS: &[&str] = &[
    "non", "né", "neanche", "nemmeno", "neppure", "mica", "mai", "senza", "nessun", "nessuna",
    "nessuno", "niente", "nulla", "not", "no", "never", "without", "none", "nobody", "nothing",
    "nor", "neither", "cannot", "noone",
];

/// Numbers written as words, as digits. "un", "una", "uno" and "primo" are a word like
/// any other for the numbers a text says ([`Facts::numbers`]), since they are mostly
/// articles.
pub(crate) const NUMBERS: &[(&str, &str)] = &[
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
    words: BTreeSet<String>,
    /// The words in the order the text says them, each time it says them: who does what
    /// to whom, from what to what.
    sequence: Vec<String>,
    numbers: BTreeSet<String>,
    negated: bool,
    /// The first word after each negation: what is negated.
    negated_words: BTreeSet<String>,
    /// The same, but a negation that repeats another of its clause (Italian negative
    /// concord, [`CONCORD`]) negates nothing new: read only by the checks of the copies
    /// step, where the model proposed the pair ([`compatible_in_concord`]). The fold, which
    /// no model checks, keeps the strict reading.
    concord_words: BTreeSet<String>,
    /// The words of the text with the clause each is in ([`clause_tokens`]): what
    /// [`compatible_keeping`] reads.
    clauses: Vec<(String, usize)>,
    /// The owner's names (a person may have several), each as folded words; an owner
    /// with no name is the same as nobody else.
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

    /// The facts of an item from its parts: `owner` holds the owner's names, `project`
    /// any id that tells two projects apart.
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
        let tokens = tokens(text);
        let sequence: Vec<String> = tokens.iter().filter_map(|t| word(t)).collect();
        let clauses = clause_tokens(text);
        let concord_words = negated_in(&clauses, true, &BTreeSet::new());
        let negated_words = negated_in(&clauses, false, &BTreeSet::new());
        Self {
            kind,
            words: sequence.iter().cloned().collect(),
            sequence,
            numbers: tokens.iter().filter_map(|t| number(t)).collect(),
            negated: tokens.iter().any(|t| NEGATIONS.contains(&t.as_str())),
            negated_words,
            concord_words,
            clauses,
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

    /// How detailed the text is: its words, each once.
    pub(crate) fn detail(&self) -> usize {
        self.words.len()
    }
}

/// Whether an item of kind `a` and one of kind `b` may be one fact: the same kind, or a
/// requirement with a decision or an action (never an action and a decision, never an
/// open question with another kind).
pub(crate) fn kinds_may_fold(a: ItemKind, b: ItemKind) -> bool {
    if a == b {
        return true;
    }
    let kinds = BTreeSet::from([rank(a), rank(b)]);
    kinds.contains(&rank(ItemKind::Requirement)) && !kinds.contains(&rank(ItemKind::OpenQuestion))
}

/// The names of an owner as folded words: "Io" for the user.
pub(crate) fn name_words(name: &str) -> Vec<String> {
    tokens(name).iter().map(|t| plain(t)).collect()
}

/// Whether nothing tells `a` and `b` apart but their words: the same negation, no two
/// projects and, for actions, the same owner, state and deadline.
pub(crate) fn compatible(a: &Facts, b: &Facts) -> bool {
    compatible_reading(a, b, false)
}

/// [`compatible`], with a negation that repeats another of its clause read as negating
/// nothing new ("non deve digitare nulla" is "senza digitare nulla"). Only for the copies
/// step, whose pairs a model proposed: the fold proves a copy from words alone and keeps
/// the strict reading, so "Non serve nessuna modifica al contratto" never swallows "Non
/// serve il contratto" without one.
pub(crate) fn compatible_in_concord(a: &Facts, b: &Facts) -> bool {
    compatible_reading(a, b, true)
}

/// [`compatible_in_concord`], with a negation `stays` says in a clause of its own left
/// aside: a clause of `stays` that has a negation, says what it negates within itself and
/// shares no word with `copy` ("…solo a chi ha dato il consenso (opt-in, mai di default)"
/// and "…solo con consenso dell'utente", "Risolvere il crash (timeout non gestito)" and
/// "Sistemare il crash") is a detail of the item that stays, which keeps it: folding the
/// copy loses nothing and contradicts nothing it says. A negated clause the copy says a
/// word of ("non a gennaio" and "a gennaio"), one whose negation reaches past it, and a
/// negation of the copy still tell them apart. Only for the copies step (#235), where
/// `stays` is the item that stays (or a copy already folded into it).
pub(crate) fn compatible_keeping(stays: &Facts, copy: &Facts) -> bool {
    if compatible_in_concord(stays, copy) {
        return true;
    }
    let own = own_negated_clauses(&stays.clauses, &copy.words);
    if own.is_empty() {
        return false;
    }
    let mut rest = stays.clone();
    rest.negated = rest
        .clauses
        .iter()
        .any(|(t, clause)| !own.contains(clause) && NEGATIONS.contains(&t.as_str()));
    rest.concord_words = negated_in(&rest.clauses, true, &own);
    compatible_reading(&rest, copy, true)
}

/// The clauses of `tokens` that have a negation, say each word they negate within
/// themselves (the concord reading), and share no word with `other`.
fn own_negated_clauses(tokens: &[(String, usize)], other: &BTreeSet<String>) -> BTreeSet<usize> {
    let mut negated: BTreeSet<usize> = BTreeSet::new();
    let mut reaching: BTreeSet<usize> = BTreeSet::new();
    let mut said: BTreeSet<usize> = BTreeSet::new();
    for (at, (token, clause)) in tokens.iter().enumerate() {
        if let Some(w) = word(token) {
            said.insert(*clause);
            if other.contains(&w) {
                // Shares a word with the other side.
                reaching.insert(*clause);
            }
        }
        if !NEGATIONS.contains(&token.as_str()) {
            continue;
        }
        negated.insert(*clause);
        let within = tokens[at + 1..]
            .iter()
            .take_while(|(_, c)| c == clause)
            .any(|(t, _)| word(t).is_some());
        let repeats = tokens[..at]
            .iter()
            .any(|(t, c)| c == clause && NEGATIONS.contains(&t.as_str()))
            && CONCORD.contains(&token.as_str());
        if !within && !repeats {
            reaching.insert(*clause);
        }
    }
    negated
        .into_iter()
        .filter(|c| said.contains(c) && !reaching.contains(c))
        .collect()
}

fn compatible_reading(a: &Facts, b: &Facts, concord: bool) -> bool {
    let two_projects = a.project.is_some() && b.project.is_some() && a.project != b.project;
    let (wa, wb) = if concord {
        (&a.concord_words, &b.concord_words)
    } else {
        (&a.negated_words, &b.negated_words)
    };
    if a.negated != b.negated || wa != wb {
        return false;
    }
    if two_projects || a.done != b.done {
        return false;
    }
    let actions = a.kind == ItemKind::Action || b.kind == ItemKind::Action;
    !(a.kind == b.kind
        && actions
        && (!same_owner(a.owner.as_deref(), b.owner.as_deref())
            || a.due_on.is_some() && b.due_on.is_some() && a.due_on != b.due_on))
}

/// Whether `later`, of the same kind as `earlier`, says nothing `earlier` does not: every
/// word of it is a word of `earlier`, in the same order, and nothing else tells them
/// apart.
pub(crate) fn covers(earlier: &Facts, later: &Facts) -> bool {
    earlier.kind == later.kind
        && compatible(earlier, later)
        && later.words.len() >= MIN_SHARED
        && within(later, earlier)
}

/// Whether every word of `short` is a word of `long`, said in the same order ("da
/// Postgres a MySQL" is not within "da MySQL a Postgres").
fn within(short: &Facts, long: &Facts) -> bool {
    let mut rest = long.sequence.iter();
    short.sequence.iter().all(|word| rest.any(|w| w == word))
}

/// How many words `earlier` has that `later` does not: the closer, the fewer.
pub(crate) fn extra_words(earlier: &Facts, later: &Facts) -> usize {
    earlier.words.difference(&later.words).count()
}

/// Whether `a` and `b` say the same fact (see the module documentation).
pub(crate) fn same_fact(a: &Facts, b: &Facts) -> bool {
    if a.kind == b.kind {
        let (earlier, later) = if a.before(b) { (a, b) } else { (b, a) };
        return covers(earlier, later);
    }
    let kinds = BTreeSet::from([rank(a.kind), rank(b.kind)]);
    let requirement = rank(ItemKind::Requirement);
    if !kinds.contains(&requirement) || kinds.contains(&rank(ItemKind::OpenQuestion)) {
        return false;
    }
    let shared = a.words.intersection(&b.words).count();
    compatible(a, b)
        && a.numbers == b.numbers
        && same_stretch(a, b)
        && shared >= MIN_SHARED
        && (within(a, b) || within(b, a))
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
pub(crate) fn rank(kind: ItemKind) -> u8 {
    match kind {
        ItemKind::Action => 3,
        ItemKind::Requirement => 2,
        ItemKind::Decision => 1,
        ItemKind::OpenQuestion => 0,
    }
}

/// The candidates without the copies of the items the filter kept, in their order, and
/// what was taken out (see the module documentation). A source read in one part
/// (`parts`) is returned as it is. `threshold` is the review threshold of the run's model
/// for an item of a kind.
///
/// Run it once per curation, on the items as the extraction and the filter gave them:
/// its result no longer says which copies an item stands for, so folding it again can
/// merge items this fold kept apart.
pub(crate) fn fold(
    candidates: Vec<ProposedItem>,
    parts: usize,
    threshold: impl Fn(ItemKind) -> f64,
) -> (Vec<ProposedItem>, Folded) {
    let mut total = Folded::default();
    if parts <= 1 {
        return (candidates, total);
    }
    let mut facts: Vec<Facts> = candidates
        .iter()
        .enumerate()
        .map(|(order, item)| Facts::of(item, order))
        .collect();
    let kept: Vec<usize> = (0..candidates.len())
        .filter(|&i| candidates[i].kept())
        .collect();
    forget_ambiguous_owners(&mut facts, &kept);
    // The facts of every item an item stands for: a later pass compares them all, so an
    // item never takes in one its copies are not the same fact as.
    let mut members: Vec<Vec<Facts>> = facts.into_iter().map(|f| vec![f]).collect();
    let mut items = candidates;
    loop {
        let (next, next_members, folded) = fold_once(items, members, &threshold);
        items = next;
        members = next_members;
        total.same_kind += folded.same_kind;
        total.other_kind += folded.other_kind;
        if folded.total() == 0 {
            return (items, total);
        }
    }
}

/// One pass of [`fold`]: `members` holds the facts of the items each candidate stands
/// for.
fn fold_once(
    candidates: Vec<ProposedItem>,
    members: Vec<Vec<Facts>>,
    threshold: &impl Fn(ItemKind) -> f64,
) -> (Vec<ProposedItem>, Vec<Vec<Facts>>, Folded) {
    let kept: Vec<usize> = (0..candidates.len())
        .filter(|&i| candidates[i].kept())
        .collect();
    let facts: Vec<Facts> = candidates
        .iter()
        .enumerate()
        .map(|(order, item)| Facts::of(item, order))
        .collect();
    let same = |a: usize, b: usize| {
        members[a]
            .iter()
            .all(|x| members[b].iter().all(|y| same_fact(x, y)))
    };
    // The most confident first, then the one said first: each item joins the first group
    // all of whose items it is the same fact as.
    let mut order = kept.clone();
    order.sort_by(|&a, &b| {
        candidates[b]
            .confidence
            .total_cmp(&candidates[a].confidence)
            .then(facts[a].span.start.cmp(&facts[b].span.start))
            .then(a.cmp(&b))
    });
    // A fact the model was sure of as one kind never becomes an uncertain item of
    // another: no group has a copy at or above its kind's threshold unless the kind that
    // stays has one too.
    let sure = |i: usize| candidates[i].confidence >= threshold(candidates[i].kind);
    let lowers = |group: &[usize], index: usize| {
        let all = || group.iter().copied().chain([index]);
        let kind = all()
            .map(|i| candidates[i].kind)
            .max_by_key(|&k| rank(k))
            .expect("a group has items");
        all().any(sure) && !all().any(|i| candidates[i].kind == kind && sure(i))
    };
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for index in order {
        match groups
            .iter_mut()
            .find(|group| group.iter().all(|&member| same(member, index)) && !lowers(group, index))
        {
            Some(group) => group.push(index),
            None => groups.push(vec![index]),
        }
    }

    let mut folded = Folded::default();
    let mut dropped = vec![false; candidates.len()];
    let mut replaced: Vec<Option<ProposedItem>> = vec![None; candidates.len()];
    let mut members = members;
    for group in groups.iter().filter(|g| g.len() > 1) {
        let kind = group
            .iter()
            .map(|&i| candidates[i].kind)
            .max_by_key(|&k| rank(k))
            .expect("a group has items");
        // The most detailed text of the kind that stays, then the most confident, then
        // the one said first.
        let &stays = group
            .iter()
            .filter(|&&i| candidates[i].kind == kind)
            .max_by(|&&a, &&b| {
                facts[a]
                    .words
                    .len()
                    .cmp(&facts[b].words.len())
                    .then(
                        candidates[a]
                            .confidence
                            .total_cmp(&candidates[b].confidence),
                    )
                    .then(facts[b].span.start.cmp(&facts[a].span.start))
                    .then(b.cmp(&a))
            })
            .expect("a group has an item of its highest kind");
        let &first = group
            .iter()
            .min_by_key(|&&i| (facts[i].span.start, i))
            .expect("a group has items");
        let mut item = candidates[stays].clone();
        item.evidence = candidates[first].evidence.clone();
        item.part = candidates[first].part;
        // A copy of another kind never lifts the confidence of the item that stays.
        item.confidence = group
            .iter()
            .filter(|&&i| candidates[i].kind == kind)
            .map(|&i| candidates[i].confidence)
            .fold(item.confidence, f64::max);
        for &copy in group.iter().filter(|&&i| i != stays) {
            dropped[copy] = true;
            let theirs = std::mem::take(&mut members[copy]);
            members[stays].extend(theirs);
            // The copy and the items it stood for go with the item that stays, for the
            // copies step to compare (#235).
            let mut gone = candidates[copy].clone();
            let before = std::mem::take(&mut gone.folded);
            item.folded.push(gone);
            item.folded.extend(before);
            let other = &candidates[copy];
            if other.kind != item.kind {
                folded.other_kind += 1;
                continue;
            }
            folded.same_kind += 1;
            item.due_on = item.due_on.take().or_else(|| other.due_on.clone());
            item.reason = item.reason.take().or_else(|| other.reason.clone());
            item.supersedes = item.supersedes.take().or_else(|| other.supersedes.clone());
        }
        replaced[stays] = Some(item);
    }
    let mut items = Vec::new();
    let mut kept_members = Vec::new();
    for (((item, replaced), dropped), facts) in candidates
        .into_iter()
        .zip(replaced)
        .zip(dropped)
        .zip(members)
    {
        if !dropped {
            items.push(replaced.unwrap_or(item));
            kept_members.push(facts);
        }
    }
    (items, kept_members, folded)
}

/// An owner whose name is part of two longer names that are not one another ("Marco",
/// with "Marco Ricci" and "Marco Bianchi") could be either: it is the same owner as
/// nobody.
pub(crate) fn forget_ambiguous_owners(facts: &mut [Facts], kept: &[usize]) {
    let names: BTreeSet<Vec<String>> = kept
        .iter()
        .filter_map(|&i| facts[i].owner.as_ref())
        .flatten()
        .cloned()
        .collect();
    let holds = |long: &Vec<String>, short: &Vec<String>| {
        long.len() > short.len() && short.iter().all(|w| long.contains(w))
    };
    for &i in kept {
        let Some(owner) = &facts[i].owner else {
            continue;
        };
        let ambiguous = owner.iter().any(|short| {
            let longer: Vec<&Vec<String>> = names.iter().filter(|n| holds(n, short)).collect();
            longer.iter().enumerate().any(|(at, a)| {
                longer[at + 1..]
                    .iter()
                    .any(|b| !b.iter().all(|w| a.contains(w)) && !a.iter().all(|w| b.contains(w)))
            })
        });
        if ambiguous {
            facts[i].owner = Some(Vec::new());
        }
    }
}

/// A text as lower-case words, accents kept: "n't" read as "not", and a number with a
/// decimal or thousands separator ("2.1", "1.500", "2,5") kept as one word.
pub(crate) fn tokens(text: &str) -> Vec<String> {
    clause_tokens(text).into_iter().map(|(t, _)| t).collect()
}

/// [`tokens`], each with the clause it is in: a clause ends at a punctuation mark that is
/// not inside a number.
fn clause_tokens(text: &str) -> Vec<(String, usize)> {
    let lower = text
        .to_lowercase()
        .replace('’', "'")
        .replace("won't", "will not")
        .replace("can't", "can not")
        .replace("shan't", "shall not")
        .replace("n't", " not");
    let chars: Vec<char> = lower.chars().collect();
    let mut out = Vec::new();
    let mut current = String::new();
    let mut clause = 0;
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
            out.push((std::mem::take(&mut current), clause));
        }
        if matches!(c, ',' | ';' | ':' | '.' | '!' | '?' | '(' | ')') {
            clause += 1;
        }
    }
    if !current.is_empty() {
        out.push((current, clause));
    }
    out
}

/// Negations that, after another negation of the same clause, repeat it rather than
/// negate something new (Italian negative concord): "non deve digitare nulla" negates
/// "digitare" once, as "senza digitare nulla" does.
const CONCORD: &[&str] = &[
    "nulla", "niente", "mai", "nessun", "nessuna", "nessuno", "mica",
];

/// The words a text ([`clause_tokens`]) negates: the first word after each negation; with
/// `concord`, but a negation of [`CONCORD`] that follows another in the same clause. The
/// negations of the clauses in `skip` are left out.
fn negated_in(
    tokens: &[(String, usize)],
    concord: bool,
    skip: &BTreeSet<usize>,
) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut negated_clause: Option<usize> = None;
    for (at, (token, clause)) in tokens.iter().enumerate() {
        if !NEGATIONS.contains(&token.as_str()) || skip.contains(clause) {
            continue;
        }
        let repeats =
            concord && negated_clause == Some(*clause) && CONCORD.contains(&token.as_str());
        negated_clause = Some(*clause);
        if repeats {
            continue;
        }
        out.extend(tokens[at + 1..].iter().find_map(|(t, _)| word(t)));
    }
    out
}

/// A word without its accents, for the accented letters of the Latin alphabets.
pub(crate) fn plain(word: &str) -> String {
    word.chars()
        .map(|c| match c {
            'à' | 'á' | 'â' | 'ä' | 'ã' | 'å' => 'a',
            'è' | 'é' | 'ê' | 'ë' => 'e',
            'ì' | 'í' | 'î' | 'ï' => 'i',
            'ò' | 'ó' | 'ô' | 'ö' | 'õ' => 'o',
            'ù' | 'ú' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            other => other,
        })
        .collect()
}

/// A word that carries meaning, as compared: a number, or a word that is not common nor
/// a negation, without accents and its ending ([`stem`]).
pub(crate) fn word(token: &str) -> Option<String> {
    if let Some(number) = number(token) {
        return Some(number);
    }
    if let Some((_, digits)) = NUMBERS.iter().find(|(word, _)| *word == token) {
        return Some((*digits).to_owned());
    }
    let plain = plain(token);
    let common = COMMON.contains(&plain.as_str()) || NEGATIONS.contains(&token);
    if common || NEGATIONS.contains(&plain.as_str()) || plain.chars().count() == 1 {
        return None;
    }
    Some(stem(&plain))
}

/// A word without the ending of an Italian infinitive ("-are", "-ere", "-ire"), then
/// without its last vowel, or an English word without a plural "s": "ordinare" and
/// "ordina", "contratti" and "contratto" are one word. A short word keeps its ending:
/// "porta" and "porto", "news" and "new" are two words.
fn stem(word: &str) -> String {
    let len = word.chars().count();
    let mut out = word.to_owned();
    if len > 5 && ["are", "ere", "ire"].iter().any(|e| out.ends_with(e)) {
        out.truncate(out.len() - 3);
        return out;
    }
    let vowel = len > 5 && out.ends_with(['a', 'e', 'i', 'o']);
    let plural = len > 4 && out.ends_with('s') && !out.ends_with("ss");
    if vowel || plural {
        out.pop();
    }
    out
}

/// A number a word says: digits (without leading zeros, separators kept) or a number
/// word, but "un", "una", "uno" and "primo".
fn number(token: &str) -> Option<String> {
    if token.chars().next().is_some_and(|c| c.is_ascii_digit())
        && token
            .chars()
            .all(|c| c.is_ascii_digit() || c == '.' || c == ',')
    {
        let trimmed = token.trim_start_matches('0');
        return Some(if trimmed.is_empty() || trimmed.starts_with(['.', ',']) {
            format!("0{trimmed}")
        } else {
            trimmed.to_owned()
        });
    }
    NUMBERS
        .iter()
        .find(|(word, _)| *word == token && !matches!(*word, "un" | "uno" | "una" | "primo"))
        .map(|(_, digits)| (*digits).to_owned())
}

#[cfg(test)]
mod tests;
