//! The copies step (#235, ADR 0009): the copies a long source still holds after the fold
//! ([`super::fold`]), found by the model and checked by code.
//!
//! The fold folds only what it can prove from the words: a later item whose words are all
//! words of an earlier one, in the same order. The copies it leaves are recaps and
//! rewordings that share few words, which only reading them can tell. On a source read in
//! more than one part, after the fold, one structured call with the `copies` prompt lists
//! the items the filter kept, each with a label (`i1`, `i2`… in the order the source says
//! them), its type, text, project and quote (an action also its owner, status and
//! deadline), and asks for the groups of labels that state the same fact. The source text
//! itself is not sent.
//!
//! The model only proposes. A wrong fold deletes something true, which is worse than a
//! copy, so code folds a proposed copy into the item that stays only when every check
//! below holds, and otherwise leaves it as it is ([`Copies::refused`]):
//!
//! - **confidence**: the group's is at or above the review threshold of the model for the
//!   kind that stays;
//! - **kinds**: the same kind, or a requirement with a decision or an action (never an
//!   action and a decision, never an open question with another kind);
//! - **nothing tells them apart** ([`fold::compatible`]): the same negation, and the same
//!   negated word when both are negated (a reversal never folds); for two actions the same
//!   owner (a name and a longer form of it are one owner, an owner and none are two, a
//!   short name two people of the source share is nobody's), the same state, and no two
//!   deadlines; no two projects. A deadline or project on one side only is no conflict: the
//!   item that stays keeps its own and takes the copy's deadline when it has none, as in
//!   the fold. An owner on one side only is a conflict: two tasks are told apart first by
//!   who does them, and "someone sends the estimate" may be another sending;
//! - **nothing specific is lost**: every number the copy says is a number the item that
//!   stays says; every name it says (a word written with a capital letter after the first
//!   word, or any word of the name of a person of the source) is a word of the text or of
//!   the owner of the item that stays; every word of scope, time, month or day ("solo",
//!   "anche", "prima", "maggio", "venerdì", "only"…) is a word of it too. A revision that
//!   changes a date, an amount, a place, a person or a scope keeps both items;
//! - **every pair**: a copy is checked against the item that stays and against every copy
//!   already folded into it in the group;
//! - **no uncertain item from a sure one**: as in the fold, a copy of another kind at or
//!   above its threshold does not fold into a kind that has no copy at or above its own;
//! - **earlier reads**: a candidate that is an item an earlier run on the source recorded
//!   (or one the user undid) is never folded away, unless the item that stays is that same
//!   item; it stays in preference to a new one ([`fold_copies`], `earlier`), and then a
//!   new copy of its kind more detailed than it stays too. So a later read never takes
//!   back, through this step, an item the user may have edited.
//!
//! The item that stays follows the fold's rules: the highest kind (action, requirement,
//! decision), the most detailed text of that kind, the highest confidence of the copies of
//! that kind, the quote said first, and a deadline, reason or earlier decision a copy of
//! its kind has and it lacks; its project stays its own. The quotes of the copies are kept
//! with it ([`ProposedItem::also_said`]): what the source said there is still shown, and a
//! later read that finds one of those copies again finds this item.
//!
//! The step is skipped, with no call, on a source read in one part, when there is nothing
//! to compare (fewer than two kept items of a kind, and no requirement with a decision or
//! an action), and above [`MAX_COPY_ITEMS`] items or the room of the context. A call that
//! fails, is cut at its output limit or is refused by the budget leaves the run as the
//! fold left it: the step never fails a source. Only a stop ends the run.

use std::collections::{BTreeSet, HashSet};

use serde_json::Value;

use super::fold::{self, Facts, Folded};
use super::prompt::{self, CopiesReply, CopyGroup, CopyView, Step};
use super::thresholds::{self, ReviewKind};
use super::{Asker, Curation, Owner, ProposedItem, SourceText, clamp};
use crate::jobs::JobError;
use crate::providers::{OutputLimit, budget, estimate_tokens, reply_tokens};
use crate::storage::{Id, ItemKind, ItemState};

/// Longest copies reply asked for, in tokens: some fifty groups.
pub const COPIES_OUTPUT_TOKENS: u32 = 2048;

/// Most items one copies request lists. Above it (or above the room of the context) the
/// step is skipped and the fold's result stays: splitting the items would miss the
/// copies across the halves. The longest meetings of the evaluation keep up to about 110.
pub const MAX_COPY_ITEMS: usize = 150;

