//! Step 4 of the curator (ADR 0009): linking the new decisions and actions to what the
//! knowledge base already holds for the same projects.
//!
//! One structured call with the `linking` prompt says which new action closes or updates
//! a known open action, and which new decision replaces a known decision in force. The
//! known items are named `k1`, `k2`… and the new ones `n1`, `n2`…, as in the evaluation;
//! the reply is checked here: an action links only to an action and a decision only to
//! a decision, ids must exist, and each item is linked at most once (the most confident
//! link wins).
//!
//! Besides the kept decisions and actions, the step gets the closed actions with no named
//! owner that the filter dropped ([`ProposedItem::closes_only`], #373): they can only
//! close a known action, and never take one from a kept item.
//!
//! When there are too many items for one request, the known items kept are the most
//! recent ones, and the new items are sent in several requests: as many as fit the
//! context, and no more than the reply can link within its output limit
//! ([`LINK_REPLY_TOKENS`]), so a long meeting with many new items is not cut off (#140).
//! The known items left out are counted ([`Linked::known_left_out`]): when not even the
//! most recent one fits, nothing is linked, and the job's report says so. The known items
//! sent keep the id of their place among all of them (`k3`, `k4`… when two are left out),
//! and a link to one that was not sent is dropped (#186).
//!
//! A reply still cut at the output limit after the client's raises is asked again in two
//! halves of its new items, at the limit it was cut at, up to three times; the new items
//! of a half are numbered by their place in it, and the known items keep their ids. One
//! new item still cut fails the job with `truncated` (#174).

use std::collections::HashSet;

use super::prompt::{self, LinkRow, LinkView, LinkingReply, Step};
use super::{Asker, Curation, MAX_HALVINGS, Owner, ProposedItem, SourceText, clamp, still_cut};
use crate::jobs::JobError;
use crate::providers::{ErrorKind, JsonSchema, OutputLimit, budget, estimate_tokens, reply_tokens};
use crate::storage::{Id, ItemKind, ItemState};

/// Longest linking reply asked for, in tokens.
pub const LINKING_OUTPUT_TOKENS: u32 = 2048;

/// Tokens of reply a new item can take: one link with its ids, relation, confidence and
/// a short reason, with room to spare. The new items of a request are at most the
/// output limit over this.
pub const LINK_REPLY_TOKENS: u32 = 100;

/// A decision in force or an open action of a project of the source, from an earlier
/// source.
#[derive(Debug, Clone, PartialEq)]
pub struct KnownItem {
    pub id: Id,
    pub kind: ItemKind,
    pub text: String,
    /// For actions: the owner as the prompts write it (`Io` for the user).
    pub owner: Option<String>,
    /// For actions: the deadline, `YYYY-MM-DD`, if it has one.
    pub due_on: Option<String>,
    pub project_id: Option<Id>,
    /// Date of the source the item was first said in, `YYYY-MM-DD`.
    pub date: String,
}

/// How a new item relates to a known one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Relation {
    /// The new action says the known action is done.
    Closes,
    /// The new action changes the known one, which stays open.
    Updates,
    /// The new decision replaces the known one.
    Replaces,
}

/// A link the model found, checked.
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    /// Index of the new item in [`Curation::candidates`].
    pub candidate: usize,
    /// Index of the known item in the list given to [`link`].
    pub known: usize,
    pub relation: Relation,
    pub confidence: f64,
    pub reason: String,
}

/// What the linking step found.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Linked {
    pub links: Vec<Link>,
    /// Known items left out of the requests for lack of room in the context, the oldest
    /// first; all of them when not even the most recent one fits, and nothing is linked.
    pub known_left_out: usize,
}

/// The new items the linking step looks at: kept decisions and actions, and the closed
/// actions with no named owner that the filter dropped ([`ProposedItem::linkable`], #373).
fn linkable(curation: &Curation) -> Vec<usize> {
    curation
        .candidates
        .iter()
        .enumerate()
        .filter(|(_, item)| item.linkable())
        .map(|(index, _)| index)
        .collect()
}

