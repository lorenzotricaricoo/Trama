//! "Check this model" (#375): a few short invented sources, bundled with the app, go
//! through the real steps of a task on the user's provider and model, and the result says
//! whether the model can do what the task asks.
//!
//! - **extraction**: the three sources of `probe/` through [`super::curate`] (assignment,
//!   extraction, filter), and the second one through [`super::linking`] too, against the
//!   items the first one holds;
//! - **summary**: one summary ([`crate::summary`]) of the source in the app's language;
//! - **page writing**: one page ([`super::pages::write_sections`]) from fixed facts of
//!   that source.
//!
//! Nothing is written to the library but the usage of the calls, which counts against the
//! monthly budget like any call; the budget guard applies to each request. The sources are
//! invented (people, companies, projects), and still the report keeps no text of the
//! model's replies: only counts, the request formats and the confidences.
//!
//! Each source has its expected content next to it (`<id>.json`): the handful of facts it
//! holds (a decision, actions with an owner and a deadline said in words, an open
//! question, an action the second source closes), the words a summary of it should name,
//! and the facts of its page. The report counts how many were found: a recall on a tiny
//! set, given as counts. The verdict is decided in one place, [`judge`].

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use serde::Deserialize;

use super::linking::{self, KnownItem, Relation};
use super::pages::{self, PageInput};
use super::prompt::{self, Step};
use super::thresholds::{self, ReviewKind};
use super::{Asker, Curation, KnownProject, NoReplies, Owner, SourceText, SourceType, evidence};
use crate::jobs::{JobError, SharedLibrary, lock};
use crate::providers::{
    self, ClientConfig, SecretStore, StructuredCall, TaskModelClient, TokenUsage, error_code,
    estimate_tokens,
};
use crate::storage::{Id, ItemKind, ItemState, ModelTask, ProviderModel, Role, Segment};

/// One bundled source: its text and what it holds.
struct Bundled {
    text: &'static str,
    expected: &'static str,
}

/// The sources, in the order they are read: two meetings of one Italian project (the
/// second closes an action of the first) and one English meeting of another.
const SOURCES: &[Bundled] = &[
    Bundled {
        text: include_str!("probe/lanterna-1.md"),
        expected: include_str!("probe/lanterna-1.json"),
    },
    Bundled {
        text: include_str!("probe/lanterna-2.md"),
        expected: include_str!("probe/lanterna-2.json"),
    },
    Bundled {
        text: include_str!("probe/kestrel-1.md"),
        expected: include_str!("probe/kestrel-1.json"),
    },
];

/// The projects the assignment chooses from.
fn projects() -> Vec<KnownProject> {
    let project = |id: &str, name: &str, description: &str| KnownProject {
        id: id.to_owned(),
        name: name.to_owned(),
        aliases: Vec::new(),
        description: description.to_owned(),
        notes: Vec::new(),
    };
    vec![
        project(
            "lanterna",
            "Lanterna",
            "App di prenotazione dei corsi per le Palestre Ardesia.",
        ),
        project(
            "kestrel",
            "Kestrel",
            "Cold room dashboard for Northfield Dairy.",
        ),
    ]
}

/// What a source is expected to hold (`probe/<id>.json`).
#[derive(Debug, Clone, Deserialize)]
struct Expected {
    date: String,
    language: String,
    /// The project the assignment should choose.
    project: String,
    facts: Vec<ExpectedFact>,
    /// What the knowledge base holds when the source arrives: the linking step runs only
    /// for a source that has some.
    #[serde(default)]
    known: Vec<ExpectedKnown>,
    #[serde(default)]
    links: Vec<ExpectedLink>,
    /// The words a summary should name: each group, all of its words (lower case,
    /// matched as the start of a word or inside one).
    #[serde(default)]
    summary: Vec<Vec<String>>,
    /// The facts of the page written from it.
    #[serde(default)]
    page: Option<PageInput>,
}

#[derive(Debug, Clone, Deserialize)]
struct ExpectedFact {
    /// `decision`, `action`, `requirement` or `open_question`.
    kind: String,
    /// Words the item's text holds, lower case: the item is this fact when its quote
    /// overlaps [`Self::evidence`] or its text holds all of them.
    keywords: Vec<String>,
    /// Where the source says it, word for word.
    evidence: String,
    /// For an action: who owns it (`Io` for the user), a part of their name.
    #[serde(default)]
    owner: Option<String>,
    /// For an action: the deadline said in words, resolved against the source's date.
    #[serde(default)]
    due_on: Option<String>,
    /// For an action: the source says it is done.
    #[serde(default)]
    closed: bool,
}

#[derive(Debug, Clone, Deserialize)]
struct ExpectedKnown {
    /// `action` or `decision`.
    kind: String,
    text: String,
    #[serde(default)]
    owner: Option<String>,
    #[serde(default)]
    due_on: Option<String>,
    date: String,
}