/// Words that change what a fact says: a scope, a time, a month or a day of the week,
/// Italian and English, without accents. A copy with one the item that stays does not
/// have is not folded.
const SPECIFIC: &[&str] = &[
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
    "oggi",
    "domani",
    "ieri",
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
    "today",
    "tomorrow",
    "yesterday",
    "january",
    "february",
    "march",
    "april",
    "may",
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

/// Why the step made no call, or did not use its reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Skipped {
    /// The source was read in one part.
    OnePart,
    /// Nothing to compare: fewer than two kept items of a kind, and no requirement with a
    /// decision or an action.
    TooFew,
    /// More items than one request takes ([`MAX_COPY_ITEMS`], or the room of the context).
    TooMany,
    /// The call failed, was cut or was refused by the budget: its error code.
    Failed(&'static str),
}

impl Skipped {
    /// For the log: a fixed word, or the error code.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::OnePart => "one_part",
            Self::TooFew => "too_few",
            Self::TooMany => "too_many",
            Self::Failed(code) => code,
        }
    }
}

/// What the copies step did on a source: counts only, never content.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Copies {
    /// Why no reply was used; `None` when one was.
    pub skipped: Option<Skipped>,
    /// Items the model named as copies of another (each group's items but one).
    pub proposed: usize,
    /// The copies folded away.
    pub folded: Folded,
    /// The copies proposed and kept: a check refused them.
    pub refused: usize,
}

/// One copy folded away, by index in the candidates as they were before the step.
#[derive(Debug, Clone, PartialEq)]
pub struct Applied {
    pub copy: usize,
    /// The item it went into.
    pub into: usize,
    /// The confidence of that item after the step.
    pub confidence: f64,
}

/// What the evaluation records of a run of the step: the labelled items (indexes in the
/// candidates before the step, by label), the reply and the copies folded away.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CopiesRun {
    /// The candidate of each label: `labels[0]` is `i1`. Empty when no request was made.
    pub labels: Vec<usize>,
    /// The reply as the model gave it, when one was used.
    pub reply: Option<Value>,
    pub applied: Vec<Applied>,
    /// The error, for a call that failed.
    pub error: Option<String>,
}

/// Runs the step on `curation` through `asker` (counted in the budget and the usage
/// rows, kept like the other replies, #174) and folds the copies it finds; records what it
/// did in [`Curation::copies`]. `earlier` names the item an earlier run on the source
/// recorded (or the user undid) that a candidate is, if any. Only a stop is an error.
pub(crate) fn fold_copies(
    asker: &Asker<'_>,
    source: &SourceText,
    curation: &mut Curation,
    earlier: &dyn Fn(&ProposedItem) -> Option<Id>,
    should_stop: &dyn Fn() -> bool,
) -> Result<CopiesRun, JobError> {
    let mut run = CopiesRun::default();
    let skip = |curation: &mut Curation, why: Skipped| {
        curation.copies = Copies {
            skipped: Some(why),
            ..Copies::default()
        };
    };
    if curation.parts <= 1 {
        skip(curation, Skipped::OnePart);
        return Ok(run);
    }
    let labels = labelled(&curation.candidates);
    if !worth_comparing(&curation.candidates, &labels) {
        skip(curation, Skipped::TooFew);
        return Ok(run);
    }
    if labels.len() > MAX_COPY_ITEMS {
        skip(curation, Skipped::TooMany);
        return Ok(run);
    }
    let limits = asker.model.limits();
    let (context, output) = match (
        budget::context_tokens(limits),
        reply_tokens(limits, COPIES_OUTPUT_TOKENS),
    ) {
        (Ok(context), Ok(output)) => (context, output),
        (Err(err), _) | (_, Err(err)) => {
            skip(curation, Skipped::Failed(err.code()));
            return Ok(run);
        }
    };
    let language = &source.language;
    let system = prompt::system(Step::Copies, language, &[]);
    let schema = prompt::schema(Step::Copies, language, &[]);
    let header = prompt::source_header(source, None);
    let views = views(&curation.candidates, &labels);
    let user = prompt::copies_user(&header, &views);
    let overhead = estimate_tokens(&system)
        .saturating_add(estimate_tokens(&schema.schema.to_string()))
        .saturating_add(budget::allowance::CURATOR);
    if estimate_tokens(&user) > super::input_room(context, overhead, output) {
        skip(curation, Skipped::TooMany);
        return Ok(run);
    }
    if should_stop() {
        return Err(JobError::stopped());
    }
    run.labels.clone_from(&labels);
    let reply = asker.ask::<Value>(
        prompt::messages(system, user),
        &schema,
        OutputLimit::new(output),
        &prompt::check_copies,
    );
    let value = match reply {
        Ok(value) => value,
        Err(err) => {
            run.error = Some(format!("{}: {}", err.code(), err.detail));
            skip(curation, Skipped::Failed(err.code()));
            return Ok(run);
        }
    };
    let Ok(parsed) = serde_json::from_value::<CopiesReply>(value.clone()) else {
        // The check read it: it cannot happen, and it would change nothing.
        skip(
            curation,
            Skipped::Failed(crate::providers::error_code::SCHEMA_MISMATCH),
        );
        return Ok(run);
    };
    run.reply = Some(value);
    let model = curation.model.clone();
    let pins: Vec<Option<Id>> = curation.candidates.iter().map(earlier).collect();
    let candidates = std::mem::take(&mut curation.candidates);
    let people = people_words(&curation.people, &candidates);
    let (kept, copies, applied) = apply_groups(
        candidates,
        &labels,
        &parsed.groups,
        &pins,
        &people,
        |kind| thresholds::review_threshold(&model, ReviewKind::Item(kind)),
    );
    curation.candidates = kept;
    curation.copies = copies;
    run.applied = applied;
    Ok(run)
}

