//! Step 5 of the curator (ADR 0009): applying what it found through the change API.
//!
//! Every write is a [`NewChange`] by the curator, recorded with the run and its
//! confidence, so the user can undo it. The curator asks only about projects and people
//! (ADR 0010):
//!
//! - a new **item** (decision, action, requirement, open question) the filter kept is
//!   applied on its own with its confidence and its quote, whatever the confidence;
//! - **closing** a known action, **updating** it or **replacing** a known decision is
//!   applied on its own when the link's own confidence is at or above the review
//!   threshold of the model and the new item's is at or above a floor
//!   ([`super::thresholds::link_applies_on_its_own`], #373); the change records the
//!   link's confidence. Otherwise the link is not made: nothing that exists changes, and
//!   the new item is recorded next to the known one (a replacing decision is recorded
//!   anyway, the older one stays in force). A closed action with no named owner that the
//!   filter dropped only closes ([`ProposedItem::closes_only`]): when its link is not
//!   made it stays dropped and nothing is recorded;
//! - an **assignment** to a known project at or above the threshold is applied on its
//!   own, one below it becomes a doubt;
//! - a **new project** is always a doubt, never created on its own;
//! - a **new person** is created on its own, but one whose name looks like a known
//!   person's (the same first name, a surname alone, or spelled alike as a transcription
//!   hears it, #374) also raises a `same_person` doubt.
//!   A source read again finds the person it gave that name to (quoted, owner of its
//!   items, or created by it), or the one the user said they are, instead of making a new
//!   one each time (never someone the run names otherwise, nor someone with a longer
//!   name, unless the user said so); a first read is unchanged. A person a run on the
//!   source created and the user removed (or undid) is not created again by a later read
//!   of it for the same name, whatever role or alias the model gives them this time, nor
//!   for a shorter form of the name that nobody else goes by (as a person or an action's
//!   owner), said where they were, or anywhere when their quotes are gone from the text;
//! - every item depends on the **assignment** that brought it (`depends_on_id`), so
//!   undoing the assignment undoes its items;
//! - the change API leaves alone a change the user undid and a field the user changed
//!   last, and the curator never asks about such a change either
//!   ([`Library::preview_change`]), nor asks again a question the user answered. A change
//!   the user answered "no" to about a source is not made on its own by a later run on
//!   that source either, however sure it is: the same change is left out, and one that
//!   may be it (other words, another owner, a meeting transcribed with other words) is
//!   never made on its own; a new item with the refused text and another owner too. An
//!   assignment that may be the refused one is asked; an item, a closing, an update or a
//!   replacement is not asked any more (the answers about them come from versions before
//!   ADR 0010, and keep their effect): such an item is left out, and such a link is not
//!   made, as below the threshold. Once the user says "no" again to such a change in
//!   other words (for a new item, with the same owner), that later answer is the one to
//!   go by, but only while its own quote is still in the text read now. After the user's
//!   own edit of a note that takes out what they refused, the same or a close change is
//!   never made on its own either;
//! - a source processed again (a note edited after the curator read it, a meeting
//!   transcribed again, a source read again after the backlog) is compared with the
//!   earlier runs. An open or skipped doubt of an earlier run that this run asks again
//!   stays as it is, and the others are marked obsolete. As for the items:
//!   - an item found again is left as it is;
//!   - an item not found again whose quote the new version still has is kept;
//!   - an item whose quote is gone is updated to the new wording when the new version
//!     says something close (same kind, mostly the same words), the new wording is at
//!     or above the threshold and nobody else holds the item; it is kept as it is when
//!     the new version says something close otherwise, and taken back when it says
//!     nothing close ([`Library::retract_change`]);
//!   - an item another source closed, updated or replaced
//!     ([`Library::item_is_held_by_other_source`]) is never reworded nor taken back;
//!   - what earlier runs did to items of other sources (closing an action, replacing a
//!     decision, updating an action) is taken back when its quote is gone; a new item
//!     with the quote of such a closing or update is that change found again, not a
//!     new item (the item it closed is no longer open, so nothing links to it);
//!   - an item the user acted on ([`Library::item_is_users`]) is never taken back, and
//!     the change API leaves alone the fields the user changed last.
//!
//!   Those changes record the source and the reason [`ChangeReason::SourceEdited`].
//! - When several sources propose the same new project, each run stores its own doubt;
//!   the review queue lists one, and accepting it assigns every one of those sources
//!   ([`Library::answer_doubt`]).

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use serde_json::Value;

use super::fold::{self, Facts};
use super::linking::{KnownItem, Link, Relation};
use super::thresholds::{ReviewKind, applies_on_its_own, link_applies_on_its_own};
use super::{
    Curation, Evidence, Owner, ProposedItem, SourceText, SourceType, evidence, fold_name, labels,
    names,
};
use crate::storage::{
    Actor, ChangeOutcome, ChangeReason, ChangeState, Doubt, DoubtKind, DoubtOption, DoubtQuestion,
    EvidenceRole, Fields, Id, Item, ItemKind, ItemState, Library, NewChange, NewDoubt, NewEvidence,
    Operation, ProposedChange, Result, SkipReason, StorageError, TargetKind, new_id,
};

/// How close a new item must be to one an earlier version said, in shared words (their
/// share of all the words of both), to be that item reworded.
const REWORDED: f64 = 0.5;

/// What [`apply`] works from.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Input<'a> {
    pub source_id: Id,
    pub version_id: Id,
    pub curation_id: Id,
    /// The id of the model that proposed the changes, for the thresholds.
    pub model: &'a str,
    /// The real id of each known project, by its id in the prompts (`p1`…).
    pub projects: &'a HashMap<String, Id>,
    pub curation: &'a Curation,
    pub known: &'a [KnownItem],
    pub links: &'a [Link],
    /// The text the run read, to tell whether what earlier versions said is still there.
    pub text: &'a SourceText,
}

/// What a run changed, for the log and the tests.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// Changes applied on their own.
    pub applied: usize,
    /// Doubts asked.
    pub doubts: usize,
    /// Items an earlier run on the source already found.
    pub unchanged: usize,
    /// Items an earlier run found and this one did not, whose quote is still there, that
    /// a new item says in other words without rewording them, or that another source
    /// closed, updated or replaced.
    pub kept: usize,
    /// Items an earlier run found, updated to the new version's wording.
    pub reworded: usize,
    /// Changes of earlier runs taken back: items, closings and replacements the new
    /// version no longer says.
    pub retracted: usize,
    /// Changes left out because the user refused them or changed those fields.
    pub refused: usize,
    /// Doubts of an earlier run on the source marked obsolete.
    pub obsolete: usize,
    /// Doubts not asked because an open one already proposes the same change to an item
    /// the user declined a change to.
    pub already_open: usize,
    /// Known items the linking step left out for lack of room in the context
    /// ([`super::linking::Linked::known_left_out`]); the job sets it, not [`apply`].
    pub known_left_out: usize,
    /// Truncated replies the client asked again with a larger output limit
    /// ([`crate::providers::Client::raises`]); the job sets it.
    pub raises: u32,
    /// Requests split in two because their reply was still cut after the raises
    /// ([`super::Curation::halvings`], and linking's); the job sets it.
    pub halvings: u32,
    /// Copies the curation folded away ([`super::Curation::folded`]); the job sets it.
    pub folded: super::Folded,
    /// What the copies step did ([`super::Curation::copies`]); the job sets it.
    pub copies: super::Copies,
}

/// The items earlier runs on a source recorded, and those the user undid, for the copies
/// step (#235): a candidate that is one of them (the same kind with the same text, or a
/// quote that holds the other, as [`Applier::find_previous`] finds them first) is never
/// folded away into another item, so a later read never takes back, through that step,
/// an item the user may have edited.
pub(crate) struct EarlierItems {
    keys: HashMap<(ItemKind, String), Id>,
    items: Vec<Earlier>,
}

/// An item of [`EarlierItems`].
struct Earlier {
    id: Id,
    kind: ItemKind,
    text: String,
    /// Its own quotes, folded: where it was said.
    own: Vec<String>,
    /// The quotes of the copies folded into it, folded: they find it only for an item
    /// nothing tells apart from it ([`strictly_the_same`]), and only while it is
    /// [`Self::said`].
    copies: Vec<String>,
    /// Whether one of its own quotes is in the text read now.
    said: bool,
    facts: Vec<Facts>,
}

impl EarlierItems {
    /// The items of `source_id`, for a read of `text`.
    pub(crate) fn of(library: &Library, source_id: Id, text: &SourceText) -> Result<Self> {
        let mut keys = HashMap::new();
        let mut items = Vec::new();
        let mut add = |item: &Item, quotes: Vec<String>, copies: Vec<String>| -> Result<()> {
            let own: Vec<&String> = quotes.iter().filter(|q| !copies.contains(q)).collect();
            items.push(Earlier {
                id: item.id,
                kind: item.kind,
                text: item.text.clone(),
                said: own.iter().any(|q| evidence::find(text, q).is_some()),
                own: own.iter().map(|q| fold_name(q)).collect(),
                copies: copies.iter().map(|q| fold_name(q)).collect(),
                facts: item_facts(library, item, 0..0, "")?,
            });
            Ok(())
        };
        for item in library.items_from_source(source_id)? {
            for key in item_keys(library, &item)? {
                keys.entry(key).or_insert(item.id);
            }
            let evidence = library.item(item.id)?.evidence;
            let copies = copy_quotes(library, item.id, &evidence)?;
            let quotes = opened(evidence);
            add(&item, quotes, copies)?;
        }
        for item in library.undone_items_from_source(source_id)? {
            for key in item_keys(library, &item)? {
                keys.entry(key).or_insert(item.id);
            }
            let (quotes, copies) = undone_quotes(library, &item)?;
            add(&item, quotes, copies)?;
        }
        Ok(Self { keys, items })
    }

    /// The earlier item `item` is, if any: as [`Applier::find_previous`] finds it, a
    /// match through a copy's quote only for an item still said that nothing tells apart
    /// from it.
    pub(crate) fn find(&self, item: &ProposedItem) -> Option<Id> {
        let strict = |earlier: &Earlier| strictly_the_same(&earlier.text, &earlier.facts, item);
        let quote = fold_name(&item.evidence.quote);
        let own_match = |earlier: &&Earlier| {
            earlier.kind == item.kind
                && earlier
                    .own
                    .iter()
                    .any(|q| finds_own(q, &quote, earlier.said, &earlier.copies))
        };
        let copy_match = |earlier: &&Earlier, quote: &str| {
            earlier.kind == item.kind
                && earlier.said
                && earlier
                    .own
                    .iter()
                    .chain(&earlier.copies)
                    .any(|q| holds(q, quote))
                && strict(earlier)
        };
        if let Some(id) = [fold_name(&item.text), quote.clone()]
            .iter()
            .find_map(|key| self.keys.get(&(item.kind, key.clone())))
        {
            return Some(*id);
        }
        if let Some(earlier) = self.items.iter().find(own_match) {
            return Some(earlier.id);
        }
        self.items
            .iter()
            .find(|e| copy_match(e, &quote))
            .map(|e| e.id)
    }
}

/// Applies a run of the curator to the library. See the module documentation.
pub(crate) fn apply(library: &mut Library, input: &Input<'_>) -> Result<Report> {
    let mut applier = Applier::new(library, input)?;
    let plan = applier.plan_projects()?;
    for person in &input.curation.people {
        applier.person(
            &person.name,
            person.role.as_deref(),
            Some(&person.evidence),
            person.confidence,
        )?;
    }
    let placed = applier.items(&plan)?;
    applier.ask_assignments(&plan, &placed)?;
    applier.ask_new_project(&plan, &placed)?;
    applier.retract_changes_to_other_items()?;
    applier.settle_earlier_doubts()?;
    Ok(applier.report)
}

/// An item an earlier run on the source found.
#[derive(Debug, Clone)]
struct Previous {
    id: Id,
    kind: ItemKind,
    text: String,
    project: Option<Id>,
    /// The quotes from where it was first said.
    quotes: Vec<String>,
    /// Those of [`Self::quotes`] that are the quotes of copies folded into it (#235): they
    /// find it only for an item nothing tells apart from it ([`strictly_the_same`]), and
    /// do not keep it said.
    copies: Vec<String>,
    /// What the fold compares of it, as it is now and as it was created (#235); empty
    /// when none of its quotes is in the text read now.
    facts: Vec<Facts>,
}

impl Previous {
    /// Its own quotes: not those of the copies folded into it.
    fn own(&self) -> impl Iterator<Item = &String> {
        self.quotes.iter().filter(|q| !self.copies.contains(q))
    }
}

/// Whether nothing tells `item` apart from an earlier item of text `text` and `facts`:
/// the fold's strict reading (owner, state, deadline, negation), and no specific the
/// earlier item lacks, as the copies step checks them (numbers, names, words of time,
/// scope and change). What a match
/// through a copy's quote needs, since a short recap quote is held by many sentences.
fn strictly_the_same(text: &str, facts: &[Facts], item: &ProposedItem) -> bool {
    let candidate = Facts::of(
        &ProposedItem {
            project: None,
            ..item.clone()
        },
        usize::MAX,
    );
    facts.iter().any(|f| fold::compatible(f, &candidate))
        && super::copies::guards::same_specifics(
            text,
            &item.text,
            item.owner.as_ref().map(|o| o.as_prompt()),
        )
}

