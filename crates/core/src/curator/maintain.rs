//! The curator's maintenance pass, the `maintain` job (issue #88): it looks over the
//! whole knowledge for what a run on one source cannot see, and asks the user about it.
//! It never changes anything on its own: everything it finds becomes a doubt.
//!
//! - **Duplicate people** (`same_person`) and **duplicate projects** (`same_project`):
//!   two records that may be the same, with the quotes of both. Answering "yes" merges
//!   one into the other.
//! - **Decisions that conflict** (`replace_decision`): two decisions in force in the same
//!   project where the newer may replace the older.
//! - **Stale actions** (`close_action`): an action open for [`STALE_ACTION_DAYS`] days
//!   without a new quote or a change by the user, while its project (or, without one,
//!   the library) has had newer sources. The doubt asks whether it is still open: `open`
//!   keeps it open and starts the count again, `done` and `dropped` close it that way.
//!
//! How it finds them, so the cost stays bounded:
//!
//! 1. **Deterministic candidates**, without the model: names and aliases that are the
//!    same, one inside the other, spelled alike or with the same surname; shared projects
//!    and roles count for, being quoted in the same source and different roles against.
//!    Decisions of the same project sharing enough words. At most
//!    [`MAX_PEOPLE_CANDIDATES`], [`MAX_PROJECT_CANDIDATES`] and
//!    [`MAX_CONFLICT_CANDIDATES`] per pass, the most likely first.
//! 2. **A model check** of the candidates that are not certain, with the model of the
//!    `extraction` task, in one call for up to [`CANDIDATES_PER_REQUEST`] of them, as
//!    many as fit the model's context window with the reply; a reply still cut at the
//!    output limit after the client's raises is asked again in halves (#174). A
//!    candidate the model rejects is remembered (`maintenance_check`) and checked again
//!    only when what the model read changes. Exact duplicates (the same name, the alias
//!    of a project) and stale actions need no model.
//! 3. **Without an `extraction` model** (none chosen, no key) the pass does only what
//!    needs no model and leaves the rest for a later pass: it does not fail.
//!
//! The user's decisions win: a merge or a replacement the user refused in a doubt
//! (answered "no", skipped, or still open), a merge the user undid (in either
//! direction), and a change whose fingerprint the user undid or whose record the user
//! removed ([`Library::preview_change`]) are never proposed again.
//!
//! **When it runs** ([`Maintain::pass_due`]): at most once every
//! [`MAINTAIN_INTERVAL_MS`] when sources were curated since the last pass, or sooner after
//! [`MAINTAIN_AFTER_CURATIONS`] curations; only when nothing else is due or running and
//! nothing is being recorded. There is never more than one pass queued or running.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::apply::proposed;
use super::fold_name;
use super::prompt::{self, MAINTENANCE_PROMPT_VERSION, MaintenanceReply};
use crate::jobs::{JobContext, JobError, JobHandler};
use crate::providers::{
    self, ClientConfig, ErrorKind, JsonSchema, OutputLimit, SecretStore, TaskModelClient, budget,
    estimate_tokens, reply_tokens, usable_room,
};
use crate::storage::{
    Actor, ChangeOutcome, DAY_MS, DoubtKind, DoubtOption, DoubtQuestion, DoubtState, Evidence,
    Fields, Id, ItemKind, ItemProfile, ItemState, Job, JobKind, Library, ModelTask, NewChange,
    NewDoubt, NewEvidence, Operation, PersonProfile, ProjectProfile, ProposedChange, Result,
    SkipReason, TargetKind, Timestamp, date_of,
};

/// Longest time between two passes, when sources were curated meanwhile.
pub const MAINTAIN_INTERVAL_MS: i64 = DAY_MS;
/// Curations after which a pass runs without waiting for [`MAINTAIN_INTERVAL_MS`].
pub const MAINTAIN_AFTER_CURATIONS: usize = 20;
/// Days an open action can go without news before the pass asks whether it is done.
pub const STALE_ACTION_DAYS: i64 = 30;

/// Pairs of people looked at per pass. A pair the model dismissed, with what it would
/// read now, takes no place: the next one does (B8).
pub const MAX_PEOPLE_CANDIDATES: usize = 8;
/// Pairs of projects looked at per pass, likewise.
pub const MAX_PROJECT_CANDIDATES: usize = 4;
/// Pairs of decisions looked at per pass, likewise.
pub const MAX_CONFLICT_CANDIDATES: usize = 6;
/// Stale actions asked about per pass.
pub const MAX_STALE_ACTIONS: usize = 10;
/// Candidates sent to the model in one request.
pub const CANDIDATES_PER_REQUEST: usize = 10;
/// Longest maintenance reply asked for, in tokens.
pub const MAINTENANCE_OUTPUT_TOKENS: u32 = 2048;

/// Likeness from which a pair is a candidate.
const CANDIDATE_SCORE: f64 = 0.55;
/// Likeness from which a pair of people or projects is asked about without the model.
const STRONG_SCORE: f64 = 0.9;
/// Share of words two decisions must have in common to be compared.
const CONFLICT_OVERLAP: f64 = 0.25;
/// Confidence of a stale-action doubt: the pass does not know, it asks.
const STALE_CONFIDENCE: f64 = 0.5;
/// The answer to a stale-action doubt that keeps the action open.
pub const STALE_OPEN: &str = "open";
/// Quotes of each record shown to the model and on the doubt.
const QUOTES_PER_RECORD: usize = 2;
/// Characters of a quote sent to the model.
const QUOTE_CHARS: usize = 300;
/// Source titles of a project shown to the model.
const TITLES_PER_PROJECT: usize = 3;

/// What a candidate asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Check {
    SamePerson,
    SameProject,
    /// The newer decision may replace the older one.
    ConflictingDecisions,
}

impl Check {
    /// The name in the prompt and in the subjects of `maintenance_check`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SamePerson => "same_person",
            Self::SameProject => "same_project",
            Self::ConflictingDecisions => "conflicting_decisions",
        }
    }
}

