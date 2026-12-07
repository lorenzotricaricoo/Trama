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
//! The model proposes and code checks. A wrong fold deletes something true, which is
//! worse than a copy, so code folds a proposed copy into the item that stays only when no
//! check of [`guards`] refuses it, and otherwise leaves it as it is ([`Copies::refused`];
//! the evaluation records the first check that refused each, [`Refused`]).
//!
//! What the checks can and cannot catch. They catch a copy that differs from the item that
//! stays in its **specifics**: a number or its unit, a name, a word of time, of scope or of
//! change, a negation, the owner, the deadline, the project. They do **not** catch a copy
//! about **another object**, or a reversal, said with common nouns: "Federico: inviare il
//! preventivo del pilota con lo sconto" and "Federico: inviare la bozza del contratto di
//! pilota", "Creare i quattro gruppi nella directory" and "Aprire la richiesta alla
//! sicurezza per i gruppi", "Inviare il nome dell'header" and "Mandare la checklist, il nome
//! dell'header e le date del freeze" pass every check. There the model's judgement is the
//! only safeguard: a wrong proposal of that kind folds two facts into one. In the replay of
//! the run of 3 December 2026 (no call), about one unique pair in six that passes every
//! check is two facts by hand (#235). No check compares the content words themselves
//! (rewordings share few, which is why the step exists); the paid run measures how often
//! the model proposes such a pair.
//!
//! The checks, in this order:
//!
//! - **confidence**: the group's is at least [`guards::COPIES_THRESHOLD`] (0.8, fixed and
//!   provisional: set from the replay of the run of 6 December 2026, to be measured by a
//!   paid run), whatever the review threshold of the items;
//! - **pin**, **more_detailed** (earlier reads): a candidate that is an item an earlier
//!   run on the source recorded (or one the user undid) is never folded away, unless the
//!   item that stays is that same item; it stays in preference to a new one
//!   ([`fold_copies`], `earlier`), and then a new copy of its kind more detailed than it
//!   stays too. So a later read never takes back, through this step, an item the user may
//!   have edited;
//! - **kinds**: the same kind, or a requirement with a decision or an action;
//! - **conflict** ([`fold::compatible_in_concord`]), against the item that stays and every
//!   copy already accepted into it: the same negation and negated word (a negation that
//!   repeats another of its clause, "non … nulla", negates nothing new: here only, since
//!   the model proposed the pair; the fold keeps the strict reading); no two projects; for
//!   two actions the same owner (an owner and none are two), the same state, no two
//!   deadlines;
//! - **chain**: the same, and no two projects, between every item either side stands for
//!   (it and the items the fold, or this step, folded into it before,
//!   [`ProposedItem::folded`]);
//! - **says_more**: the copy has no deadline, owner or project the item that stays lacks
//!   (what only the item that stays has is kept: no loss); into an earlier item, no reason
//!   or earlier decision it lacks either;
//! - **numbers**: the numbers, each with its unit ("20%", "20 euro", "€20" and "$20" are
//!   four; "20 per cento" is "20%"), read one way ("1.500" and "1500", "2,5" and "2.5",
//!   "40k", "quarantamila", "terza" as "3rd"): the same set when both say some, none in a
//!   copy of an item that says none;
//! - **names**: every name of the copy (a word written with a capital letter after the
//!   first; a first word only when the source writes it so elsewhere, or it is a person's
//!   or a project's name) is a word of the item that stays or of its owner, and when both
//!   list two or more names the lists are the same;
//! - **order**: the names and numbers both say come in the same order; and when either
//!   moves something ("spostare", "passare", "migrare"), so do the words both say ("dallo
//!   staging alla produzione" is not "dalla produzione allo staging");
//! - **scope**: every word of scope of the copy ("solo", "anche", "ogni", "più", "prima",
//!   "only"…) is a word of the item that stays; when both say some, the same ones, as many
//!   times and in the same order, and neither says one of what the other says another of,
//!   unless it says that one of it too ("più personale e meno consulenti" is not "meno
//!   personale e più consulenti", "i test prima e dopo il deploy" is not "prima il deploy,
//!   dopo i test"; "almeno ogni ora" is "almeno ogni ora"). A later read's match through a
//!   copy's quote keeps the reading of #255 (`guards::same_specifics`);
//! - **time**: a copy that says when says it with the same words of time: a month, a day,
//!   "entro", a unit ("giorni" and "ore", "settimane" and "mesi" are two; "ora" is an hour
//!   only after a number), and the words that say a time only near one ("prossimo",
//!   "fine", "by", "end", "march"…) when one is near;
//! - **change_words**: both say the same changes by class (postpone, cancel, approve,
//!   reject, increase, decrease, remove, extend, replace, close…), or none: "slitta" and
//!   "spostato" are one change, "accettata" and "respinta" two; words that confirm,
//!   include or add what the item says are no change;
//! - **lowers**: as in the fold, a copy of another kind the model was sure of does not
//!   fold into a kind that has no item it was sure of.
//!
//! The item that stays is of the highest kind (action, requirement, decision): an earlier
//! item first, then the most detailed text of that kind, the highest confidence, the one
//! said first. It takes the highest confidence of the copies of its kind, the quote said
//! first (an earlier item keeps its own, by which a later read finds it), and a reason or
//! earlier decision a copy of its kind has and it lacks (never into an earlier item:
//! says_more refuses that copy). The quotes of the copies are kept with it
//! ([`ProposedItem::also_said`]), and attached to it when it is an earlier item found
//! again, once (never to an item the user edited): what the source said there is still
//! shown, and a later read that finds one of those copies again finds this item, but only
//! while one of its own quotes is still in the source and nothing tells them apart
//! (`apply`, `strictly_the_same`; a copy's quote is no key): a copy's quote is short, and
//! held by sentences about other deadlines or objects. Only an item's own quotes keep it
//! said; and for an item that carries copies' quotes, once none of its own quotes is in
//! the source, a new quote a copy's quote holds no longer finds it by its own quote either
//! (`apply::finds_own`). Items with no copies are matched as before.
//!
//! Limits, left to the model: another object or a reversal said with common nouns (above);
//! a change said with words outside these lists (an antonym the lists lack, "da remoto"
//! then "in ufficio"); a copy the model wrongly matched to an earlier item, which then
//! carries its copies with it; an item the user undid, found again, swallows the copies
//! folded into it, which stay undone with it; a copy's reason is taken only when the item
//! that stays has none, so a different reason is dropped with the copy; a copy of another
//! kind is found again on a later read only among the items of its kind; undoing a change
//! that only added a copy's quote makes the item the user's, so no later read adds one.
//!
//! The step is skipped, with no call, on a source read in one part, when there is nothing
//! to compare (fewer than two kept items of a kind, and no requirement with a decision or
//! an action), and above [`MAX_COPY_ITEMS`] items or the room of the context. A call that
//! fails, is cut at its output limit or is refused by the budget, or whose earlier items
//! cannot be read (`earlier_items`, read only when the step is about to call), leaves the
//! run as the fold left it: the step never fails a source. Only a stop ends the run.