/// The quotes of `evidence` that are copies folded into the item (#235): those its
/// creation added after its first, and those of a change that only added quotes.
fn copy_quotes(
    library: &Library,
    id: Id,
    evidence: &[crate::storage::Evidence],
) -> Result<Vec<String>> {
    let history = library.history(TargetKind::Item, id)?;
    let creation = history.first().map(|c| c.id);
    let quotes_only: HashSet<Id> = history
        .iter()
        .skip(1)
        .filter(|c| c.after.is_empty())
        .map(|c| c.id)
        .collect();
    let mut first = true;
    let mut out = Vec::new();
    for e in evidence.iter().filter(|e| e.role == EvidenceRole::Opened) {
        match e.change_id {
            Some(change) if Some(change) == creation => {
                if !std::mem::take(&mut first) {
                    out.push(e.quote.clone());
                }
            }
            Some(change) if quotes_only.contains(&change) => out.push(e.quote.clone()),
            _ => {}
        }
    }
    Ok(out)
}

/// The quotes of these evidence rows that open the item.
fn opened(evidence: Vec<crate::storage::Evidence>) -> Vec<String> {
    evidence
        .into_iter()
        .filter(|e| e.role == EvidenceRole::Opened)
        .map(|e| e.quote)
        .collect()
}

/// The quotes of an item the user undid: those its creation added, no longer shown, and
/// which of them are copies' (all but the first).
fn undone_quotes(library: &Library, item: &Item) -> Result<(Vec<String>, Vec<String>)> {
    let quotes = match library.history(TargetKind::Item, item.id)?.first() {
        Some(created) => opened(library.change_evidence(created.id)?),
        None => Vec::new(),
    };
    let copies = quotes.iter().skip(1).cloned().collect();
    Ok((quotes, copies))
}

/// The share of words two texts have in common, out of all their words.
fn shared_words(a: &str, b: &str) -> f64 {
    let a: HashSet<String> = fold_name(a).split(' ').map(str::to_owned).collect();
    let b: HashSet<String> = fold_name(b).split(' ').map(str::to_owned).collect();
    let all = a.union(&b).filter(|w| !w.is_empty()).count();
    if all == 0 {
        return 0.0;
    }
    a.intersection(&b).filter(|w| !w.is_empty()).count() as f64 / all as f64
}

/// Whether a new item's folded `quote` finds an earlier item by one of its own folded
/// quotes `own`: one holds the other, as for every item. One exception (#235): when the
/// new quote is also held by one of the quotes of the copies folded into the item
/// (`copies`, folded) and none of the item's own quotes is still in the text read now
/// (`said`), it is a recap of a sentence that is gone: "Marco manda il preventivo", after
/// "… entro venerdì" was corrected to "… entro lunedì", does not keep that item alive.
/// An item with no copies, or one whose own sentence is still said, is matched as before;
/// so is a shorter quote of a retranscribed sentence that no copy's quote holds.
fn finds_own(own: &str, quote: &str, said: bool, copies: &[String]) -> bool {
    let recap = !said && copies.iter().any(|c| holds(c, quote));
    holds(own, quote) && !recap
}

/// Whether one folded text holds the other as whole words.
fn holds(a: &str, b: &str) -> bool {
    !a.is_empty()
        && !b.is_empty()
        && (format!(" {a} ").contains(&format!(" {b} "))
            || format!(" {b} ").contains(&format!(" {a} ")))
}

/// How a project of the source stands.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Standing {
    /// Assigned: the change that assigned it, which its items depend on.
    Assigned(Option<Id>),
    /// Below the threshold: the assignment is a doubt.
    Asked(f64),
}

/// The projects of the source after the assignment step.
#[derive(Debug, Default)]
struct Plan {
    /// Every project the source belongs to or may belong to, in order.
    projects: Vec<(Id, Standing)>,
    /// Real ids by prompt id, for the item projects.
    by_prompt_id: HashMap<String, Id>,
}

impl Plan {
    fn standing(&self, project: Id) -> Option<Standing> {
        self.projects
            .iter()
            .find(|(id, _)| *id == project)
            .map(|(_, s)| *s)
    }

    /// The project an item goes to: the one the model gave for it, if the source
    /// belongs to it; else the only project of the source. An item about a project the
    /// source does not belong to (the user removed that assignment) gets none.
    fn project_of(&self, item: &ProposedItem) -> Option<Id> {
        if let Some(prompt_id) = item.project.as_deref() {
            let id = *self.by_prompt_id.get(prompt_id)?;
            return self.standing(id).map(|_| id);
        }
        match self.projects.as_slice() {
            [(only, _)] => Some(*only),
            _ => None,
        }
    }
}

/// Where an item ended up, for the doubts about projects that move it.
#[derive(Debug, Clone, Copy)]
struct Placed {
    item_id: Id,
    /// The project the item would go to if the doubt about it is answered yes.
    pending_project: Option<Id>,
    /// Whether the item has no project now.
    without_project: bool,
}

struct Applier<'a, 'l> {
    library: &'l mut Library,
    input: &'a Input<'a>,
    report: Report,
    /// Questions already asked or answered, by kind: they are not asked again. An item
    /// question counts while it is open, or once answered about this source.
    asked: HashMap<DoubtKind, HashSet<String>>,
    /// The questions of `asked` still open (other sources', the maintenance pass's):
    /// never asked once more while they are.
    open: HashMap<DoubtKind, HashSet<String>>,
    /// Changes the user answered "no" to about this source, whose quote it still says:
    /// they are not made on its own either.
    refused: Vec<Refusal>,
    /// Changes to known items the user did not take in a doubt, about any source: the
    /// same kind of change to that item is asked, not applied on its own.
    declined: Vec<Declined>,
    /// The closings and updates of known items that open doubts propose first (other
    /// sources', the maintenance pass's, this source's), by kind, with the values they
    /// set: one the user declined is not asked again while the same is open
    /// ([`same_item_change`]).
    open_item_changes: HashMap<(DoubtKind, Operation, Id), Vec<Fields>>,
    /// Answered questions that may be the refused change but may not (another owner, a
    /// note the user edited since): asked once more by this run.
    asked_once_more: HashSet<(DoubtKind, String)>,
    /// Open or skipped doubts of earlier runs on the source, by kind and question.
    earlier: HashMap<(DoubtKind, String), Id>,
    /// Those this run asks again: they stay as they are.
    asked_again: HashSet<Id>,
    /// Items of earlier runs on the source, by kind and folded text: (id, project).
    previous: HashMap<(ItemKind, String), (Id, Option<Id>)>,
    /// The same items, in order.
    previous_items: Vec<Previous>,
    /// Items of earlier runs on the source that the user undid, by kind and folded text.
    undone: HashSet<(ItemKind, String)>,
    /// The same items, with what the fold compares of them: a copy of one of them is
    /// not made again either (#235).
    undone_items: Vec<Previous>,
    /// Items of other sources that earlier runs on the source closed or updated, still
    /// in effect: their kind and the folded quotes those runs added.
    acted_on: Vec<(ItemKind, Vec<String>)>,
    people: People,
}

/// The people known, indexed by folded name and alias.
#[derive(Default)]
struct People {
    me: Option<Id>,
    by_name: HashMap<String, Vec<Id>>,
    /// Folded names and aliases of each person, as words.
    words: Vec<(Id, Vec<Vec<String>>)>,
    roles: HashMap<Id, String>,
    /// The folded name of each person.
    names: HashMap<Id, String>,
    /// People with a quote from this source.
    mentioned: HashSet<Id>,
    /// People earlier runs on the source named (with a quote, as the owner of its items,
    /// or by creating them), and those they were merged into.
    mentioned_before: HashSet<Id>,
    /// Of those merged into someone else: by the folded name the source gave them, who
    /// they were merged into. The user's answer to "who is this?" for this source.
    merged_names: HashMap<String, HashSet<Id>>,
    /// People an earlier run on the source created for a name like known people's and
    /// still asks about in a `same_person` doubt: the doubt.
    in_earlier_doubt: HashMap<Id, Id>,
    /// Known people this run names by a name that is theirs alone, by folded name.
    claimed: HashMap<Id, HashSet<String>>,
    /// Known people this run names by a shorter form of their name that is no one's name
    /// and theirs alone to shorten, and that it takes for them ([`People::claim`]).
    claimed_short: HashMap<Id, HashSet<String>>,
    /// Names resolved during this run.
    resolved: HashMap<String, Option<Id>>,
    /// Folded names of the people earlier runs on the source created and the user
    /// removed, or whose creation they undid: not created again, whatever role or alias
    /// this run gives them.
    refused: HashSet<String>,
    /// Folded names this run gives (as a person, or as an action's owner) that are a
    /// shorter form of one of those (`giulia` or `ferri` for `giulia ferri`) that no known
    /// person goes by, in full or as a shorter form of theirs, and that may be the removed
    /// person: not created either (#171). It may be them when its quote overlaps where a
    /// quote of their creation is in the text read now; a quote of the creation no longer
    /// found counts when one quote holds the other; when none is found, or the creation
    /// had none, or the name's quote is in the text more than once, the name cannot be
    /// placed and it may be them. Said elsewhere, the name may be someone else, and goes
    /// as any new name.
    refused_short: HashSet<String>,
    /// Folded names the user said are not a known person, with that person: in a
    /// `same_person` doubt answered otherwise, or by undoing their merge. A name spelled
    /// like theirs is not asked about again ([`Applier::spelled_alike`]).
    not_them: HashSet<(String, Id)>,
    /// Folded names the user said are a known person, in a `same_person` doubt answered
    /// by merging the person of that name into them: the people they were merged into
    /// (merges followed). A name spelled like theirs is them ([`People::said_to_be`]).
    said_to_be: HashMap<String, HashSet<Id>>,
    /// People this run created.
    created: HashSet<Id>,
    /// The projects of the source (assigned, or proposed by this run), read once a name
    /// needs them.
    source_projects: Option<HashSet<Id>>,
}

impl People {
    fn add(&mut self, id: Id, names: &[String]) {
        if let Some(name) = names.first() {
            self.names.insert(id, fold_name(name));
        }
        let mut words = Vec::new();
        for name in names {
            let folded = fold_name(name);
            if folded.is_empty() {
                continue;
            }
            let ids = self.by_name.entry(folded.clone()).or_default();
            if !ids.contains(&id) {
                ids.push(id);
            }
            words.push(folded.split(' ').map(str::to_owned).collect());
        }
        self.words.push((id, words));
    }

    /// People whose name looks like `folded` without being it: one name's words are
    /// all among the other's (`marco` and `marco rossi`).
    fn alike(&self, folded: &str) -> Vec<Id> {
        let words: HashSet<&str> = folded.split(' ').collect();
        let mut alike = Vec::new();
        for (id, names) in &self.words {
            let close = names.iter().any(|name| {
                let theirs: HashSet<&str> = name.iter().map(String::as_str).collect();
                theirs.is_subset(&words) || words.is_subset(&theirs)
            });
            if close && !alike.contains(id) {
                alike.push(*id);
            }
        }
        alike
    }

    /// People `folded` is a shorter form of: all its words are among one of their names'
    /// (`marco` for `marco rossi`, not the other way round).
    fn shorter_form_of(&self, folded: &str) -> Vec<Id> {
        let words: HashSet<&str> = folded.split(' ').collect();
        self.words
            .iter()
            .filter(|(_, names)| {
                names.iter().any(|name| {
                    let theirs: HashSet<&str> = name.iter().map(String::as_str).collect();
                    words.is_subset(&theirs)
                })
            })
            .map(|(id, _)| *id)
            .collect()
    }

