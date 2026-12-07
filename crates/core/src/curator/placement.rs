//! The read that places items (#335): when a source belongs to several projects, the
//! items first said in it that have no project are read again, and each goes to the
//! project of the source it is about, in silence (ADR 0010: no doubts about items).
//!
//! It runs in the `curate` job of the source ([`super::Curate`]), when the job finds its
//! current version already read: the runner's sweep queues that job for every source due
//! ([`Library::sources_to_place`], whose documentation says when one is), and so does an
//! answer or an assignment that leaves a source with several projects, which asks for a
//! sweep. One call to the model of the `extraction` task, with the client's retries and
//! usage records, per [`ITEMS_PER_REQUEST`] items, as many as fit the context window
//! with the reply; a reply still cut at the output limit is asked again in halves. The
//! request lists the source's projects (name, other names, description, the user's
//! notes) and the items (type, text, up to [`QUOTES_PER_ITEM`] quotes of the source); the
//! reply names one of those projects, or none, for each item, with a confidence.
//!
//! A placement at or above the review threshold of the model
//! ([`ReviewKind::Placement`]) is made as a change by the curator, with the model and the
//! confidence, recorded with the source and depending on the assignment of the project:
//! it shows in the history and is undone like the curator's other changes, and undoing
//! the assignment takes the item out again. Below it, or when the reply says none or
//! names a project that is not one of the source's, the item stays without a project.
//! What the read found is written in one transaction with the record that it read the
//! source for those projects: it is not read again until they change, whatever it
//! placed.
//!
//! Without a model for `extraction` the job waits for one, like a run on the source; the
//! budget pauses it like any call. Prompt, schema and input format are versioned apart
//! from the run on a source, as [`PLACEMENT_PROMPT_VERSION`].

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::job::wait_for_model;
use super::prompt::{FORMAT_HINT, messages, project_block, python_json};
use super::thresholds::{ReviewKind, applies_on_its_own};
use super::{KnownProject, clamp};
use crate::jobs::{JobContext, JobError};
use crate::providers::{
    self, ClientConfig, ErrorKind, JsonSchema, OutputLimit, ProviderError, SecretStore,
    TaskModelClient, budget, estimate_tokens, reply_tokens,
};
use crate::storage::{
    ChangeOutcome, EvidenceRole, Id, ItemsToPlace, Job, Library, ModelTask, Result, TargetKind,
};

/// Version of the placement prompt, schema and input format: `placement-v1`.
pub const PLACEMENT_PROMPT_VERSION: &str = "placement-v1";

pub(crate) const PLACEMENT_PROMPT: &str = include_str!("prompts/placement.txt");
pub(crate) const PLACEMENT_SCHEMA: &str = include_str!("schemas/placement.schema.json");

/// Items sent to the model in one request.
pub const ITEMS_PER_REQUEST: usize = 40;
/// Longest placement reply asked for, in tokens.
pub const PLACEMENT_OUTPUT_TOKENS: u32 = 2048;
/// Quotes of an item shown to the model.
pub const QUOTES_PER_ITEM: usize = 2;
/// Characters of a quote sent to the model.
const QUOTE_CHARS: usize = 300;
/// Room for the framing of a request, besides the prompt, the schema and the items.
const ALLOWANCE: u32 = 200;

