//! The curator (ADR 0009): it reads each source and keeps the knowledge model up to date.
//!
//! [`curate`] runs the first three steps on one source and proposes what to change:
//!
//! 1. **Assignment**: the known projects the source belongs to, each with a confidence,
//!    and maybe a project that does not exist yet.
//! 2. **Extraction**: people, decisions, actions, requirements and open questions, each
//!    with a verbatim evidence quote, a confidence and, when the source has more than
//!    one project, the project it is about.
//! 3. **Filter**: a second pass on actions (an owner and a commitment) and requirements
//!    (a stated need); the candidates it rejects are dropped, except a closed action
//!    with no named owner, which may still close a known action
//!    ([`ProposedItem::closes_only`], #373). A part with more candidates than one reply
//!    can judge ([`VERDICT_TOKENS`]) is judged in several requests.
//!
//! After the filter, the copies a long source produces across its parts (a recap, a
//! rewording, the same fact as two kinds) are folded into one item, with no model call
//! ([`fold`], #235). The job then asks the model for the copies the fold cannot see, and
//! code checks each before folding it ([`copies`]). Then [`linking`] finds the new actions that close or update a known
//! open action and the new decisions that replace a known one (step 4), and [`apply`]
//! writes it all
//! through the change API (step 5): items whatever their confidence, assignments when
//! they reach the review threshold of the model ([`thresholds`]), and links when their
//! own confidence reaches it and their new item's reaches a floor (#373). The
//! user is asked only about people and projects (ADR 0010). The [`job`] runs the whole
//! pipeline as the `curate` job.
//!
//! Each step is a separate structured call to the model of the `extraction` task, with
//! the client's retries. Before anything is proposed:
//!
//! - **degenerate replies** (empty texts, a confidence of 0, text that is not a sentence,
//!   a filter that skips a candidate) are asked again, and fail the call after the last
//!   attempt (`degenerate_output`);
//! - **evidence** must be found in the source, allowing for spacing and punctuation, and
//!   is mapped to its transcript segment, recording note or stretch of note text; an item
//!   whose quote is not found is dropped ([`Curation::unsupported`]);
//! - **long sources** are split on segment boundaries, with some overlap, and the
//!   results of the parts are merged. The assignment reads as much as fits the model's
//!   context window; the extraction and the filter read parts small enough for the
//!   extraction reply to fit its output limit ([`PART_TEXT_PERCENT`]), since the reply
//!   quotes every item and grows with the source (#140). A reply cut at the output limit
//!   is asked again with a larger limit by the client, when the model allows it; an
//!   extraction still cut is split in two again;
//! - **replies off the schema** (not JSON, or JSON missing a list) that the client asked
//!   again for without success are read again in halves, as a cut reply is, for the
//!   extraction and the filter (#342). A list written as a JSON string is decoded by the
//!   client's check; a missing list is never taken as empty.
//!
//! Prompts and schemas are versioned as [`PROMPT_VERSION`] and measured by the
//! evaluation in `evals/curator/` ([`eval`]).

pub mod apply;
pub mod confidence;
pub mod copies;
pub mod eval;
mod evidence;
mod fold;
pub mod job;
mod labels;
pub mod linking;
pub mod maintain;
mod names;
pub mod pages;
pub mod placement;
pub mod probe;
mod prompt;
pub mod replies;
mod source;
mod split;
pub mod thresholds;

use std::cell::Cell;
use std::collections::{BTreeMap, HashMap};

pub use copies::Copies;
pub use fold::Folded;
use serde::de::DeserializeOwned;
use serde_json::Value;

pub use apply::Report;
pub use evidence::{Anchor, Evidence};
pub use job::Curate;
pub use maintain::Maintain;
pub use prompt::{PROMPT_VERSION, Step};
pub use replies::{Asker, NoReplies, ReplyStore};
pub use source::{SourceError, SourceText, SourceType, UserName};

use crate::jobs::JobError;
use crate::providers::{
    ErrorKind, JsonSchema, Message, OutputLimit, ProviderError, Sizer, TaskModelClient, budget,
    estimate_tokens, is_too_long, reply_tokens, usable_room,
};
use crate::storage::{ItemKind, ItemState, ModelLimits};
use prompt::{
    ActionRow, ActionView, AssignmentReply, CandidatesView, DecisionRow, ExtractionReply,
    FilterReply, PersonRow, RequirementView, TextRow,
};
use source::Line;

/// Longest extraction reply asked for, in tokens; less when the model's output limit, or
/// a quarter of its context window, is smaller.
pub const EXTRACTION_OUTPUT_TOKENS: u32 = 8192;
/// Longest assignment reply asked for.
pub const ASSIGNMENT_OUTPUT_TOKENS: u32 = 1024;
/// Longest filter reply asked for.
pub const FILTER_OUTPUT_TOKENS: u32 = 4096;

/// Tokens of filter reply a candidate can take: its index, the verdict, a short reason
/// and a confidence, with room to spare. A filter request judges at most the filter's
/// output limit over this.
pub const VERDICT_TOKENS: u32 = 80;

/// Smallest room for source text in one request, in tokens.
pub const MIN_INPUT_TOKENS: u32 = 1024;

/// The room a step has for its request, in tokens: the model's context window less the
/// prompt's overhead (system, schema, allowance…) and the reply asked for, with the
/// [`usable_room`] reserve left free. The linking, maintenance and page steps all ask
/// for room the same way.
pub(crate) fn input_room(context: u32, overhead: u32, output: u32) -> u32 {
    usable_room(context.saturating_sub(overhead).saturating_sub(output))
}