    /// Records the shorter forms of the names of removed people ([`Self::refused_short`])
    /// among the people this run names, each with where it says them, before any of them
    /// is resolved or made, so the answer does not depend on their order. `removed` holds
    /// each refused name with the quotes its creation added.
    fn refuse_short_forms<'n>(
        &mut self,
        removed: &[(String, Vec<String>)],
        named: impl IntoIterator<Item = (&'n str, &'n Evidence)>,
        text: &SourceText,
    ) {
        for (name, said) in named {
            let folded = fold_name(name);
            if folded.is_empty()
                || self.refused.contains(&folded)
                || self.by_name.contains_key(&folded)
                || !self.shorter_form_of(&folded).is_empty()
            {
                continue;
            }
            let words: HashSet<&str> = folded.split(' ').collect();
            let quote = fold_name(&said.quote);
            let same_place = removed.iter().any(|(name, quotes)| {
                if !words.is_subset(&fold_name(name).split(' ').collect()) {
                    return false;
                }
                let found: Vec<_> = quotes
                    .iter()
                    .map(|q| (q, evidence::find(text, q)))
                    .collect();
                // None of the quotes of the creation is in the text read now (transcribed
                // again, edited away), or it had none; or the name's own quote is found
                // more than once (a bare "Giulia"), so where it is said is not known: the
                // name cannot be placed against the removed person, and may be them.
                if found.iter().all(|(_, at)| at.is_none())
                    || evidence::found_more_than_once(text, &said.quote)
                {
                    return true;
                }
                found.iter().any(|(q, at)| match at {
                    Some(at) => at.span.start < said.span.end && said.span.start < at.span.end,
                    None => {
                        let q = fold_name(q);
                        holds(&q, &quote) || holds(&quote, &q)
                    }
                })
            });
            if same_place {
                self.refused_short.insert(folded);
            }
        }
    }

    /// Who the user said a name of this source is: the one person that the person an
    /// earlier run gave this name to was merged into. It wins over every guess.
    fn merged_answer(&self, folded: &str) -> Option<Id> {
        let ids = self.merged_names.get(folded)?;
        let mut active = ids.iter().filter(|id| self.names.contains_key(id));
        match (active.next(), active.next()) {
            (Some(id), None) => Some(*id),
            _ => None,
        }
    }

    /// Whether this run names the person by another name than `folded`: as someone else,
    /// then, not as them. Only the names that are theirs alone count ([`Self::claimed`],
    /// [`Self::claimed_short`]), never the names resolved so far in the run, so the
    /// answer does not depend on the order of the names (#171).
    fn named_otherwise(&self, id: Id, folded: &str) -> bool {
        let other = |claims: &HashMap<Id, HashSet<String>>| {
            claims
                .get(&id)
                .is_some_and(|names| names.iter().any(|name| name != folded))
        };
        other(&self.claimed)
            || (other(&self.claimed_short)
                && !self
                    .claimed_short
                    .get(&id)
                    .is_some_and(|names| names.contains(folded)))
    }

    /// Records the names this run gives that are one known person's alone: a name or
    /// alias only they have ([`Self::claimed`]), then a name nobody has that is a shorter
    /// form of theirs only and that a second read of the source takes for them
    /// ([`Self::claimed_short`]: "rossi" for "marco rossi", once the source named him).
    fn claim<'n>(&mut self, names: impl IntoIterator<Item = &'n str>) {
        let names: HashSet<String> = names.into_iter().map(fold_name).collect();
        for folded in &names {
            if let Some([id]) = self.by_name.get(folded).map(Vec::as_slice) {
                self.claimed.entry(*id).or_default().insert(folded.clone());
            }
        }
        let mut short: HashMap<Id, HashSet<String>> = HashMap::new();
        for folded in &names {
            if folded.is_empty() || self.by_name.contains_key(folded) {
                continue;
            }
            if let [id] = self.shorter_form_of(folded).as_slice()
                && self.known_for(folded, &[*id], false) == Some(*id)
            {
                short.entry(*id).or_default().insert(folded.clone());
            }
        }
        self.claimed_short = short;
    }

    /// The one known person the user said a name is, in a doubt of any source, when it
    /// is spelled like a name of theirs ([`Self::said_to_be`]): "Marko Bellini", once
    /// merged into Marco Bellini, is him, and is not asked about again. A name that is
    /// one inside the other ("Marco" for Marco Rossi) is not: in another source it may be
    /// someone else.
    fn said_to_be(&self, folded: &str) -> Option<Id> {
        let read: Vec<String> = folded.split(' ').map(str::to_owned).collect();
        let mut them = self.said_to_be.get(folded)?.iter().filter(|id| {
            self.words.iter().any(|(person, names)| {
                person == *id
                    && names
                        .iter()
                        .any(|name| names::spelled_alike(&read, name).is_some())
            })
        });
        match (them.next(), them.next()) {
            (Some(id), None) => Some(*id),
            _ => None,
        }
    }

    /// On a second read of a source, of the known people a name `folded` may be
    /// (`candidates`, who go by it when `exact`), the one it already stood for: the only
    /// one an earlier run on the source mentioned (the one called so, if several), or,
    /// for a name several people go by, the one an earlier run on the source created and
    /// still asks about. Without it, every read of a source would make that name a new
    /// person again. Nobody this run names otherwise is chosen, and on a first read
    /// nobody is: when unsure, the name is a new person and a doubt, as on a first read.
    fn known_for(&self, folded: &str, candidates: &[Id], exact: bool) -> Option<Id> {
        let only = |ids: Vec<Id>| match ids.as_slice() {
            [id] => Some(*id),
            _ => None,
        };
        let candidates: Vec<Id> = candidates
            .iter()
            .copied()
            .filter(|id| !self.named_otherwise(*id, folded))
            .collect();
        let mentioned: Vec<Id> = candidates
            .iter()
            .copied()
            .filter(|id| self.mentioned_before.contains(id))
            .collect();
        let called_so: Vec<Id> = mentioned
            .iter()
            .copied()
            .filter(|id| self.names.get(id).map(String::as_str) == Some(folded))
            .collect();
        only(mentioned).or_else(|| only(called_so)).or_else(|| {
            exact
                .then(|| {
                    only(
                        candidates
                            .iter()
                            .copied()
                            .filter(|id| self.in_earlier_doubt.contains_key(id))
                            .collect(),
                    )
                })
                .flatten()
        })
    }
}

fn fields(pairs: impl IntoIterator<Item = (&'static str, Value)>) -> Fields {
    pairs
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect()
}

/// A change as a doubt proposes it: applied by the user when chosen. The maintenance
/// pass proposes its changes the same way.
pub(super) fn proposed(change: &NewChange, depends_on: Option<usize>) -> ProposedChange {
    let mut after = change.after.clone();
    if after.get("closed_by").is_some() {
        after.insert("closed_by".into(), Actor::User.as_str().into());
    }
    ProposedChange {
        operation: change.operation,
        target_kind: change.target_kind,
        target_id: change.target_id,
        after,
        evidence: change.evidence.clone(),
        depends_on,
        depends_on_id: if depends_on.is_none() {
            change.depends_on_id
        } else {
            None
        },
    }
}

/// `after` of an update of the item `target` without a text that is the item's own once
/// folded, which changes nothing: updates asked before #171 always set the text, so the
/// same question asked then and now compares equal. `known` gives the items' texts.
fn without_own_text<'f>(
    after: &'f Fields,
    target: Option<Id>,
    known: &[KnownItem],
) -> std::borrow::Cow<'f, Fields> {
    let own = target.and_then(|id| known.iter().find(|k| k.id == id));
    match (own, after.get("text").and_then(Value::as_str)) {
        (Some(own), Some(text)) if fold_name(text) == fold_name(&own.text) => {
            let mut after = after.clone();
            after.remove("text");
            std::borrow::Cow::Owned(after)
        }
        _ => std::borrow::Cow::Borrowed(after),
    }
}

/// What a doubt asks, to tell whether the same question was asked before: the first
/// change of the proposed option, without the ids that differ from one run to the next
/// (and, for an update of an item, without a text that is its own, [`without_own_text`]).
fn subject(question: &DoubtQuestion, known: &[KnownItem]) -> Option<String> {
    let option = question
        .options
        .iter()
        .find(|option| option.key == question.proposal)?;
    let first = option.changes.first()?;
    let text = |key: &str| {
        first
            .after
            .get(key)
            .and_then(Value::as_str)
            .map(fold_name)
            .unwrap_or_default()
    };
    Some(match (first.operation, first.target_kind) {
        (Operation::Create, TargetKind::Item) => {
            format!("create item {} {}", text("kind"), text("text"))
        }
        (Operation::Create, kind) => format!("create {} {}", kind.as_str(), text("name")),
        (Operation::Assign, _) => format!("assign {} {}", text("source_id"), text("project_id")),
        (operation, kind) => {
            let after = if (operation, kind) == (Operation::Update, TargetKind::Item) {
                without_own_text(&first.after, first.target_id, known)
            } else {
                std::borrow::Cow::Borrowed(&first.after)
            };
            format!(
                "{} {} {} {}",
                operation.as_str(),
                kind.as_str(),
                first.target_id.map(|id| id.to_string()).unwrap_or_default(),
                Value::Object(after.into_owned())
            )
        }
    })
}

/// The person a run of the curator created and asks about in a `same_person` doubt.
fn person_in_doubt(doubt: &Doubt) -> Option<Id> {
    if doubt.kind != DoubtKind::SamePerson || doubt.curation_id.is_none() {
        return None;
    }
    let option = doubt
        .question
        .options
        .iter()
        .find(|option| option.key == doubt.question.proposal)?;
    let first = option.changes.first()?;
    (first.operation == Operation::Merge && first.target_kind == TargetKind::Person)
        .then_some(first.target_id)
        .flatten()
}

/// Folded names with a person they are not ([`People::not_them`]).
type NotThem = HashSet<(String, Id)>;
/// Folded names with the people they are ([`People::said_to_be`]).
type SaidToBe = HashMap<String, HashSet<Id>>;

/// What the user answered about names in `same_person` doubts: the names they said are
/// not a known person ([`People::not_them`]: each pair of a doubt answered with another
/// option than merging them, and each merge of people the user undid, both ways, by every
/// name and alias of the person), and the names they said are one
/// ([`People::said_to_be`]: the name of each person merged by the option chosen, with
/// the live person they were merged into).
fn answered_names(library: &Library) -> Result<(NotThem, SaidToBe)> {
    let merge = |change: &ProposedChange| {
        let into = change
            .after
            .get("merged_into_id")
            .and_then(Value::as_str)
            .and_then(|id| Id::parse_str(id).ok());
        match (change.operation, change.target_id, into) {
            (Operation::Merge, Some(from), Some(into)) => Some((from, into)),
            _ => None,
        }
    };
    let mut refused: Vec<(Id, Id)> = Vec::new();
    let mut said_to_be: HashMap<String, HashSet<Id>> = HashMap::new();
    for doubt in library.answered_doubts(DoubtKind::SamePerson)? {
        let chosen = doubt.answer.as_ref().map(|a| a.option.as_str());
        for option in &doubt.question.options {
            let merges = option.changes.iter().filter_map(merge);
            if Some(option.key.as_str()) != chosen {
                refused.extend(merges);
                continue;
            }
            for (from, _) in merges {
                let person = library.person(from)?;
                if person.merged_into_id.is_some() {
                    said_to_be
                        .entry(fold_name(&person.name))
                        .or_default()
                        .insert(library.person_root(from)?);
                }
            }
        }
    }
    refused.extend(library.merges_undone_by_user(TargetKind::Person)?);
    let mut not_them = HashSet::new();
    for (a, b) in refused {
        for (named, other) in [(a, b), (b, a)] {
            let Ok(person) = library.person(named) else {
                continue;
            };
            for name in std::iter::once(&person.name).chain(&person.aliases) {
                not_them.insert((fold_name(name), other));
            }
        }
    }
    Ok((not_them, said_to_be))
}

/// The owner of an item that the source named (its runs, or the answers to their doubts)
/// or that the user set by hand, as it stands last: not one that a run on another source
/// handed the item over to.
fn owner_named_by(library: &Library, item: Id, source: Id) -> Result<Option<Id>> {
    let history = library.history(TargetKind::Item, item)?;
    let owner = history
        .iter()
        .rev()
        .filter(|c| c.state == ChangeState::Applied && c.undoes_id.is_none())
        .filter(|c| {
            c.source_id == Some(source)
                || (c.source_id.is_none() && c.curation_id.is_none() && c.doubt_id.is_none())
        })
        .find_map(|c| c.after.get("owner_id"));
    Ok(owner
        .and_then(Value::as_str)
        .and_then(|id| Id::parse_str(id).ok()))
}

/// What the user's earlier answers about the source say of a change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Verdict {
    /// Nothing: the change goes as usual.
    Free,
    /// It may be what the user refused: asked, never applied on its own.
    Ask,
    /// It is what the user refused: left out.
    Refused,
}

/// A change the user answered "no" to in a doubt about the source.
struct Refusal {
    kind: DoubtKind,
    /// What the doubt asked ([`subject`]).
    subject: String,
    operation: Operation,
    /// The record changed; for a new item, none.
    target_id: Option<Id>,
    /// For a new item: its kind, text and owner.
    item_kind: Option<String>,
    text: String,
    owner: Option<String>,
    /// The folded quotes the doubt showed.
    quotes: Vec<String>,
    /// Where those quotes fall in the text read now ([`Evidence::span`]), for those it
    /// still says.
    spans: Vec<Range<usize>>,
    /// Whether the version read now still says one of those quotes (or there are none).
    said: bool,
    /// Whether the user edited the note since and took those quotes out: what it says
    /// now is theirs, so the refusal only asks, once.
    edited: bool,
    /// Whether the user refused again, in a later doubt about the source, a close change
    /// ([`Refusal::answered_again_by`]): that answer is the one to go by, so this one no
    /// longer asks about a change only because its own quote is gone (#171).
    retired: bool,
}

impl Refusal {
    /// The refusal a doubt records, if it is a yes-or-no question answered with something
    /// other than the proposal. A `same_person` or `new_project` answer is a choice, not
    /// a refusal.
    fn of(
        doubt: &Doubt,
        subject: &str,
        text: &SourceText,
        known: &[KnownItem],
        project_root: impl Fn(Id) -> Id,
    ) -> Option<Self> {
        if !matches!(
            doubt.kind,
            DoubtKind::Item
                | DoubtKind::Assignment
                | DoubtKind::CloseAction
                | DoubtKind::ReplaceDecision
        ) || doubt.answer.as_ref()?.option == doubt.question.proposal
        {
            return None;
        }
        let first = doubt
            .question
            .options
            .iter()
            .find(|option| option.key == doubt.question.proposal)?
            .changes
            .first()?;
        // "Another project…" that keeps the proposed one besides others (#148) agrees with
        // the proposal: no refusal of it.
        if let (Some(other), Some(project)) = (
            doubt
                .answer
                .as_ref()
                .and_then(|answer| answer.other.as_ref()),
            first
                .after
                .get("project_id")
                .and_then(Value::as_str)
                .and_then(|id| Id::parse_str(id).ok()),
        ) && other
            .ids
            .iter()
            .any(|&id| project_root(id) == project_root(project))
        {
            return None;
        }
        let creates = first.operation == Operation::Create;
        // For an update of an item, without a text that is its own, as in [`subject`].
        let after = if (first.operation, first.target_kind) == (Operation::Update, TargetKind::Item)
        {
            without_own_text(&first.after, first.target_id, known)
        } else {
            std::borrow::Cow::Borrowed(&first.after)
        };
        let field = |key: &str| after.get(key).and_then(Value::as_str);
        let spans: Vec<Range<usize>> = doubt
            .evidence
            .iter()
            .filter_map(|e| evidence::find(text, &e.quote))
            .map(|found| found.span)
            .collect();
        let said = doubt.evidence.is_empty() || !spans.is_empty();
        Some(Self {
            kind: doubt.kind,
            subject: subject.to_owned(),
            operation: first.operation,
            target_id: if creates { None } else { first.target_id },
            item_kind: if creates {
                field("kind").map(str::to_owned)
            } else {
                None
            },
            text: field("text").unwrap_or_default().to_owned(),
            owner: field("owner_id").map(str::to_owned),
            quotes: doubt
                .evidence
                .iter()
                .map(|e| fold_name(&e.quote))
                .filter(|q| !q.is_empty())
                .collect(),
            spans,
            said,
            edited: !said && text.source_type == SourceType::Note,
            retired: false,
        })
    }