/// Two records the pass may ask about.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub check: Check,
    /// The record that goes: merged into `keep`, or the older decision, replaced.
    pub drop: Id,
    /// The record that stays: the one merged into, or the newer decision.
    pub keep: Id,
    /// How likely it is, from the deterministic signals.
    pub score: f64,
}

impl Candidate {
    /// What is checked, the same whichever record goes.
    pub fn subject(&self) -> String {
        subject(self.check, self.drop, self.keep)
    }

    /// Asked about without the model.
    fn certain(&self) -> bool {
        self.check != Check::ConflictingDecisions && self.score >= STRONG_SCORE
    }
}

fn subject(check: Check, a: Id, b: Id) -> String {
    let (low, high) = if a <= b { (a, b) } else { (b, a) };
    format!("{} {low} {high}", check.as_str())
}

/// What a pass did, for the log and the tests.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MaintenanceReport {
    /// Doubts asked, by kind.
    pub same_person: usize,
    pub same_project: usize,
    pub replace_decision: usize,
    pub close_action: usize,
    /// Candidates sent to the model.
    pub checked: usize,
    /// Candidates the model found nothing to ask about.
    pub dismissed: usize,
    /// Candidates left for a pass with a model.
    pub waiting: usize,
    /// Candidates left out because the user refused that change before.
    pub refused: usize,
    /// Earlier doubts of the pass that no longer apply.
    pub obsolete: usize,
    /// Requests split in two because their reply was still cut at the output limit after
    /// the client's raises.
    pub halvings: u32,
}

impl MaintenanceReport {
    /// Doubts asked in all.
    pub fn doubts(&self) -> usize {
        self.same_person + self.same_project + self.replace_decision + self.close_action
    }
}

// Names.