/// The candidates the step lists, by label: those the filter kept, in the order the
/// source says them.
fn labelled(candidates: &[ProposedItem]) -> Vec<usize> {
    let mut labels: Vec<usize> = (0..candidates.len())
        .filter(|&i| candidates[i].kept())
        .collect();
    labels.sort_by_key(|&i| (candidates[i].evidence.span.start, i));
    labels
}

/// Whether two of the listed items could be copies: two of a kind, or a requirement with
/// a decision or an action.
fn worth_comparing(candidates: &[ProposedItem], labels: &[usize]) -> bool {
    let count = |kind: ItemKind| {
        labels
            .iter()
            .filter(|&&i| candidates[i].kind == kind)
            .count()
    };
    let kinds = [
        ItemKind::Decision,
        ItemKind::Action,
        ItemKind::Requirement,
        ItemKind::OpenQuestion,
    ];
    kinds.iter().any(|&kind| count(kind) >= 2)
        || count(ItemKind::Requirement) >= 1
            && (count(ItemKind::Decision) >= 1 || count(ItemKind::Action) >= 1)
}

fn kind_name(kind: ItemKind) -> &'static str {
    match kind {
        ItemKind::Decision => "decision",
        ItemKind::Action => "action",
        ItemKind::Requirement => "requirement",
        ItemKind::OpenQuestion => "open_question",
    }
}

fn views<'a>(candidates: &'a [ProposedItem], labels: &[usize]) -> Vec<CopyView<'a>> {
    labels
        .iter()
        .enumerate()
        .map(|(at, &index)| {
            let item = &candidates[index];
            let label = format!("i{}", at + 1);
            let kind = kind_name(item.kind);
            if item.kind == ItemKind::Action {
                CopyView::Action {
                    label,
                    kind,
                    text: &item.text,
                    owner: item.owner.as_ref().map(Owner::as_prompt),
                    status: if item.state == ItemState::Done {
                        "closed"
                    } else {
                        "open"
                    },
                    due_on: item.due_on.as_deref(),
                    project: item.project.as_deref(),
                    evidence: &item.evidence.quote,
                }
            } else {
                CopyView::Other {
                    label,
                    kind,
                    text: &item.text,
                    project: item.project.as_deref(),
                    evidence: &item.evidence.quote,
                }
            }
        })
        .collect()
}

/// The words of the names of the people of the source and of the owners of its actions,
/// lower case and without accents: a capitalised first word of an item that is one of
/// them is a name.
fn people_words(people: &[super::ProposedPerson], candidates: &[ProposedItem]) -> HashSet<String> {
    people
        .iter()
        .map(|p| p.name.as_str())
        .chain(candidates.iter().filter_map(|c| match &c.owner {
            Some(Owner::Named(name)) => Some(name.as_str()),
            _ => None,
        }))
        .flat_map(fold::name_words)
        .collect()
}