    /// Whether `later`, a refusal of a later doubt about the source, refuses a change
    /// close to this one: of the same kind and operation, to the same record (for a new
    /// item, of the same kind and with the same owner), with a close text when they have
    /// one. The user answered it after this one asked, so its quote, not this one's, says
    /// where the refused change is said: only while the text read now still has it.
    fn answered_again_by(&self, later: &Refusal) -> bool {
        later.said
            && !later.spans.is_empty()
            && self.kind == later.kind
            && self.operation == later.operation
            && self.target_id == later.target_id
            && self.item_kind == later.item_kind
            && (self.item_kind.is_none() || self.owner == later.owner)
            && ((self.text.is_empty() && later.text.is_empty())
                || shared_words(&self.text, &later.text) >= REWORDED)
    }

    /// What it says of `change` (whose question is `subject`, said at `said_now`). The
    /// same question is refused (for a new item, with the same owner; with another, it is
    /// asked). The same quote said again in other words is refused too for the same
    /// record, and for a new item with a close text and the same owner; with another
    /// owner, it is asked. A quote that only overlaps the refused one, or a new item in
    /// words that share little with the refused one quoted at its place, may be it or news
    /// said there: it is asked. When the source no longer has the refused quote word for
    /// word (a meeting transcribed again), a change to the same record or a new item with
    /// a close text may still be the refused one: it is asked, until the user refuses a
    /// close change again (`retired`). After the user's own edit of a note, what would be
    /// refused is asked instead.
    fn verdict(
        &self,
        kind: DoubtKind,
        change: &NewChange,
        subject: Option<&str>,
        said_now: Option<&Evidence>,
    ) -> Verdict {
        if self.kind != kind || self.operation != change.operation {
            return Verdict::Free;
        }
        let field = |key: &str| change.after.get(key).and_then(Value::as_str);
        let same_owner = self.item_kind.is_none() || field("owner_id") == self.owner.as_deref();
        // Where the refused quote and this one fall in the text read now (#171). The same
        // quote: one holds the other, or, for a new item, they overlap by at least half of
        // the shorter one. Any overlap at all may be the same: asked.
        let holds_quote = said_now.is_some_and(|now| {
            let quote = fold_name(&now.quote);
            self.quotes.iter().any(|q| holds(q, &quote))
        });
        let overlaps = |share: f64| {
            said_now.is_some_and(|now| {
                self.spans.iter().any(|span| {
                    let shared = span
                        .end
                        .min(now.span.end)
                        .saturating_sub(span.start.max(now.span.start));
                    let shorter = span.len().min(now.span.len());
                    shared > 0 && shared as f64 >= share * shorter as f64
                })
            })
        };
        let same_quote = holds_quote || (self.item_kind.is_some() && overlaps(0.5));
        let near_quote = holds_quote || overlaps(0.0);
        // Its quote is gone, so a close change may be the refused one: asked, unless the
        // user has answered a close one since.
        let unsaid = !self.said && !self.retired;
        let verdict = if subject == Some(self.subject.as_str()) {
            if same_owner {
                Verdict::Refused
            } else {
                Verdict::Ask
            }
        } else {
            match &self.item_kind {
                Some(item_kind) => {
                    if field("kind") != Some(item_kind.as_str()) {
                        Verdict::Free
                    } else if shared_words(&self.text, field("text").unwrap_or_default()) < REWORDED
                    {
                        // Other words from where the refused change is said: maybe it,
                        // maybe another item said there too.
                        if near_quote {
                            Verdict::Ask
                        } else {
                            Verdict::Free
                        }
                    } else if same_quote && same_owner {
                        Verdict::Refused
                    } else if near_quote || unsaid {
                        Verdict::Ask
                    } else {
                        Verdict::Free
                    }
                }
                None if self.target_id.is_none() || self.target_id != change.target_id => {
                    Verdict::Free
                }
                None if same_quote => Verdict::Refused,
                None if near_quote || unsaid => Verdict::Ask,
                None => Verdict::Free,
            }
        };
        if self.edited {
            verdict.min(Verdict::Ask)
        } else {
            verdict
        }
    }
}

/// A change to a known item that the user did not take in a doubt, from any source or
/// from the maintenance pass: closing it ("no", "still open", or another state) or
/// updating it (its text, owner or deadline, or marking a decision replaced). The "no"
/// writes nothing on the item, so neither the field guard nor a source's [`Refusal`]
/// sees it. A change of the same doubt kind and operation to that item may be what the
/// user said no to, or news from a later source: it is asked, never applied on its own
/// (#178). This holds for items the curator made on its own too.
///
/// A "no" to an update of an item (an action's text, owner or deadline, a decision's new
/// wording) says that what it would have changed is not so (the new text is a separate
/// item): a later update that changes none of those fields (a deadline, in the action's
/// own words) is free again; one that changes any of them is asked (#171). Closings and
/// replacements are declined whole.
struct Declined {
    kind: DoubtKind,
    operation: Operation,
    item: Id,
    /// For an update of an action: the fields the declined proposal would change on the
    /// item as it is now, and the item, to tell which fields a later update changes.
    /// `None` for a closing or a replacement, or an item no longer there.
    fields: Option<(HashSet<String>, Item)>,
}

/// The fields of `after` that would change `item`, the text compared once folded (case,
/// punctuation and spacing aside). A field this does not know counts as changed.
fn changed_fields(item: &Item, after: &Fields) -> HashSet<String> {
    let id = |id: Option<Id>| id.map_or(Value::Null, |id| Value::from(id.to_string()));
    let date = |date: &Option<String>| date.as_deref().map_or(Value::Null, Value::from);
    after
        .iter()
        .filter(|(key, value)| {
            let now = match key.as_str() {
                "text" => {
                    return value.as_str().map(fold_name) != Some(fold_name(&item.text));
                }
                "owner_id" => id(item.owner_id),
                "project_id" => id(item.project_id),
                "replaced_by_id" => id(item.replaced_by_id),
                "due_on" => date(&item.due_on),
                "decided_on" => date(&item.decided_on),
                "state" => Value::from(item.state.as_str()),
                _ => return true,
            };
            **value != now
        })
        .map(|(key, _)| key.clone())
        .collect()
}

impl Declined {
    /// What an answered doubt declined, if it proposed closing or updating an item and
    /// the user chose another option.
    fn of(library: &Library, doubt: &Doubt) -> Result<Option<Self>> {
        let Some(answer) = &doubt.answer else {
            return Ok(None);
        };
        if answer.option == doubt.question.proposal {
            return Ok(None);
        }
        let Some((operation, item, after)) = item_change(&doubt.question) else {
            return Ok(None);
        };
        let fields = if doubt.kind == DoubtKind::Item && operation == Operation::Update {
            match library.item(item) {
                Ok(now) => Some((changed_fields(&now.item, after), now.item)),
                Err(StorageError::NotFound { .. }) => None,
                Err(err) => return Err(err),
            }
        } else {
            None
        };
        Ok(Some(Self {
            kind: doubt.kind,
            operation,
            item,
            fields,
        }))
    }

    /// Whether a doubt of `kind` proposing `operation` on `item`, setting `after`, may be
    /// what the user declined: the same change to the item, and for an update of an
    /// item one that changes a field the declined proposal would have changed.
    fn covers(
        &self,
        kind: DoubtKind,
        operation: Operation,
        item: Option<Id>,
        after: &Fields,
    ) -> bool {
        self.kind == kind
            && self.operation == operation
            && item == Some(self.item)
            && self.fields.as_ref().is_none_or(|(fields, now)| {
                changed_fields(now, after)
                    .iter()
                    .any(|field| fields.contains(field))
            })
    }

    fn verdict(&self, kind: DoubtKind, change: &NewChange) -> Verdict {
        if self.covers(kind, change.operation, change.target_id, &change.after) {
            Verdict::Ask
        } else {
            Verdict::Free
        }
    }
}

/// The closing or update of a known item a question proposes first, if it does, with
/// the values it sets.
fn item_change(question: &DoubtQuestion) -> Option<(Operation, Id, &Fields)> {
    let first = question
        .options
        .iter()
        .find(|option| option.key == question.proposal)?
        .changes
        .first()?;
    let changes_item = first.target_kind == TargetKind::Item
        && matches!(first.operation, Operation::Close | Operation::Update);
    changes_item.then_some((first.operation, first.target_id?, &first.after))
}

/// Whether two doubts of `kind` propose the same `operation` on one item, setting `a` and
/// `b` (#178). Closing it is one question, whatever the state. Marking a decision
/// replaced is one too, whichever decision replaces it: the newer decision is made
/// anyway, only its link waits. An update of an action is the same only if it sets the
/// same fields to the same values, its text once folded (case, punctuation and spaces
/// aside): a new owner, deadline or wording is news, and is asked. A text that is the
/// item's own is left out of both ([`without_own_text`]).
fn same_item_change(
    kind: DoubtKind,
    operation: Operation,
    item: Id,
    a: &Fields,
    b: &Fields,
    known: &[KnownItem],
) -> bool {
    if operation == Operation::Close || kind == DoubtKind::ReplaceDecision {
        return true;
    }
    let a = without_own_text(a, Some(item), known);
    let b = without_own_text(b, Some(item), known);
    a.len() == b.len()
        && a.iter().all(|(key, value)| {
            b.get(key).is_some_and(|other| match (value, other) {
                (Value::String(x), Value::String(y)) if key == "text" => {
                    fold_name(x) == fold_name(y)
                }
                _ => value == other,
            })
        })
}