#[derive(Debug, Clone, Deserialize)]
struct ExpectedLink {
    /// The quote of the new item.
    evidence: String,
    /// Its place in `known`.
    known: usize,
    /// `closes`, `updates` or `replaces`.
    relation: String,
}

fn expected(source: &Bundled) -> Expected {
    serde_json::from_str(source.expected).expect("the expected content of a probe source is JSON")
}

fn source_text(source: &Bundled, expected: &Expected) -> SourceText {
    SourceText::from_text(
        SourceType::Meeting,
        &expected.date,
        &expected.language,
        source.text,
    )
}

/// The source the summary and the page are written from: the one in the app's language,
/// English for any language without one.
fn single_source(language: &str) -> &'static Bundled {
    let italian = language.split(['-', '_']).next() == Some("it");
    if italian { &SOURCES[0] } else { &SOURCES[2] }
}

fn kind_of(name: &str) -> Option<ItemKind> {
    match name {
        "decision" => Some(ItemKind::Decision),
        "action" => Some(ItemKind::Action),
        "requirement" => Some(ItemKind::Requirement),
        "open_question" => Some(ItemKind::OpenQuestion),
        _ => None,
    }
}

/// A step of the check, as the progress and the report name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ProbeStep {
    Assignment,
    Extraction,
    Filter,
    Linking,
    Summary,
    Page,
}

impl ProbeStep {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Assignment => "assignment",
            Self::Extraction => "extraction",
            Self::Filter => "filter",
            Self::Linking => "linking",
            Self::Summary => "summary",
            Self::Page => "page",
        }
    }

    /// The step a structured call is for, by the name of its schema.
    fn of_schema(name: &str) -> Option<Self> {
        match name {
            "curator_assignment" => Some(Self::Assignment),
            "curator_extraction" => Some(Self::Extraction),
            "curator_filter" => Some(Self::Filter),
            "curator_linking" => Some(Self::Linking),
            "meeting_summary" | "meeting_notes" => Some(Self::Summary),
            "page_writing" => Some(Self::Page),
            _ => None,
        }
    }
}

/// Where the check is: the step that just started, on which source (from 1) of how many.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub step: ProbeStep,
    pub source: usize,
    pub sources: usize,
}

/// Told when each step starts.
pub type ProgressHook = Arc<dyn Fn(Progress) + Send + Sync>;

/// How the structured replies of one step went, over all its calls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepReport {
    pub step: ProbeStep,
    /// Structured calls made.
    pub calls: u32,
    /// Replies received: more than `calls` when a reply was asked again.
    pub replies: u32,
    /// Calls that ended without the structure asked for.
    pub failed_calls: u32,
    /// The request format that finally gave the structure: the furthest from
    /// `json_schema` over the calls that got it (`json_schema`, `json_object` or
    /// `prompted`); `None` when no call did.
    pub format: Option<&'static str>,
}

/// How many of something were found, of how many.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Count {
    pub found: u32,
    pub of: u32,
}

impl Count {
    fn add(&mut self, found: bool) {
        self.of += 1;
        self.found += u32::from(found);
    }

    fn all(self) -> bool {
        self.found == self.of
    }
}

/// The confidences of the items found.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Confidences {
    pub items: u32,
    pub min: f64,
    pub median: f64,
    pub max: f64,
    /// Items at or above the review threshold of the model for their kind.
    pub confident: u32,
    /// The review threshold of the model ([`thresholds`]): the one of a decision, which
    /// every kind shares today.
    pub threshold: f64,
}

/// Time, tokens and cost of the check.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    /// Replies the provider sent with their usage.
    pub requests: u32,
    pub input_tokens: u64,
    pub output_tokens: u64,
    /// In millionths of the currency of Settings; `None` when the model has no price.
    pub cost_micros: Option<u64>,
    pub elapsed_ms: u64,
}

/// What the check says of the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Good,
    Warning,
    NotUsable,
}

impl Verdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Good => "good",
            Self::Warning => "warning",
            Self::NotUsable => "not_usable",
        }
    }
}

/// Why the verdict is what it is, each with what the user can read in the detail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    /// A step never got the structure asked for (`code`: the error it ended with).
    NoStructure { step: ProbeStep, code: String },
    /// Fewer than half of the quotes were found in the source.
    QuotesNotFound(Count),
    /// Fewer than half of the citations were to facts the page was given.
    CitationsNotGiven(Count),
    /// None of the expected content was found.
    NothingFound(Count),
    /// The structure came only with a request format other than `json_schema`.
    FallbackFormat { format: &'static str },
    /// A step needed more than one reply for the structure.
    Retried { step: ProbeStep },
    /// Some quotes were not found in the source.
    SomeQuotesNotFound(Count),
    /// Some citations were to facts the page was not given.
    SomeCitationsNotGiven(Count),
    /// Some of the expected content was not found.
    FactsMissed(Count),
    /// No item reached the review threshold: nothing would be confident.
    NothingConfident { threshold_percent: u32 },
}