fn known_view(index: usize, item: &KnownItem) -> LinkView<'_> {
    let id = format!("k{}", index + 1);
    match item.kind {
        ItemKind::Action => LinkView::Action {
            id,
            kind: "action",
            text: &item.text,
            owner: item.owner.as_deref(),
            status: "open",
            due_on: item.due_on.as_deref(),
            from_source_of: Some(&item.date),
            evidence: None,
        },
        _ => LinkView::Decision {
            id,
            kind: "decision",
            text: &item.text,
            from_source_of: Some(&item.date),
            evidence: None,
        },
    }
}

fn new_view(index: usize, item: &ProposedItem) -> LinkView<'_> {
    let id = format!("n{}", index + 1);
    match item.kind {
        ItemKind::Action => LinkView::Action {
            id,
            kind: "action",
            text: &item.text,
            owner: item.owner.as_ref().map(Owner::as_prompt),
            status: if item.state == ItemState::Done {
                "closed"
            } else {
                "open"
            },
            due_on: item.due_on.as_deref(),
            from_source_of: None,
            evidence: Some(&item.evidence.quote),
        },
        _ => LinkView::Decision {
            id,
            kind: "decision",
            text: &item.text,
            from_source_of: None,
            evidence: Some(&item.evidence.quote),
        },
    }
}

/// Tokens a view takes in the request, roughly.
fn view_tokens(view: &LinkView<'_>) -> u32 {
    estimate_tokens(&serde_json::to_string(view).unwrap_or_default()).saturating_add(8)
}

/// Links the kept decisions and actions of `curation` to `known` (oldest first), with
/// the model of the `extraction` task, through `asker` (which reuses the replies kept by
/// an earlier run of the same version, #174). `notes` are the user's notes about the
/// projects, people and known items involved. No call is made when there is nothing to
/// link.
pub fn link(
    asker: &Asker<'_>,
    source: &SourceText,
    curation: &Curation,
    known: &[KnownItem],
    notes: &[String],
    should_stop: &dyn Fn() -> bool,
) -> Result<Linked, JobError> {
    let model = asker.model;
    let new = linkable(curation);
    let has_kind = |kind: ItemKind| {
        known.iter().any(|k| k.kind == kind)
            && new.iter().any(|&i| curation.candidates[i].kind == kind)
    };
    if !has_kind(ItemKind::Action) && !has_kind(ItemKind::Decision) {
        return Ok(Linked::default());
    }

    let language = &source.language;
    let limits = model.limits();
    let context = budget::context_tokens(limits)?;
    let output = reply_tokens(limits, LINKING_OUTPUT_TOKENS)?;
    let header = prompt::source_header(source, None);
    let notes_tokens: u32 = notes.iter().map(|n| estimate_tokens(n) + 2).sum();
    let overhead = estimate_tokens(&prompt::system(Step::Linking, language, &[]))
        .saturating_add(estimate_tokens(
            &prompt::schema(Step::Linking, language, &[])
                .schema
                .to_string(),
        ))
        .saturating_add(estimate_tokens(&header))
        .saturating_add(notes_tokens)
        .saturating_add(budget::allowance::LINKING);
    let room = super::input_room(context, overhead, output);
    // Half the room for the known items, the most recent first; the rest for the new
    // ones, in as many requests as needed.
    let (kept_known, used) = fit_known(known, room / 2);
    let known_left_out = known.len() - kept_known.len();
    if kept_known.is_empty() {
        return Ok(Linked {
            links: Vec::new(),
            known_left_out,
        });
    }
    let known_views: Vec<LinkView<'_>> = kept_known
        .iter()
        .map(|&index| known_view(index, &known[index]))
        .collect();
    let new_room = room.saturating_sub(used).max(1);
    let per_request = usize::try_from(output / LINK_REPLY_TOKENS)
        .unwrap_or(usize::MAX)
        .max(1);
    let chunks = chunks(&new, new_room, per_request, |candidate| {
        view_tokens(&new_view(candidate, &curation.candidates[candidate]))
    });

    let request = Request {
        asker,
        curation,
        known,
        kept_known: &kept_known,
        known_views: &known_views,
        header: &header,
        notes,
        system: prompt::system(Step::Linking, language, &[]),
        schema: prompt::schema(Step::Linking, language, &[]),
        should_stop,
    };
    let mut links = Vec::new();
    for chunk in chunks {
        links.extend(request.links(&chunk, OutputLimit::new(output), 0)?);
    }
    Ok(Linked {
        links: at_most_once(links, |candidate| {
            curation.candidates[candidate].closes_only()
        }),
        known_left_out,
    })
}