fn words(name: &str) -> Vec<String> {
    fold_name(name)
        .split(' ')
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Edit distance of two words, in characters.
fn edit_distance(a: &str, b: &str) -> usize {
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

/// Two words that may be the same: equal, an initial of the other, or spelled alike.
fn words_close(a: &str, b: &str) -> bool {
    let (la, lb) = (a.chars().count(), b.chars().count());
    a == b
        || (la == 1 && b.starts_with(a))
        || (lb == 1 && a.starts_with(b))
        || (la >= 4 && lb >= 4 && {
            let distance = edit_distance(a, b) as f64;
            1.0 - distance / la.max(lb) as f64 >= 0.7
        })
}

/// How alike two names are, from 0 to 1: the same words (1), one inside the other (0.7),
/// spelled alike word by word (0.65), or the same surname (0.4).
pub fn name_likeness(a: &[String], b: &[String]) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let (mut sorted_a, mut sorted_b) = (a.to_vec(), b.to_vec());
    sorted_a.sort_unstable();
    sorted_b.sort_unstable();
    if sorted_a == sorted_b {
        return 1.0;
    }
    let set_a: HashSet<&String> = a.iter().collect();
    let set_b: HashSet<&String> = b.iter().collect();
    if set_a.is_subset(&set_b) || set_b.is_subset(&set_a) {
        return 0.7;
    }
    if a.len() == b.len() && a.iter().zip(b).all(|(x, y)| words_close(x, y)) {
        return 0.65;
    }
    let (last_a, last_b) = (&a[a.len() - 1], &b[b.len() - 1]);
    if a.len() >= 2 && b.len() >= 2 && last_a == last_b && last_a.chars().count() >= 3 {
        return 0.4;
    }
    0.0
}

/// How alike two people's names are. Two full names with different surnames are two
/// people; a match through an alias (often a first name the curator added) counts at
/// most as one name inside the other.
fn person_likeness(a: &PersonProfile, b: &PersonProfile) -> f64 {
    let (name_a, name_b) = (words(&a.person.name), words(&b.person.name));
    if name_a.len() >= 2
        && name_b.len() >= 2
        && !words_close(&name_a[name_a.len() - 1], &name_b[name_b.len() - 1])
    {
        return 0.0;
    }
    let mut best = name_likeness(&name_a, &name_b);
    let aliases = |p: &PersonProfile| -> Vec<Vec<String>> {
        p.person.aliases.iter().map(|a| words(a)).collect()
    };
    let (aliases_a, aliases_b) = (aliases(a), aliases(b));
    for x in std::iter::once(&name_a).chain(&aliases_a) {
        for y in std::iter::once(&name_b).chain(&aliases_b) {
            if std::ptr::eq(x, &name_a) && std::ptr::eq(y, &name_b) {
                continue;
            }
            best = best.max(name_likeness(x, y).min(0.7));
        }
    }
    best
}

/// How alike two projects' names and aliases are.
fn project_likeness(a: &ProjectProfile, b: &ProjectProfile) -> f64 {
    let names = |p: &ProjectProfile| -> Vec<Vec<String>> {
        std::iter::once(&p.project.name)
            .chain(&p.project.aliases)
            .map(|n| words(n))
            .collect()
    };
    let (names_a, names_b) = (names(a), names(b));
    let mut best: f64 = 0.0;
    for x in &names_a {
        for y in &names_b {
            best = best.max(name_likeness(x, y));
        }
    }
    best
}

fn shares<T: PartialEq>(a: &[T], b: &[T]) -> bool {
    a.iter().any(|x| b.contains(x))
}

/// Pairs of people who may be the same person, the most likely first, all of them (the
/// pass keeps [`MAX_PEOPLE_CANDIDATES`]). `blocked` holds the subjects not to propose.
pub fn person_candidates(people: &[PersonProfile], blocked: &HashSet<String>) -> Vec<Candidate> {
    let mut out = Vec::new();
    for (i, a) in people.iter().enumerate() {
        for b in &people[i + 1..] {
            if a.person.name.trim().is_empty() || b.person.name.trim().is_empty() {
                continue;
            }
            let likeness = person_likeness(a, b);
            if likeness <= 0.0 {
                continue;
            }
            let mut score = likeness;
            if shares(&a.projects, &b.projects) {
                score += 0.15;
            }
            let (role_a, role_b) = (fold_name(&a.person.role), fold_name(&b.person.role));
            if !role_a.is_empty() && !role_b.is_empty() {
                score += if role_a == role_b { 0.15 } else { -0.2 };
            }
            // Two people quoted in the same source are two people.
            if shares(&a.sources, &b.sources) {
                score -= 0.5;
            }
            if score < CANDIDATE_SCORE {
                continue;
            }
            // The user always stays; otherwise the person quoted in more sources, and on
            // a tie the one known first.
            let rank = |p: &PersonProfile| {
                (
                    !p.person.is_me,
                    std::cmp::Reverse(p.sources.len()),
                    p.person.created_at,
                    p.person.id,
                )
            };
            let (keep, drop) = if rank(a) <= rank(b) { (a, b) } else { (b, a) };
            let candidate = Candidate {
                check: Check::SamePerson,
                drop: drop.person.id,
                keep: keep.person.id,
                score,
            };
            if !blocked.contains(&candidate.subject()) {
                out.push(candidate);
            }
        }
    }
    best_first(out)
}

/// Pairs of projects that may be the same project, the most likely first, all of them
/// (the pass keeps [`MAX_PROJECT_CANDIDATES`]).
pub fn project_candidates(
    projects: &[ProjectProfile],
    blocked: &HashSet<String>,
) -> Vec<Candidate> {
    let mut out = Vec::new();
    for (i, a) in projects.iter().enumerate() {
        for b in &projects[i + 1..] {
            let likeness = project_likeness(a, b);
            if likeness <= 0.0 {
                continue;
            }
            let mut score = likeness;
            if shares(&a.people, &b.people) {
                score += 0.15;
            }
            if score < CANDIDATE_SCORE {
                continue;
            }
            // The project with more sources stays; on a tie, the older one.
            let rank = |p: &ProjectProfile| {
                (
                    std::cmp::Reverse(p.sources.len()),
                    p.project.created_at,
                    p.project.id,
                )
            };
            let (keep, drop) = if rank(a) <= rank(b) { (a, b) } else { (b, a) };
            let candidate = Candidate {
                check: Check::SameProject,
                drop: drop.project.id,
                keep: keep.project.id,
                score,
            };
            if !blocked.contains(&candidate.subject()) {
                out.push(candidate);
            }
        }
    }
    best_first(out)
}

/// The words of a decision that say what it is about: four letters or more.
fn content_words(text: &str) -> HashSet<String> {
    words(text)
        .into_iter()
        .filter(|w| w.chars().count() >= 4)
        .collect()
}

/// When a decision was taken, to tell the older from the newer: its date, then the
/// date of its first source, then its creation.
fn decided(profile: &ItemProfile) -> (String, Timestamp, Timestamp) {
    (
        profile.item.decided_on.clone().unwrap_or_default(),
        profile.sources.first().map_or(0, |(_, at)| *at),
        profile.item.created_at,
    )
}

/// Pairs of decisions in force in the same project that may conflict, the most similar
/// first, all of them (the pass keeps [`MAX_CONFLICT_CANDIDATES`]). Decisions first said
/// in the same source are left to the run on that source.
pub fn conflict_candidates(decisions: &[ItemProfile], blocked: &HashSet<String>) -> Vec<Candidate> {
    let mut out = Vec::new();
    for (i, a) in decisions.iter().enumerate() {
        for b in &decisions[i + 1..] {
            if a.item.project_id.is_none() || a.item.project_id != b.item.project_id {
                continue;
            }
            if let (Some((sa, _)), Some((sb, _))) = (a.sources.first(), b.sources.first())
                && sa == sb
            {
                continue;
            }
            let (wa, wb) = (content_words(&a.item.text), content_words(&b.item.text));
            let union = wa.union(&wb).count();
            if union == 0 {
                continue;
            }
            let overlap = wa.intersection(&wb).count() as f64 / union as f64;
            if overlap < CONFLICT_OVERLAP {
                continue;
            }
            let (older, newer) = if decided(a) <= decided(b) {
                (a, b)
            } else {
                (b, a)
            };
            let candidate = Candidate {
                check: Check::ConflictingDecisions,
                drop: older.item.id,
                keep: newer.item.id,
                score: overlap,
            };
            if !blocked.contains(&candidate.subject()) {
                out.push(candidate);
            }
        }
    }
    best_first(out)
}

fn best_first(mut candidates: Vec<Candidate>) -> Vec<Candidate> {
    candidates.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.subject().cmp(&b.subject()))
    });
    candidates
}

/// The most candidates of a check a pass looks at.
fn max_candidates(check: Check) -> usize {
    match check {
        Check::SamePerson => MAX_PEOPLE_CANDIDATES,
        Check::SameProject => MAX_PROJECT_CANDIDATES,
        Check::ConflictingDecisions => MAX_CONFLICT_CANDIDATES,
    }
}

// What the pass reads.

/// The doubts asked before, as the pass needs them.
#[derive(Default)]
struct Asked {
    /// Subjects of merges and replacements asked about, in any state but obsolete.
    subjects: HashSet<String>,
    /// Actions with an open `close_action` doubt.
    open_actions: HashSet<Id>,
    /// When each action was last asked about (answered or skipped): it counts as news.
    actions_asked_at: HashMap<Id, Timestamp>,
}

fn id_value(value: Option<&Value>) -> Option<Id> {
    value
        .and_then(Value::as_str)
        .and_then(|text| Id::parse_str(text).ok())
}