impl Reason {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NoStructure { .. } => "no_structure",
            Self::QuotesNotFound(_) => "quotes_not_found",
            Self::CitationsNotGiven(_) => "citations_not_given",
            Self::NothingFound(_) => "nothing_found",
            Self::FallbackFormat { .. } => "fallback_format",
            Self::Retried { .. } => "retried",
            Self::SomeQuotesNotFound(_) => "some_quotes_not_found",
            Self::SomeCitationsNotGiven(_) => "some_citations_not_given",
            Self::FactsMissed(_) => "facts_missed",
            Self::NothingConfident { .. } => "nothing_confident",
        }
    }
}

/// The result of a check.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub task: ModelTask,
    pub model_id: String,
    /// The steps, in the order of the pipeline.
    pub steps: Vec<StepReport>,
    /// Extraction: the quotes of the items, people and projects found in the source.
    pub quotes: Option<Count>,
    /// Page writing: the citations to facts the page was given.
    pub citations: Option<Count>,
    /// The expected content found.
    pub facts: Count,
    /// Extraction: the confidences of the items kept.
    pub confidences: Option<Confidences>,
    pub usage: Usage,
    pub verdict: Verdict,
    /// The verdict's reasons, those that make a model not usable first; empty for a good
    /// one.
    pub reasons: Vec<Reason>,
}

/// About what a check costs, before it starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Estimate {
    pub requests: u32,
    pub input_tokens: u64,
    pub output_tokens: u64,
    /// `None` when the model has no price.
    pub cost_micros: Option<u64>,
}

/// Tokens of reply each step is guessed to take, for [`estimate`].
const REPLY_GUESS: &[(Step, u64)] = &[
    (Step::Assignment, 150),
    (Step::Extraction, 900),
    (Step::Filter, 300),
    (Step::Linking, 200),
];
const SUMMARY_REPLY_GUESS: u64 = 400;
const PAGE_REPLY_GUESS: u64 = 500;

/// About what a check of `task` with `model` costs: one request per step, no retry, the
/// prompts measured as the client measures them and the replies guessed. `language` is
/// the app's, which picks the source of the summary and the page.
pub fn estimate(task: ModelTask, model: &ProviderModel, language: &str) -> Estimate {
    let mut requests = 0u32;
    let mut input = 0u64;
    let mut output = 0u64;
    let mut add = |prompt: &[&str], reply: u64| {
        requests += 1;
        input += prompt
            .iter()
            .map(|p| u64::from(estimate_tokens(p)))
            .sum::<u64>();
        output += reply;
    };
    match task {
        ModelTask::Extraction => {
            let projects = projects();
            for source in SOURCES {
                let expected = expected(source);
                let language = expected.language.as_str();
                let mut steps = vec![Step::Assignment, Step::Extraction, Step::Filter];
                if !expected.known.is_empty() {
                    steps.push(Step::Linking);
                }
                for step in steps {
                    let system = prompt::system(step, language, &projects);
                    let schema = prompt::schema(step, language, &projects).schema.to_string();
                    let reply = REPLY_GUESS
                        .iter()
                        .find(|(s, _)| *s == step)
                        .map_or(0, |(_, r)| *r);
                    // The filter and the linking send items back: about an extraction reply.
                    let sent = match step {
                        Step::Filter | Step::Linking => "x".repeat(2_700),
                        _ => String::new(),
                    };
                    add(&[&system, &schema, source.text, &sent], reply);
                }
            }
        }
        ModelTask::Summary => {
            let source = single_source(language);
            let language = expected(source).language;
            let system = crate::summary::prompt::summary_system(&language);
            let schema = crate::summary::prompt::summary_schema().schema.to_string();
            add(&[&system, &schema, source.text], SUMMARY_REPLY_GUESS);
        }
        ModelTask::PageWriting => {
            let expected = expected(single_source(language));
            let input = expected.page.unwrap_or_default();
            let system = pages::system_prompt(&expected.language);
            let schema = pages::schema(&expected.language).schema.to_string();
            add(
                &[&system, &schema, &pages::user_message(&input)],
                PAGE_REPLY_GUESS,
            );
        }
        // No check of answers yet; the embeddings have their own, of one short text
        // (`providers::check_embeddings`): nothing is asked here.
        ModelTask::Answers | ModelTask::Embeddings => {}
    }
    Estimate {
        requests,
        input_tokens: input,
        output_tokens: output,
        cost_micros: model.prices.cost_micros(input, output),
    }
}

/// What the hooks of the client record while the check runs.
#[derive(Debug, Default)]
struct Recorder {
    steps: BTreeMap<ProbeStep, StepReport>,
    /// The step of the last call that ended without the structure.
    failed_step: Option<ProbeStep>,
    /// The step of the last call started.
    current: Option<ProbeStep>,
    source: usize,
    usage: Usage,
}