/// Source text of an extraction part, in percent of the extraction's output limit
/// (counted by the [`Sizer`], per language). The reply quotes each item's
/// evidence verbatim and adds its text and fields, so a dense stretch of a meeting can
/// take more tokens of reply than of source; half the limit leaves room for that and for
/// the reasoning some models count as output. With the default limit a part holds about
/// 4,000 tokens: a 48-minute meeting is four parts (#140).
pub const PART_TEXT_PERCENT: u32 = 50;

/// How many times a part, a list of filter candidates, of new items to link or of
/// maintenance candidates is halved after a reply cut at the output limit (and, for the
/// extraction and the filter, after a reply that is not the JSON asked for).
pub(crate) const MAX_HALVINGS: u32 = 3;

/// Whether the extraction or the filter reads a request again in halves after `err`: a
/// reply still cut at the output limit, or one that is still not JSON or not of the
/// schema after the client's attempts. A cheaper model answers a long part off the
/// schema now and then, and a smaller request often gets a proper reply (#342). A
/// missing list is never taken as empty: that would drop people and decisions without a
/// trace.
fn read_in_halves(err: &ProviderError) -> bool {
    matches!(
        err.kind,
        ErrorKind::Truncated | ErrorKind::SchemaMismatch | ErrorKind::InvalidJson
    )
}

/// A reply that is still not the JSON asked for after `halvings` halvings, with a
/// detail that names the step; a reply still cut, as [`still_cut`]. Other errors are
/// left as they are.
fn still_bad(step: &str, halvings: u32, err: ProviderError) -> ProviderError {
    if !matches!(err.kind, ErrorKind::SchemaMismatch | ErrorKind::InvalidJson) {
        return still_cut(step, err);
    }
    let detail = if halvings == 0 {
        format!("the {step} reply is not the JSON asked for: {}", err.detail)
    } else {
        format!(
            "the {step} reply is still not the JSON asked for after halving the request {halvings} times: {}",
            err.detail
        )
    };
    ProviderError { detail, ..err }
}

/// A reply still cut at the output limit after the client's raises, and after any
/// halving, with a detail that names the step: the job fails for good with `truncated`
/// (#174). Other errors are left as they are.
pub(crate) fn still_cut(step: &str, err: ProviderError) -> ProviderError {
    if err.kind != ErrorKind::Truncated {
        return err;
    }
    let detail = format!(
        "the {step} reply is still cut after raising the output limit: {}",
        err.detail
    );
    ProviderError { detail, ..err }
}

/// Logs that a request whose reply was not the JSON asked for is read again in halves.
/// Only the step and the code: the detail of a check that reads the reply as a type may
/// quote it, and the reply comes from the user's source.
fn bad_reply_halved(step: &str, depth: u32, err: &ProviderError) {
    if matches!(err.kind, ErrorKind::SchemaMismatch | ErrorKind::InvalidJson) {
        crate::diagnostic!(
            "INFO",
            "the {step} reply was {} after the client's attempts; reading the request in halves (halving {})",
            err.code(),
            depth + 1
        );
    }
}

/// A project the source can be assigned to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownProject {
    /// What the model copies back in its reply: a short key such as `p1` or a slug.
    pub id: String,
    pub name: String,
    pub aliases: Vec<String>,
    /// One line on what the project is about.
    pub description: String,
    /// The user's notes to the curator about the project, listed under it.
    pub notes: Vec<String>,
}

/// What the curator proposes for one source.
#[derive(Debug, Clone, PartialEq)]
pub struct Curation {
    /// The extraction model, as the provider names it.
    pub model: String,
    pub prompt_version: String,
    /// Parts the source was split into for the extraction and the filter (1 when it fit
    /// one request).
    pub parts: usize,
    /// Requests split in two because their reply was still cut at the output limit
    /// after the client's raises, or still not the JSON asked for after its attempts:
    /// extraction parts and lists of filter candidates. After
    /// a refusal as too long, those of the run cut short are counted too.
    pub halvings: u32,
    pub assignment: AssignmentProposal,
    pub people: Vec<ProposedPerson>,
    /// Every item whose evidence was found, in the order of the extraction (decisions,
    /// actions, requirements, open questions). Actions and requirements carry the
    /// filter's verdict; [`Curation::items`] leaves out those it rejected.
    pub candidates: Vec<ProposedItem>,
    /// What was dropped because its quote is not in the source.
    pub unsupported: Vec<Unsupported>,
    /// The copies folded away after the filter ([`fold`]): counts only.
    pub folded: Folded,
    /// What the copies step did after the fold ([`copies`]): counts only. The job and the
    /// evaluation run it after [`curate`]; until then it is the default.
    pub copies: Copies,
}

impl Curation {
    /// The items to propose: the candidates the filter did not reject.
    pub fn items(&self) -> impl Iterator<Item = &ProposedItem> {
        self.candidates.iter().filter(|item| item.kept())
    }
}

/// Which projects the source belongs to.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AssignmentProposal {
    /// Known projects, at most once each, by decreasing confidence.
    pub projects: Vec<ProjectAssignment>,
    /// The model's confidence that the whole set is exactly right, including an empty
    /// set; the lowest over the parts of a long source.
    pub set_confidence: f64,
    pub new_project: Option<NewProjectProposal>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectAssignment {
    /// The [`KnownProject::id`].
    pub project_id: String,
    pub confidence: f64,
    pub reason: String,
}