impl<'a, 'l> Applier<'a, 'l> {
    fn new(library: &'l mut Library, input: &'a Input<'a>) -> Result<Self> {
        let mut asked: HashMap<DoubtKind, HashSet<String>> = HashMap::new();
        // The doubts of earlier runs on the source: asked again, they stay; the others
        // no longer apply ([`Self::settle_earlier_doubts`]).
        let mut earlier = HashMap::new();
        // People an earlier run on the source created for a name like known people's,
        // still asked about: a later read of the source that says the name finds them
        // ([`People::known_for`]).
        let mut in_earlier_doubt = HashMap::new();
        for doubt in library.pending_source_doubts(input.source_id)? {
            if doubt.curation_id != Some(input.curation_id)
                && let Some(subject) = subject(&doubt.question, input.known)
            {
                let kept = *earlier.entry((doubt.kind, subject)).or_insert(doubt.id);
                if let Some(person) = person_in_doubt(&doubt) {
                    in_earlier_doubt.entry(person).or_insert(kept);
                }
            }
        }
        let earlier_ids: HashSet<Id> = earlier.values().copied().collect();
        let mut open: HashMap<DoubtKind, HashSet<String>> = HashMap::new();
        let mut open_item_changes: HashMap<_, Vec<Fields>> = HashMap::new();
        for doubt in library.open_doubts()? {
            // Every source that proposes a new project keeps its own doubt, so that
            // accepting the project assigns all of them; the queue lists one.
            if doubt.curation_id != Some(input.curation_id)
                && !earlier_ids.contains(&doubt.id)
                && doubt.kind != DoubtKind::NewProject
                && let Some(subject) = subject(&doubt.question, input.known)
            {
                if let Some((operation, item, after)) = item_change(&doubt.question) {
                    open_item_changes
                        .entry((doubt.kind, operation, item))
                        .or_default()
                        .push(after.clone());
                }
                asked.entry(doubt.kind).or_default().insert(subject.clone());
                open.entry(doubt.kind).or_default().insert(subject);
            }
        }
        // An item answered about another source is asked again: the same action can come
        // back every week. About this source, it is answered (below). Each kind is read
        // once, for that and for what the user declined.
        let mut declined = Vec::new();
        for kind in [
            DoubtKind::NewProject,
            DoubtKind::Assignment,
            DoubtKind::SamePerson,
            DoubtKind::CloseAction,
            DoubtKind::ReplaceDecision,
            DoubtKind::SameProject,
            DoubtKind::Item,
        ] {
            for doubt in library.answered_doubts(kind)? {
                declined.extend(Declined::of(library, &doubt)?);
                if kind != DoubtKind::Item
                    && let Some(subject) = subject(&doubt.question, input.known)
                {
                    asked.entry(kind).or_default().insert(subject);
                }
            }
        }
        let mut refused = Vec::new();
        for doubt in library.answered_source_doubts(input.source_id)? {
            let Some(subject) = subject(&doubt.question, input.known) else {
                continue;
            };
            refused.extend(Refusal::of(
                &doubt,
                &subject,
                input.text,
                input.known,
                |id| library.project_root(id).unwrap_or(id),
            ));
            asked.entry(doubt.kind).or_default().insert(subject);
        }
        // Oldest first: a refusal the user gave again, in other words, in a later doubt is
        // retired ([`Refusal::answered_again_by`]).
        for at in 0..refused.len() {
            let (earlier, later) = refused.split_at_mut(at + 1);
            let refusal = &mut earlier[at];
            refusal.retired = later.iter().any(|l| refusal.answered_again_by(l));
        }

        let mut previous = HashMap::new();
        let mut previous_items = Vec::new();
        let mut owners = Vec::new();
        for item in library.items_from_source(input.source_id)? {
            owners.extend(owner_named_by(library, item.id, input.source_id)?);
            for key in item_keys(library, &item)? {
                previous.entry(key).or_insert((item.id, item.project_id));
            }
            let evidence = library.item(item.id)?.evidence;
            let copies = copy_quotes(library, item.id, &evidence)?;
            let quotes = opened(evidence);
            let facts = previous_facts(library, &item, &quotes, input.text)?;
            previous_items.push(Previous {
                id: item.id,
                kind: item.kind,
                text: item.text,
                project: item.project_id,
                quotes,
                copies,
                facts,
            });
        }
        let mut undone = HashSet::new();
        let mut undone_items = Vec::new();
        for item in library.undone_items_from_source(input.source_id)? {
            undone.extend(item_keys(library, &item)?);
            // Undone, its quotes are no longer shown: those its creation added.
            let (quotes, copies) = undone_quotes(library, &item)?;
            let facts = previous_facts(library, &item, &quotes, input.text)?;
            undone_items.push(Previous {
                id: item.id,
                kind: item.kind,
                text: item.text,
                project: item.project_id,
                quotes,
                copies,
                facts,
            });
        }
        let mut acted_on = Vec::new();
        for (change, quotes) in
            library.changes_to_other_items(input.source_id, Some(input.curation_id))?
        {
            let kind = library.item(change.target_id)?.item.kind;
            let quotes = quotes.iter().map(|q| fold_name(&q.quote)).collect();
            acted_on.push((kind, quotes));
        }

        let mentioned: HashSet<Id> = library
            .source_people(input.source_id)?
            .into_iter()
            .collect();
        // Who earlier runs on the source named: quoted, owning its items (as the source or
        // the user set them, not as another source handed them over) or created by them
        // (a name said only as an owner has no quote), and who they were merged into.
        let mut mentioned_before = HashSet::new();
        let mut merged_names: HashMap<String, HashSet<Id>> = HashMap::new();
        let named_before: HashSet<Id> = mentioned
            .iter()
            .copied()
            .chain(owners)
            .chain(library.people_created_by_source(input.source_id)?)
            .collect();
        for id in named_before {
            mentioned_before.insert(id);
            let person = library.person(id)?;
            let mut into = person.merged_into_id;
            let mut last = id;
            let mut seen = HashSet::from([id]);
            while let Some(next) = into
                && seen.insert(next)
            {
                mentioned_before.insert(next);
                last = next;
                into = library.person(next)?.merged_into_id;
            }
            if last != id {
                merged_names
                    .entry(fold_name(&person.name))
                    .or_default()
                    .insert(last);
            }
        }
        let removed_people = library.people_refused_by_user(input.source_id)?;
        let refused_people = removed_people
            .iter()
            .map(|(name, _)| fold_name(name))
            .collect();
        let (not_them, said_to_be) = answered_names(library)?;
        let mut people = People {
            mentioned,
            mentioned_before,
            merged_names,
            in_earlier_doubt,
            refused: refused_people,
            not_them,
            said_to_be,
            ..People::default()
        };
        for person in library.people()? {
            if person.is_me {
                people.me = Some(person.id);
            }
            let mut names = vec![person.name.clone()];
            names.extend(person.aliases.iter().cloned());
            people.add(person.id, &names);
            people.roles.insert(person.id, person.role.clone());
        }
        // The names this run gives that are one known person's alone.
        let named = input
            .curation
            .people
            .iter()
            .map(|person| person.name.as_str())
            .chain(
                input
                    .curation
                    .candidates
                    .iter()
                    .filter_map(|item| match &item.owner {
                        Some(Owner::Named(name)) => Some(name.as_str()),
                        _ => None,
                    }),
            );
        people.claim(named);
        // Each name with where it is said: a person by their quote, an owner by the quote
        // of their action.
        people.refuse_short_forms(
            &removed_people,
            input
                .curation
                .people
                .iter()
                .map(|person| (person.name.as_str(), &person.evidence))
                .chain(
                    input
                        .curation
                        .candidates
                        .iter()
                        .filter_map(|item| match &item.owner {
                            Some(Owner::Named(name)) => Some((name.as_str(), &item.evidence)),
                            _ => None,
                        }),
                ),
            input.text,
        );

        Ok(Self {
            library,
            input,
            report: Report::default(),
            asked,
            open,
            refused,
            declined,
            open_item_changes,
            asked_once_more: HashSet::new(),
            earlier,
            asked_again: HashSet::new(),
            previous,
            previous_items,
            undone,
            undone_items,
            acted_on,
            people,
        })
    }

    fn evidence(&self, evidence: &Evidence, role: EvidenceRole) -> NewEvidence {
        evidence.new_evidence(role, self.input.version_id)
    }

    fn by_this_run(&self, change: NewChange, confidence: f64) -> NewChange {
        change.from_curation(self.input.curation_id, confidence)
    }

    fn on_its_own(&self, kind: ReviewKind, confidence: f64) -> bool {
        applies_on_its_own(self.input.model, kind, confidence)
    }

    /// Applies a change by the curator; `None` when it was skipped.
    fn apply(&mut self, change: NewChange) -> Result<Option<Id>> {
        Ok(match self.library.apply_change(change)? {
            ChangeOutcome::Applied(change) => {
                self.report.applied += 1;
                Some(change.id)
            }
            ChangeOutcome::Skipped(SkipReason::NoChange) => None,
            ChangeOutcome::Skipped(_) => {
                self.report.refused += 1;
                None
            }
        })
    }

    /// Whether a change can be proposed in a doubt: the user did not refuse it, and it
    /// would change something.
    fn worth_asking(&mut self, change: &NewChange) -> Result<bool> {
        Ok(match self.library.preview_change(change.clone())? {
            ChangeOutcome::Applied(_) => true,
            ChangeOutcome::Skipped(SkipReason::NoChange) => false,
            ChangeOutcome::Skipped(_) => {
                self.report.refused += 1;
                false
            }
        })
    }

    /// What the user's "no" answers about this source say of this change ([`Verdict`]):
    /// a refused change is neither applied on its own nor asked again (counted as
    /// refused); one that may be refused is asked, never applied on its own. `said` is
    /// where the source says it now; none for an assignment.
    fn verdict(&mut self, kind: DoubtKind, change: &NewChange, said: Option<&Evidence>) -> Verdict {
        let question = DoubtQuestion {
            proposal: "yes".into(),
            confidence: None,
            options: Self::yes_no(vec![proposed(change, None)]),
        };
        let subject = subject(&question, self.input.known);
        let verdict = self
            .refused
            .iter()
            .map(|refusal| refusal.verdict(kind, change, subject.as_deref(), said))
            .chain(self.declined.iter().map(|d| d.verdict(kind, change)))
            .max()
            .unwrap_or(Verdict::Free);
        if verdict == Verdict::Refused {
            self.report.refused += 1;
        }
        // The same question as an answered one, which this may not be: asked once more.
        // Not while the same question is still open: that doubt asks it.
        if verdict == Verdict::Ask
            && let Some(subject) = subject
            && !self
                .open
                .get(&kind)
                .is_some_and(|open| open.contains(&subject))
            && self.asked_once_more.insert((kind, subject.clone()))
            && let Some(asked) = self.asked.get_mut(&kind)
        {
            asked.remove(&subject);
        }
        verdict
    }

    /// Stores a doubt, unless the same question is open or was answered.
    fn ask(
        &mut self,
        kind: DoubtKind,
        confidence: f64,
        options: Vec<DoubtOption>,
        evidence: Vec<NewEvidence>,
    ) -> Result<()> {
        let Some(proposal) = options.first().map(|o| o.key.clone()) else {
            return Ok(());
        };
        let question = DoubtQuestion {
            proposal,
            confidence: Some(confidence),
            options,
        };
        if let Some(subject) = subject(&question, self.input.known) {
            // An earlier run on the source asked the same: its doubt stays as it is, and
            // is open for what follows.
            if let Some(&earlier) = self.earlier.get(&(kind, subject.clone())) {
                self.asked_again.insert(earlier);
                self.note_open_item_change(kind, &question);
                return Ok(());
            }
            if !self.asked.entry(kind).or_default().insert(subject) {
                return Ok(());
            }
        }
        // A change to an item the user declined, which an open doubt already proposes:
        // one doubt at a time about it (#178), counted.
        if let Some((operation, item, after)) = item_change(&question) {
            let declined = self
                .declined
                .iter()
                .any(|d| d.covers(kind, operation, Some(item), after));
            let open = self
                .open_item_changes
                .get(&(kind, operation, item))
                .is_some_and(|open| {
                    open.iter().any(|other| {
                        same_item_change(kind, operation, item, after, other, self.input.known)
                    })
                });
            if declined && open {
                self.report.already_open += 1;
                return Ok(());
            }
        }
        self.note_open_item_change(kind, &question);
        self.library.add_doubt(NewDoubt {
            kind,
            curation_id: Some(self.input.curation_id),
            question,
            evidence,
        })?;
        self.report.doubts += 1;
        Ok(())
    }

    /// Records that a doubt asking `question` is open, if it changes a known item.
    fn note_open_item_change(&mut self, kind: DoubtKind, question: &DoubtQuestion) {
        if let Some((operation, item, after)) = item_change(question) {
            self.open_item_changes
                .entry((kind, operation, item))
                .or_default()
                .push(after.clone());
        }
    }

    fn yes_no(yes: Vec<ProposedChange>) -> Vec<DoubtOption> {
        vec![
            DoubtOption {
                key: "yes".into(),
                changes: yes,
            },
            DoubtOption {
                key: "no".into(),
                changes: Vec::new(),
            },
        ]
    }

    /// The open or skipped doubts of earlier runs on the source that this run did not
    /// ask again no longer apply. Those it asked again stay as they are, so reading an
    /// unchanged version again leaves the review queue as it was.
    fn settle_earlier_doubts(&mut self) -> Result<()> {
        for doubt in self.library.pending_source_doubts(self.input.source_id)? {
            if doubt.curation_id != Some(self.input.curation_id)
                && !self.asked_again.contains(&doubt.id)
            {
                self.library.mark_doubt_obsolete(doubt.id)?;
                self.report.obsolete += 1;
            }
        }
        Ok(())
    }

    /// Assigns the source to the projects the model is sure of; the others are asked
    /// about once the items are placed ([`Self::ask_assignments`]).
    fn plan_projects(&mut self) -> Result<Plan> {
        let input = self.input;
        let mut plan = Plan {
            by_prompt_id: input.projects.clone(),
            ..Plan::default()
        };
        for assignment in self.library.assignments(input.source_id)? {
            let change = self
                .library
                .assignment_change(input.source_id, assignment.project_id)?;
            plan.projects
                .push((assignment.project_id, Standing::Assigned(change)));
        }
        for proposal in &input.curation.assignment.projects {
            let Some(&project) = input.projects.get(&proposal.project_id) else {
                continue;
            };
            if plan.standing(project).is_some() {
                continue;
            }
            let confidence = proposal.confidence;
            let change = self.by_this_run(
                NewChange::assign(Actor::Curator, input.source_id, project, Some(confidence)),
                confidence,
            );
            let verdict = self.verdict(DoubtKind::Assignment, &change, None);
            if verdict == Verdict::Refused {
                continue;
            }
            if verdict == Verdict::Free && self.on_its_own(ReviewKind::Assignment, confidence) {
                match self.library.apply_change(change)? {
                    ChangeOutcome::Applied(change) => {
                        self.report.applied += 1;
                        plan.projects
                            .push((project, Standing::Assigned(Some(change.id))));
                    }
                    ChangeOutcome::Skipped(SkipReason::NoChange) => {
                        let change = self.library.assignment_change(input.source_id, project)?;
                        plan.projects.push((project, Standing::Assigned(change)));
                    }
                    // The user removed this assignment, or undid it: not again.
                    ChangeOutcome::Skipped(_) => self.report.refused += 1,
                }
            } else if self.worth_asking(&change)? {
                plan.projects.push((project, Standing::Asked(confidence)));
            }
        }
        Ok(plan)
    }