/// The rank of a request format, from the one asked first.
fn format_rank(format: &str) -> u8 {
    match format {
        "json_schema" => 0,
        "json_object" => 1,
        _ => 2,
    }
}

/// Checks the model chosen for `task` in the library: gets its client as a task does (no
/// model, no key, an unknown context window or a budget already spent refuse here, before
/// any call), records the usage of every reply and checks the budget before every
/// request. The library is locked only to read the model and to record each reply, never
/// during a call. `language` is the app's. `should_stop` is asked between calls; a stop
/// ends with [`JobError::stopped`]. Errors that are not about the model's replies (the
/// provider unreachable, the key refused, the budget, a stop) end the check with their
/// code; a model that never gives the structure is a report, with its verdict.
pub fn run(
    library: &SharedLibrary,
    secrets: &dyn SecretStore,
    config: ClientConfig,
    task: ModelTask,
    language: &str,
    progress: ProgressHook,
    should_stop: &dyn Fn() -> bool,
) -> Result<Report, JobError> {
    let model = {
        let library = lock(library);
        providers::task_client(&library, secrets, task, config)?
    };
    let model = model.recording_usage(Arc::clone(library));
    check(model, task, language, progress, should_stop)
}

/// [`run`] with a client ready: hooks are added to it to follow the calls.
pub fn check(
    mut model: TaskModelClient,
    task: ModelTask,
    language: &str,
    progress: ProgressHook,
    should_stop: &dyn Fn() -> bool,
) -> Result<Report, JobError> {
    let started = Instant::now();
    let recorder = Arc::new(Mutex::new(Recorder::default()));
    let sources = match task {
        ModelTask::Extraction => SOURCES.len(),
        _ => 1,
    };
    let on_usage = Arc::clone(&recorder);
    let on_call = Arc::clone(&recorder);
    model.client = model
        .client
        .also_on_usage(Arc::new(move |usage: TokenUsage| {
            if let Ok(mut recorder) = on_usage.lock() {
                recorder.usage.requests += 1;
                recorder.usage.input_tokens += usage.input_tokens;
                recorder.usage.output_tokens += usage.output_tokens;
            }
        }))
        .with_structured_hook(Arc::new(move |call: &StructuredCall<'_>| {
            let Ok(mut recorder) = on_call.lock() else {
                return;
            };
            match *call {
                StructuredCall::Started { schema } => {
                    let Some(step) = ProbeStep::of_schema(schema) else {
                        return;
                    };
                    let changed = recorder.current != Some(step);
                    recorder.current = Some(step);
                    let source = recorder.source;
                    drop(recorder);
                    if changed {
                        progress(Progress {
                            step,
                            source,
                            sources,
                        });
                    }
                }
                StructuredCall::Ended {
                    schema,
                    format,
                    replies,
                    ok,
                } => {
                    let Some(step) = ProbeStep::of_schema(schema) else {
                        return;
                    };
                    let entry = recorder.steps.entry(step).or_insert(StepReport {
                        step,
                        calls: 0,
                        replies: 0,
                        failed_calls: 0,
                        format: None,
                    });
                    entry.calls += 1;
                    entry.replies += replies;
                    if ok {
                        if entry
                            .format
                            .is_none_or(|f| format_rank(format) > format_rank(f))
                        {
                            entry.format = Some(format);
                        }
                    } else {
                        entry.failed_calls += 1;
                        recorder.failed_step = Some(step);
                    }
                }
            }
        }));

    let mut outcome = Outcome::default();
    let result = match task {
        ModelTask::Extraction => extraction(&model, &recorder, should_stop, &mut outcome),
        ModelTask::Summary => summary(&model, language, should_stop, &mut outcome),
        ModelTask::PageWriting => page(&model, language, should_stop, &mut outcome),
        ModelTask::Answers | ModelTask::Embeddings => {
            return Err(JobError::permanent(
                "invalid_operation",
                "no check of this task here",
            ));
        }
    };
    // A model that never gives the structure is a verdict; anything else ends the check.
    let failure = match result {
        Ok(()) => None,
        Err(err) if never_structured(&err.code) => Some(err.code),
        Err(err) => return Err(err),
    };

    let recorder = std::mem::take(&mut *recorder.lock().unwrap_or_else(PoisonError::into_inner));
    let mut usage = recorder.usage;
    usage.cost_micros = model
        .model
        .prices
        .cost_micros(usage.input_tokens, usage.output_tokens);
    usage.elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let steps: Vec<StepReport> = recorder.steps.into_values().collect();
    let failed = failure.map(|code| {
        let step = recorder
            .failed_step
            .or(recorder.current)
            .unwrap_or(ProbeStep::Extraction);
        (step, code)
    });
    let confidences = (task == ModelTask::Extraction).then(|| confidences(&model, &outcome.items));
    let mut report = Report {
        task,
        model_id: model.model.model_id.clone(),
        steps,
        quotes: (task == ModelTask::Extraction).then_some(outcome.quotes),
        citations: (task == ModelTask::PageWriting).then_some(outcome.citations),
        facts: outcome.facts,
        confidences: confidences.flatten(),
        usage,
        verdict: Verdict::Good,
        reasons: Vec::new(),
    };
    (report.verdict, report.reasons) = judge(&report, failed);
    Ok(report)
}