/// A project that does not exist yet. ADR 0009: it always becomes a doubt.
#[derive(Debug, Clone, PartialEq)]
pub struct NewProjectProposal {
    pub name: String,
    pub description: String,
    pub evidence: Evidence,
    pub confidence: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProposedPerson {
    /// The fullest name in the source.
    pub name: String,
    pub role: Option<String>,
    pub evidence: Evidence,
    pub confidence: f64,
}

/// Who owns an action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Owner {
    /// The user ("Io" in the prompts): the person with `is_me`.
    Me,
    /// Someone named in the source.
    Named(String),
}

impl Owner {
    /// The owner as the model wrote it; `None` for nobody.
    fn parse(owner: Option<&str>) -> Option<Self> {
        let owner = owner?.trim();
        if prompt_placeholder(owner) {
            None
        } else if owner.eq_ignore_ascii_case(labels::ME) {
            Some(Self::Me)
        } else {
            Some(Self::Named(owner.to_owned()))
        }
    }

    /// The owner as the prompts write it.
    pub fn as_prompt(&self) -> &str {
        match self {
            Self::Me => labels::ME,
            Self::Named(name) => name,
        }
    }
}

/// A decision, action, requirement or open question to propose.
#[derive(Debug, Clone, PartialEq)]
pub struct ProposedItem {
    pub kind: ItemKind,
    /// One sentence, in the language of the source.
    pub text: String,
    /// `done` for an action the source says was done, otherwise the kind's first state.
    pub state: ItemState,
    /// For actions.
    pub owner: Option<Owner>,
    /// For actions: the deadline the source says, `YYYY-MM-DD`, resolved by the model
    /// against the source date; `None` when none was said or the model's was not a
    /// calendar date.
    pub due_on: Option<String>,
    /// For decisions: when it was taken, `YYYY-MM-DD` (the source date unless the model
    /// read another one).
    pub decided_on: Option<String>,
    /// For decisions: why, if stated.
    pub reason: Option<String>,
    /// For decisions: the earlier decision it changes, as the source describes it.
    pub supersedes: Option<String>,
    /// The [`KnownProject::id`] the model says the item is about; `None` for none, more
    /// than one, or can't tell. It matters when the source has more than one project.
    pub project: Option<String>,
    pub evidence: Evidence,
    pub confidence: f64,
    /// The filter's verdict, for actions and requirements.
    pub verdict: Option<Verdict>,
    /// Where the copies the copies step folded into it were said (#235), besides
    /// [`Self::evidence`]: kept with the item, so what the source said there stays shown,
    /// and a later read that finds one of those copies finds this item.
    pub also_said: Vec<Evidence>,
    /// The copies the fold ([`fold`]) or the copies step folded into it, as they were:
    /// the copies step compares a new copy with each of them too, so two passes never
    /// chain items that are not one fact. Not stored.
    pub folded: Vec<ProposedItem>,
    /// Index of the part it was found in.
    part: usize,
}

impl ProposedItem {
    /// Whether the filter kept it (items it does not check are always kept).
    pub fn kept(&self) -> bool {
        self.verdict.as_ref().is_none_or(|v| v.keep)
    }

    /// A closed action with no named owner that the filter dropped (#273, #373). Its only
    /// use is to close a known action, which has its owner, so the linking step looks at
    /// it, and it can only close there. When that link is made the known action is closed;
    /// otherwise it stays dropped, as the filter said, and is never recorded as an item of
    /// its own. An open action with no owner that the filter dropped stays dropped.
    pub fn closes_only(&self) -> bool {
        self.kind == ItemKind::Action
            && self.state == ItemState::Done
            && self.owner.is_none()
            && !self.kept()
    }

    /// Whether the linking step looks at it: a kept decision or action, or an action that
    /// [only closes](Self::closes_only).
    pub fn linkable(&self) -> bool {
        (self.kept() && matches!(self.kind, ItemKind::Decision | ItemKind::Action))
            || self.closes_only()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Verdict {
    pub keep: bool,
    pub reason: String,
    /// Confidence that the verdict is right.
    pub confidence: f64,
}

/// Something the model extracted whose quote is not in the source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unsupported {
    /// `people`, `decisions`, `actions`, `requirements`, `open_questions` or
    /// `new_project`.
    pub what: &'static str,
    pub text: String,
    pub quote: String,
}

/// Runs assignment, extraction and filter on `source` with the model of the
/// `extraction` task. `progress` gets the share done; `should_stop` is asked between
/// calls, and a stop ends with [`JobError::stopped`].
///
/// If the provider refuses a request as too long despite the estimates, the source is
/// split again, once, into parts half the size.
pub fn curate(
    model: &TaskModelClient,
    source: &SourceText,
    projects: &[KnownProject],
    progress: &dyn Fn(f32),
    should_stop: &dyn Fn() -> bool,
) -> Result<Curation, JobError> {
    let asker = Asker {
        model,
        replies: &NoReplies,
        halvings: &Cell::new(0),
    };
    curate_with(&asker, source, projects, progress, should_stop)
}

/// [`curate`] with `asker`: it reuses the replies kept by an earlier run of the same
/// version and keeps the new ones (#174), and counts the requests it halves as it goes,
/// so the count is known when it fails too. The count is never reset: after a refusal as
/// too long, the halvings of the run cut short stay in it, as they were paid for.
pub fn curate_with(
    asker: &Asker<'_>,
    source: &SourceText,
    projects: &[KnownProject],
    progress: &dyn Fn(f32),
    should_stop: &dyn Fn() -> bool,
) -> Result<Curation, JobError> {
    let run = Run {
        asker,
        source,
        projects,
        progress,
        should_stop,
    };
    let budget = Budget::new(asker.model.limits(), source, projects)?;
    match run.curate(budget) {
        Err(err) if is_too_long(&err) => run.curate(budget.halved()),
        result => result,
    }
}

/// Sizes of the requests, in tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Budget {
    assignment: u32,
    extraction: u32,
    filter: u32,
    /// Room for the source text of a request in the context window: the assignment's
    /// parts.
    text: u32,
    /// Source text of an extraction part: what fits the context, and no more than the
    /// extraction reply can cover ([`PART_TEXT_PERCENT`]). The filter reads the same parts.
    part: u32,
}