impl Asked {
    fn read(library: &Library) -> Result<Self> {
        let mut asked = Self::default();
        for (kind, check) in [
            (DoubtKind::SamePerson, Check::SamePerson),
            (DoubtKind::SameProject, Check::SameProject),
        ] {
            for doubt in library.doubts_of_kind(kind)? {
                if doubt.state == DoubtState::Obsolete {
                    continue;
                }
                for change in doubt.question.options.iter().flat_map(|o| &o.changes) {
                    if change.operation == Operation::Merge
                        && let (Some(from), Some(into)) = (
                            change.target_id,
                            id_value(change.after.get("merged_into_id")),
                        )
                    {
                        asked.subjects.insert(subject(check, from, into));
                    }
                }
            }
        }
        for doubt in library.doubts_of_kind(DoubtKind::ReplaceDecision)? {
            if doubt.state == DoubtState::Obsolete {
                continue;
            }
            for change in doubt.question.options.iter().flat_map(|o| &o.changes) {
                if let (Some(old), Some(new)) = (
                    change.target_id,
                    id_value(change.after.get("replaced_by_id")),
                ) {
                    asked
                        .subjects
                        .insert(subject(Check::ConflictingDecisions, old, new));
                }
            }
        }
        for doubt in library.doubts_of_kind(DoubtKind::CloseAction)? {
            let closes: Vec<Id> = doubt
                .question
                .options
                .iter()
                .flat_map(|o| &o.changes)
                .filter(|c| c.operation == Operation::Close)
                .filter_map(|c| c.target_id)
                .collect();
            for action in closes {
                match doubt.state {
                    DoubtState::Open => {
                        asked.open_actions.insert(action);
                    }
                    DoubtState::Answered | DoubtState::Skipped => {
                        let at = doubt.answered_at.unwrap_or(doubt.created_at);
                        let entry = asked.actions_asked_at.entry(action).or_insert(at);
                        *entry = (*entry).max(at);
                    }
                    DoubtState::Obsolete => {}
                }
            }
        }
        for (kind, check) in [
            (TargetKind::Person, Check::SamePerson),
            (TargetKind::Project, Check::SameProject),
        ] {
            for (from, into) in library.merges_undone_by_user(kind)? {
                asked.subjects.insert(subject(check, from, into));
            }
        }
        Ok(asked)
    }
}

/// Everything a pass found, before the model.
struct Plan {
    people: HashMap<Id, PersonProfile>,
    projects: HashMap<Id, ProjectProfile>,
    decisions: HashMap<Id, ItemProfile>,
    candidates: Vec<Candidate>,
    stale: Vec<ItemProfile>,
    /// Names of every project, by id, for the views.
    project_names: HashMap<Id, String>,
    /// Titles of the sources of the candidate projects.
    titles: HashMap<Id, String>,
    /// The offset of the user's time zone at a time, in minutes.
    utc_offset_minutes: fn(Timestamp) -> i32,
}

impl Plan {
    /// `YYYY-MM-DD` of a time in the user's time zone.
    fn date_of(&self, at: Timestamp) -> String {
        date_of(at, (self.utc_offset_minutes)(at))
    }

    fn gather(library: &Library, utc_offset_minutes: fn(Timestamp) -> i32) -> Result<Self> {
        let now = library.now();
        let asked = Asked::read(library)?;
        let people = library.person_profiles()?;
        let projects = library.project_profiles()?;
        let decisions = library.item_profiles(ItemKind::Decision, ItemState::Active)?;

        let mut candidates = person_candidates(&people, &asked.subjects);
        candidates.extend(project_candidates(&projects, &asked.subjects));
        candidates.extend(conflict_candidates(&decisions, &asked.subjects));

        // A deadline is a date of the user's calendar, as the header of the source gave
        // it to the model: compared with the user's today, not UTC's (B15).
        let today = date_of(now, utc_offset_minutes(now));
        let mut stale = Vec::new();
        for action in library.item_profiles(ItemKind::Action, ItemState::Open)? {
            let id = action.item.id;
            if asked.open_actions.contains(&id)
                || action
                    .item
                    .due_on
                    .as_deref()
                    .is_some_and(|due| due >= today.as_str())
            {
                continue;
            }
            let news = asked
                .actions_asked_at
                .get(&id)
                .map_or(action.last_news, |at| (*at).max(action.last_news));
            if now - news < STALE_ACTION_DAYS * DAY_MS {
                continue;
            }
            let project = match action.item.project_id {
                Some(project) => Some(library.project_root(project)?),
                None => None,
            };
            if library.sources_after(project, news)? == 0 {
                continue;
            }
            stale.push((news, action));
        }
        stale.sort_by_key(|(news, action)| (*news, action.item.id));
        stale.truncate(MAX_STALE_ACTIONS);

        let mut project_names = HashMap::new();
        for project in library.projects()? {
            project_names.insert(project.id, project.name);
        }
        Ok(Self {
            people: people.into_iter().map(|p| (p.person.id, p)).collect(),
            projects: projects.into_iter().map(|p| (p.project.id, p)).collect(),
            decisions: decisions.into_iter().map(|d| (d.item.id, d)).collect(),
            candidates,
            stale: stale.into_iter().map(|(_, action)| action).collect(),
            project_names,
            titles: HashMap::new(),
            utc_offset_minutes,
        })
    }

    /// Reads the titles the model sees for the projects of a candidate.
    fn read_titles(&mut self, library: &Library, candidate: &Candidate) -> Result<()> {
        if candidate.check != Check::SameProject {
            return Ok(());
        }
        for id in [candidate.drop, candidate.keep] {
            let Some(profile) = self.projects.get(&id) else {
                continue;
            };
            for &source in profile.sources.iter().take(TITLES_PER_PROJECT) {
                if let std::collections::hash_map::Entry::Vacant(entry) = self.titles.entry(source)
                {
                    entry.insert(library.source(source)?.title);
                }
            }
        }
        Ok(())
    }

    fn quotes(evidence: &[Evidence]) -> Vec<String> {
        evidence
            .iter()
            .rev()
            .take(QUOTES_PER_RECORD)
            .rev()
            .map(|e| e.quote.chars().take(QUOTE_CHARS).collect())
            .collect()
    }