/// Errors that mean the model's replies never had the structure asked for: a bad reply
/// still bad after the client's attempts, or one still cut at the output limit after its
/// raises (the bundled sources are short: a model whose reply does not fit is not usable).
fn never_structured(code: &str) -> bool {
    error_code::BAD_CONTENT.contains(&code) || code == error_code::TRUNCATED
}

/// What the steps found, counted as they go.
#[derive(Debug, Default)]
struct Outcome {
    quotes: Count,
    citations: Count,
    facts: Count,
    /// Kind and confidence of each item kept.
    items: Vec<(ItemKind, f64)>,
}

fn confidences(model: &TaskModelClient, items: &[(ItemKind, f64)]) -> Option<Confidences> {
    if items.is_empty() {
        return None;
    }
    let model_id = &model.model.model_id;
    let mut values: Vec<f64> = items.iter().map(|(_, c)| *c).collect();
    values.sort_by(f64::total_cmp);
    let n = values.len();
    let median = if n % 2 == 1 {
        values[n / 2]
    } else {
        f64::midpoint(values[n / 2 - 1], values[n / 2])
    };
    let confident = items
        .iter()
        .filter(|(kind, c)| thresholds::applies_on_its_own(model_id, ReviewKind::Item(*kind), *c))
        .count();
    Some(Confidences {
        items: u32::try_from(n).unwrap_or(u32::MAX),
        min: values[0],
        median,
        max: values[n - 1],
        confident: u32::try_from(confident).unwrap_or(u32::MAX),
        threshold: thresholds::review_threshold(model_id, ReviewKind::Item(ItemKind::Decision)),
    })
}

fn stop(should_stop: &dyn Fn() -> bool) -> Result<(), JobError> {
    if should_stop() {
        Err(JobError::stopped())
    } else {
        Ok(())
    }
}

/// The extraction task: every source through assignment, extraction and filter, and
/// linking where the source has known items.
fn extraction(
    model: &TaskModelClient,
    recorder: &Mutex<Recorder>,
    should_stop: &dyn Fn() -> bool,
    outcome: &mut Outcome,
) -> Result<(), JobError> {
    let projects = projects();
    // Every expected fact counts, also those of a source a failure did not reach.
    let all: Vec<Expected> = SOURCES.iter().map(expected).collect();
    let total: u32 = all.iter().map(fact_count).sum();
    outcome.facts.of = total;
    for (index, (bundled, expected)) in SOURCES.iter().zip(&all).enumerate() {
        stop(should_stop)?;
        if let Ok(mut recorder) = recorder.lock() {
            recorder.source = index + 1;
            recorder.current = None;
        }
        let source = source_text(bundled, expected);
        let curation = super::curate(model, &source, &projects, &|_| {}, should_stop)?;
        count_quotes(&curation, &mut outcome.quotes);
        outcome
            .items
            .extend(curation.items().map(|item| (item.kind, item.confidence)));
        let text = source.text();
        let mut facts = Count::default();
        facts.add(
            curation
                .assignment
                .projects
                .first()
                .is_some_and(|p| p.project_id == expected.project),
        );
        for fact in &expected.facts {
            count_fact(&curation, &text, fact, &mut facts);
        }
        if !expected.known.is_empty() {
            stop(should_stop)?;
            let known = known_items(&expected.known);
            let asker = Asker {
                model,
                replies: &NoReplies,
                halvings: &std::cell::Cell::new(0),
            };
            let linked = linking::link(&asker, &source, &curation, &known, &[], should_stop)?;
            for link in &expected.links {
                let relation = match link.relation.as_str() {
                    "closes" => Relation::Closes,
                    "updates" => Relation::Updates,
                    _ => Relation::Replaces,
                };
                facts.add(linked.links.iter().any(|l| {
                    l.known == link.known
                        && l.relation == relation
                        && overlaps(
                            &text,
                            &curation.candidates[l.candidate].evidence.quote,
                            &link.evidence,
                        )
                }));
            }
        }
        outcome.facts.found += facts.found;
    }
    Ok(())
}

/// The facts a source counts for the extraction: the assignment, each item, its owner,
/// deadline and closing, and each link.
fn fact_count(expected: &Expected) -> u32 {
    let facts: usize = expected
        .facts
        .iter()
        .map(|f| {
            1 + usize::from(f.owner.is_some())
                + usize::from(f.due_on.is_some())
                + usize::from(f.closed)
        })
        .sum();
    u32::try_from(1 + facts + expected.links.len()).unwrap_or(u32::MAX)
}