/// What every linking request of a run shares.
struct Request<'a> {
    asker: &'a Asker<'a>,
    curation: &'a Curation,
    known: &'a [KnownItem],
    kept_known: &'a [usize],
    known_views: &'a [LinkView<'a>],
    header: &'a str,
    notes: &'a [String],
    system: String,
    schema: JsonSchema,
    should_stop: &'a dyn Fn() -> bool,
}

impl Request<'_> {
    /// The links of the new items of `chunk`; asked again in halves, up to
    /// [`MAX_HALVINGS`] times, while the reply is still cut at the output limit after the
    /// client's raises (#174).
    fn links(
        &self,
        chunk: &[usize],
        output: OutputLimit,
        depth: u32,
    ) -> Result<Vec<Link>, JobError> {
        if (self.should_stop)() {
            return Err(JobError::stopped());
        }
        // The new items are numbered by their position in the request; the known ones
        // keep their ids.
        let new_views: Vec<LinkView<'_>> = chunk
            .iter()
            .enumerate()
            .map(|(position, &candidate)| new_view(position, &self.curation.candidates[candidate]))
            .collect();
        let user = prompt::linking_user(self.header, self.known_views, &new_views, self.notes);
        let reply = self.asker.ask::<LinkingReply>(
            prompt::messages(self.system.clone(), user),
            &self.schema,
            output,
            &prompt::check_linking,
        );
        match reply {
            Ok(reply) => Ok(reply
                .links
                .iter()
                .filter_map(|row| check(row, chunk, self.kept_known, self.curation, self.known))
                .collect()),
            Err(err)
                if err.kind == ErrorKind::Truncated && depth < MAX_HALVINGS && chunk.len() > 1 =>
            {
                let output = self.asker.halving(output, &err);
                let (first, second) = chunk.split_at(chunk.len() / 2);
                let mut links = self.links(first, output, depth + 1)?;
                links.extend(self.links(second, output, depth + 1)?);
                Ok(links)
            }
            Err(err) => Err(still_cut(Step::Linking.as_str(), err).into()),
        }
    }
}

/// The known items that fit in `room` tokens, the most recent first, given back oldest
/// first, and the tokens they take.
fn fit_known(known: &[KnownItem], room: u32) -> (Vec<usize>, u32) {
    let mut kept = Vec::new();
    let mut used = 0u32;
    for index in (0..known.len()).rev() {
        let tokens = view_tokens(&known_view(index, &known[index]));
        if used.saturating_add(tokens) > room {
            break;
        }
        used += tokens;
        kept.push(index);
    }
    kept.reverse();
    (kept, used)
}

/// `new` in consecutive requests of at most `room` tokens (a single item may pass it) and
/// at most `per_request` items. The maintenance pass sends its candidates the same way.
pub(super) fn chunks(
    new: &[usize],
    room: u32,
    per_request: usize,
    tokens: impl Fn(usize) -> u32,
) -> Vec<Vec<usize>> {
    let mut chunks: Vec<Vec<usize>> = vec![Vec::new()];
    let mut chunk_tokens = 0u32;
    for &candidate in new {
        let tokens = tokens(candidate);
        let last = &chunks[chunks.len() - 1];
        if !last.is_empty()
            && (chunk_tokens.saturating_add(tokens) > room || last.len() >= per_request)
        {
            chunks.push(Vec::new());
            chunk_tokens = 0;
        }
        chunk_tokens = chunk_tokens.saturating_add(tokens);
        let last = chunks.len() - 1;
        chunks[last].push(candidate);
    }
    chunks
}