    /// Finds or creates a person by name. A known name or alias is that person; a new
    /// name is a new person, and if it looks like known people (one name inside the
    /// other, or spelled alike, [`Self::spelled_alike`]), a `same_person` doubt asks
    /// whether they are the same. `None` when the user removed that person.
    fn person(
        &mut self,
        name: &str,
        role: Option<&str>,
        evidence: Option<&Evidence>,
        confidence: f64,
    ) -> Result<Option<Id>> {
        let folded = fold_name(name);
        if folded.is_empty() {
            return Ok(None);
        }
        if let Some(resolved) = self.people.resolved.get(&folded) {
            return Ok(*resolved);
        }
        if self.people.refused_short.contains(&folded) {
            // A shorter form of the name of a person the user removed from this source,
            // said where they were: not again, whoever this run makes before it.
            self.report.refused += 1;
            self.people.resolved.insert(folded, None);
            return Ok(None);
        }
        let exact = self
            .people
            .by_name
            .get(&folded)
            .cloned()
            .unwrap_or_default();
        let answered = self.people.merged_answer(&folded);
        let known = match exact.as_slice() {
            _ if answered.is_some() => answered,
            [id] => Some(*id),
            [] => {
                let longer = self.people.shorter_form_of(&folded);
                self.people
                    .known_for(&folded, &longer, false)
                    .or_else(|| self.people.said_to_be(&folded))
            }
            several => self.people.known_for(&folded, several, true),
        };
        if let Some(id) = known {
            self.mention(id, role, evidence, confidence)?;
            // Still said: the question an earlier run asked about them stays.
            if let Some(&doubt) = self.people.in_earlier_doubt.get(&id) {
                self.asked_again.insert(doubt);
            }
            self.people.resolved.insert(folded, Some(id));
            return Ok(Some(id));
        }
        if self.people.refused.contains(&folded) {
            // The user removed the person an earlier read of the source made for this
            // name, or undid them: not again, though the role or alias may differ.
            self.report.refused += 1;
            self.people.resolved.insert(folded, None);
            return Ok(None);
        }
        let alike = if !exact.is_empty() {
            exact
        } else {
            match self.people.alike(&folded) {
                alike if alike.is_empty() => self.spelled_alike(&folded)?.into_iter().collect(),
                alike => alike,
            }
        };

        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut after = fields([
            ("name", Value::from(name.as_str())),
            ("role", Value::from(role.unwrap_or_default().trim())),
        ]);
        // A first name is an alias, so a later source that says only that finds them,
        // unless someone else goes by it.
        let words: Vec<&str> = name.split(' ').collect();
        let first = words[0];
        if words.len() > 1
            && !self.people.by_name.contains_key(&fold_name(first))
            && alike.is_empty()
        {
            after.insert("aliases".into(), Value::from(vec![first]));
        }
        let id = new_id();
        let mut change = self.by_this_run(
            NewChange::create(Actor::Curator, TargetKind::Person, after).with_id(id),
            confidence,
        );
        let quotes: Vec<NewEvidence> = evidence
            .map(|e| self.evidence(e, EvidenceRole::Mentioned))
            .into_iter()
            .collect();
        change = change.with_evidence(quotes.clone());
        let created = self.apply(change)?.is_some();
        if !created {
            self.people.resolved.insert(folded, None);
            return Ok(None);
        }
        let mut names = vec![name.clone()];
        if words.len() > 1 && alike.is_empty() {
            names.push(first.to_owned());
        }
        self.people.add(id, &names);
        self.people.mentioned.insert(id);
        self.people.created.insert(id);
        self.people.resolved.insert(folded, Some(id));

        if !alike.is_empty() {
            let mut options: Vec<DoubtOption> = alike
                .iter()
                .map(|other| DoubtOption {
                    key: format!("person:{other}"),
                    changes: vec![proposed(
                        &NewChange::merge(Actor::User, TargetKind::Person, id, *other),
                        None,
                    )],
                })
                .collect();
            options.push(DoubtOption {
                key: "no".into(),
                changes: Vec::new(),
            });
            self.ask(DoubtKind::SamePerson, confidence, options, quotes)?;
        }
        Ok(Some(id))
    }

    /// The one known person a new name may be, spelled otherwise by the transcription
    /// (#374, [`names::spelled_alike`]): "Marko Bellini" for Marco Bellini, "Federica"
    /// for Federico Neri of a project of the source. Nobody when several are close and not
    /// just one of them shares a project with the source, when the only one is at the
    /// limit and shares none ([`names::whom_to_ask`]), nor someone this run names by a
    /// name of theirs or created (two people named in one source are two people), nor
    /// someone the user said this name is not ([`People::not_them`]).
    fn spelled_alike(&mut self, folded: &str) -> Result<Option<Id>> {
        let read: Vec<String> = folded.split(' ').map(str::to_owned).collect();
        let people = &self.people;
        let close: Vec<(Id, names::Closeness)> = people
            .words
            .iter()
            .filter(|(id, _)| {
                !people.created.contains(id)
                    && !people.claimed.contains_key(id)
                    && !people.claimed_short.contains_key(id)
                    && !people.not_them.contains(&(folded.to_owned(), *id))
            })
            .filter_map(|(id, theirs)| {
                theirs
                    .iter()
                    .filter_map(|name| names::spelled_alike(&read, name))
                    .max()
                    .map(|closeness| (*id, closeness))
            })
            .collect();
        if close.is_empty() {
            return Ok(None);
        }
        let source_projects = match &self.people.source_projects {
            Some(projects) => projects.clone(),
            None => {
                let mut projects: HashSet<Id> = self
                    .library
                    .assignments(self.input.source_id)?
                    .into_iter()
                    .map(|a| a.project_id)
                    .collect();
                for proposal in &self.input.curation.assignment.projects {
                    if let Some(&project) = self.input.projects.get(&proposal.project_id) {
                        projects.insert(self.library.project_root(project)?);
                    }
                }
                self.people.source_projects = Some(projects.clone());
                projects
            }
        };
        let mut near = Vec::new();
        for (id, closeness) in close {
            let shares_project = !source_projects.is_empty()
                && self
                    .library
                    .person_projects(id)?
                    .iter()
                    .any(|p| source_projects.contains(p));
            near.push(names::Near {
                id,
                closeness,
                shares_project,
            });
        }
        Ok(names::whom_to_ask(&near).map(|n| n.id))
    }

    /// Adds a quote from this source to a known person, and their role if they had none.
    fn mention(
        &mut self,
        id: Id,
        role: Option<&str>,
        evidence: Option<&Evidence>,
        confidence: f64,
    ) -> Result<()> {
        let mut after = Fields::new();
        if let Some(role) = role.map(str::trim).filter(|r| !r.is_empty())
            && self.people.roles.get(&id).is_some_and(String::is_empty)
        {
            after.insert("role".into(), role.into());
            self.people.roles.insert(id, role.to_owned());
        }
        let quotes: Vec<NewEvidence> = match evidence {
            Some(e) if !self.people.mentioned.contains(&id) => {
                vec![self.evidence(e, EvidenceRole::Mentioned)]
            }
            _ => Vec::new(),
        };
        if after.is_empty() && quotes.is_empty() {
            return Ok(());
        }
        let change = self.by_this_run(
            NewChange::update(Actor::Curator, TargetKind::Person, id, after).with_evidence(quotes),
            confidence,
        );
        self.apply(change)?;
        self.people.mentioned.insert(id);
        Ok(())
    }

    /// The owner of an action, found or created.
    fn owner(&mut self, item: &ProposedItem) -> Result<Option<Id>> {
        match &item.owner {
            None => Ok(None),
            Some(Owner::Me) => Ok(self.people.me),
            Some(Owner::Named(name)) => self.person(name, None, None, item.confidence),
        }
    }

    /// The creation of an item, with its evidence and the assignment it depends on.
    fn item_change(
        &mut self,
        item: &ProposedItem,
        project: Option<Id>,
        depends_on: Option<Id>,
    ) -> Result<NewChange> {
        let mut after = fields([
            ("kind", Value::from(item.kind.as_str())),
            ("text", Value::from(item.text.as_str())),
            ("state", Value::from(item.state.as_str())),
        ]);
        if let Some(project) = project {
            after.insert("project_id".into(), project.to_string().into());
        }
        if item.kind == ItemKind::Action {
            if let Some(owner) = self.owner(item)? {
                after.insert("owner_id".into(), owner.to_string().into());
            }
            if item.state == ItemState::Done {
                after.insert("closed_by".into(), Actor::Curator.as_str().into());
            }
            if let Some(due_on) = &item.due_on {
                after.insert("due_on".into(), due_on.as_str().into());
            }
        }
        if let Some(date) = &item.decided_on {
            after.insert("decided_on".into(), date.as_str().into());
        }
        let mut change = self.by_this_run(
            NewChange::create(Actor::Curator, TargetKind::Item, after)
                .with_id(new_id())
                .with_evidence(
                    std::iter::once(&item.evidence)
                        .chain(&item.also_said)
                        .map(|said| self.evidence(said, EvidenceRole::Opened))
                        .collect(),
                ),
            item.confidence,
        );
        change.depends_on_id = depends_on;
        Ok(change)
    }

    /// Places the kept items: links to known items first, then new items. Items of
    /// earlier runs on the source are compared with them (see the module documentation).
    fn items(&mut self, plan: &Plan) -> Result<Vec<Placed>> {
        let input = self.input;
        let mut links: HashMap<usize, &Link> =
            input.links.iter().map(|l| (l.candidate, l)).collect();
        // The closings and updates of known items first: one that is not made leaves its
        // item unlinked, a new item like the others (ADR 0010). A closed action with no
        // owner the filter dropped only closes: unlinked, it stays dropped (#373).
        for (index, item) in input.curation.candidates.iter().enumerate() {
            let Some(&link) = links
                .get(&index)
                .filter(|_| item.kept() || item.closes_only())
            else {
                continue;
            };
            let made = match link.relation {
                Relation::Closes => self.close(plan, item, link)?,
                Relation::Updates => self.update(plan, item, link)?,
                Relation::Replaces => continue,
            };
            if !made {
                links.remove(&index);
            }
        }
        let unlinked: Vec<(usize, &ProposedItem)> = input
            .curation
            .candidates
            .iter()
            .enumerate()
            .filter(|(index, item)| {
                item.kept()
                    && !matches!(
                        links.get(index).map(|l| l.relation),
                        Some(Relation::Closes | Relation::Updates)
                    )
            })
            .collect();
        // What an earlier run on the source already closed or updated: the item is no
        // longer open, so nothing links to it, but it is not a new item either.
        // A copy the fold took away on an earlier run is looked for only in a source read
        // in parts, and only for an item linked to nothing (#235).
        let linked: HashSet<usize> = input.links.iter().map(|l| l.candidate).collect();
        let copy = |index: usize| input.curation.parts > 1 && !linked.contains(&index);
        let done_before: HashSet<usize> = unlinked
            .iter()
            .filter(|(index, item)| {
                self.find_previous(plan, item, copy(*index)).is_none() && self.acted_on_before(item)
            })
            .map(|(index, _)| *index)
            .collect();
        let own: Vec<(usize, &ProposedItem)> = unlinked
            .into_iter()
            .filter(|(index, _)| !done_before.contains(index))
            .collect();

        // The earlier items each new one finds again.
        let mut again: HashMap<usize, (Id, Option<Id>)> = HashMap::new();
        for &(index, item) in &own {
            if let Some(found) = self.find_previous(plan, item, copy(index)) {
                again.insert(index, found);
            }
        }
        // A copy of an item the user undid, the recap read alone: not again either.
        let undone_copies: HashSet<usize> = own
            .iter()
            .filter(|(index, item)| {
                copy(*index)
                    && !again.contains_key(index)
                    && self.copy_of(plan, item, &self.undone_items).is_some()
            })
            .map(|(index, _)| *index)
            .collect();
        let found: HashSet<Id> = again.values().map(|(id, _)| *id).collect();
        // The earlier items not found again: kept while their own quote is still there (a
        // copy's quote still said is the copy's, #235).
        let mut unsaid = Vec::new();
        for previous in &self.previous_items {
            if found.contains(&previous.id) {
                continue;
            }
            if previous.own().any(|q| self.still_said(q)) {
                self.report.kept += 1;
            } else {
                unsaid.push(previous.clone());
            }
        }
        // Who else holds an item no longer said: the user, who acted on it, or another
        // source, which closed, updated or replaced it. Such an item is never reworded nor
        // taken back because this source stopped saying it.
        let mut users = HashSet::new();
        let mut others = HashSet::new();
        for previous in &unsaid {
            if self.library.item_is_users(previous.id)? {
                users.insert(previous.id);
            } else if self
                .library
                .item_is_held_by_other_source(previous.id, input.source_id)?
            {
                others.insert(previous.id);
            }
        }
        // The new items not found again, which may say an old one in other words.
        let fresh: Vec<&ProposedItem> = own
            .iter()
            .filter(|(index, _)| !again.contains_key(index))
            .map(|&(_, item)| item)
            .collect();
        // A new item close to one no longer said is that item, reworded: only one that is
        // the curator's alone, and at or above the threshold (ADR 0010). Otherwise nothing
        // that exists changes: the old item is kept as it is, and the new one is recorded
        // next to it.
        let mut reworded: HashMap<usize, Previous> = HashMap::new();
        for &(index, item) in &own {
            if again.contains_key(&index) {
                continue;
            }
            let best = unsaid
                .iter()
                .enumerate()
                .filter(|(_, p)| p.kind == item.kind)
                .map(|(at, p)| (at, shared_words(&p.text, &item.text)))
                .filter(|(_, share)| *share >= REWORDED)
                .max_by(|a, b| a.1.total_cmp(&b.1));
            let Some((at, _)) = best else { continue };
            let previous = unsaid.remove(at);
            if self.on_its_own(ReviewKind::Item(item.kind), item.confidence)
                && !users.contains(&previous.id)
                && !others.contains(&previous.id)
            {
                reworded.insert(index, previous);
            } else {
                self.report.kept += 1;
            }
        }
        // Every other item no longer said is taken back, unless someone else holds it or a
        // new item says it in other words (one new item may say several).
        let mut gone = Vec::new();
        for previous in unsaid {
            let close = fresh.iter().any(|item| {
                item.kind == previous.kind && shared_words(&previous.text, &item.text) >= REWORDED
            });
            if users.contains(&previous.id) {
                self.report.refused += 1;
            } else if close || others.contains(&previous.id) {
                self.report.kept += 1;
            } else {
                gone.push(previous);
            }
        }

        let mut placed = Vec::new();
        for (index, item) in input.curation.candidates.iter().enumerate() {
            if !item.kept() {
                continue;
            }
            if done_before.contains(&index) {
                self.report.unchanged += 1;
                continue;
            }
            let link = links.get(&index).copied();
            match link {
                // Made above.
                Some(link) if matches!(link.relation, Relation::Closes | Relation::Updates) => {}
                _ => {
                    let placement = if let Some(previous) = reworded.get(&index) {
                        self.reword(plan, item, previous)?
                    } else if undone_copies.contains(&index) {
                        self.report.refused += 1;
                        None
                    } else {
                        self.create(plan, item, link, again.get(&index).copied())?
                    };
                    placed.extend(placement);
                }
            }
        }
        for previous in gone {
            self.retract_item(&previous)?;
        }
        Ok(placed)
    }