/// The quotes the model gave and how many were found in the source: those of the items
/// and people kept, of a new project, and those dropped because they were not found.
fn count_quotes(curation: &Curation, quotes: &mut Count) {
    let found = curation.candidates.len()
        + curation.people.len()
        + usize::from(curation.assignment.new_project.is_some());
    let found = u32::try_from(found).unwrap_or(u32::MAX);
    let missing = u32::try_from(curation.unsupported.len()).unwrap_or(u32::MAX);
    quotes.found += found;
    quotes.of += found + missing;
}

/// Whether `quote` and `expected` are said at overlapping places of `text`.
fn overlaps(text: &str, quote: &str, expected: &str) -> bool {
    match (
        evidence::locate(text, quote),
        evidence::locate(text, expected),
    ) {
        (Some(a), Some(b)) => a.start < b.end && b.start < a.end,
        _ => false,
    }
}

/// Adds the fact and its owner, deadline and closing to `facts`: each is found when a
/// kept item of its kind is the fact (its quote overlaps the fact's, or its text holds
/// the keywords) and has it right.
fn count_fact(curation: &Curation, text: &str, fact: &ExpectedFact, facts: &mut Count) {
    let kind = kind_of(&fact.kind);
    let item = curation.items().find(|item| {
        Some(item.kind) == kind
            && (overlaps(text, &item.evidence.quote, &fact.evidence) || {
                let lower = item.text.to_lowercase();
                fact.keywords.iter().all(|k| lower.contains(k.as_str()))
            })
    });
    facts.add(item.is_some());
    if let Some(owner) = &fact.owner {
        let right = item
            .and_then(|i| i.owner.as_ref())
            .is_some_and(|o| match o {
                Owner::Me => owner == "Io",
                Owner::Named(name) => name.to_lowercase().contains(&owner.to_lowercase()),
            });
        facts.add(right);
    }
    if let Some(due_on) = &fact.due_on {
        facts.add(item.is_some_and(|i| i.due_on.as_deref() == Some(due_on.as_str())));
    }
    if fact.closed {
        facts.add(item.is_some_and(|i| i.state == ItemState::Done));
    }
}

fn known_items(known: &[ExpectedKnown]) -> Vec<KnownItem> {
    known
        .iter()
        .enumerate()
        .map(|(at, k)| KnownItem {
            id: Id::from_u128(at as u128 + 1),
            kind: kind_of(&k.kind).unwrap_or(ItemKind::Decision),
            text: k.text.clone(),
            owner: k.owner.clone(),
            due_on: k.due_on.clone(),
            project_id: None,
            date: k.date.clone(),
        })
        .collect()
}

/// The segments of a bundled meeting: one per `[HH:MM:SS] Io|Altri: …` line.
fn segments(text: &str) -> Vec<Segment> {
    let mut segments: Vec<Segment> = Vec::new();
    for line in text.lines() {
        let Some((time, rest)) = line.strip_prefix('[').and_then(|l| l.split_once("] ")) else {
            continue;
        };
        let Some(start_ms) = crate::summary::prompt::parse_time(time) else {
            continue;
        };
        let (role, said) = match rest.split_once(": ") {
            Some(("Io", said)) => (Role::Me, said),
            Some((_, said)) => (Role::Others, said),
            None => (Role::Others, rest),
        };
        if let Some(last) = segments.last_mut() {
            last.end_ms = start_ms;
        }
        let seq = u32::try_from(segments.len() + 1).unwrap_or(u32::MAX);
        segments.push(Segment {
            id: i64::from(seq),
            version_id: Id::from_u128(0),
            seq,
            role,
            start_ms,
            end_ms: start_ms + 5_000,
            text: said.to_owned(),
        });
    }
    segments
}

/// The summary task: one summary of the source in the app's language.
fn summary(
    model: &TaskModelClient,
    language: &str,
    should_stop: &dyn Fn() -> bool,
    outcome: &mut Outcome,
) -> Result<(), JobError> {
    let source = single_source(language);
    let expected = expected(source);
    outcome.facts.of = u32::try_from(expected.summary.len()).unwrap_or(u32::MAX);
    stop(should_stop)?;
    let summary = crate::summary::write(
        model.clone(),
        &expected.language,
        segments(source.text),
        should_stop,
    )?;
    let mut said = format!("{}\n{}", summary.title, summary.body);
    for point in &summary.key_points {
        said.push('\n');
        said.push_str(&point.text);
    }
    let said = said.to_lowercase();
    outcome.facts.found = u32::try_from(
        expected
            .summary
            .iter()
            .filter(|words| words.iter().all(|w| said.contains(w.as_str())))
            .count(),
    )
    .unwrap_or(u32::MAX);
    Ok(())
}