    /// A record as the model reads it.
    fn record(&self, check: Check, id: Id) -> Value {
        match check {
            Check::SamePerson => {
                let Some(p) = self.people.get(&id) else {
                    return Value::Null;
                };
                let projects: Vec<&str> = p
                    .projects
                    .iter()
                    .filter_map(|id| self.project_names.get(id).map(String::as_str))
                    .collect();
                json!({
                    "name": p.person.name,
                    "aliases": p.person.aliases,
                    "role": (!p.person.role.trim().is_empty()).then_some(&p.person.role),
                    "projects": projects,
                    "quotes": Self::quotes(&p.quotes),
                })
            }
            Check::SameProject => {
                let Some(p) = self.projects.get(&id) else {
                    return Value::Null;
                };
                let titles: Vec<&str> = p
                    .sources
                    .iter()
                    .take(TITLES_PER_PROJECT)
                    .filter_map(|id| self.titles.get(id).map(String::as_str))
                    .filter(|t| !t.trim().is_empty())
                    .collect();
                json!({
                    "name": p.project.name,
                    "aliases": p.project.aliases,
                    "description": p.project.description,
                    "sources": titles,
                })
            }
            Check::ConflictingDecisions => {
                let Some(d) = self.decisions.get(&id) else {
                    return Value::Null;
                };
                let date = d
                    .item
                    .decided_on
                    .clone()
                    .or_else(|| d.sources.first().map(|(_, at)| self.date_of(*at)));
                json!({
                    "text": d.item.text,
                    "date": date,
                    "quotes": Self::quotes(&d.quotes),
                })
            }
        }
    }

    /// Keeps the most likely candidates of each check, up to its maximum, leaving out
    /// those `model` dismissed (`checks`, see [`Library::maintenance_checks`]) and would
    /// read the same about now: a candidate dismissed before does not take the place of
    /// one never checked (B8). Reads the source titles of the candidates it looks at.
    fn keep_room(
        &mut self,
        library: &Library,
        model: Option<&str>,
        checks: &HashMap<String, String>,
    ) -> Result<()> {
        let mut kept: HashMap<Check, usize> = HashMap::new();
        for candidate in std::mem::take(&mut self.candidates) {
            let count = kept.entry(candidate.check).or_default();
            if *count >= max_candidates(candidate.check) {
                continue;
            }
            self.read_titles(library, &candidate)?;
            if let Some(model) = model
                && !candidate.certain()
            {
                let view = CandidateView {
                    id: String::new(),
                    check: candidate.check.as_str(),
                    a: self.record(candidate.check, candidate.drop),
                    b: self.record(candidate.check, candidate.keep),
                };
                if checks.get(&candidate.subject()) == Some(&basis(model, &view)) {
                    continue;
                }
            }
            *kept.entry(candidate.check).or_default() += 1;
            self.candidates.push(candidate);
        }
        Ok(())
    }
}

/// A candidate as the model reads it: `a` is the record that goes (the older decision),
/// `b` the one that stays.
#[derive(Debug, Clone, Serialize)]
struct CandidateView {
    id: String,
    check: &'static str,
    a: Value,
    b: Value,
}

/// Hash of the model, the prompt version and what the model reads about a candidate.
fn basis(model: &str, view: &CandidateView) -> String {
    let content = json!({
        "model": model,
        "prompt": MAINTENANCE_PROMPT_VERSION,
        "check": view.check,
        "a": view.a,
        "b": view.b,
    });
    let digest = Sha256::digest(content.to_string().as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The model's verdict on a candidate.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Verdict {
    matches: bool,
    confidence: f64,
}

/// Asks the model about `views`: at most [`CANDIDATES_PER_REQUEST`] at a time, and no
/// more than fit the model's context window with the reply (a candidate larger than that
/// goes alone). Also returns how many requests were halved because their reply was still
/// cut after the client's raises.
fn check_with_model(
    model: &TaskModelClient,
    language: &str,
    views: &[CandidateView],
    should_stop: &dyn Fn() -> bool,
) -> std::result::Result<(HashMap<String, Verdict>, u32), JobError> {
    let limits = model.limits();
    let context = budget::context_tokens(limits)?;
    let output = reply_tokens(limits, MAINTENANCE_OUTPUT_TOKENS)?;
    let system = prompt::maintenance_system(language);
    let schema = prompt::maintenance_schema(language);
    let overhead = estimate_tokens(&system)
        .saturating_add(estimate_tokens(&schema.schema.to_string()))
        .saturating_add(budget::allowance::MAINTENANCE);
    let room = usable_room(context.saturating_sub(overhead).saturating_sub(output));
    let indexes: Vec<usize> = (0..views.len()).collect();
    let chunks = super::linking::chunks(&indexes, room, CANDIDATES_PER_REQUEST, |index| {
        estimate_tokens(&prompt::maintenance_user(std::slice::from_ref(
            &views[index],
        )))
    });
    let mut request = Request {
        model,
        system,
        schema,
        should_stop,
        halvings: 0,
    };
    let mut verdicts = HashMap::new();
    for chunk in chunks {
        let chunk: Vec<&CandidateView> = chunk.iter().map(|&index| &views[index]).collect();
        request.verdicts(&chunk, OutputLimit::new(output), 0, &mut verdicts)?;
    }
    Ok((verdicts, request.halvings))
}

/// What every maintenance request of a pass shares.
struct Request<'a> {
    model: &'a TaskModelClient,
    system: String,
    schema: JsonSchema,
    should_stop: &'a dyn Fn() -> bool,
    /// Requests halved so far.
    halvings: u32,
}

impl Request<'_> {
    /// Adds the verdicts on `chunk` to `verdicts`; asked again in halves, up to
    /// [`super::MAX_HALVINGS`] times, while the reply is still cut at the output limit
    /// after the client's raises (#174).
    fn verdicts(
        &mut self,
        chunk: &[&CandidateView],
        output: OutputLimit,
        depth: u32,
        verdicts: &mut HashMap<String, Verdict>,
    ) -> std::result::Result<(), JobError> {
        if (self.should_stop)() {
            return Err(JobError::stopped());
        }
        let ids: Vec<String> = chunk.iter().map(|v| v.id.clone()).collect();
        let reply = self.model.ask_typed_within::<MaintenanceReply>(
            prompt::messages(self.system.clone(), prompt::maintenance_user(chunk)),
            &self.schema,
            output,
            &|value| prompt::check_maintenance(value, &ids),
        );
        match reply {
            Ok(reply) => {
                for row in reply.verdicts {
                    let id = row.id.trim().to_owned();
                    if ids.contains(&id) {
                        verdicts.insert(
                            id,
                            Verdict {
                                matches: row.matches,
                                confidence: super::clamp(row.confidence),
                            },
                        );
                    }
                }
                Ok(())
            }
            Err(err)
                if err.kind == ErrorKind::Truncated
                    && depth < super::MAX_HALVINGS
                    && chunk.len() > 1 =>
            {
                self.halvings += 1;
                let output = output.for_halves(&err);
                let (first, second) = chunk.split_at(chunk.len() / 2);
                self.verdicts(first, output, depth + 1, verdicts)?;
                self.verdicts(second, output, depth + 1, verdicts)
            }
            Err(err) => Err(super::still_cut("maintenance", err).into()),
        }
    }
}