use std::collections::HashSet;

use serde_json::Value;

use super::fold::{self, Facts, Folded};
use super::prompt::{self, CopiesReply, CopyGroup, CopyView, Step};
use super::thresholds::{self, ReviewKind};
pub use guards::Guard;
use guards::{COPIES_THRESHOLD, NameWords, Said};

pub mod guards;
use super::{Asker, Curation, Owner, ProposedItem, SourceText, clamp};
use crate::jobs::JobError;
use crate::providers::{OutputLimit, budget, estimate_tokens, reply_tokens};
use crate::storage::{Id, ItemKind, ItemState};

/// Longest copies reply asked for, in tokens, as for an extraction. The groups themselves
/// take far fewer (some fifty fit in 2048), but a model may spend more output tokens than
/// its reply shows: in the run of 6 December 2026 (#235) Haiku spent some 1,250 to give no
/// group at all, and on three sources of four its replies went past 2048, so the client
/// asked again with twice the limit, once or twice, sending the whole request each time
/// (by the tokens recorded: the raw replies were not kept); at 8192 none of them would
/// have been cut (the most was some 6,100). A model with a smaller limit or context gets
/// less ([`reply_tokens`]). The larger ask takes room from the items: on a context where
/// the items no longer fit beside it, the step asks for [`COPIES_SMALL_OUTPUT_TOKENS`]
/// instead, so it skips no list it took before.
pub const COPIES_OUTPUT_TOKENS: u32 = 8192;

/// The reply asked for when the items do not fit beside [`COPIES_OUTPUT_TOKENS`]: the
/// limit before #235's tuning. A reply cut there is asked again with a larger limit, as
/// before.
pub const COPIES_SMALL_OUTPUT_TOKENS: u32 = 2048;

/// Most items one copies request lists. Above it (or above the room of the context) the
/// step is skipped and the fold's result stays: splitting the items would miss the
/// copies across the halves. The longest meetings of the evaluation keep up to about 110.
pub const MAX_COPY_ITEMS: usize = 150;

/// The code of [`Skipped::Failed`] when the items of earlier reads could not be read.
pub const EARLIER_ITEMS_FAILED: &str = "earlier_items";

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