impl Budget {
    fn new(
        limits: ModelLimits,
        source: &SourceText,
        projects: &[KnownProject],
    ) -> Result<Self, ProviderError> {
        let context = budget::context_tokens(limits)?;
        let (assignment, extraction, filter) = (
            reply_tokens(limits, ASSIGNMENT_OUTPUT_TOKENS)?,
            reply_tokens(limits, EXTRACTION_OUTPUT_TOKENS)?,
            reply_tokens(limits, FILTER_OUTPUT_TOKENS)?,
        );
        let language = &source.language;
        let overhead = [Step::Assignment, Step::Extraction, Step::Filter]
            .iter()
            .map(|&step| {
                estimate_tokens(&prompt::system(step, language, projects)).saturating_add(
                    estimate_tokens(&prompt::schema(step, language, projects).schema.to_string()),
                )
            })
            .max()
            .unwrap_or(0)
            .saturating_add(budget::allowance::CURATOR);
        // The filter sends the candidates back with the text: they take about as much as
        // an extraction reply.
        let room = context
            .saturating_sub(overhead)
            .saturating_sub(extraction)
            .saturating_sub(extraction.max(filter).max(assignment));
        let text = usable_room(room);
        if text < MIN_INPUT_TOKENS {
            return Err(ProviderError::new(
                ErrorKind::ContextExceeded,
                format!(
                    "a context of {context} tokens leaves {text} for the source; the curator \
                     needs at least {MIN_INPUT_TOKENS}"
                ),
            ));
        }
        // Never below half the smallest room, so a model with a tiny output limit still
        // reads parts of a useful size.
        let part = (extraction.saturating_mul(PART_TEXT_PERCENT) / 100)
            .max(MIN_INPUT_TOKENS / 2)
            .min(text);
        Ok(Self {
            assignment,
            extraction,
            filter,
            text,
            part,
        })
    }

    /// Both sizes of source text halved, after the provider refused a request as too
    /// long: the assignment's parts and the extraction's (#174).
    fn halved(self) -> Self {
        let text = (self.text / 2).max(1);
        Self {
            text,
            part: (self.part / 2).max(1).min(text),
            ..self
        }
    }
}

/// One run of the pipeline on a source.
struct Run<'a> {
    /// The model, the kept replies and [`Curation::halvings`] so far.
    asker: &'a Asker<'a>,
    source: &'a SourceText,
    projects: &'a [KnownProject],
    progress: &'a dyn Fn(f32),
    should_stop: &'a dyn Fn() -> bool,
}