/// An item as the request shows it.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct ItemView {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub text: String,
    pub quotes: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub(crate) struct PlacementReply {
    pub items: Vec<PlacementRow>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub(crate) struct PlacementRow {
    pub id: String,
    pub project_id: Option<String>,
    pub confidence: f64,
}

/// The system prompt, with the source's projects.
pub(crate) fn system(projects: &[KnownProject]) -> String {
    PLACEMENT_PROMPT
        .replace("{projects}", &project_block(projects))
        .replace("{format_hint}", FORMAT_HINT)
}

/// The reply schema. The project id is a string or null, not an enum of the listed ids:
/// the client checks a reply against the schema, and a reply naming another project
/// would fail the whole read, where [`Request::ask`] refuses that row only.
pub(crate) fn schema() -> JsonSchema {
    JsonSchema {
        name: "curator_placement".to_owned(),
        schema: serde_json::from_str(PLACEMENT_SCHEMA).expect("curator schemas are JSON"),
        strict: true,
    }
}

/// The user message: the items, as in the evaluation.
pub(crate) fn user(items: &[&ItemView]) -> String {
    format!("ITEMS\n{}", python_json(items))
}

/// A reply must answer every item of `ids`, with a confidence: one missing, or a
/// confidence of 0, is a degenerate reply, asked again.
pub(crate) fn check(value: &Value, ids: &[String]) -> std::result::Result<(), ProviderError> {
    let reply: PlacementReply = providers::from_reply(value.clone())?;
    let mut problems = Vec::new();
    for (i, row) in reply.items.iter().enumerate() {
        if !row.confidence.is_finite() || row.confidence <= 0.0 {
            problems.push(format!("$.items[{i}].confidence"));
        }
    }
    for id in ids {
        if !reply.items.iter().any(|row| row.id.trim() == id) {
            problems.push(format!("$.items: no row for {id}"));
        }
    }
    if problems.is_empty() {
        return Ok(());
    }
    Err(ProviderError::new(
        ErrorKind::Degenerate {
            fields: problems.clone(),
        },
        format!("curator reply with empty fields: {}", problems.join(", ")),
    ))
}

/// What the model said about one item.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Verdict {
    /// One of the source's projects.
    Project { project: Id, confidence: f64 },
    /// None, more than one, or can't tell.
    NoProject,
    /// A project id that is not one of the source's: refused.
    Refused,
}

/// What a read found, by item.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Read {
    pub verdicts: HashMap<Id, Verdict>,
    /// Requests split in two because their reply was still cut at the output limit.
    pub halvings: u32,
}

/// What a read did, for the log and the tests: counts only.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlacementReport {
    /// Items read.
    pub read: usize,
    /// Items placed.
    pub placed: usize,
    /// Items whose project was below the threshold.
    pub below: usize,
    /// Items the model gave no project.
    pub none: usize,
    /// Items for which the model named a project that is not one of the source's.
    pub refused: usize,
    /// Placements not made: the item or the project changed meanwhile, or the user undid
    /// the same change.
    pub skipped: usize,
    pub halvings: u32,
}

/// The request's view of what is to place: the projects as `p1`, `p2`…, the items as
/// `i1`, `i2`…, with the real ids.
pub(crate) struct Views {
    pub projects: Vec<KnownProject>,
    pub project_ids: HashMap<String, Id>,
    pub items: Vec<ItemView>,
    pub item_ids: HashMap<String, Id>,
}

impl Views {
    pub(crate) fn of(library: &Library, to_place: &ItemsToPlace) -> Result<Self> {
        let mut projects = Vec::new();
        let mut project_ids = HashMap::new();
        for (index, project) in to_place.projects.iter().enumerate() {
            let id = format!("p{}", index + 1);
            let notes = library
                .curator_notes(TargetKind::Project, project.id)?
                .into_iter()
                .map(|n| n.text)
                .collect();
            project_ids.insert(id.clone(), project.id);
            projects.push(KnownProject {
                id,
                name: project.name.clone(),
                aliases: project.aliases.clone(),
                description: project.description.clone(),
                notes,
            });
        }
        let mut versions: HashMap<Id, bool> = HashMap::new();
        let mut items = Vec::new();
        let mut item_ids = HashMap::new();
        for (index, entry) in to_place.items.iter().enumerate() {
            let id = format!("i{}", index + 1);
            // The quotes of this source, the one that opened the item first.
            let mut quotes = Vec::new();
            let mut seen = HashSet::new();
            let mut evidence: Vec<_> = entry.evidence.iter().collect();
            evidence.sort_by_key(|e| e.role != EvidenceRole::Opened);
            for quote in evidence {
                let here = match versions.get(&quote.version_id) {
                    Some(&here) => here,
                    None => {
                        let here =
                            library.version(quote.version_id)?.source_id == to_place.source_id;
                        versions.insert(quote.version_id, here);
                        here
                    }
                };
                let text: String = quote.quote.trim().chars().take(QUOTE_CHARS).collect();
                if here && !text.is_empty() && seen.insert(text.clone()) {
                    quotes.push(text);
                }
                if quotes.len() == QUOTES_PER_ITEM {
                    break;
                }
            }
            item_ids.insert(id.clone(), entry.item.id);
            items.push(ItemView {
                id,
                kind: entry.item.kind.as_str(),
                text: entry.item.text.clone(),
                quotes,
            });
        }
        Ok(Self {
            projects,
            project_ids,
            items,
            item_ids,
        })
    }
}