/// The reply to ask for a request of `needed` tokens: `output` when the items fit beside
/// it, else [`COPIES_SMALL_OUTPUT_TOKENS`] (or `output` if less) when they fit beside that,
/// as they did before #235 raised the ask; `None` when they fit beside neither.
pub(crate) fn reply_room(needed: u32, context: u32, overhead: u32, output: u32) -> Option<u32> {
    [output, output.min(COPIES_SMALL_OUTPUT_TOKENS)]
        .into_iter()
        .find(|&output| needed <= super::input_room(context, overhead, output))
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
    /// The group's confidence.
    pub group_confidence: f64,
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
    /// The copies the checks refused, with the check that did.
    pub refused: Vec<Refused>,
    /// The error, for a call that failed.
    pub error: Option<String>,
}

/// For each candidate, the earlier item it is, if any; `None` when the library could not
/// be read ([`fold_copies`]).
pub(crate) type EarlierOf<'a> = &'a dyn Fn(&[ProposedItem]) -> Option<Vec<Option<Id>>>;

/// Runs the step on `curation` through `asker` (counted in the budget and the usage
/// rows, kept like the other replies, #174) and folds the copies it finds; records what it
/// did in [`Curation::copies`]. `earlier` names, for each candidate, the item an earlier
/// run on the source recorded (or the user undid) that it is, if any: it is asked only
/// when the step is about to call, and when it cannot tell (`None`, the library could not
/// be read) the step makes no call and leaves the fold's result
/// ([`Skipped::Failed`]`("earlier_items")`). `projects` are the names of the projects the
/// curator knows (a capitalised first word that is one of them is a name). Only a stop is
/// an error.
pub(crate) fn fold_copies(
    asker: &Asker<'_>,
    source: &SourceText,
    curation: &mut Curation,
    projects: &[String],
    earlier: EarlierOf<'_>,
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
    let Some(output) = reply_room(estimate_tokens(&user), context, overhead, output) else {
        skip(curation, Skipped::TooMany);
        return Ok(run);
    };
    if should_stop() {
        return Err(JobError::stopped());
    }
    let Some(pins) = earlier(&curation.candidates) else {
        skip(curation, Skipped::Failed(EARLIER_ITEMS_FAILED));
        return Ok(run);
    };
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
    let people: Vec<String> = curation.people.iter().map(|p| p.name.clone()).collect();
    if !use_reply(curation, &mut run, value, &pins, &people, projects) {
        // The check read it: it cannot happen, and it would change nothing.
        skip(
            curation,
            Skipped::Failed(crate::providers::error_code::SCHEMA_MISMATCH),
        );
    }
    Ok(run)
}

/// Folds the groups of `value`, a reply of the step to the request `run.labels` names, into
/// `curation`, and records what was done in `run` and [`Curation::copies`]. `people` are
/// the names of the source's people. `false`, and nothing done, when the reply is not one.
fn use_reply(
    curation: &mut Curation,
    run: &mut CopiesRun,
    value: Value,
    pins: &[Option<Id>],
    people: &[String],
    projects: &[String],
) -> bool {
    let Ok(parsed) = serde_json::from_value::<CopiesReply>(value.clone()) else {
        return false;
    };
    run.reply = Some(value);
    let model = curation.model.clone();
    let candidates = std::mem::take(&mut curation.candidates);
    let names = name_words(people, &candidates, projects);
    let grouped = apply_groups(
        candidates,
        &run.labels,
        &parsed.groups,
        pins,
        &names,
        |kind| thresholds::review_threshold(&model, ReviewKind::Item(kind)),
    );
    curation.candidates = grouped.kept;
    curation.copies = grouped.copies;
    run.applied = grouped.applied;
    run.refused = grouped.refused;
    true
}

/// Replays a recorded reply of the step through the checks as they are now, with no call
/// (the evaluation's replay, [`super::eval::recopy`]): `labels` is the candidate of each
/// label of the recorded request, `people` the names of the source's people, `projects`
/// the names of the projects the curator knows. No item is an earlier one, as in the
/// evaluation. `None` when `reply` is not a reply of the step.
pub(crate) fn replay(
    curation: &mut Curation,
    labels: Vec<usize>,
    reply: Value,
    people: &[String],
    projects: &[String],
) -> Option<CopiesRun> {
    let mut run = CopiesRun {
        labels,
        ..CopiesRun::default()
    };
    let pins = vec![None; curation.candidates.len()];
    use_reply(curation, &mut run, reply, &pins, people, projects).then_some(run)
}