/// What an item says that a copy of it may not drop.
#[derive(Debug, Clone)]
struct Specifics {
    /// Names, as compared ([`fold::word`]).
    names: BTreeSet<String>,
    /// Words of [`SPECIFIC`] the text says.
    specific: BTreeSet<String>,
    /// Every word of the text and of its owner's names: what the item says, for a copy's
    /// names and specific words to be found in.
    vocabulary: BTreeSet<String>,
}

impl Specifics {
    fn of(item: &ProposedItem, facts: &Facts, people: &HashSet<String>) -> Self {
        let words: Vec<&str> = item
            .text
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .collect();
        let mut names = BTreeSet::new();
        for (at, word) in words.iter().enumerate() {
            let lower = word.to_lowercase();
            let capital = word.chars().next().is_some_and(char::is_uppercase);
            if capital
                && (at > 0 || people.contains(&fold::plain(&lower)))
                && let Some(compared) = fold::word(&lower)
            {
                names.insert(compared);
            }
        }
        let plain: BTreeSet<String> = fold::tokens(&item.text)
            .iter()
            .map(|t| fold::plain(t))
            .collect();
        let specific = plain
            .iter()
            .filter(|w| SPECIFIC.contains(&w.as_str()))
            .cloned()
            .collect();
        let mut vocabulary: BTreeSet<String> = facts.words().clone();
        vocabulary.extend(plain);
        for name in facts.owner_names() {
            for word in name {
                vocabulary.insert(word.clone());
                vocabulary.extend(fold::word(word));
            }
        }
        Self {
            names,
            specific,
            vocabulary,
        }
    }
}

/// An item the step compares: what the fold compares of it and what it says.
struct Compared<'a> {
    item: &'a ProposedItem,
    facts: &'a Facts,
    specifics: &'a Specifics,
}

/// Whether `copy` may fold into `stays` (see the module documentation): the kinds, nothing
/// that tells them apart, and nothing specific of the copy missing from the item that
/// stays. The confidence, the other copies of the group and earlier reads are checked by
/// the caller.
fn may_fold(stays: &Compared<'_>, copy: &Compared<'_>) -> bool {
    fold::kinds_may_fold(stays.item.kind, copy.item.kind)
        && fold::compatible(stays.facts, copy.facts)
        && copy.facts.numbers().is_subset(stays.facts.numbers())
        && copy.specifics.names.is_subset(&stays.specifics.vocabulary)
        && copy
            .specifics
            .specific
            .is_subset(&stays.specifics.vocabulary)
}