/// Asks the model where each item goes: at most [`ITEMS_PER_REQUEST`] at a time, and no
/// more than fit the context window with the reply.
pub(crate) fn read(
    model: &TaskModelClient,
    views: &Views,
    should_stop: &dyn Fn() -> bool,
) -> std::result::Result<Read, JobError> {
    let limits = model.limits();
    let context = budget::context_tokens(limits)?;
    let output = reply_tokens(limits, PLACEMENT_OUTPUT_TOKENS)?;
    let system = system(&views.projects);
    let schema = schema();
    let overhead = estimate_tokens(&system)
        .saturating_add(estimate_tokens(&schema.schema.to_string()))
        .saturating_add(ALLOWANCE);
    let room = super::input_room(context, overhead, output);
    let indexes: Vec<usize> = (0..views.items.len()).collect();
    let chunks = super::linking::chunks(&indexes, room, ITEMS_PER_REQUEST, |index| {
        estimate_tokens(&user(&[&views.items[index]]))
    });
    let mut request = Request {
        model,
        system,
        schema,
        views,
        should_stop,
        read: Read::default(),
    };
    for chunk in chunks {
        let chunk: Vec<&ItemView> = chunk.iter().map(|&index| &views.items[index]).collect();
        request.ask(&chunk, OutputLimit::new(output), 0)?;
    }
    Ok(request.read)
}

struct Request<'a> {
    model: &'a TaskModelClient,
    system: String,
    schema: JsonSchema,
    views: &'a Views,
    should_stop: &'a dyn Fn() -> bool,
    read: Read,
}

impl Request<'_> {
    /// Adds the verdicts on `chunk`; asked again in halves, up to
    /// [`super::MAX_HALVINGS`] times, while the reply is still cut at the output limit.
    fn ask(
        &mut self,
        chunk: &[&ItemView],
        output: OutputLimit,
        depth: u32,
    ) -> std::result::Result<(), JobError> {
        if (self.should_stop)() {
            return Err(JobError::stopped());
        }
        let ids: Vec<String> = chunk.iter().map(|v| v.id.clone()).collect();
        let reply = self.model.ask_typed_within::<PlacementReply>(
            messages(self.system.clone(), user(chunk)),
            &self.schema,
            output,
            &|value| check(value, &ids),
        );
        match reply {
            Ok(reply) => {
                for row in reply.items {
                    let id = row.id.trim();
                    if !ids.iter().any(|i| i == id) {
                        continue;
                    }
                    let Some(&item) = self.views.item_ids.get(id) else {
                        continue;
                    };
                    let verdict = match row.project_id.as_deref().map(str::trim) {
                        None | Some("") => Verdict::NoProject,
                        Some(project) => match self.views.project_ids.get(project) {
                            Some(&project) => Verdict::Project {
                                project,
                                confidence: clamp(row.confidence),
                            },
                            None => Verdict::Refused,
                        },
                    };
                    self.read.verdicts.insert(item, verdict);
                }
                Ok(())
            }
            Err(err)
                if err.kind == ErrorKind::Truncated
                    && depth < super::MAX_HALVINGS
                    && chunk.len() > 1 =>
            {
                self.read.halvings += 1;
                let output = output.for_halves(&err);
                let (first, second) = chunk.split_at(chunk.len() / 2);
                self.ask(first, output, depth + 1)?;
                self.ask(second, output, depth + 1)
            }
            Err(err) => Err(super::still_cut("placement", err).into()),
        }
    }
}

/// Writes what a read found, and records the read, in one transaction (see the module
/// documentation). `basis` is what was read; a project the source no longer has is not
/// placed in.
pub(crate) fn write(
    library: &mut Library,
    to_place: &ItemsToPlace,
    read: &Read,
    model_id: &str,
) -> Result<PlacementReport> {
    library.transaction(|library| {
        let mut report = PlacementReport {
            read: to_place.items.len(),
            halvings: read.halvings,
            ..PlacementReport::default()
        };
        let projects = library.source_project_ids(to_place.source_id)?;
        for entry in &to_place.items {
            let item = entry.item.id;
            match read.verdicts.get(&item) {
                None | Some(Verdict::NoProject) => report.none += 1,
                Some(Verdict::Refused) => report.refused += 1,
                Some(&Verdict::Project {
                    project,
                    confidence,
                }) => {
                    if !applies_on_its_own(model_id, ReviewKind::Placement, confidence) {
                        report.below += 1;
                    } else if !projects.contains(&project) {
                        report.skipped += 1;
                    } else {
                        match library.place_item(
                            to_place.source_id,
                            item,
                            project,
                            model_id,
                            confidence,
                        )? {
                            ChangeOutcome::Applied(_) => report.placed += 1,
                            ChangeOutcome::Skipped(_) => report.skipped += 1,
                        }
                    }
                }
            }
        }
        library.record_placement_read(to_place.source_id, &to_place.basis, model_id)?;
        Ok(report)
    })
}