/// The candidates the step lists, by label: those the filter kept, in the order the
/// source says them.
pub(crate) fn labelled(candidates: &[ProposedItem]) -> Vec<usize> {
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

pub(crate) fn views<'a>(candidates: &'a [ProposedItem], labels: &[usize]) -> Vec<CopyView<'a>> {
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

/// The words that tell a name in the source's items ([`guards::NameWords`]): its people,
/// the owners of its actions, the words its items write with a capital letter after
/// their first, and its projects' names.
fn name_words(people: &[String], candidates: &[ProposedItem], projects: &[String]) -> NameWords {
    let owners = candidates.iter().filter_map(|c| match &c.owner {
        Some(Owner::Named(name)) => Some(name.clone()),
        _ => None,
    });
    let people: Vec<String> = people.iter().cloned().chain(owners).collect();
    NameWords::of(people, candidates.iter().map(|c| c.text.as_str()), projects)
}

/// One copy the checks refused: by index in the candidates as they were before the step.
#[derive(Debug, Clone, PartialEq)]
pub struct Refused {
    pub copy: usize,
    /// The item it would have gone into.
    pub into: usize,
    /// The first check that refused it.
    pub guard: Guard,
    /// The group's confidence.
    pub group_confidence: f64,
}

/// The first check that refuses `copy` as a copy of `stays`, if any (see the module
/// documentation), against the copies already accepted into it (`accepted`, `stays`
/// first). The group's confidence and the kinds a group may lower are checked by the
/// caller. `pins` names the earlier item each candidate is.
fn refusal(
    candidates: &[ProposedItem],
    facts: &[Facts],
    said: &[Said],
    pins: &[Option<Id>],
    stays: usize,
    copy: usize,
    accepted: &[usize],
) -> Option<Guard> {
    let (s, c) = (&candidates[stays], &candidates[copy]);
    let pinned = pins[stays].is_some();
    let members = |i: usize| -> Vec<(&ProposedItem, Facts)> {
        std::iter::once(&candidates[i])
            .chain(&candidates[i].folded)
            .chain(if i == stays {
                accepted[1..]
                    .iter()
                    .flat_map(|&a| std::iter::once(&candidates[a]).chain(&candidates[a].folded))
                    .collect::<Vec<_>>()
            } else {
                Vec::new()
            })
            .enumerate()
            .map(|(order, item)| (item, Facts::of(item, order)))
            .collect()
    };
    if pins[copy].is_some() && pins[copy] != pins[stays] {
        return Some(Guard::Pin);
    }
    // An earlier item that stays may be less detailed than a new copy of its kind: that
    // copy stays too.
    if pinned && c.kind == s.kind && facts[copy].detail() > facts[stays].detail() {
        return Some(Guard::MoreDetailed);
    }
    let checks: [(Guard, bool); 10] = [
        (Guard::Kinds, !guards::kinds(s.kind, c.kind)),
        (
            Guard::Conflict,
            accepted
                .iter()
                .any(|&other| guards::conflict(&facts[other], &facts[copy])),
        ),
        (Guard::Chain, guards::chain(&members(stays), &members(copy))),
        (Guard::SaysMore, guards::says_more(s, c, pinned)),
        (Guard::Numbers, !guards::numbers(&said[stays], &said[copy])),
        (Guard::Names, !guards::names(&said[stays], &said[copy])),
        (Guard::Order, !guards::order(&said[stays], &said[copy])),
        (Guard::Scope, !guards::scope(&said[stays], &said[copy])),
        (Guard::Time, !guards::time(&said[stays], &said[copy])),
        (
            Guard::ChangeWords,
            !guards::change_words(&said[stays], &said[copy]),
        ),
    ];
    checks
        .into_iter()
        .find_map(|(guard, refused)| refused.then_some(guard))
}

/// What [`apply_groups`] did: the candidates left, in their order, the counts, each copy
/// folded away and each copy refused.
struct Grouped {
    kept: Vec<ProposedItem>,
    copies: Copies,
    applied: Vec<Applied>,
    refused: Vec<Refused>,
}