/// Folds the groups of the reply into `candidates`, checked as the module documentation
/// says: the candidates left, in their order, what the step did, and each copy folded
/// away. `labels` is the candidate of each label, `pins` the earlier item each candidate
/// is, `people` the words of the names of the source, `threshold` the review threshold
/// of the model for a kind.
fn apply_groups(
    candidates: Vec<ProposedItem>,
    labels: &[usize],
    groups: &[CopyGroup],
    pins: &[Option<Id>],
    people: &HashSet<String>,
    threshold: impl Fn(ItemKind) -> f64,
) -> (Vec<ProposedItem>, Copies, Vec<Applied>) {
    let mut facts: Vec<Facts> = candidates
        .iter()
        .enumerate()
        .map(|(order, item)| Facts::of(item, order))
        .collect();
    fold::forget_ambiguous_owners(&mut facts, labels);
    let specifics: Vec<Specifics> = candidates
        .iter()
        .zip(&facts)
        .map(|(item, facts)| Specifics::of(item, facts, people))
        .collect();
    let compared = |i: usize| Compared {
        item: &candidates[i],
        facts: &facts[i],
        specifics: &specifics[i],
    };
    let sure = |i: usize| candidates[i].confidence >= threshold(candidates[i].kind);

    let mut copies = Copies::default();
    let mut seen: HashSet<usize> = HashSet::new();
    // Each accepted group: the item that stays and its copies.
    let mut folds: Vec<(usize, Vec<usize>)> = Vec::new();
    for group in groups {
        let mut members: Vec<usize> = Vec::new();
        for label in &group.labels {
            let Some(&index) = label
                .trim()
                .strip_prefix('i')
                .and_then(|n| n.parse::<usize>().ok())
                .and_then(|n| n.checked_sub(1))
                .and_then(|n| labels.get(n))
            else {
                continue;
            };
            // A label in an earlier group, or twice in this one, counts once.
            if seen.insert(index) {
                members.push(index);
            }
        }
        if members.len() < 2 {
            continue;
        }
        copies.proposed += members.len() - 1;
        let top = members
            .iter()
            .map(|&i| candidates[i].kind)
            .max_by_key(|&k| fold::rank(k))
            .expect("a group has items");
        if clamp(group.confidence) < threshold(top) {
            copies.refused += members.len() - 1;
            continue;
        }
        // An item of the kind that stays: one an earlier read recorded first, then the
        // most detailed, the most confident, the one said first.
        let &stays = members
            .iter()
            .filter(|&&i| candidates[i].kind == top)
            .max_by(|&&a, &&b| {
                pins[a]
                    .is_some()
                    .cmp(&pins[b].is_some())
                    .then(facts[a].detail().cmp(&facts[b].detail()))
                    .then(
                        candidates[a]
                            .confidence
                            .total_cmp(&candidates[b].confidence),
                    )
                    .then(
                        candidates[b]
                            .evidence
                            .span
                            .start
                            .cmp(&candidates[a].evidence.span.start),
                    )
                    .then(b.cmp(&a))
            })
            .expect("a group has an item of its highest kind");
        let mut others: Vec<usize> = members.iter().copied().filter(|&i| i != stays).collect();
        others.sort_by_key(|&i| (candidates[i].evidence.span.start, i));
        let mut accepted = vec![stays];
        for copy in others {
            let pinned_elsewhere = pins[copy].is_some() && pins[copy] != pins[stays];
            // An earlier item that stays may be less detailed than a new copy of its kind:
            // that copy stays too.
            let more_detailed = candidates[copy].kind == candidates[stays].kind
                && facts[copy].detail() > facts[stays].detail();
            if !pinned_elsewhere
                && !more_detailed
                && may_fold(&compared(stays), &compared(copy))
                && accepted
                    .iter()
                    .all(|&other| fold::compatible(&facts[other], &facts[copy]))
            {
                accepted.push(copy);
            }
        }
        // A fact the model was sure of as one kind never becomes an uncertain item of
        // another: the copies of another kind stay then.
        let lowers = accepted.iter().any(|&i| sure(i))
            && !accepted
                .iter()
                .any(|&i| candidates[i].kind == top && sure(i));
        if lowers {
            accepted.retain(|&i| candidates[i].kind == top);
        }
        copies.refused += members.len() - accepted.len();
        if accepted.len() > 1 {
            folds.push((stays, accepted[1..].to_vec()));
        }
    }

    let mut dropped = vec![false; candidates.len()];
    let mut replaced: Vec<Option<ProposedItem>> = vec![None; candidates.len()];
    let mut applied = Vec::new();
    for (stays, group) in &folds {
        let kind = candidates[*stays].kind;
        let all = || std::iter::once(*stays).chain(group.iter().copied());
        let first = all()
            .min_by_key(|&i| (candidates[i].evidence.span.start, i))
            .expect("a group has items");
        let mut item = candidates[*stays].clone();
        item.evidence = candidates[first].evidence.clone();
        item.part = candidates[first].part;
        // A copy of another kind never lifts the confidence of the item that stays.
        item.confidence = all()
            .filter(|&i| candidates[i].kind == kind)
            .map(|i| candidates[i].confidence)
            .fold(item.confidence, f64::max);
        let mut said: Vec<super::Evidence> = Vec::new();
        for i in all() {
            said.push(candidates[i].evidence.clone());
            said.extend(candidates[i].also_said.iter().cloned());
        }
        for &copy in group {
            dropped[copy] = true;
            let other = &candidates[copy];
            if other.kind != kind {
                copies.folded.other_kind += 1;
                continue;
            }
            copies.folded.same_kind += 1;
            item.due_on = item.due_on.take().or_else(|| other.due_on.clone());
            item.reason = item.reason.take().or_else(|| other.reason.clone());
            item.supersedes = item.supersedes.take().or_else(|| other.supersedes.clone());
        }
        let mut spans: HashSet<std::ops::Range<usize>> = HashSet::new();
        spans.insert(item.evidence.span.clone());
        item.also_said = said
            .into_iter()
            .filter(|e| spans.insert(e.span.clone()))
            .collect();
        for &copy in group {
            applied.push(Applied {
                copy,
                into: *stays,
                confidence: item.confidence,
            });
        }
        replaced[*stays] = Some(item);
    }
    let kept = candidates
        .into_iter()
        .zip(replaced)
        .zip(dropped)
        .filter(|(_, dropped)| !dropped)
        .map(|((item, replaced), _)| replaced.unwrap_or(item))
        .collect();
    (kept, copies, applied)
}

#[cfg(test)]
mod tests;