fn as_new(evidence: &Evidence) -> NewEvidence {
    NewEvidence {
        role: evidence.role,
        version_id: evidence.version_id,
        segment_id: evidence.segment_id,
        recording_note_id: evidence.recording_note_id,
        char_start: evidence.char_start,
        char_end: evidence.char_end,
        quote: evidence.quote.clone(),
    }
}

fn last_quotes(evidence: &[Evidence]) -> Vec<NewEvidence> {
    let skip = evidence.len().saturating_sub(QUOTES_PER_RECORD);
    evidence[skip..].iter().map(as_new).collect()
}

/// Writes the doubts of a pass.
struct Writer<'l> {
    library: &'l mut Library,
    report: MaintenanceReport,
}

impl Writer<'_> {
    /// Whether a change is worth asking about: it would change something, and the user
    /// did not refuse it (undo the same change, or remove the record). A field the user
    /// changed last does not stop the question, unlike a change the curator applies on
    /// its own: answering is the user's change, and projects, for one, are always the
    /// user's.
    fn worth_asking(&mut self, change: &NewChange) -> Result<bool> {
        Ok(match self.library.preview_change(change.clone())? {
            ChangeOutcome::Applied(_) | ChangeOutcome::Skipped(SkipReason::ChangedByUser) => true,
            ChangeOutcome::Skipped(SkipReason::NoChange) => false,
            ChangeOutcome::Skipped(SkipReason::RefusedByUser) => {
                self.report.refused += 1;
                false
            }
        })
    }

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
        self.ask_with(kind, &proposal, confidence, options, evidence)
    }

    /// Asks a doubt whose proposal is `proposal`, one of its option keys.
    fn ask_with(
        &mut self,
        kind: DoubtKind,
        proposal: &str,
        confidence: f64,
        options: Vec<DoubtOption>,
        evidence: Vec<NewEvidence>,
    ) -> Result<()> {
        let proposal = proposal.to_owned();
        self.library.add_doubt(NewDoubt {
            kind,
            curation_id: None,
            question: DoubtQuestion {
                proposal,
                confidence: Some(super::clamp(confidence)),
                options,
            },
            evidence,
        })?;
        match kind {
            DoubtKind::SamePerson => self.report.same_person += 1,
            DoubtKind::SameProject => self.report.same_project += 1,
            DoubtKind::ReplaceDecision => self.report.replace_decision += 1,
            DoubtKind::CloseAction => self.report.close_action += 1,
            _ => {}
        }
        Ok(())
    }

    /// Asks about a candidate, if both records are still there as the pass read them.
    fn candidate(&mut self, plan: &Plan, candidate: &Candidate, confidence: f64) -> Result<()> {
        match candidate.check {
            Check::SamePerson => {
                let live = |id: Id| {
                    self.library
                        .person(id)
                        .map(|p| p.merged_into_id.is_none() && p.removed_at.is_none())
                };
                if !live(candidate.drop)? || !live(candidate.keep)? {
                    return Ok(());
                }
                let merge = NewChange::merge(
                    Actor::Curator,
                    TargetKind::Person,
                    candidate.drop,
                    candidate.keep,
                );
                if !self.worth_asking(&merge)? {
                    return Ok(());
                }
                let mut quotes = Vec::new();
                for id in [candidate.drop, candidate.keep] {
                    if let Some(profile) = plan.people.get(&id) {
                        quotes.extend(last_quotes(&profile.quotes));
                    }
                }
                let merge = NewChange::merge(
                    Actor::User,
                    TargetKind::Person,
                    candidate.drop,
                    candidate.keep,
                );
                let options = vec![
                    DoubtOption {
                        key: format!("person:{}", candidate.keep),
                        changes: vec![proposed(&merge, None)],
                    },
                    DoubtOption {
                        key: "no".into(),
                        changes: Vec::new(),
                    },
                ];
                self.ask(DoubtKind::SamePerson, confidence, options, quotes)
            }
            Check::SameProject => {
                let live = |id: Id| {
                    self.library.project(id).map(|p| {
                        p.merged_into_id.is_none()
                            && p.removed_at.is_none()
                            && p.archived_at.is_none()
                    })
                };
                if !live(candidate.drop)? || !live(candidate.keep)? {
                    return Ok(());
                }
                let merge = NewChange::merge(
                    Actor::Curator,
                    TargetKind::Project,
                    candidate.drop,
                    candidate.keep,
                );
                if !self.worth_asking(&merge)? {
                    return Ok(());
                }
                // A project has no quotes of its own: those that opened its latest items.
                let mut quotes = Vec::new();
                for id in [candidate.drop, candidate.keep] {
                    let filter = crate::storage::ItemFilter {
                        project_id: Some(id),
                        ..Default::default()
                    };
                    let opened: Vec<Evidence> = self
                        .library
                        .items(&filter)?
                        .into_iter()
                        .filter_map(|entry| entry.evidence.into_iter().next())
                        .collect();
                    quotes.extend(last_quotes(&opened));
                }
                let merge = NewChange::merge(
                    Actor::User,
                    TargetKind::Project,
                    candidate.drop,
                    candidate.keep,
                );
                let options = vec![
                    DoubtOption {
                        key: format!("project:{}", candidate.keep),
                        changes: vec![proposed(&merge, None)],
                    },
                    DoubtOption {
                        key: "no".into(),
                        changes: Vec::new(),
                    },
                ];
                self.ask(DoubtKind::SameProject, confidence, options, quotes)
            }
            Check::ConflictingDecisions => {
                let active = |id: Id| {
                    self.library.item(id).map(|i| {
                        i.item.state == ItemState::Active
                            && i.item.removed_at.is_none()
                            && i.item.merged_into_id.is_none()
                    })
                };
                if !active(candidate.drop)? || !active(candidate.keep)? {
                    return Ok(());
                }
                let (Some(older), Some(newer)) = (
                    plan.decisions.get(&candidate.drop),
                    plan.decisions.get(&candidate.keep),
                ) else {
                    return Ok(());
                };
                let closing: Vec<NewEvidence> = newer
                    .quotes
                    .first()
                    .map(|e| NewEvidence {
                        role: crate::storage::EvidenceRole::Closed,
                        ..as_new(e)
                    })
                    .into_iter()
                    .collect();
                let mut after = Fields::new();
                after.insert("state".into(), ItemState::Replaced.as_str().into());
                after.insert("replaced_by_id".into(), candidate.keep.to_string().into());
                let change =
                    NewChange::update(Actor::Curator, TargetKind::Item, candidate.drop, after)
                        .with_evidence(closing);
                if !self.worth_asking(&change)? {
                    return Ok(());
                }
                let mut quotes = last_quotes(&newer.quotes);
                quotes.extend(last_quotes(&older.quotes));
                let options = vec![
                    DoubtOption {
                        key: "yes".into(),
                        changes: vec![proposed(&change, None)],
                    },
                    DoubtOption {
                        key: "no".into(),
                        changes: Vec::new(),
                    },
                ];
                self.ask(DoubtKind::ReplaceDecision, confidence, options, quotes)
            }
        }
    }

    /// Asks whether a stale action is done.
    fn stale(&mut self, action: &ItemProfile) -> Result<()> {
        let current = self.library.item(action.item.id)?.item;
        if current.state != ItemState::Open
            || current.removed_at.is_some()
            || current.merged_into_id.is_some()
        {
            return Ok(());
        }
        let close = NewChange::close(Actor::Curator, action.item.id, ItemState::Done);
        if !self.worth_asking(&close)? {
            return Ok(());
        }
        // "Is it still open?": still open, done, or dropped. The proposal is "done".
        let close = |state: ItemState| DoubtOption {
            key: state.as_str().into(),
            changes: vec![proposed(
                &NewChange::close(Actor::User, action.item.id, state),
                None,
            )],
        };
        let options = vec![
            DoubtOption {
                key: STALE_OPEN.into(),
                changes: Vec::new(),
            },
            close(ItemState::Done),
            close(ItemState::Dropped),
        ];
        self.ask_with(
            DoubtKind::CloseAction,
            ItemState::Done.as_str(),
            STALE_CONFIDENCE,
            options,
            last_quotes(&action.quotes),
        )
    }

    /// Marks obsolete the open doubts of earlier passes whose records changed since: the
    /// people or projects merged or removed, the action closed, a decision no longer in
    /// force.
    fn obsolete_earlier_doubts(&mut self) -> Result<()> {
        for doubt in self.library.open_doubts()? {
            if doubt.curation_id.is_some() {
                continue;
            }
            let changes: Vec<&ProposedChange> = doubt
                .question
                .options
                .iter()
                .flat_map(|o| &o.changes)
                .collect();
            let mut stands = true;
            for change in changes {
                let Some(target) = change.target_id else {
                    continue;
                };
                stands &= match doubt.kind {
                    DoubtKind::SamePerson => {
                        let into = id_value(change.after.get("merged_into_id"));
                        [Some(target), into].into_iter().flatten().all(|id| {
                            self.library
                                .person(id)
                                .is_ok_and(|p| p.merged_into_id.is_none() && p.removed_at.is_none())
                        })
                    }
                    DoubtKind::SameProject => {
                        let into = id_value(change.after.get("merged_into_id"));
                        [Some(target), into].into_iter().flatten().all(|id| {
                            self.library
                                .project(id)
                                .is_ok_and(|p| p.merged_into_id.is_none() && p.removed_at.is_none())
                        })
                    }
                    DoubtKind::CloseAction => self
                        .library
                        .item(target)
                        .is_ok_and(|i| i.item.state == ItemState::Open),
                    DoubtKind::ReplaceDecision => {
                        let newer = id_value(change.after.get("replaced_by_id"));
                        [Some(target), newer].into_iter().flatten().all(|id| {
                            self.library.item(id).is_ok_and(|i| {
                                i.item.state == ItemState::Active && i.item.removed_at.is_none()
                            })
                        })
                    }
                    _ => true,
                };
            }
            if !stands {
                self.library.mark_doubt_obsolete(doubt.id)?;
                self.report.obsolete += 1;
            }
        }
        Ok(())
    }
}