/// Folds the groups of the reply into `candidates`, checked as the module documentation
/// says. `labels` is the candidate of each label, `pins` the earlier item each candidate
/// is, `names` the words that tell a name in the source, `threshold` the review threshold
/// of the model for a kind (for the copies a group may not lower).
fn apply_groups(
    candidates: Vec<ProposedItem>,
    labels: &[usize],
    groups: &[CopyGroup],
    pins: &[Option<Id>],
    names: &NameWords,
    threshold: impl Fn(ItemKind) -> f64,
) -> Grouped {
    let mut facts: Vec<Facts> = candidates
        .iter()
        .enumerate()
        .map(|(order, item)| Facts::of(item, order))
        .collect();
    fold::forget_ambiguous_owners(&mut facts, labels);
    let said: Vec<Said> = candidates
        .iter()
        .map(|item| Said::of(item, names))
        .collect();
    let sure = |i: usize| candidates[i].confidence >= threshold(candidates[i].kind);

    let mut copies = Copies::default();
    let mut refused: Vec<Refused> = Vec::new();
    let mut seen: HashSet<usize> = HashSet::new();
    // Each accepted group: the item that stays and its copies.
    let mut folds: Vec<(usize, Vec<usize>, f64)> = Vec::new();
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
        let group_confidence = clamp(group.confidence);
        let top = members
            .iter()
            .map(|&i| candidates[i].kind)
            .max_by_key(|&k| fold::rank(k))
            .expect("a group has items");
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
        let refuse = |copy: usize, guard: Guard| Refused {
            copy,
            into: stays,
            guard,
            group_confidence,
        };
        if group_confidence < COPIES_THRESHOLD {
            refused.extend(others.iter().map(|&copy| refuse(copy, Guard::Confidence)));
            copies.refused += others.len();
            continue;
        }
        let mut accepted = vec![stays];
        for copy in others {
            match refusal(&candidates, &facts, &said, pins, stays, copy, &accepted) {
                Some(guard) => refused.push(refuse(copy, guard)),
                None => accepted.push(copy),
            }
        }
        // A fact the model was sure of as one kind never becomes an uncertain item of
        // another: the copies of another kind stay then.
        let lowers = accepted.iter().any(|&i| sure(i))
            && !accepted
                .iter()
                .any(|&i| candidates[i].kind == top && sure(i));
        if lowers {
            for &copy in accepted.iter().filter(|&&i| candidates[i].kind != top) {
                refused.push(refuse(copy, Guard::Lowers));
            }
            accepted.retain(|&i| candidates[i].kind == top);
        }
        copies.refused += members.len() - accepted.len();
        if accepted.len() > 1 {
            folds.push((stays, accepted[1..].to_vec(), group_confidence));
        }
    }

    let mut dropped = vec![false; candidates.len()];
    let mut replaced: Vec<Option<ProposedItem>> = vec![None; candidates.len()];
    let mut applied = Vec::new();
    for (stays, group, group_confidence) in &folds {
        let kind = candidates[*stays].kind;
        let all = || std::iter::once(*stays).chain(group.iter().copied());
        // The quote said first; but an earlier item keeps its own, by which a later read
        // finds it again (the others go to `also_said`).
        let first = if pins[*stays].is_some() {
            *stays
        } else {
            all()
                .min_by_key(|&i| (candidates[i].evidence.span.start, i))
                .expect("a group has items")
        };
        let mut item = candidates[*stays].clone();
        item.evidence = candidates[first].evidence.clone();
        item.part = candidates[first].part;
        // A copy of another kind never lifts the confidence of the item that stays.
        item.confidence = all()
            .filter(|&i| candidates[i].kind == kind)
            .map(|i| candidates[i].confidence)
            .fold(item.confidence, f64::max);
        let mut said_at: Vec<super::Evidence> = Vec::new();
        for i in all() {
            said_at.push(candidates[i].evidence.clone());
            said_at.extend(candidates[i].also_said.iter().cloned());
        }
        for &copy in group {
            dropped[copy] = true;
            let mut gone = candidates[copy].clone();
            let before = std::mem::take(&mut gone.folded);
            item.folded.push(gone);
            item.folded.extend(before);
            let other = &candidates[copy];
            if other.kind != kind {
                copies.folded.other_kind += 1;
                continue;
            }
            copies.folded.same_kind += 1;
            // A copy that says a deadline the item lacks is refused ([`guards::says_more`]);
            // a reason or an earlier decision it lacks is taken, but never into an earlier
            // item, which a new read does not rewrite.
            item.reason = item.reason.take().or_else(|| other.reason.clone());
            item.supersedes = item.supersedes.take().or_else(|| other.supersedes.clone());
        }
        let mut spans: HashSet<std::ops::Range<usize>> = HashSet::new();
        spans.insert(item.evidence.span.clone());
        item.also_said = said_at
            .into_iter()
            .filter(|e| spans.insert(e.span.clone()))
            .collect();
        for &copy in group {
            applied.push(Applied {
                copy,
                into: *stays,
                confidence: item.confidence,
                group_confidence: *group_confidence,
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
    Grouped {
        kept,
        copies,
        applied,
        refused,
    }
}

#[cfg(test)]
mod tests;