impl Run<'_> {
    fn stop(&self) -> Result<(), JobError> {
        if (self.should_stop)() {
            Err(JobError::stopped())
        } else {
            Ok(())
        }
    }

    fn curate(&self, budget: Budget) -> Result<Curation, JobError> {
        let sizer = Sizer::for_language(&self.source.language);
        let tokens = |budget: u32| usize::try_from(budget).unwrap_or(usize::MAX);
        // The assignment's reply does not grow with the source: it reads as much as fits.
        let assignment_parts = split::parts(self.source, tokens(budget.text), sizer);
        let parts = split::parts(self.source, tokens(budget.part), sizer);
        let count = parts.len();
        let total = (assignment_parts.len() + count * 2) as f32;
        let mut done = 0.0;
        let mut step = || {
            done += 1.0;
            (self.progress)((done / total).min(0.99));
        };

        let mut assignments = Vec::with_capacity(assignment_parts.len());
        for (index, lines) in assignment_parts.iter().enumerate() {
            let header = self.header(index, assignment_parts.len());
            self.stop()?;
            assignments.push(self.assign(&header, lines, budget)?);
            step();
        }
        let mut extracted = Extracted::default();
        for (index, lines) in parts.iter().enumerate() {
            let header = self.header(index, count);
            let output = OutputLimit::new(budget.extraction);
            for (reply, lines) in self.extract(&header, lines, output, 0)? {
                extracted.add(self.source, self.projects, index, &lines, reply);
            }
            step();
        }

        let mut candidates = merge_items(extracted.items);
        for (index, lines) in parts.iter().enumerate() {
            let header = self.header(index, count);
            self.filter_part(&header, lines, index, &mut candidates, budget)?;
            step();
        }
        let model = &self.asker.model.model.model_id;
        let (candidates, folded) = fold::fold(candidates, count, |kind| {
            thresholds::review_threshold(model, thresholds::ReviewKind::Item(kind))
        });

        let mut unsupported = extracted.unsupported;
        let assignment = self.merge_assignments(assignments, &mut unsupported);
        (self.progress)(1.0);
        Ok(Curation {
            model: self.asker.model.model.model_id.clone(),
            prompt_version: PROMPT_VERSION.to_owned(),
            parts: count,
            halvings: self.asker.halvings.get(),
            assignment,
            people: merge_people(extracted.people),
            candidates,
            unsupported,
            folded,
            copies: Copies::default(),
        })
    }

    fn header(&self, index: usize, count: usize) -> String {
        prompt::source_header(self.source, (count > 1).then_some((index + 1, count)))
    }

    fn ask<T: DeserializeOwned>(
        &self,
        step: Step,
        user: String,
        output: OutputLimit,
        check: &dyn Fn(&Value) -> Result<(), ProviderError>,
    ) -> Result<T, ProviderError> {
        let language = &self.source.language;
        let schema: JsonSchema = prompt::schema(step, language, self.projects);
        let messages: Vec<Message> =
            prompt::messages(prompt::system(step, language, self.projects), user);
        self.asker.ask(messages, &schema, output, check)
    }

    /// The output limit for the halves of a request whose reply `err` was still cut, and
    /// one more halving counted.
    fn halving(&self, output: OutputLimit, err: &ProviderError) -> OutputLimit {
        self.asker.halving(output, err)
    }

    fn assign(
        &self,
        header: &str,
        lines: &[Line],
        budget: Budget,
    ) -> Result<(AssignmentReply, Vec<Line>), JobError> {
        let user = prompt::source_user(header, &source::join(lines));
        // Nothing to halve: a reply still cut fails for good, saying so.
        let reply = self
            .ask(
                Step::Assignment,
                user,
                OutputLimit::new(budget.assignment),
                &prompt::check_assignment,
            )
            .map_err(|err| still_cut(Step::Assignment.as_str(), err))?;
        Ok((reply, lines.to_vec()))
    }

    /// The extraction of a part; halves of it if the reply is cut at the output limit, or
    /// is still not the JSON asked for after the client's attempts ([`read_in_halves`]).
    fn extract(
        &self,
        header: &str,
        lines: &[Line],
        output: OutputLimit,
        depth: u32,
    ) -> Result<Vec<(ExtractionReply, Vec<Line>)>, JobError> {
        self.stop()?;
        let user = prompt::source_user(header, &source::join(lines));
        let step = Step::Extraction.as_str();
        match self.ask::<ExtractionReply>(Step::Extraction, user, output, &prompt::check_extraction)
        {
            Ok(reply) => Ok(vec![(reply, lines.to_vec())]),
            Err(err) if read_in_halves(&err) && depth < MAX_HALVINGS => {
                let Some((first, second)) = split::halves(lines) else {
                    return Err(still_bad(step, depth, err).into());
                };
                bad_reply_halved(step, depth, &err);
                let output = self.halving(output, &err);
                let mut replies = self.extract(header, &first, output, depth + 1)?;
                replies.extend(self.extract(header, &second, output, depth + 1)?);
                Ok(replies)
            }
            Err(err) => Err(still_bad(step, depth, err).into()),
        }
    }

    /// Runs the filter on the actions and requirements found in one part.
    fn filter_part(
        &self,
        header: &str,
        lines: &[Line],
        part: usize,
        candidates: &mut [ProposedItem],
        budget: Budget,
    ) -> Result<(), JobError> {
        let checked: Vec<usize> = candidates
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                item.part == part && matches!(item.kind, ItemKind::Action | ItemKind::Requirement)
            })
            .map(|(index, _)| index)
            .collect();
        // As many candidates per request as the reply can judge within its limit.
        let per_request = usize::try_from(budget.filter / VERDICT_TOKENS)
            .unwrap_or(usize::MAX)
            .max(1);
        for chunk in checked.chunks(per_request) {
            let output = OutputLimit::new(budget.filter);
            let verdicts = self.judge(header, lines, candidates, chunk, output, 0)?;
            for (&index, verdict) in chunk.iter().zip(verdicts) {
                candidates[index].verdict = Some(verdict);
            }
        }
        Ok(())
    }

    /// The filter's verdicts on `checked` (indexes into `candidates`), in order; on
    /// halves of the list if the reply is cut at the output limit, or is still not the
    /// JSON asked for after the client's attempts ([`read_in_halves`]).
    fn judge(
        &self,
        header: &str,
        lines: &[Line],
        candidates: &[ProposedItem],
        checked: &[usize],
        output: OutputLimit,
        depth: u32,
    ) -> Result<Vec<Verdict>, JobError> {
        self.stop()?;
        let mut view = CandidatesView {
            actions: Vec::new(),
            requirements: Vec::new(),
        };
        // Position in `checked` of each action and requirement of the view.
        let mut actions = Vec::new();
        let mut requirements = Vec::new();
        for (position, &index) in checked.iter().enumerate() {
            let item = &candidates[index];
            if item.kind == ItemKind::Action {
                view.actions.push(ActionView {
                    index: view.actions.len(),
                    text: &item.text,
                    owner: item.owner.as_ref().map(Owner::as_prompt),
                    status: if item.state == ItemState::Done {
                        "closed"
                    } else {
                        "open"
                    },
                    evidence: &item.evidence.quote,
                });
                actions.push(position);
            } else {
                view.requirements.push(RequirementView {
                    index: view.requirements.len(),
                    text: &item.text,
                    evidence: &item.evidence.quote,
                });
                requirements.push(position);
            }
        }
        let user = prompt::filter_user(header, &source::join(lines), &view);
        let (action_count, requirement_count) = (actions.len(), requirements.len());
        let check =
            move |value: &Value| prompt::check_filter(value, action_count, requirement_count);
        match self.ask::<FilterReply>(Step::Filter, user, output, &check) {
            Ok(reply) => {
                let mut verdicts: Vec<Option<Verdict>> = vec![None; checked.len()];
                for (rows, positions) in [
                    (reply.actions, &actions),
                    (reply.requirements, &requirements),
                ] {
                    for row in rows {
                        let Some(&position) = usize::try_from(row.index)
                            .ok()
                            .and_then(|i| positions.get(i))
                        else {
                            continue;
                        };
                        // The first verdict on a candidate counts.
                        verdicts[position].get_or_insert(Verdict {
                            keep: row.keep,
                            reason: row.reason.trim().to_owned(),
                            confidence: clamp(row.confidence),
                        });
                    }
                }
                // The check made sure every candidate has a verdict.
                Ok(verdicts
                    .into_iter()
                    .map(|v| {
                        v.unwrap_or(Verdict {
                            keep: true,
                            reason: String::new(),
                            confidence: 0.0,
                        })
                    })
                    .collect())
            }
            Err(err) if read_in_halves(&err) && depth < MAX_HALVINGS && checked.len() > 1 => {
                let (first, second) = checked.split_at(checked.len() / 2);
                bad_reply_halved(Step::Filter.as_str(), depth, &err);
                let output = self.halving(output, &err);
                let mut verdicts =
                    self.judge(header, lines, candidates, first, output, depth + 1)?;
                verdicts.extend(self.judge(
                    header,
                    lines,
                    candidates,
                    second,
                    output,
                    depth + 1,
                )?);
                Ok(verdicts)
            }
            Err(err) => Err(still_bad(Step::Filter.as_str(), depth, err).into()),
        }
    }

    /// One assignment for the whole source: a project assigned in any part, with its
    /// highest confidence; the lowest confidence in the set; the most confident new
    /// project whose evidence is found.
    fn merge_assignments(
        &self,
        replies: Vec<(AssignmentReply, Vec<Line>)>,
        unsupported: &mut Vec<Unsupported>,
    ) -> AssignmentProposal {
        let mut proposal = AssignmentProposal {
            set_confidence: 1.0,
            ..AssignmentProposal::default()
        };
        let known: Vec<String> = self
            .projects
            .iter()
            .flat_map(|p| std::iter::once(&p.name).chain(&p.aliases))
            .map(|name| fold_name(name))
            .collect();
        for (reply, lines) in replies {
            proposal.set_confidence = proposal
                .set_confidence
                .min(clamp(reply.decision_confidence));
            for row in reply.assignments {
                let id = row.project_id.trim();
                if !self.projects.iter().any(|p| p.id == id) {
                    continue;
                }
                let confidence = clamp(row.confidence);
                match proposal.projects.iter_mut().find(|p| p.project_id == id) {
                    Some(existing) if existing.confidence >= confidence => {}
                    Some(existing) => {
                        existing.confidence = confidence;
                        existing.reason = row.reason.trim().to_owned();
                    }
                    None => proposal.projects.push(ProjectAssignment {
                        project_id: id.to_owned(),
                        confidence,
                        reason: row.reason.trim().to_owned(),
                    }),
                }
            }
            let Some(new) = reply.new_project else {
                continue;
            };
            if known.contains(&fold_name(&new.name)) {
                continue;
            }
            let Some(evidence) = evidence::find_in(&lines, &new.evidence)
                .or_else(|| evidence::find(self.source, &new.evidence))
            else {
                unsupported.push(Unsupported {
                    what: "new_project",
                    text: new.name.trim().to_owned(),
                    quote: new.evidence,
                });
                continue;
            };
            let confidence = clamp(new.confidence);
            if proposal
                .new_project
                .as_ref()
                .is_none_or(|current| current.confidence < confidence)
            {
                proposal.new_project = Some(NewProjectProposal {
                    name: new.name.trim().to_owned(),
                    description: new.description.trim().to_owned(),
                    evidence,
                    confidence,
                });
            }
        }
        proposal
            .projects
            .sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
        proposal
    }
}