/// Handler for [`JobKind::Maintain`].
pub struct Maintain {
    secrets: Arc<dyn SecretStore>,
    config: ClientConfig,
    /// The offset of the user's time zone at a time, in minutes: "today" for the
    /// deadlines of actions, and the dates the model reads.
    utc_offset_minutes: fn(Timestamp) -> i32,
}

impl std::fmt::Debug for Maintain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Maintain")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

/// Whether a pass is due now (see the module documentation).
pub fn pass_due(library: &Library) -> Result<bool> {
    if library.is_busy()? {
        return Ok(false);
    }
    let last = library.last_pass_finished(JobKind::Maintain)?;
    let curated = library.curations_done_since(last)?;
    Ok(match last {
        None => curated > 0,
        Some(at) => {
            curated >= MAINTAIN_AFTER_CURATIONS
                || (curated > 0 && library.now() - at >= MAINTAIN_INTERVAL_MS)
        }
    })
}

impl Maintain {
    pub fn new(secrets: Arc<dyn SecretStore>, config: ClientConfig) -> Self {
        Self {
            secrets,
            config,
            utc_offset_minutes: super::job::local_utc_offset_minutes,
        }
    }

    /// The same handler with another time zone, for tests.
    pub fn with_utc_offset(mut self, utc_offset_minutes: fn(Timestamp) -> i32) -> Self {
        self.utc_offset_minutes = utc_offset_minutes;
        self
    }