    /// The item of an earlier run that a new one is: the same text or quote, or a quote
    /// that holds the other. With `copy`, else the one item the fold would have folded it
    /// into ([`Self::copy_of`], #235), so a copy an earlier run folded away does not come
    /// back as a new item.
    fn find_previous(
        &self,
        plan: &Plan,
        item: &ProposedItem,
        copy: bool,
    ) -> Option<(Id, Option<Id>)> {
        let quote = fold_name(&item.evidence.quote);
        let keys = [
            (item.kind, fold_name(&item.text)),
            (item.kind, quote.clone()),
        ];
        if let Some(found) = keys.iter().find_map(|key| self.previous.get(key)) {
            return Some(*found);
        }
        // A quote that holds an own quote or is held by it, but not a recap of an own
        // sentence that is gone ([`finds_own`]).
        if let Some(found) = self.previous_items.iter().find(|p| {
            let copies: Vec<String> = p.copies.iter().map(|q| fold_name(q)).collect();
            let said = || p.own().any(|q| self.still_said(q));
            p.kind == item.kind
                && p.own().any(|q| {
                    let own = fold_name(q);
                    // `finds_own` alone says the same; the guard only saves the
                    // `still_said` lookups for an item with no copies.
                    holds(&own, &quote)
                        && (copies.is_empty() || finds_own(&own, &quote, said(), &copies))
                })
        }) {
            return Some((found.id, found.project));
        }
        // Through the quote of a copy folded into it (#235): a short recap quote is held
        // by many sentences, so only for an item nothing tells apart from it, and only
        // while one of its own quotes is still said: a recap read again does not keep
        // alive an item whose own sentence was corrected. (Not through
        // the quotes of the copies folded into the new item: a copy whose quote finds an
        // earlier item is that item, pinned by the copies step, and is never folded into
        // another; the fold keeps no quote of what it folds.)
        if let Some(found) = self.previous_items.iter().find(|p| {
            p.kind == item.kind
                && p.quotes.iter().any(|q| holds(&fold_name(q), &quote))
                && p.own().any(|q| self.still_said(q))
                && self.strictly_the_same(plan, item, p)
        }) {
            return Some((found.id, found.project));
        }
        if !copy {
            return None;
        }
        self.copy_of(plan, item, &self.previous_items)
            .map(|p| (p.id, p.project))
    }

    /// [`strictly_the_same`], with no two projects.
    fn strictly_the_same(&self, plan: &Plan, item: &ProposedItem, previous: &Previous) -> bool {
        let project = plan.project_of(item);
        let two_projects =
            project.is_some() && previous.project.is_some() && project != previous.project;
        !two_projects && strictly_the_same(&previous.text, &previous.facts, item)
    }

    /// The one item of `among`, of the same kind, the fold would have folded `item` into:
    /// every word of `item` is a word of it, in the same order, nothing else tells them
    /// apart (owner, state, deadline, project, negation), and it is the closest such item;
    /// with two equally close, none.
    fn copy_of<'p>(
        &self,
        plan: &Plan,
        item: &ProposedItem,
        among: &'p [Previous],
    ) -> Option<&'p Previous> {
        // Projects are compared by their real ids, below.
        let facts = Facts::of(
            &ProposedItem {
                project: None,
                ..item.clone()
            },
            usize::MAX,
        );
        let project = plan.project_of(item);
        let mut best: Option<(usize, &'p Previous)> = None;
        let mut tied = false;
        for previous in among {
            let two_projects =
                project.is_some() && previous.project.is_some() && project != previous.project;
            if previous.kind != item.kind || two_projects {
                continue;
            }
            let Some(extra) = previous
                .facts
                .iter()
                .filter(|f| fold::covers(f, &facts))
                .map(|f| fold::extra_words(f, &facts))
                .min()
            else {
                continue;
            };
            match best {
                Some((closest, _)) if extra > closest => {}
                Some((closest, _)) if extra == closest => tied = true,
                _ => {
                    best = Some((extra, previous));
                    tied = false;
                }
            }
        }
        best.filter(|_| !tied).map(|(_, p)| p)
    }

    /// Whether an earlier run on the source closed or updated an item of another source
    /// with this item's quote (the same, or one holding the other).
    fn acted_on_before(&self, item: &ProposedItem) -> bool {
        let quote = fold_name(&item.evidence.quote);
        self.acted_on
            .iter()
            .any(|(kind, quotes)| *kind == item.kind && quotes.iter().any(|q| holds(q, &quote)))
    }

    /// Whether the text the run read still has this quote.
    fn still_said(&self, quote: &str) -> bool {
        evidence::find(self.input.text, quote).is_some()
    }

    /// Updates an item of an earlier run, the curator's alone, to the new version's
    /// wording, with a quote from it; the caller checked the threshold. Not when the user
    /// may have refused that change.
    fn reword(
        &mut self,
        plan: &Plan,
        item: &ProposedItem,
        previous: &Previous,
    ) -> Result<Option<Placed>> {
        let (_, depends_on, pending) = self.place(plan, item);
        let mut after = fields([("text", Value::from(item.text.as_str()))]);
        if item.kind == ItemKind::Action
            && let Some(owner) = self.owner(item)?
        {
            after.insert("owner_id".into(), owner.to_string().into());
        }
        if item.kind == ItemKind::Action
            && let Some(due_on) = &item.due_on
        {
            after.insert("due_on".into(), due_on.as_str().into());
        }
        if let Some(date) = &item.decided_on {
            after.insert("decided_on".into(), date.as_str().into());
        }
        let mut change = self
            .by_this_run(
                NewChange::update(Actor::Curator, TargetKind::Item, previous.id, after)
                    .with_evidence(vec![self.evidence(&item.evidence, EvidenceRole::Updated)]),
                item.confidence,
            )
            .because(self.input.source_id, ChangeReason::SourceEdited);
        change.depends_on_id = depends_on;
        let placed = Placed {
            item_id: previous.id,
            pending_project: pending,
            without_project: previous.project.is_none(),
        };
        if self.item_is_free(&change, &item.evidence) && self.apply(change)?.is_some() {
            self.report.reworded += 1;
        }
        Ok(Some(placed))
    }

    /// Whether an item, or a change to one, is made (ADR 0010): whatever its confidence,
    /// unless an answer the user gave about the source refuses it or may (counted as
    /// refused). It is never asked.
    fn item_is_free(&mut self, change: &NewChange, said: &Evidence) -> bool {
        match self.verdict(DoubtKind::Item, change, Some(said)) {
            Verdict::Free => true,
            Verdict::Ask => {
                self.report.refused += 1;
                false
            }
            Verdict::Refused => false,
        }
    }

    /// Takes back an item of an earlier run that the new version no longer says; the
    /// caller checked that nobody else holds it.
    fn retract_item(&mut self, previous: &Previous) -> Result<()> {
        let Some(creation) = self.library.creation(TargetKind::Item, previous.id)? else {
            return Ok(());
        };
        let source = self.input.source_id;
        if !self
            .library
            .retract_change(creation.id, source, ChangeReason::SourceEdited)?
            .is_empty()
        {
            self.report.retracted += 1;
        }
        Ok(())
    }

    /// Takes back what earlier runs on the source did to items of other sources when
    /// the new version no longer has its quote. A replacement stays while the decision
    /// that replaces is there: kept because someone else holds it, or reworded.
    fn retract_changes_to_other_items(&mut self) -> Result<()> {
        let input = self.input;
        let earlier = self
            .library
            .changes_to_other_items(input.source_id, Some(input.curation_id))?;
        for (change, quotes) in earlier {
            if quotes.is_empty() || quotes.iter().any(|q| self.still_said(&q.quote)) {
                continue;
            }
            let replaced_by = change
                .after
                .get("replaced_by_id")
                .and_then(Value::as_str)
                .and_then(|id| Id::parse_str(id).ok());
            if let Some(by) = replaced_by
                && self.library.item(by)?.item.removed_at.is_none()
            {
                self.report.kept += 1;
                continue;
            }
            if !self
                .library
                .retract_change(change.id, input.source_id, ChangeReason::SourceEdited)?
                .is_empty()
            {
                self.report.retracted += 1;
            }
        }
        Ok(())
    }

    /// The project of an item and the change it depends on: (project now, change,
    /// project if a doubt is answered yes).
    fn place(&self, plan: &Plan, item: &ProposedItem) -> (Option<Id>, Option<Id>, Option<Id>) {
        match plan.project_of(item) {
            Some(project) => match plan.standing(project) {
                Some(Standing::Assigned(change)) => (Some(project), change, None),
                _ => (None, None, Some(project)),
            },
            None => (None, None, None),
        }
    }

    /// Creates a new item, or leaves it as it is when an earlier run found it (`found`);
    /// with a `replaces` link, the known decision it replaces is marked replaced.
    fn create(
        &mut self,
        plan: &Plan,
        item: &ProposedItem,
        link: Option<&Link>,
        found: Option<(Id, Option<Id>)>,
    ) -> Result<Option<Placed>> {
        let (project, depends_on, pending) = self.place(plan, item);
        let keys = [
            (item.kind, fold_name(&item.text)),
            (item.kind, fold_name(&item.evidence.quote)),
        ];
        if let Some((id, current_project)) = found {
            self.report.unchanged += 1;
            self.keep_copies_quotes(id, item)?;
            if let Some(link) = link {
                self.replace(plan, item, link, id, None)?;
            }
            return Ok(Some(Placed {
                item_id: id,
                pending_project: pending,
                without_project: current_project.is_none(),
            }));
        }
        if keys.iter().any(|key| self.undone.contains(key)) {
            // The user undid it, maybe with the assignment that brought it: not again.
            self.report.refused += 1;
            return Ok(None);
        }
        let change = self.item_change(item, project, depends_on)?;
        let id = change
            .target_id
            .ok_or(StorageError::Invalid("a new item is created with its id"))?;
        if !self.item_is_free(&change, &item.evidence) {
            return Ok(None);
        }
        let Some(created) = self.apply(change)? else {
            return Ok(None);
        };
        if let Some(link) = link {
            self.replace(plan, item, link, id, Some(created))?;
        }
        Ok(Some(Placed {
            item_id: id,
            pending_project: pending,
            without_project: project.is_none(),
        }))
    }

    /// Adds to an earlier item found again the quotes of the copies folded into it this
    /// time (#235) that it does not have yet, so a later read that does not fold them finds
    /// it by them instead of recording them again. Nothing is written when it has them all:
    /// a read that finds the same leaves no change.
    fn keep_copies_quotes(&mut self, id: Id, item: &ProposedItem) -> Result<()> {
        let Some(at) = self.previous_items.iter().position(|p| p.id == id) else {
            return Ok(());
        };
        // Never on an item the user acted on: what it shows is theirs.
        if item.also_said.is_empty() || self.library.item_is_users(id)? {
            return Ok(());
        }
        // A quote is known when it holds a known one, or lands where one does in the text
        // read now: the extraction may cut the same sentence at other bounds on each read.
        let mut known: Vec<(String, Option<Range<usize>>)> = self.previous_items[at]
            .quotes
            .iter()
            .map(|q| {
                (
                    fold_name(q),
                    evidence::find(self.input.text, q).map(|e| e.span),
                )
            })
            .collect();
        let overlaps = |a: &Range<usize>, b: &Range<usize>| a.start < b.end && b.start < a.end;
        let mut new: Vec<&Evidence> = Vec::new();
        for said in &item.also_said {
            let quote = fold_name(&said.quote);
            if known.iter().any(|(q, span)| {
                holds(q, &quote) || span.as_ref().is_some_and(|span| overlaps(span, &said.span))
            }) {
                continue;
            }
            known.push((quote, Some(said.span.clone())));
            new.push(said);
        }
        if new.is_empty() {
            return Ok(());
        }
        // Two items found to this one in a run add each quote once.
        let previous = &mut self.previous_items[at];
        for said in &new {
            previous.quotes.push(said.quote.clone());
            previous.copies.push(said.quote.clone());
        }
        let quotes = new
            .into_iter()
            .map(|said| self.evidence(said, EvidenceRole::Opened))
            .collect();
        let change = self.by_this_run(
            NewChange::update(Actor::Curator, TargetKind::Item, id, Fields::new())
                .with_evidence(quotes),
            item.confidence,
        );
        self.apply(change)?;
        Ok(())
    }

    /// The assignment change a known item depends on in this source; `Err` when the
    /// source's assignment to its project is itself a doubt.
    fn known_dependency(
        &self,
        plan: &Plan,
        known: &KnownItem,
    ) -> std::result::Result<Option<Id>, ()> {
        match known.project_id.and_then(|p| plan.standing(p)) {
            Some(Standing::Assigned(change)) => Ok(change),
            Some(Standing::Asked(_)) => Err(()),
            None => Ok(None),
        }
    }

    /// Makes a link to a known item (closing it, updating it, replacing it) on its own
    /// when the link's own confidence is at or above the threshold of `review` and the
    /// new item's is at or above the floor ([`link_applies_on_its_own`], #373), the user
    /// did not refuse it nor may have (an answer about the source, a declined doubt), and
    /// the source's assignment to the item's project is not itself a doubt (`assigned`).
    /// Returns whether the link is settled: made, or refused (the user's "no" recorded
    /// the new item). Otherwise it is not made and nothing that exists changes; the
    /// caller records the new item (ADR 0010), or drops one that only closes. Nothing is
    /// asked.
    fn make_link(
        &mut self,
        kind: DoubtKind,
        review: ReviewKind,
        link: &Link,
        item: &ProposedItem,
        change: NewChange,
        assigned: bool,
    ) -> Result<bool> {
        let sure =
            link_applies_on_its_own(self.input.model, review, link.confidence, item.confidence);
        Ok(match self.verdict(kind, &change, Some(&item.evidence)) {
            Verdict::Refused => true,
            Verdict::Ask => false,
            Verdict::Free if assigned && sure => {
                self.apply(change)?;
                true
            }
            Verdict::Free => false,
        })
    }

    /// Closes a known action that a new one says is done. Returns whether the link is
    /// settled ([`Self::make_link`]); when it is not, [`Self::items`] records the new
    /// item instead, or drops one that only closes.
    ///
    /// The closing, an update and a replacement record the link's confidence (#373): it is
    /// what decided the change, while the item's only had to reach the floor. Recording
    /// the lower of the two would say the curator made a change on its own below the
    /// threshold. The new item's confidence stays on its own creation, when it is recorded,
    /// and that creation is what makes an item less certain ([`super::confidence`]): a
    /// closing never makes the known action more or less certain.
    fn close(&mut self, plan: &Plan, item: &ProposedItem, link: &Link) -> Result<bool> {
        let input = self.input;
        let known = &input.known[link.known];
        let mut change = self.by_this_run(
            NewChange::close(Actor::Curator, known.id, ItemState::Done)
                .with_evidence(vec![self.evidence(&item.evidence, EvidenceRole::Closed)]),
            link.confidence,
        );
        let dependency = self.known_dependency(plan, known);
        change.depends_on_id = dependency.unwrap_or(None);
        // An action the user opened again stays open: the change API leaves alone the
        // state they set last, and the quote alone would show the action closed here while
        // it is open. So a closing that would not close writes nothing, and is settled
        // (#373): the source that closed the action, read again, does not close it again.
        let sure = link_applies_on_its_own(
            input.model,
            ReviewKind::CloseAction,
            link.confidence,
            item.confidence,
        );
        if sure
            && dependency.is_ok()
            && let ChangeOutcome::Applied(preview) = self.library.preview_change(change.clone())?
            && !preview.after.contains_key("state")
        {
            self.report.refused += 1;
            return Ok(true);
        }
        self.make_link(
            DoubtKind::CloseAction,
            ReviewKind::CloseAction,
            link,
            item,
            change,
            dependency.is_ok(),
        )
    }

    /// Updates a known open action that a new one changes (text, owner, deadline). A
    /// deadline the new one does not say is left as it is, and so is a text that differs
    /// only in case, punctuation or spacing: the model's spelling does not replace the
    /// user's. Returns whether the link is settled, as [`Self::close`].
    fn update(&mut self, plan: &Plan, item: &ProposedItem, link: &Link) -> Result<bool> {
        let input = self.input;
        let known = &input.known[link.known];
        let mut after = Fields::new();
        if fold_name(&item.text) != fold_name(&known.text) {
            after.insert("text".into(), item.text.as_str().into());
        }
        if let Some(owner) = self.owner(item)? {
            after.insert("owner_id".into(), owner.to_string().into());
        }
        if let Some(due_on) = &item.due_on {
            after.insert("due_on".into(), due_on.as_str().into());
        }
        // Nothing to change: nothing written, not even the quote. A quote-only change
        // would not match an update of this source the user undid (its fingerprint is
        // another), and would bring that quote back.
        if after.is_empty() {
            return Ok(true);
        }
        let quotes = if self.has_evidence_from_source(known.id)? {
            Vec::new()
        } else {
            vec![self.evidence(&item.evidence, EvidenceRole::Updated)]
        };
        let mut change = self.by_this_run(
            NewChange::update(Actor::Curator, TargetKind::Item, known.id, after)
                .with_evidence(quotes),
            link.confidence,
        );
        let dependency = self.known_dependency(plan, known);
        change.depends_on_id = dependency.unwrap_or(None);
        self.make_link(
            DoubtKind::Item,
            ReviewKind::UpdateAction,
            link,
            item,
            change,
            dependency.is_ok(),
        )
    }

    /// Whether a known item already has a quote from a version of this source.
    fn has_evidence_from_source(&self, item_id: Id) -> Result<bool> {
        let versions: HashSet<Id> = self
            .library
            .versions(self.input.source_id)?
            .into_iter()
            .map(|v| v.id)
            .collect();
        Ok(self
            .library
            .item(item_id)?
            .evidence
            .iter()
            .any(|e| versions.contains(&e.version_id)))
    }

    /// Marking a known decision replaced by the new one `new_id`.
    fn replace_change(
        &self,
        plan: &Plan,
        item: &ProposedItem,
        link: &Link,
        new_id: Id,
    ) -> NewChange {
        let known = &self.input.known[link.known];
        let after = fields([
            ("state", Value::from(ItemState::Replaced.as_str())),
            ("replaced_by_id", Value::from(new_id.to_string())),
        ]);
        let mut change = self.by_this_run(
            NewChange::update(Actor::Curator, TargetKind::Item, known.id, after)
                .with_evidence(vec![self.evidence(&item.evidence, EvidenceRole::Closed)]),
            link.confidence,
        );
        change.depends_on_id = self.known_dependency(plan, known).unwrap_or(None);
        change
    }

    /// Marks a known decision replaced by the new one, as [`Self::make_link`] says: the
    /// new decision is recorded either way. `created` is the change that created the new
    /// decision, which this one then depends on.
    fn replace(
        &mut self,
        plan: &Plan,
        item: &ProposedItem,
        link: &Link,
        new_id: Id,
        created: Option<Id>,
    ) -> Result<()> {
        let known = &self.input.known[link.known];
        let mut change = self.replace_change(plan, item, link, new_id);
        if created.is_some() {
            change.depends_on_id = created;
        }
        let assigned = self.known_dependency(plan, known).is_ok();
        self.make_link(
            DoubtKind::ReplaceDecision,
            ReviewKind::ReplaceDecision,
            link,
            item,
            change,
            assigned,
        )?;
        Ok(())
    }

    /// Asks about the assignments below the threshold; "yes" also moves their items.
    fn ask_assignments(&mut self, plan: &Plan, placed: &[Placed]) -> Result<()> {
        let source = self.input.source_id;
        for &(project, standing) in &plan.projects {
            let Standing::Asked(confidence) = standing else {
                continue;
            };
            let assign = self.by_this_run(
                NewChange::assign(Actor::Curator, source, project, Some(confidence)),
                confidence,
            );
            let mut yes = vec![proposed(&assign, None)];
            yes.extend(moves(placed, Some(project), project));
            self.ask(
                DoubtKind::Assignment,
                confidence,
                Self::yes_no(yes),
                Vec::new(),
            )?;
        }
        Ok(())
    }

    /// A new project is always a doubt: "yes" creates it, assigns the source to it and,
    /// when the source has no other project, moves its items there. The items still in
    /// doubts follow when they are accepted, before or after the project: the change API
    /// gives an item the project of a source that has exactly one.
    fn ask_new_project(&mut self, plan: &Plan, placed: &[Placed]) -> Result<()> {
        let Some(new) = &self.input.curation.assignment.new_project else {
            return Ok(());
        };
        let project = new_id();
        let create = NewChange::create(
            Actor::User,
            TargetKind::Project,
            fields([
                ("name", Value::from(new.name.as_str())),
                ("description", Value::from(new.description.as_str())),
            ]),
        )
        .with_id(project);
        let assign = NewChange::assign(Actor::User, self.input.source_id, project, None);
        let mut yes = vec![proposed(&create, None), proposed(&assign, Some(0))];
        if plan.projects.is_empty() {
            for change in moves(placed, None, project) {
                yes.push(ProposedChange {
                    depends_on: Some(1),
                    ..change
                });
            }
        }
        let quotes = vec![self.evidence(&new.evidence, EvidenceRole::Mentioned)];
        self.ask(
            DoubtKind::NewProject,
            new.confidence,
            Self::yes_no(yes),
            quotes,
        )
    }
}