/// What the extraction found, before merging the parts.
#[derive(Default)]
struct Extracted {
    people: Vec<ProposedPerson>,
    items: Vec<ProposedItem>,
    unsupported: Vec<Unsupported>,
}

impl Extracted {
    /// Adds the reply on one part (or half part), keeping only what its quotes support.
    fn add(
        &mut self,
        source: &SourceText,
        projects: &[KnownProject],
        part: usize,
        lines: &[Line],
        reply: ExtractionReply,
    ) {
        // A project id that is not in the list counts as no project.
        let project = |id: Option<String>| -> Option<String> {
            let id = id?;
            let id = id.trim();
            projects.iter().find(|p| p.id == id).map(|p| p.id.clone())
        };
        // A quote is looked for in the part first, so a phrase said twice maps to the
        // place the model read; then anywhere in the source.
        let mut find = |what: &'static str, text: &str, quote: &str| {
            let found = evidence::find_in(lines, quote).or_else(|| evidence::find(source, quote));
            if found.is_none() {
                self.unsupported.push(Unsupported {
                    what,
                    text: text.trim().to_owned(),
                    quote: quote.to_owned(),
                });
            }
            found
        };
        let mut people = Vec::new();
        for PersonRow {
            name,
            role,
            evidence,
            confidence,
        } in reply.people
        {
            // The user is not a person to extract.
            if name.trim().eq_ignore_ascii_case(labels::ME) {
                continue;
            }
            if let Some(evidence) = find("people", &name, &evidence) {
                people.push(ProposedPerson {
                    name: name.trim().to_owned(),
                    role: role
                        .map(|r| r.trim().to_owned())
                        .filter(|r| !prompt_placeholder(r)),
                    evidence,
                    confidence: clamp(confidence),
                });
            }
        }
        let mut items = Vec::new();
        let mut item = |kind: ItemKind, text: &str, quote: &str, confidence: f64| {
            let what = match kind {
                ItemKind::Decision => "decisions",
                ItemKind::Action => "actions",
                ItemKind::Requirement => "requirements",
                ItemKind::OpenQuestion => "open_questions",
            };
            find(what, text, quote).map(|evidence| ProposedItem {
                kind,
                text: text.trim().to_owned(),
                state: kind.initial_state(),
                owner: None,
                due_on: None,
                decided_on: None,
                reason: None,
                supersedes: None,
                project: None,
                evidence,
                confidence: clamp(confidence),
                verdict: None,
                also_said: Vec::new(),
                folded: Vec::new(),
                part,
            })
        };
        for DecisionRow {
            text,
            date,
            reason,
            supersedes,
            evidence,
            confidence,
            project: about,
        } in reply.decisions
        {
            if let Some(mut decision) = item(ItemKind::Decision, &text, &evidence, confidence) {
                decision.project = project(about);
                decision.decided_on = Some(
                    date.filter(|d| is_date(d.trim()))
                        .map_or_else(|| source.date.clone(), |d| d.trim().to_owned()),
                );
                decision.reason = optional_text(reason);
                decision.supersedes = optional_text(supersedes);
                items.push(decision);
            }
        }
        for ActionRow {
            text,
            owner,
            status,
            due_on,
            evidence,
            confidence,
            project: about,
        } in reply.actions
        {
            if let Some(mut action) = item(ItemKind::Action, &text, &evidence, confidence) {
                action.project = project(about);
                action.owner = Owner::parse(owner.as_deref());
                // A deadline that is not a calendar date is left out, not the action.
                action.due_on = due_on.map(|d| d.trim().to_owned()).filter(|d| is_date(d));
                if status.trim().eq_ignore_ascii_case("closed") {
                    action.state = ItemState::Done;
                }
                items.push(action);
            }
        }
        for (kind, rows) in [
            (ItemKind::Requirement, reply.requirements),
            (ItemKind::OpenQuestion, reply.open_questions),
        ] {
            for TextRow {
                text,
                evidence,
                confidence,
                project: about,
            } in rows
            {
                if let Some(mut found) = item(kind, &text, &evidence, confidence) {
                    found.project = project(about);
                    items.push(found);
                }
            }
        }
        self.people.extend(people);
        self.items.extend(items);
    }
}