    fn attempt(&self, ctx: &JobContext) -> std::result::Result<(), JobError> {
        let (mut plan, language, mut report) = {
            let mut library = ctx.library();
            let mut writer = Writer {
                library: &mut library,
                report: MaintenanceReport::default(),
            };
            writer.obsolete_earlier_doubts()?;
            let report = writer.report;
            let plan = Plan::gather(&library, self.utc_offset_minutes)?;
            let language = library.meeting_language()?;
            (plan, language, report)
        };
        ctx.progress(0.3);

        // The candidates that need the model and were not already checked with what it
        // would read now.
        let model = providers::task_client(
            &ctx.library(),
            self.secrets.as_ref(),
            ModelTask::Extraction,
            self.config.clone(),
        );
        let model = match model {
            Ok(model) => Some(model.recording_usage(ctx.shared_library())),
            Err(err) => {
                eprintln!(
                    "trama: maintenance without a model ({}): only what needs none",
                    err.code()
                );
                None
            }
        };
        let checks = {
            let library = ctx.library();
            let checks = library.maintenance_checks()?;
            let model_id = model.as_ref().map(|m| m.model.model_id.as_str());
            plan.keep_room(&library, model_id, &checks)?;
            checks
        };
        let mut views = Vec::new();
        let mut bases = HashMap::new();
        for (index, candidate) in plan.candidates.iter().enumerate() {
            if candidate.certain() {
                continue;
            }
            let Some(model) = &model else {
                report.waiting += 1;
                continue;
            };
            let view = CandidateView {
                id: format!("c{}", index + 1),
                check: candidate.check.as_str(),
                a: plan.record(candidate.check, candidate.drop),
                b: plan.record(candidate.check, candidate.keep),
            };
            let basis = basis(&model.model.model_id, &view);
            if checks.get(&candidate.subject()) == Some(&basis) {
                continue;
            }
            bases.insert(view.id.clone(), basis);
            views.push(view);
        }
        let verdicts = match (&model, views.is_empty()) {
            (Some(model), false) => {
                report.checked = views.len();
                let (verdicts, halvings) =
                    check_with_model(model, &language, &views, &|| ctx.should_stop())?;
                report.halvings = halvings;
                verdicts
            }
            _ => HashMap::new(),
        };
        ctx.progress(0.9);

        let mut library = ctx.library();
        // Cancelled, or the app stopping: write nothing.
        if !ctx.still_running(&library)? {
            return Err(JobError::stopped());
        }
        let model_id = model.as_ref().map(|m| m.model.model_id.clone());
        let mut writer = Writer {
            library: &mut library,
            report,
        };
        for (index, candidate) in plan.candidates.iter().enumerate() {
            if candidate.certain() {
                writer.candidate(&plan, candidate, candidate.score)?;
                continue;
            }
            let id = format!("c{}", index + 1);
            let Some(verdict) = verdicts.get(&id) else {
                continue;
            };
            if verdict.matches {
                writer.candidate(&plan, candidate, verdict.confidence)?;
            } else if let (Some(model), Some(basis)) = (&model_id, bases.get(&id)) {
                writer.library.record_maintenance_check(
                    &candidate.subject(),
                    basis,
                    model,
                    verdict.confidence,
                )?;
                writer.report.dismissed += 1;
            }
        }
        for action in &plan.stale {
            writer.stale(action)?;
        }
        let report = writer.report;
        drop(library);
        eprintln!(
            "trama: maintenance: {} doubts ({} people, {} projects, {} decisions, {} actions), {} checked by the model, {} dismissed, {} waiting for a model, {} left to the user, {} doubts obsolete, {} requests halved",
            report.doubts(),
            report.same_person,
            report.same_project,
            report.replace_decision,
            report.close_action,
            report.checked,
            report.dismissed,
            report.waiting,
            report.refused,
            report.obsolete,
            report.halvings,
        );
        ctx.progress(1.0);
        Ok(())
    }
}

impl JobHandler for Maintain {
    fn kind(&self) -> JobKind {
        JobKind::Maintain
    }

    fn run(&self, _job: &Job, ctx: &JobContext) -> std::result::Result<(), JobError> {
        self.attempt(ctx)
    }

    fn pass_due(&self, library: &Library) -> Result<bool> {
        pass_due(library)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(name: &str) -> Vec<String> {
        words(name)
    }

    #[test]
    fn names_are_alike_by_words_spelling_and_surname() {
        assert_eq!(
            name_likeness(&w("Giulia Bianchi"), &w("bianchi giulia")),
            1.0
        );
        assert_eq!(name_likeness(&w("Marco"), &w("Marco Rossi")), 0.7);
        assert_eq!(
            name_likeness(&w("Giulia Bianchi"), &w("Giulia Bianki")),
            0.65
        );
        assert_eq!(name_likeness(&w("G. Bianchi"), &w("Giulia Bianchi")), 0.65);
        assert_eq!(
            name_likeness(&w("Roberto Esposito"), &w("Bob Esposito")),
            0.4
        );
        assert_eq!(name_likeness(&w("Marco Rossi"), &w("Luca Bianchi")), 0.0);
        assert_eq!(name_likeness(&[], &w("Luca")), 0.0);
    }

    #[test]
    fn edit_distance_counts_characters() {
        assert_eq!(edit_distance("bianchi", "bianki"), 2);
        assert_eq!(edit_distance("", "abc"), 3);
        assert_eq!(edit_distance("città", "citta"), 1);
    }

    #[test]
    fn subjects_do_not_depend_on_the_direction() {
        let (a, b) = (crate::storage::new_id(), crate::storage::new_id());
        assert_eq!(
            subject(Check::SamePerson, a, b),
            subject(Check::SamePerson, b, a)
        );
        assert_ne!(
            subject(Check::SamePerson, a, b),
            subject(Check::SameProject, a, b)
        );
    }
}