/// The page-writing task: one project page from the fixed facts of the source in the
/// app's language.
fn page(
    model: &TaskModelClient,
    language: &str,
    should_stop: &dyn Fn() -> bool,
    outcome: &mut Outcome,
) -> Result<(), JobError> {
    let expected = expected(single_source(language));
    let input = expected.page.unwrap_or_default();
    let mut fact_ids: Vec<&str> = input
        .sections
        .iter()
        .flat_map(|s| &s.facts)
        .map(|f| f.id.as_str())
        .collect();
    fact_ids.sort_unstable();
    fact_ids.dedup();
    outcome.facts.of = u32::try_from(fact_ids.len()).unwrap_or(u32::MAX);
    stop(should_stop)?;
    let written = pages::write_sections(model, &input, &expected.language)?;
    let cited: Vec<&String> = written
        .sections
        .values()
        .flatten()
        .flat_map(|s| &s.citations)
        .collect();
    // A quote stands for its fact.
    let fact_of = |id: &str| -> Option<&str> {
        input.sections.iter().flat_map(|s| &s.facts).find_map(|f| {
            (f.id == id || f.quotes.iter().any(|q| q.id == id)).then_some(f.id.as_str())
        })
    };
    outcome.facts.found = u32::try_from(
        fact_ids
            .iter()
            .filter(|id| cited.iter().any(|c| fact_of(c) == Some(**id)))
            .count(),
    )
    .unwrap_or(u32::MAX);
    let valid = u32::try_from(cited.len()).unwrap_or(u32::MAX);
    let invalid = u32::try_from(written.invalid_citations).unwrap_or(u32::MAX);
    outcome.citations = Count {
        found: valid,
        of: valid + invalid,
    };
    Ok(())
}

/// The verdict and its reasons. The one rule of the check:
///
/// - **not usable** when a step never got the structure asked for (after the client's
///   attempts and formats), when fewer than half of the quotes are found in the source
///   (or of the page's citations are to facts it was given), or when none of the expected
///   content is found;
/// - otherwise **usable with a warning** when the structure came only with a fallback
///   format (`json_object`, `prompted`) or after asking again, when some quotes or
///   citations are wrong, when some expected content is missed, or when no item reaches
///   the review threshold (nothing would be confident: every change would wait as a doubt);
/// - otherwise **good**: the structure at the first format and the first reply, every
///   quote found, every expected fact found.
///
/// A handful of facts on three short sources: the counts are what they are, not a
/// measure of precision, and the report gives them as counts.
pub fn judge(report: &Report, failed: Option<(ProbeStep, String)>) -> (Verdict, Vec<Reason>) {
    let mut blocking = Vec::new();
    let mut warnings = Vec::new();
    if let Some((step, code)) = failed {
        blocking.push(Reason::NoStructure { step, code });
    }
    if let Some(quotes) = report.quotes.filter(|q| q.of > 0) {
        if quotes.found * 2 < quotes.of {
            blocking.push(Reason::QuotesNotFound(quotes));
        } else if !quotes.all() {
            warnings.push(Reason::SomeQuotesNotFound(quotes));
        }
    }
    if let Some(citations) = report.citations.filter(|c| c.of > 0) {
        if citations.found * 2 < citations.of {
            blocking.push(Reason::CitationsNotGiven(citations));
        } else if !citations.all() {
            warnings.push(Reason::SomeCitationsNotGiven(citations));
        }
    }
    if blocking.is_empty() {
        let facts = report.facts;
        if facts.of > 0 && facts.found == 0 {
            blocking.push(Reason::NothingFound(facts));
        } else if !facts.all() {
            warnings.push(Reason::FactsMissed(facts));
        }
    }
    let fallback = report
        .steps
        .iter()
        .filter_map(|s| s.format)
        .max_by_key(|f| format_rank(f))
        .filter(|f| format_rank(f) > 0);
    if let Some(format) = fallback {
        warnings.push(Reason::FallbackFormat { format });
    }
    for step in &report.steps {
        let retried = step.replies > step.calls || step.failed_calls > 0;
        if retried
            && !blocking
                .iter()
                .any(|r| matches!(r, Reason::NoStructure { step: s, .. } if *s == step.step))
        {
            warnings.push(Reason::Retried { step: step.step });
        }
    }
    if let Some(c) = report
        .confidences
        .filter(|c| c.items > 0 && c.confident == 0)
    {
        warnings.push(Reason::NothingConfident {
            threshold_percent: percent(c.threshold),
        });
    }
    let verdict = if !blocking.is_empty() {
        Verdict::NotUsable
    } else if !warnings.is_empty() {
        Verdict::Warning
    } else {
        Verdict::Good
    };
    blocking.extend(warnings);
    (verdict, blocking)
}