/// Items of all parts, in extraction order (by kind, then part), without the copies
/// found twice in the overlap between parts: the same kind, and the same quoted stretch
/// or the same text. The first copy stays, with the higher confidence of the two.
fn merge_items(items: Vec<ProposedItem>) -> Vec<ProposedItem> {
    let rank = |kind: ItemKind| match kind {
        ItemKind::Decision => 0,
        ItemKind::Action => 1,
        ItemKind::Requirement => 2,
        ItemKind::OpenQuestion => 3,
    };
    let mut items = items;
    items.sort_by_key(|item| (rank(item.kind), item.part));
    let mut merged: Vec<ProposedItem> = Vec::with_capacity(items.len());
    // Indexes of the kept items, so a long source with many items is merged in
    // O(n log n): by kind and folded text, and by kind and start of the quoted stretch.
    let mut by_text: HashMap<(ItemKind, String), Vec<usize>> = HashMap::new();
    let mut by_start: HashMap<ItemKind, BTreeMap<usize, Vec<usize>>> = HashMap::new();
    let mut longest = 0;
    for item in items {
        let text = fold_name(&item.text);
        let span = item.evidence.span.clone();
        let other_part = |index: &usize| merged[*index].part != item.part;
        let same_text = by_text
            .get(&(item.kind, text.clone()))
            .and_then(|kept| kept.iter().copied().find(other_part));
        let overlapping = || {
            let starts = by_start.get(&item.kind)?;
            starts
                .range(span.start.saturating_sub(longest)..span.end)
                .flat_map(|(_, kept)| kept.iter().copied())
                .find(|index| other_part(index) && overlaps(&merged[*index].evidence.span, &span))
        };
        match same_text.or_else(overlapping) {
            Some(index) => {
                let kept = &mut merged[index];
                kept.confidence = kept.confidence.max(item.confidence);
                if kept.project.is_none() {
                    kept.project = item.project;
                }
                if kept.due_on.is_none() {
                    kept.due_on = item.due_on;
                }
            }
            None => {
                let index = merged.len();
                longest = longest.max(span.len());
                by_text.entry((item.kind, text)).or_default().push(index);
                by_start
                    .entry(item.kind)
                    .or_default()
                    .entry(span.start)
                    .or_default()
                    .push(index);
                merged.push(item);
            }
        }
    }
    merged
}

/// People without repeats: the same name, ignoring case and punctuation. The most
/// confident copy stays, with a role if any copy has one.
fn merge_people(people: Vec<ProposedPerson>) -> Vec<ProposedPerson> {
    let mut merged: Vec<ProposedPerson> = Vec::with_capacity(people.len());
    // Index in `merged` of the kept entry for each folded name, so a person is
    // matched in O(1) instead of scanning the whole merged list each time (which
    // is O(n²) overall, checking every kept name on every call).
    let mut by_name: HashMap<String, usize> = HashMap::with_capacity(people.len());
    for person in people {
        let folded = fold_name(&person.name);
        match by_name.get(&folded).copied() {
            Some(index) => {
                let kept = &mut merged[index];
                let role = kept.role.clone().or_else(|| person.role.clone());
                if person.confidence > kept.confidence {
                    *kept = person;
                }
                kept.role = kept.role.clone().or(role);
            }
            None => {
                by_name.insert(folded, merged.len());
                merged.push(person);
            }
        }
    }
    merged
}