/// The number after `prefix` in an id like `k3`, from 1.
fn position(id: &str, prefix: char) -> Option<usize> {
    let rest = id.trim().strip_prefix(prefix)?;
    rest.parse::<usize>().ok()?.checked_sub(1)
}

/// A reply row as a [`Link`], if it makes sense. `chunk` holds the new items of the
/// request, by their place in it; `kept_known` the known items sent, in order.
fn check(
    row: &LinkRow,
    chunk: &[usize],
    kept_known: &[usize],
    curation: &Curation,
    known: &[KnownItem],
) -> Option<Link> {
    let candidate = *chunk.get(position(&row.new_id, 'n')?)?;
    // A known item's id is its place among all the known items, also when the oldest
    // are left out (#186): only one that was sent can be linked.
    let known_index = position(&row.known_id, 'k')?;
    kept_known.binary_search(&known_index).ok()?;
    let new_item = &curation.candidates[candidate];
    let known_item = &known[known_index];
    if new_item.kind != known_item.kind {
        return None;
    }
    let relation = match (row.relation.trim(), new_item.kind) {
        // An action said done closes; one still open updates, whatever the model said.
        ("closes" | "updates", ItemKind::Action) if new_item.state == ItemState::Done => {
            Relation::Closes
        }
        ("closes" | "updates", ItemKind::Action) => Relation::Updates,
        ("replaces", ItemKind::Decision) => Relation::Replaces,
        _ => return None,
    };
    Some(Link {
        candidate,
        known: known_index,
        relation,
        confidence: clamp(row.confidence),
        reason: row.reason.trim().to_owned(),
    })
}

/// Each new item and each known item in at most one link, the most confident first. A
/// candidate that [only closes](ProposedItem::closes_only) never takes a known item from a
/// kept one, whatever their confidences: its closing may not be made, and the kept item
/// would have lost its link for nothing.
fn at_most_once(mut links: Vec<Link>, closes_only: impl Fn(usize) -> bool) -> Vec<Link> {
    links.sort_by(|a, b| {
        closes_only(a.candidate)
            .cmp(&closes_only(b.candidate))
            .then(b.confidence.total_cmp(&a.confidence))
    });
    let mut new = HashSet::new();
    let mut known = HashSet::new();
    links.retain(|link| new.insert(link.candidate) && known.insert(link.known));
    links.sort_by_key(|link| link.candidate);
    links
}