/// What the fold compares of an item an earlier run on the source found, as it is now and
/// as it was created (the user may have edited it since), placed where its first quote
/// still in `text` is. Empty when none is.
fn previous_facts(
    library: &Library,
    item: &Item,
    quotes: &[String],
    text: &SourceText,
) -> Result<Vec<Facts>> {
    let Some((quote, span)) = quotes
        .iter()
        .find_map(|q| evidence::find(text, q).map(|found| (q, found.span)))
    else {
        return Ok(Vec::new());
    };
    item_facts(library, item, span, quote)
}

/// What the fold compares of an item, as it is now and as it was created, at `span`.
fn item_facts(
    library: &Library,
    item: &Item,
    span: Range<usize>,
    quote: &str,
) -> Result<Vec<Facts>> {
    let owner = |id: Option<Id>| -> Option<Vec<Vec<String>>> {
        let person = library.person(id?).ok()?;
        if person.is_me {
            return Some(vec![fold::name_words(labels::ME)]);
        }
        Some(
            std::iter::once(&person.name)
                .chain(&person.aliases)
                .map(|name| fold::name_words(name))
                .collect(),
        )
    };
    let facts = |text: &str, owner_id: Option<Id>, due_on: Option<String>, state: ItemState| {
        Facts::new(
            item.kind,
            text,
            owner(owner_id),
            due_on,
            state == ItemState::Done,
            None,
            span.clone(),
            quote,
            0,
        )
    };
    let mut all = vec![facts(
        &item.text,
        item.owner_id,
        item.due_on.clone(),
        item.state,
    )];
    if let Some(created) = library.history(TargetKind::Item, item.id)?.first() {
        let field = |name: &str| created.after.get(name).and_then(Value::as_str);
        let state = field("state")
            .and_then(|s| s.parse().ok())
            .unwrap_or(item.state);
        all.push(facts(
            field("text").unwrap_or(&item.text),
            field("owner_id").and_then(|id| Id::parse_str(id).ok()),
            field("due_on").map(str::to_owned),
            state,
        ));
    }
    Ok(all)
}

/// How an item of an earlier run is recognised when the source is processed again: by
/// its text now, the text it was created with (the user may have edited it since) and
/// its own quotes from where it was first said. Not by the quotes of the copies folded
/// into it (#235): those find it only through [`Applier::find_previous`]'s strict check.
fn item_keys(library: &Library, item: &Item) -> Result<Vec<(ItemKind, String)>> {
    let mut texts = vec![item.text.clone()];
    if let Some(created) = library.history(TargetKind::Item, item.id)?.first()
        && let Some(text) = created.after.get("text").and_then(Value::as_str)
    {
        texts.push(text.to_owned());
    }
    let evidence = library.item(item.id)?.evidence;
    let copies = copy_quotes(library, item.id, &evidence)?;
    texts.extend(
        evidence
            .into_iter()
            .filter(|e| e.role == EvidenceRole::Opened && !copies.contains(&e.quote))
            .map(|e| e.quote),
    );
    Ok(texts
        .iter()
        .map(|t| (item.kind, fold_name(t)))
        .filter(|(_, t)| !t.is_empty())
        .collect())
}

/// Moving to `to` the placed items without a project whose pending project is
/// `pending`, each depending on the option's first change.
fn moves(placed: &[Placed], pending: Option<Id>, to: Id) -> Vec<ProposedChange> {
    placed
        .iter()
        .filter(|p| p.without_project && p.pending_project == pending)
        .map(|p| {
            proposed(
                &NewChange::update(
                    Actor::User,
                    TargetKind::Item,
                    p.item_id,
                    fields([("project_id", Value::from(to.to_string()))]),
                ),
                Some(0),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::storage::{DoubtAnswer, DoubtState};

    /// "Does this note belong to Orion?", answered with other projects (#148).
    fn assignment(orion: Id, ids: Vec<Id>) -> Doubt {
        let after = json!({"source_id": new_id().to_string(), "project_id": orion.to_string()});
        let Value::Object(after) = after else {
            unreachable!("an object")
        };
        Doubt {
            id: new_id(),
            kind: DoubtKind::Assignment,
            curation_id: None,
            question: DoubtQuestion {
                proposal: "yes".into(),
                confidence: Some(0.6),
                options: vec![
                    DoubtOption {
                        key: "yes".into(),
                        changes: vec![ProposedChange {
                            operation: Operation::Assign,
                            target_kind: TargetKind::Assignment,
                            target_id: None,
                            after,
                            evidence: vec![],
                            depends_on: None,
                            depends_on_id: None,
                        }],
                    },
                    DoubtOption {
                        key: "no".into(),
                        changes: vec![],
                    },
                ],
            },
            evidence: vec![],
            state: DoubtState::Answered,
            answer: Some(DoubtAnswer::other(ids, None)),
            created_at: 0,
            answered_at: Some(0),
        }
    }

    #[test]
    fn other_projects_besides_the_proposed_one_are_no_refusal_of_it() {
        let text = SourceText::from_text(SourceType::Note, "2026-12-03", "en", "Send the slides.");
        let (orion, vega) = (new_id(), new_id());
        let same = |id: Id| id;
        let both = assignment(orion, vec![orion, vega]);
        assert!(Refusal::of(&both, "", &text, &[], same).is_none());
        let instead = assignment(orion, vec![vega]);
        assert!(Refusal::of(&instead, "", &text, &[], same).is_some());

        // Orion was merged into Orion 2 before the answer: the answer names Orion 2, and
        // that is still the proposed project.
        let orion_2 = new_id();
        let merged = move |id: Id| if id == orion { orion_2 } else { id };
        let both = assignment(orion, vec![orion_2, vega]);
        assert!(Refusal::of(&both, "", &text, &[], merged).is_none());
        let instead = assignment(orion, vec![vega]);
        assert!(Refusal::of(&instead, "", &text, &[], merged).is_some());
    }
}