fn overlaps(a: &std::ops::Range<usize>, b: &std::ops::Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}

/// A name or text compared ignoring case, spacing and punctuation.
fn fold_name(text: &str) -> String {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn clamp(confidence: f64) -> f64 {
    if confidence.is_finite() {
        confidence.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn prompt_placeholder(text: &str) -> bool {
    crate::providers::structured::is_placeholder(text)
}

fn optional_text(text: Option<String>) -> Option<String> {
    text.map(|t| t.trim().to_owned())
        .filter(|t| !prompt_placeholder(t))
}

/// Whether `text` is a calendar date written `YYYY-MM-DD`: a day that exists, since the
/// library refuses one that does not (`2026-02-30`).
pub(crate) fn is_date(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    let number = |range: std::ops::Range<usize>| -> Option<u32> {
        text.get(range)
            .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))?
            .parse()
            .ok()
    };
    let (Some(year), Some(month), Some(day)) = (number(0..4), number(5..7), number(8..10)) else {
        return false;
    };
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=days).contains(&day)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits(context: u32, output: Option<u32>) -> ModelLimits {
        ModelLimits {
            context_tokens: Some(context),
            max_output_tokens: output,
        }
    }

    fn source() -> SourceText {
        SourceText::from_text(SourceType::Note, "2026-10-01", "it", "Testo.")
    }

    #[test]
    fn budgets_follow_the_model_limits() {
        let big = Budget::new(limits(200_000, Some(16_000)), &source(), &[]).unwrap();
        assert_eq!(big.extraction, EXTRACTION_OUTPUT_TOKENS);
        assert_eq!(big.assignment, ASSIGNMENT_OUTPUT_TOKENS);
        assert!(big.text > 140_000 && big.text < 160_000, "{big:?}");
        assert_eq!(big.halved().text, big.text / 2);
        // Extraction parts are sized for the reply, not for the context.
        assert_eq!(big.part, EXTRACTION_OUTPUT_TOKENS / 2);
        // After "prompt too long" the extraction parts are halved too, not only the
        // assignment's: on a large context they are much smaller than the room (#174).
        assert_eq!(big.halved().part, big.part / 2);

        let small = Budget::new(limits(16_000, Some(2_000)), &source(), &[]).unwrap();
        assert_eq!(small.extraction, 2_000);
        assert!(small.text >= MIN_INPUT_TOKENS);
        assert_eq!(small.part, 1_000);

        let tiny_output = Budget::new(limits(16_000, Some(500)), &source(), &[]).unwrap();
        assert_eq!(tiny_output.part, MIN_INPUT_TOKENS / 2);
        let halved = Budget::new(limits(9_000, Some(2_000)), &source(), &[])
            .unwrap()
            .halved();
        assert!(halved.part <= halved.text, "{halved:?}");

        let err = Budget::new(limits(4_000, None), &source(), &[]).unwrap_err();
        assert_eq!(err.kind, ErrorKind::ContextExceeded);
        let err = Budget::new(ModelLimits::default(), &source(), &[]).unwrap_err();
        assert_eq!(err.kind, ErrorKind::LimitsUnknown);
    }

    #[test]
    fn owners_and_dates_are_read() {
        assert_eq!(Owner::parse(Some(" io ")), Some(Owner::Me));
        assert_eq!(
            Owner::parse(Some("Marco")),
            Some(Owner::Named("Marco".into()))
        );
        assert_eq!(Owner::parse(Some("null")), None);
        assert_eq!(Owner::parse(None), None);
        for good in ["2026-09-21", "2026-12-31", "2028-02-29", "2000-02-29"] {
            assert!(is_date(good), "{good}");
        }
        for bad in [
            "2026-13-01",
            "21/09/2026",
            "2026-9-21",
            "domani",
            "2026-02-29",
            "2100-02-29",
            "2026-11-31",
            "2026-12-00",
            "2026-00-10",
            "2026-12-04T10:00",
        ] {
            assert!(!is_date(bad), "{bad}");
        }
    }

    fn item(
        kind: ItemKind,
        text: &str,
        span: std::ops::Range<usize>,
        part: usize,
        confidence: f64,
    ) -> ProposedItem {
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
                quote: text.into(),
                anchor: Anchor::Segment(1),
                span,
            },
            confidence,
            verdict: None,
            also_said: Vec::new(),
            folded: Vec::new(),
            part,
        }
    }

    #[test]
    fn copies_from_the_overlap_are_merged() {
        let items = vec![
            item(ItemKind::Action, "Mandare la stima", 10..30, 0, 0.7),
            item(ItemKind::Decision, "Lancio a maggio", 40..60, 0, 0.9),
            item(ItemKind::Action, "Mandare la stima!", 12..28, 1, 0.8),
            item(ItemKind::Action, "Mandare la stima", 500..520, 1, 0.6),
            item(ItemKind::Action, "Altro compito", 700..720, 1, 0.9),
            // The same stretch in the same part is two items the model meant.
            item(ItemKind::Action, "Secondo compito", 10..30, 0, 0.9),
        ];
        let merged = merge_items(items);
        let texts: Vec<(&str, f64)> = merged
            .iter()
            .map(|i| (i.text.as_str(), i.confidence))
            .collect();
        assert_eq!(
            texts,
            [
                ("Lancio a maggio", 0.9),
                ("Mandare la stima", 0.8),
                ("Secondo compito", 0.9),
                ("Altro compito", 0.9)
            ]
        );
    }
}