fn percent(value: f64) -> u32 {
    // A threshold is between 0 and 1.
    (value * 100.0).round().clamp(0.0, 100.0) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every bundled source reads, and every quote it expects is in its text, word for
    /// word as the evidence check reads it.
    #[test]
    fn the_expected_content_is_in_the_sources() {
        for (id, source) in SOURCES.iter().enumerate() {
            let expected = expected(source);
            let text = source_text(source, &expected).text();
            for fact in &expected.facts {
                assert!(kind_of(&fact.kind).is_some(), "{id}: {}", fact.kind);
                assert!(
                    evidence::locate(&text, &fact.evidence).is_some(),
                    "{id}: {}",
                    fact.evidence
                );
            }
            for link in &expected.links {
                assert!(evidence::locate(&text, &link.evidence).is_some());
                assert!(link.known < expected.known.len());
            }
            if let Some(page) = &expected.page {
                for quote in page
                    .sections
                    .iter()
                    .flat_map(|s| &s.facts)
                    .flat_map(|f| &f.quotes)
                {
                    let found = SOURCES.iter().any(|s| {
                        let e = super::expected(s);
                        evidence::locate(&source_text(s, &e).text(), &quote.text).is_some()
                    });
                    assert!(found, "{id}: {}", quote.text);
                }
            }
            assert!(projects().iter().any(|p| p.id == expected.project));
        }
    }

    /// A meeting's lines become segments, with their speaker and time.
    #[test]
    fn a_bundled_meeting_reads_as_segments() {
        let segments = segments(SOURCES[0].text);
        assert_eq!(segments.len(), 14);
        assert_eq!(segments[0].role, Role::Me);
        assert_eq!(segments[1].role, Role::Others);
        assert_eq!(segments[1].start_ms, 9_000);
        assert_eq!(segments[0].end_ms, 9_000);
        assert!(segments[1].text.starts_with("Ciao, sono Bianca"));
    }

    #[test]
    fn the_extraction_counts_twenty_three_facts() {
        let total: u32 = SOURCES.iter().map(|s| fact_count(&expected(s))).sum();
        assert_eq!(total, 23);
    }

    #[test]
    fn the_summary_and_the_page_follow_the_app_language() {
        assert_eq!(expected(single_source("it")).language, "it");
        assert_eq!(expected(single_source("it-IT")).language, "it");
        assert_eq!(expected(single_source("en")).language, "en");
        assert_eq!(expected(single_source("fr")).language, "en");
    }

    fn report() -> Report {
        Report {
            task: ModelTask::Extraction,
            model_id: "m".into(),
            steps: vec![StepReport {
                step: ProbeStep::Extraction,
                calls: 3,
                replies: 3,
                failed_calls: 0,
                format: Some("json_schema"),
            }],
            quotes: Some(Count { found: 10, of: 10 }),
            citations: None,
            facts: Count { found: 23, of: 23 },
            confidences: Some(Confidences {
                items: 8,
                min: 0.8,
                median: 0.9,
                max: 0.95,
                confident: 5,
                threshold: 0.9,
            }),
            usage: Usage::default(),
            verdict: Verdict::Good,
            reasons: Vec::new(),
        }
    }

    #[test]
    fn the_verdict_follows_the_rule() {
        assert_eq!(judge(&report(), None), (Verdict::Good, vec![]));

        let failed = Some((ProbeStep::Filter, "schema_mismatch".to_owned()));
        let (verdict, reasons) = judge(&report(), failed);
        assert_eq!(verdict, Verdict::NotUsable);
        assert_eq!(reasons[0].code(), "no_structure");

        let mut paraphrases = report();
        paraphrases.quotes = Some(Count { found: 4, of: 10 });
        assert_eq!(judge(&paraphrases, None).0, Verdict::NotUsable);
        paraphrases.quotes = Some(Count { found: 5, of: 10 });
        let (verdict, reasons) = judge(&paraphrases, None);
        assert_eq!(verdict, Verdict::Warning);
        assert_eq!(
            reasons[0],
            Reason::SomeQuotesNotFound(Count { found: 5, of: 10 })
        );

        let mut fallback = report();
        fallback.steps[0].format = Some("json_object");
        assert_eq!(
            judge(&fallback, None),
            (
                Verdict::Warning,
                vec![Reason::FallbackFormat {
                    format: "json_object"
                }]
            )
        );

        let mut missed = report();
        missed.facts = Count { found: 20, of: 23 };
        assert_eq!(judge(&missed, None).0, Verdict::Warning);
        missed.facts = Count { found: 0, of: 23 };
        assert_eq!(judge(&missed, None).0, Verdict::NotUsable);

        let mut unsure = report();
        if let Some(c) = &mut unsure.confidences {
            c.confident = 0;
        }
        assert_eq!(
            judge(&unsure, None),
            (
                Verdict::Warning,
                vec![Reason::NothingConfident {
                    threshold_percent: 90
                }]
            )
        );

        let mut retried = report();
        retried.steps[0].replies = 4;
        assert_eq!(
            judge(&retried, None),
            (
                Verdict::Warning,
                vec![Reason::Retried {
                    step: ProbeStep::Extraction
                }]
            )
        );
    }
}