/// The read of the `curate` job whose source's current version was read already: `None`
/// when the source has nothing to place.
pub(super) fn place(
    secrets: &dyn SecretStore,
    config: &ClientConfig,
    job: &Job,
    ctx: &JobContext,
) -> std::result::Result<Option<PlacementReport>, JobError> {
    let source_id = job.target()?;
    let (to_place, views) = {
        let library = ctx.library();
        let Some(to_place) = library.items_to_place(source_id)? else {
            return Ok(None);
        };
        let views = Views::of(&library, &to_place)?;
        (to_place, views)
    };
    let model = providers::task_client(
        &ctx.library(),
        secrets,
        ModelTask::Extraction,
        config.clone(),
    )
    .map_err(wait_for_model)?
    .recording_usage(ctx.shared_library());
    ctx.progress(0.1);
    let read = read(&model, &views, &|| ctx.should_stop())?;
    ctx.progress(0.9);
    let mut library = ctx.library();
    // Cancelled, or the app stopping: write nothing.
    if !ctx.still_running(&library)? {
        return Err(JobError::stopped());
    }
    // Trashed while the model read: nothing is written, and the read is not recorded.
    if library.source(source_id)?.deleted_at.is_some() {
        return Ok(None);
    }
    let report = write(&mut library, &to_place, &read, &model.model.model_id)?;
    crate::diagnostic!(
        "INFO",
        "placed the items of source {source_id}: {} read, {} placed, {} below the threshold, {} without a project, {} refused, {} skipped, {} requests halved",
        report.read,
        report.placed,
        report.below,
        report.none,
        report.refused,
        report.skipped,
        report.halvings,
    );
    Ok(Some(report))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn projects() -> Vec<KnownProject> {
        ["Orion", "Vega"]
            .iter()
            .enumerate()
            .map(|(i, name)| KnownProject {
                id: format!("p{}", i + 1),
                name: (*name).into(),
                aliases: vec![],
                description: String::new(),
                notes: vec![],
            })
            .collect()
    }

    #[test]
    fn the_prompt_lists_the_source_projects() {
        assert!(schema().strict);
        assert!(system(&projects()).contains("- p1: Orion"));
        assert!(system(&projects()).contains("- p2: Vega"));
        assert!(!system(&projects()).contains("{projects}"));
        assert!(!system(&projects()).contains("{format_hint}"));
    }

    #[test]
    fn a_reply_must_answer_every_item_with_a_confidence() {
        let ids = vec!["i1".to_owned(), "i2".to_owned()];
        let good = json!({"items": [
            {"id": "i1", "project_id": "p1", "confidence": 0.9},
            {"id": " i2 ", "project_id": null, "confidence": 0.6}
        ]});
        assert!(check(&good, &ids).is_ok());
        let missing = json!({"items": [{"id": "i1", "project_id": "p1", "confidence": 0.9}]});
        assert!(check(&missing, &ids).is_err());
        let zero = json!({"items": [
            {"id": "i1", "project_id": "p1", "confidence": 0.0},
            {"id": "i2", "project_id": null, "confidence": 0.6}
        ]});
        assert!(check(&zero, &ids).is_err());
    }

    /// The evaluation measures what the app sends.
    #[test]
    fn the_prompt_and_schema_match_the_evaluation() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../evals/curator");
        let prompt = std::fs::read_to_string(root.join("prompts/placement.txt")).unwrap();
        assert_eq!(PLACEMENT_PROMPT, prompt);
        let schema: Value = serde_json::from_str(
            &std::fs::read_to_string(root.join("schemas/placement.schema.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(PLACEMENT_SCHEMA).unwrap(),
            schema
        );
    }
}