/// The JSON a mock reply for tests would send, kept here so the check above and the
/// reply type stay in step.
#[cfg(test)]
pub(crate) fn reply(links: &[(&str, &str, &str, f64)]) -> serde_json::Value {
    serde_json::json!({
        "links": links
            .iter()
            .map(|(new, known, relation, confidence)| serde_json::json!({
                "new_id": new,
                "known_id": known,
                "relation": relation,
                "confidence": confidence,
                "reason": "Stessa attività citata di nuovo.",
            }))
            .collect::<Vec<_>>()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curator::{Anchor, AssignmentProposal, Evidence, Folded, Verdict};

    fn item(kind: ItemKind, text: &str, state: ItemState) -> ProposedItem {
        ProposedItem {
            kind,
            text: text.into(),
            state,
            owner: None,
            due_on: None,
            decided_on: None,
            reason: None,
            supersedes: None,
            project: None,
            evidence: Evidence {
                quote: text.into(),
                anchor: Anchor::Text {
                    char_start: 0,
                    char_end: 1,
                },
                span: 0..1,
            },
            confidence: 0.9,
            verdict: None,
            also_said: Vec::new(),
            folded: Vec::new(),
            part: 0,
        }
    }

    fn known(kind: ItemKind, text: &str) -> KnownItem {
        KnownItem {
            id: crate::storage::new_id(),
            kind,
            text: text.into(),
            owner: None,
            due_on: None,
            project_id: None,
            date: "2026-11-01".into(),
        }
    }

    fn curation(candidates: Vec<ProposedItem>) -> Curation {
        Curation {
            model: "m".into(),
            prompt_version: prompt::PROMPT_VERSION.into(),
            parts: 1,
            halvings: 0,
            assignment: AssignmentProposal::default(),
            people: vec![],
            candidates,
            unsupported: vec![],
            folded: Folded::default(),
            copies: crate::curator::Copies::default(),
        }
    }

    fn row(new: &str, known: &str, relation: &str, confidence: f64) -> LinkRow {
        LinkRow {
            new_id: new.into(),
            known_id: known.into(),
            relation: relation.into(),
            confidence,
            reason: "Stessa cosa.".into(),
        }
    }

    #[test]
    fn links_are_checked() {
        let curation = curation(vec![
            item(
                ItemKind::Action,
                "Ho inviato il preventivo.",
                ItemState::Done,
            ),
            item(
                ItemKind::Action,
                "Invio il preventivo entro venerdì.",
                ItemState::Open,
            ),
            item(ItemKind::Decision, "Usiamo Postgres.", ItemState::Active),
        ]);
        let known = vec![
            known(ItemKind::Action, "Inviare il preventivo."),
            known(ItemKind::Decision, "Usiamo MySQL."),
        ];
        let chunk = [0, 1, 2];
        let kept = [0, 1];
        let at = |r: &LinkRow| check(r, &chunk, &kept, &curation, &known);
        // A done action that "updates" closes; an open one that "closes" updates.
        assert_eq!(
            at(&row("n1", "k1", "updates", 0.9)).unwrap().relation,
            Relation::Closes
        );
        assert_eq!(
            at(&row("n2", "k1", "closes", 0.9)).unwrap().relation,
            Relation::Updates
        );
        assert_eq!(
            at(&row("n3", "k2", "replaces", 0.9)).unwrap().relation,
            Relation::Replaces
        );
        // Kinds must match, relations must fit, ids must exist.
        assert!(at(&row("n1", "k2", "closes", 0.9)).is_none());
        assert!(at(&row("n3", "k2", "closes", 0.9)).is_none());
        assert!(at(&row("n4", "k1", "closes", 0.9)).is_none());
        assert!(at(&row("n1", "k0", "closes", 0.9)).is_none());
        assert!(at(&row("x1", "k1", "closes", 0.9)).is_none());
    }

    #[test]
    fn each_item_is_linked_once() {
        let link = |candidate, known, confidence| Link {
            candidate,
            known,
            relation: Relation::Closes,
            confidence,
            reason: String::new(),
        };
        let links = at_most_once(
            vec![link(0, 0, 0.6), link(1, 0, 0.9), link(0, 1, 0.8)],
            |_| false,
        );
        assert_eq!(links, vec![link(0, 1, 0.8), link(1, 0, 0.9)]);
    }

    /// #373: a candidate that only closes never takes a known item from a kept one,
    /// whatever their confidences. As for any candidate, a link it lost still counts as its
    /// one link, so it takes no other.
    #[test]
    fn a_candidate_that_only_closes_never_takes_a_known_item_from_a_kept_one() {
        let link = |candidate, known, confidence| Link {
            candidate,
            known,
            relation: Relation::Closes,
            confidence,
            reason: String::new(),
        };
        // Candidate 0 only closes; 1 and 2 are kept.
        let closes_only = |candidate: usize| candidate == 0;
        let links = at_most_once(
            vec![link(0, 0, 0.95), link(1, 0, 0.5), link(0, 1, 0.9)],
            closes_only,
        );
        assert_eq!(links, vec![link(1, 0, 0.5)]);
        // Among kept ones the most confident still wins.
        let links = at_most_once(
            vec![link(0, 0, 0.95), link(1, 0, 0.5), link(2, 0, 0.7)],
            closes_only,
        );
        assert_eq!(links, vec![link(2, 0, 0.7)]);
        // Alone on its known item, it keeps its link.
        let links = at_most_once(vec![link(0, 1, 0.9), link(1, 0, 0.5)], closes_only);
        assert_eq!(links, vec![link(0, 1, 0.9), link(1, 0, 0.5)]);
    }

    #[test]
    fn only_kept_decisions_and_actions_are_linked() {
        let mut dropped = item(ItemKind::Action, "Forse ci penso.", ItemState::Open);
        dropped.verdict = Some(Verdict {
            keep: false,
            reason: "Nessun impegno.".into(),
            confidence: 0.9,
        });
        let curation = curation(vec![
            item(ItemKind::Requirement, "Serve SSO.", ItemState::Active),
            dropped,
            item(ItemKind::Action, "Preparo la demo.", ItemState::Open),
        ]);
        assert_eq!(linkable(&curation), vec![2]);
    }

    /// #373 (#273): a closed action with no named owner that the filter dropped is still
    /// looked at, to close a known action; an open one with no owner, or a closed one with
    /// an owner, that the filter dropped is not. None of them is an item of its own.
    #[test]
    fn a_dropped_closed_action_with_no_owner_is_linked() {
        let dropped = |text: &str, state: ItemState, owner: Option<Owner>| {
            let mut item = item(ItemKind::Action, text, state);
            item.owner = owner;
            item.verdict = Some(Verdict {
                keep: false,
                reason: "Nessun responsabile.".into(),
                confidence: 0.9,
            });
            item
        };
        let mut kept_closed = item(ItemKind::Action, "Il verbale è partito.", ItemState::Done);
        kept_closed.verdict = Some(Verdict {
            keep: true,
            reason: "Fatto.".into(),
            confidence: 0.9,
        });
        let curation = curation(vec![
            dropped("I kit sono arrivati.", ItemState::Done, None),
            dropped("La pagina va aggiornata.", ItemState::Open, None),
            dropped(
                "Forse l'ho già fatto.",
                ItemState::Done,
                Some(Owner::Named("Sara".into())),
            ),
            kept_closed,
        ]);
        assert_eq!(linkable(&curation), vec![0, 3]);
        assert!(curation.candidates[0].closes_only());
        assert!(!curation.candidates[1].closes_only());
        assert!(!curation.candidates[2].closes_only());
        // A kept one is linked as before, not as one that only closes.
        assert!(!curation.candidates[3].closes_only());
        assert_eq!(curation.items().count(), 1);
    }

    #[test]
    fn new_items_are_sent_within_the_room_and_the_reply_limit() {
        let new: Vec<usize> = (0..50).collect();
        // The reply limit: the default output allows 20 items per request.
        let per_request = (LINKING_OUTPUT_TOKENS / LINK_REPLY_TOKENS) as usize;
        assert_eq!(per_request, 20);
        let sizes: Vec<usize> = chunks(&new, 100_000, per_request, |_| 30)
            .iter()
            .map(Vec::len)
            .collect();
        assert_eq!(sizes, [20, 20, 10]);
        // The room: 100 tokens hold three items of 30.
        let sizes: Vec<usize> = chunks(&new[..7], 100, per_request, |_| 30)
            .iter()
            .map(Vec::len)
            .collect();
        assert_eq!(sizes, [3, 3, 1]);
        // An item larger than the room goes alone.
        assert_eq!(chunks(&[0, 1], 10, 20, |_| 30), [vec![0], vec![1]]);
    }

    #[test]
    fn known_items_without_room_are_counted() {
        let known: Vec<KnownItem> = (0..4)
            .map(|i| known(ItemKind::Action, &format!("Attività numero {i}.")))
            .collect();
        let one = view_tokens(&known_view(3, &known[3]));
        // Room for the two most recent ones.
        let (kept, used) = fit_known(&known, 2 * one + 1);
        assert_eq!(kept, [2, 3]);
        assert_eq!(used, 2 * one);
        // No room for any: the linking step links nothing and reports all four.
        let (kept, used) = fit_known(&known, one - 1);
        assert!(kept.is_empty());
        assert_eq!(used, 0);
    }

    #[test]
    fn a_link_goes_to_the_known_item_shown_with_that_id_when_some_are_left_out() {
        // Five known actions, room for the three most recent: they are sent as k3, k4
        // and k5, the ids of their place among all five (#186).
        let known: Vec<KnownItem> = (0..5)
            .map(|i| known(ItemKind::Action, &format!("Attività numero {i}.")))
            .collect();
        let one = view_tokens(&known_view(4, &known[4]));
        let (kept, _) = fit_known(&known, 3 * one + 1);
        assert_eq!(kept, [2, 3, 4]);
        let ids: Vec<String> = kept
            .iter()
            .map(|&index| match known_view(index, &known[index]) {
                LinkView::Action { id, .. } | LinkView::Decision { id, .. } => id,
            })
            .collect();
        assert_eq!(ids, ["k3", "k4", "k5"]);

        let curation = curation(vec![item(
            ItemKind::Action,
            "Ho finito l'attività numero 2.",
            ItemState::Done,
        )]);
        let chunk = [0];
        let at = |r: &LinkRow| check(r, &chunk, &kept, &curation, &known);
        // The oldest one sent is the one linked, not the one two places further.
        let link = at(&row("n1", "k3", "closes", 0.9)).unwrap();
        assert_eq!(link.known, 2);
        assert_eq!(at(&row("n1", "k5", "closes", 0.9)).unwrap().known, 4);
        // An item that was not sent cannot be linked: the link is dropped.
        assert!(at(&row("n1", "k1", "closes", 0.9)).is_none());
        assert!(at(&row("n1", "k2", "closes", 0.9)).is_none());
        assert!(at(&row("n1", "k6", "closes", 0.9)).is_none());
    }

    #[test]
    fn linking_without_room_reports_the_known_items_left_out() {
        use crate::providers::{Client, ClientConfig, TaskModelClient};
        use crate::storage::{ModelLimits, ModelPrices, ModelTask, Provider, ProviderModel};
        // A context so small that not even the most recent known item fits: no request
        // is sent (nothing listens at the address), and the count comes back.
        let limits = ModelLimits {
            context_tokens: Some(1_000),
            max_output_tokens: None,
        };
        let provider_id = crate::storage::new_id();
        let model = TaskModelClient {
            task: ModelTask::Extraction,
            provider: Provider {
                id: provider_id,
                name: "Mock".into(),
                base_url: "http://127.0.0.1:9".into(),
                key_ref: None,
                catalog_fetched_at: None,
                created_at: 0,
                updated_at: 0,
            },
            model: ProviderModel {
                provider_id,
                model_id: "m".into(),
                listed: true,
                catalog: limits,
                overrides: ModelLimits::default(),
                prices: ModelPrices::default(),
                reasoning_effort: None,
                updated_at: 0,
            },
            client: Client::new("http://127.0.0.1:9", None, ClientConfig::default()),
        };
        let source = SourceText::from_text(
            super::super::SourceType::Meeting,
            "2026-11-02",
            "it",
            "Paola: il preventivo è partito ieri.",
        );
        let curation = curation(vec![item(
            ItemKind::Action,
            "Ho inviato il preventivo.",
            ItemState::Done,
        )]);
        let known: Vec<KnownItem> = (0..3)
            .map(|i| known(ItemKind::Action, &format!("Inviare il preventivo {i}.")))
            .collect();
        let asker = Asker {
            model: &model,
            replies: &crate::curator::NoReplies,
            halvings: &std::cell::Cell::new(0),
        };
        let linked = link(&asker, &source, &curation, &known, &[], &|| false).unwrap();
        assert!(linked.links.is_empty());
        assert_eq!(linked.known_left_out, 3);
    }

    #[test]
    fn mock_replies_pass_the_check() {
        let value = reply(&[("n1", "k1", "closes", 0.9)]);
        assert!(prompt::check_linking(&value).is_ok());
    }
}
