//! Running the curator over the cases of the evaluation (`evals/curator/`), so the Rust
//! pipeline is scored by the same script as the prompts
//! (`docs/development/curator-eval.md`, "Evaluating another implementation").
//!
//! [`run`] reads the cases that `evaluate.py cases` writes, runs [`super::curate`] on
//! every source and appends one line per step to `calls.jsonl`, which
//! `evaluate.py score` turns into the summary:
//!
//! - `assignment`: the projects and the set confidence (plus `new_project`, which the
//!   evaluation ignores);
//! - `extraction`: the candidates whose evidence was found, after the parts of a long
//!   source are merged and the copies folded, in the evaluation's schema, with `folded`:
//!   how many copies the fold took out, of the same kind and of another kind (#235);
//! - `filter`: one verdict per action and requirement of that extraction, by index;
//! - `copies`: on a source read in parts with something to compare, the copies step after
//!   the fold ([`copies_line`]): the request's labels, the reply, and the copies code
//!   folded away, by their place in the extraction line, with their own tokens and cost.
//!   The extraction line holds the items before that step, so the evaluation reports the
//!   copies before and after it;
//! - `linking`: the linking step ([`linking_line`], #177), after the copies step, over the
//!   kept decisions and actions the curator recorded and the known items of the earlier
//!   sources of the case's projects (the cases file's `linking`), with its own tokens and
//!   cost. The links name the new items as the copies line does (`"actions:3"`: the
//!   extraction line's list of their type, and the place in it) and the known items by
//!   their id in the truth. Without `--no-linking`; no line when the case has no known
//!   item.
//!
//! A source that fails records `ok: false` for its steps. The example
//! `curator_eval` runs this against a real provider; the tests run it against a fake one.
//!
//! [`refold`] replays recorded lines through the fold of the copies (#235) without calling
//! anything: the extraction and the filter of a run made before the fold, folded as the
//! pipeline folds them now (the example `curator_refold`). [`pair`] runs the code's pair
//! finder of #270 ([`super::pairs`], not part of the pipeline) over the items a recorded
//! run left after the copies step, also without calling anything.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::time::Instant;

use serde::Deserialize;
use serde_json::{Value, json};

use super::copies::{CopiesRun, fold_copies};
use super::linking::{self, KnownItem, Linked};
use super::{
    Asker, AssignmentProposal, Curation, Folded, KnownProject, NoReplies, Owner, ProposedItem,
    SourceText, SourceType, Verdict, curate, evidence, fold, is_date,
};
use crate::jobs::JobError;
use crate::providers::TaskModelClient;
use crate::storage::{Id, ItemKind, ItemState};

/// The file `evaluate.py cases` writes.
#[derive(Debug, Clone, Deserialize)]
pub struct Cases {
    pub projects: Vec<CaseProject>,
    /// In processing order.
    pub sources: Vec<CaseSource>,
    /// The known items of the linking step, by source id: what the knowledge base holds
    /// when the source arrives (the `linking` of the file `evaluate.py cases` writes; its
    /// `new` items are not used, the curator's own are). A source with no entry has
    /// nothing to link to.
    #[serde(default)]
    pub linking: HashMap<String, CaseLinking>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct CaseLinking {
    pub known: Vec<CaseKnown>,
}

/// A decision in force or an open action of an earlier source of the same projects, as
/// the truth has it.
#[derive(Debug, Clone, Deserialize)]
pub struct CaseKnown {
    /// Its id in the truth (`S15-a1`), which the line names it by.
    pub id: String,
    /// `decisions` or `actions`.
    #[serde(rename = "type")]
    pub kind: String,
    pub text: String,
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default)]
    pub due_on: Option<String>,
    /// Date of the source it was said in, `YYYY-MM-DD`.
    pub date: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CaseProject {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CaseSource {
    pub id: String,
    /// `meeting`, `note` or `document`.
    #[serde(rename = "type")]
    pub source_type: String,
    pub date: String,
    pub text: String,
    /// The language of the source (BCP 47), the `language` of its truth; Italian when the
    /// file does not say.
    #[serde(default = "italian")]
    pub language: String,
}

fn italian() -> String {
    "it".to_owned()
}

/// How to run the cases.
#[derive(Debug, Clone)]
pub struct Options {
    /// The `model` of every line: the model id, or a label such as `rust-fake`.
    pub label: String,
    pub repeats: u32,
    /// Only these sources; all when empty.
    pub only: Vec<String>,
    /// Runs the linking step after the copies step. `false` leaves the run as the runs
    /// of 3 and 6 December 2026 were, which had none.
    pub linking: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            label: "rust".into(),
            repeats: 1,
            only: Vec::new(),
            linking: true,
        }
    }
}

/// What a run did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    pub sources_ok: usize,
    pub sources_failed: usize,
    /// Sources curated whose linking step failed (their line says why): the next run with
    /// the same output folder does them again.
    pub linking_failed: usize,
    /// Already in `calls.jsonl` from an earlier run with the same output folder.
    pub skipped: usize,
}

/// Tokens and cost of one source, filled by the caller's usage hook if it has one.
pub trait Meter {
    /// Starts counting for a new source.
    fn reset(&self);
    /// Prompt tokens, reply tokens and cost in USD since the last reset.
    fn read(&self) -> (u64, u64, Option<f64>);
}

/// Runs every case and appends its lines to `<out>/calls.jsonl`. Sources already
/// recorded as successful for the same label and repeat are skipped, so a run can be
/// resumed; with linking on, that includes its linking step ([`done_sources`]).
pub fn run(
    cases: &Cases,
    model: &TaskModelClient,
    options: &Options,
    out: &Path,
    meter: Option<&dyn Meter>,
    log: &dyn Fn(&str),
) -> std::io::Result<Summary> {
    std::fs::create_dir_all(out)?;
    let path = out.join("calls.jsonl");
    let wants_linking = |id: &str| options.linking && cases.linking.contains_key(id);
    let done = done_sources(&path, &options.label, &wants_linking)?;
    let mut file = OpenOptions::new().create(true).append(true).open(&path)?;
    let projects: Vec<KnownProject> = cases
        .projects
        .iter()
        .map(|p| KnownProject {
            id: p.id.clone(),
            name: p.name.clone(),
            aliases: Vec::new(),
            description: p.description.clone(),
            notes: Vec::new(),
        })
        .collect();
    let mut summary = Summary::default();
    for repeat in 0..options.repeats {
        for case in &cases.sources {
            if !options.only.is_empty() && !options.only.contains(&case.id) {
                continue;
            }
            if done.contains(&(case.id.clone(), repeat)) {
                summary.skipped += 1;
                continue;
            }
            let source_type = SourceType::parse(&case.source_type).unwrap_or(SourceType::Note);
            let source = SourceText::from_text(source_type, &case.date, &case.language, &case.text);
            if let Some(meter) = meter {
                meter.reset();
            }
            let started = Instant::now();
            let result = curate(model, &source, &projects, &|_| {}, &|| false);
            let latency = started.elapsed().as_secs_f64();
            let base = json!({"model": options.label, "source_id": case.id, "repeat": repeat});
            let lines = match &result {
                Ok(curation) => {
                    summary.sources_ok += 1;
                    let mut lines = lines(curation, &base);
                    // Tokens, cost and time of the source up to the fold go on its
                    // extraction line, so the totals per source are right.
                    if let Some(extraction) = lines.iter_mut().find(|l| l["task"] == "extraction") {
                        extraction["latency_s"] = json!((latency * 1000.0).round() / 1000.0);
                        if let Some(meter) = meter {
                            let (tokens_in, tokens_out, cost) = meter.read();
                            extraction["tokens_in"] = json!(tokens_in);
                            extraction["tokens_out"] = json!(tokens_out);
                            if let Some(cost) = cost {
                                extraction["cost_usd"] = json!(cost);
                            }
                        }
                    }
                    // The copies step, as the job runs it (#235), with its own tokens,
                    // cost and time.
                    if let Some(meter) = meter {
                        meter.reset();
                    }
                    let started = Instant::now();
                    let raised = model.client.raises();
                    let mut after = curation.clone();
                    let run = copies_step(model, &source, &projects, &mut after);
                    if let Some(mut line) = copies_line(curation, &after, &run, &base) {
                        let latency = started.elapsed().as_secs_f64();
                        line["latency_s"] = json!((latency * 1000.0).round() / 1000.0);
                        // Replies cut at the output limit and asked again (#235): each
                        // sends the whole request once more.
                        line["raises"] = json!(model.client.raises().saturating_sub(raised));
                        if let Some(meter) = meter {
                            let (tokens_in, tokens_out, cost) = meter.read();
                            line["tokens_in"] = json!(tokens_in);
                            line["tokens_out"] = json!(tokens_out);
                            if let Some(cost) = cost {
                                line["cost_usd"] = json!(cost);
                            }
                        }
                        lines.push(line);
                    }
                    // The linking step, as the job runs it after the copies step (#177),
                    // over what the curator recorded and the known items of the case.
                    let mut links = String::new();
                    if options.linking
                        && let Some(known) = cases.linking.get(&case.id)
                    {
                        if let Some(meter) = meter {
                            meter.reset();
                        }
                        let started = Instant::now();
                        let items = known_items(known);
                        let result = linking_step(model, &source, &after, &items);
                        let mut line = linking_line(curation, &after, &run, known, &result, &base);
                        let latency = started.elapsed().as_secs_f64();
                        line["latency_s"] = json!((latency * 1000.0).round() / 1000.0);
                        if let Some(meter) = meter {
                            let (tokens_in, tokens_out, cost) = meter.read();
                            line["tokens_in"] = json!(tokens_in);
                            line["tokens_out"] = json!(tokens_out);
                            if let Some(cost) = cost {
                                line["cost_usd"] = json!(cost);
                            }
                        }
                        summary.linking_failed += usize::from(result.is_err());
                        links = match &result {
                            Ok(linked) => format!(
                                ", {} links from {} known items{}",
                                linked.links.len(),
                                items.len(),
                                match linked.known_left_out {
                                    0 => String::new(),
                                    left => format!(" ({left} left out)"),
                                }
                            ),
                            Err(err) => format!(", linking failed: {}", err.code),
                        };
                        lines.push(line);
                    }
                    log(&format!(
                        "{} r{repeat}: {} parts, {} candidates, {} kept, {} unsupported, {} copies folded, {} by the copies step ({} proposed, {} refused{}){links}",
                        case.id,
                        curation.parts,
                        curation.candidates.len(),
                        curation.items().count(),
                        curation.unsupported.len(),
                        curation.folded.total(),
                        after.copies.folded.total(),
                        after.copies.proposed,
                        after.copies.refused,
                        match &after.copies.skipped {
                            None => String::new(),
                            Some(skipped) => format!(", skipped: {}", skipped.as_str()),
                        }
                    ));
                    lines
                }
                Err(err) => {
                    summary.sources_failed += 1;
                    log(&format!(
                        "{} r{repeat}: failed: {}: {}",
                        case.id, err.code, err.detail
                    ));
                    // A failed source has no links: its linking line says so, so the
                    // evaluation counts the links it should have made as missed.
                    let linking = (options.linking && cases.linking.contains_key(&case.id))
                        .then_some("linking");
                    ["assignment", "extraction"]
                        .into_iter()
                        .chain(linking)
                        .map(|task| {
                            let mut line = base.clone();
                            line["task"] = json!(task);
                            if task == "linking" {
                                line["input"] = json!("recorded");
                            }
                            line["ok"] = json!(false);
                            line["error"] = json!(format!("{}: {}", err.code, err.detail));
                            line
                        })
                        .collect()
                }
            };
            for line in lines {
                writeln!(file, "{line}")?;
            }
            file.flush()?;
        }
    }
    Ok(summary)
}

/// (source, repeat) pairs already recorded: their extraction is recorded as successful
/// and, for a source `wants_linking` names, its last `linking` line too. A source whose
/// linking failed, or was left out by an earlier run (`--no-linking`), is not done: it is
/// run again whole, since the linking needs the items of the curation, which are not kept.
/// The new lines come after the old ones, and `evaluate.py score` takes the last line of
/// each step, so the old ones are not scored (the money they cost is not in its totals).
fn done_sources(
    path: &Path,
    label: &str,
    wants_linking: &dyn Fn(&str) -> bool,
) -> std::io::Result<HashSet<(String, u32)>> {
    let mut extracted = HashSet::new();
    let mut linked: HashMap<(String, u32), bool> = HashMap::new();
    let Ok(file) = std::fs::File::open(path) else {
        return Ok(extracted);
    };
    for line in BufReader::new(file).lines() {
        let Ok(value) = serde_json::from_str::<Value>(&line?) else {
            continue;
        };
        if value["model"] != label {
            continue;
        }
        let (Some(id), Some(repeat)) = (value["source_id"].as_str(), value["repeat"].as_u64())
        else {
            continue;
        };
        let key = (id.to_owned(), u32::try_from(repeat).unwrap_or(u32::MAX));
        match value["task"].as_str() {
            Some("extraction") if value["ok"] == true => {
                extracted.insert(key);
            }
            Some("linking") => {
                linked.insert(key, value["ok"] == true);
            }
            _ => {}
        }
    }
    extracted.retain(|key| !wants_linking(&key.0) || linked.get(key) == Some(&true));
    Ok(extracted)
}

/// The lines of a successful curation, in the evaluation's schemas.
pub fn lines(curation: &Curation, base: &Value) -> Vec<Value> {
    let line = |task: &str, parsed: Value| {
        let mut line = base.clone();
        line["task"] = json!(task);
        line["ok"] = json!(true);
        line["parsed"] = parsed;
        line["prompt_version"] = json!(curation.prompt_version);
        line["parts"] = json!(curation.parts);
        line
    };
    let assignment = &curation.assignment;
    let mut out = vec![line(
        "assignment",
        json!({
            "assignments": assignment.projects.iter().map(|p| json!({
                "project_id": p.project_id, "confidence": p.confidence, "reason": p.reason
            })).collect::<Vec<_>>(),
            "decision_confidence": assignment.set_confidence,
            "new_project": assignment.new_project.as_ref().map(|n| json!({
                "name": n.name, "description": n.description,
                "evidence": n.evidence.quote, "confidence": n.confidence
            })),
        }),
    )];

    let of = |kind: ItemKind| curation.candidates.iter().filter(move |i| i.kind == kind);
    let people: Vec<Value> = curation
        .people
        .iter()
        .map(|p| {
            json!({"name": p.name, "role": p.role, "evidence": p.evidence.quote,
                   "confidence": p.confidence})
        })
        .collect();
    let decisions: Vec<Value> = of(ItemKind::Decision)
        .map(|d| {
            json!({"text": d.text, "date": d.decided_on, "reason": d.reason,
                   "supersedes": d.supersedes, "evidence": d.evidence.quote,
                   "confidence": d.confidence, "project": d.project})
        })
        .collect();
    let actions: Vec<Value> = of(ItemKind::Action)
        .map(|a| {
            json!({"text": a.text, "owner": a.owner.as_ref().map(Owner::as_prompt),
                   "status": if a.state == ItemState::Done { "closed" } else { "open" },
                   "due_on": a.due_on, "evidence": a.evidence.quote, "confidence": a.confidence,
                   "project": a.project})
        })
        .collect();
    let texts = |kind: ItemKind| -> Vec<Value> {
        of(kind)
            .map(|i| {
                json!({"text": i.text, "evidence": i.evidence.quote, "confidence": i.confidence,
                       "project": i.project})
            })
            .collect()
    };
    let (requirements, open_questions) =
        (texts(ItemKind::Requirement), texts(ItemKind::OpenQuestion));
    let has_candidates = !actions.is_empty() || !requirements.is_empty();
    let mut extraction = line(
        "extraction",
        json!({"people": people, "decisions": decisions, "actions": actions,
               "requirements": requirements, "open_questions": open_questions}),
    );
    extraction["folded"] = json!({"same_kind": curation.folded.same_kind,
                                  "other_kind": curation.folded.other_kind});
    out.push(extraction);

    if has_candidates {
        let verdicts = |kind: ItemKind| -> Vec<Value> {
            of(kind)
                .enumerate()
                .filter_map(|(index, item)| {
                    item.verdict.as_ref().map(|v| {
                        json!({"index": index, "keep": v.keep, "reason": v.reason,
                               "confidence": v.confidence})
                    })
                })
                .collect()
        };
        out.push(line(
            "filter",
            json!({"actions": verdicts(ItemKind::Action),
                   "requirements": verdicts(ItemKind::Requirement)}),
        ));
    }
    out
}

/// Runs the copies step on `curation` as the job does, with no earlier read.
fn copies_step(
    model: &TaskModelClient,
    source: &SourceText,
    projects: &[KnownProject],
    curation: &mut Curation,
) -> CopiesRun {
    let names: Vec<String> = projects.iter().map(|p| p.name.clone()).collect();
    let asker = Asker {
        model,
        replies: &NoReplies,
        halvings: &Cell::new(0),
    };
    // Only a stop is an error, and nothing stops this run.
    fold_copies(
        &asker,
        source,
        curation,
        &names,
        &|c| Some(vec![None; c.len()]),
        &|| false,
    )
    .unwrap_or_default()
}

/// The known items of a case as the linking step takes them, oldest first as the file
/// gives them. The line names each by its id in the truth, by its place in this list.
fn known_items(known: &CaseLinking) -> Vec<KnownItem> {
    known
        .known
        .iter()
        .enumerate()
        .map(|(at, k)| KnownItem {
            id: Id::from_u128(at as u128 + 1),
            kind: if k.kind == "actions" {
                ItemKind::Action
            } else {
                ItemKind::Decision
            },
            text: k.text.clone(),
            owner: k.owner.clone(),
            due_on: k.due_on.clone(),
            project_id: None,
            date: k.date.clone(),
        })
        .collect()
}

/// Runs the linking step on `curation` (after the copies step) as the job does, with no
/// notes and no earlier read.
fn linking_step(
    model: &TaskModelClient,
    source: &SourceText,
    curation: &Curation,
    known: &[KnownItem],
) -> Result<Linked, JobError> {
    let asker = Asker {
        model,
        replies: &NoReplies,
        halvings: &Cell::new(0),
    };
    linking::link(&asker, source, curation, known, &[], &|| false)
}

/// The place in `before.candidates` of each of `after.candidates`, which the copies step
/// took the copies out of (`run.applied`, by index before it); `None` when the two lists
/// do not match, which would make the line name another item.
///
/// The step keeps the candidates in their order and takes out only the copies
/// (`apply_groups`), so the places are those that were not taken out: by construction. The
/// check is only a guard, and it must not look at the quote: the item that stays takes the
/// quote said first of its group, which is not its own when the later mention stays (a
/// fuller recap, a more confident restatement), while its kind and its text are the ones
/// it had.
fn places_before(before: &Curation, after: &Curation, run: &CopiesRun) -> Option<Vec<usize>> {
    let gone: HashSet<usize> = run.applied.iter().map(|a| a.copy).collect();
    let places: Vec<usize> = (0..before.candidates.len())
        .filter(|at| !gone.contains(at))
        .collect();
    let same = |&at: &usize, item: &ProposedItem| {
        let first = &before.candidates[at];
        first.kind == item.kind && first.text == item.text
    };
    (places.len() == after.candidates.len()
        && places
            .iter()
            .zip(&after.candidates)
            .all(|(at, item)| same(at, item)))
    .then_some(places)
}

/// The line of the linking step (#177): the links the app would make over what the
/// curator recorded. `before` is the curation as the extraction line records it, `after`
/// the one the step linked (after the copies step, `run`), `known` the case's known items,
/// which the step was given in order. Each link names the new item as `"<type>:<index>"`
/// in the extraction line's list of its type (the copies line's `[type, index]`) and the
/// known item by its id in the truth, with the relation the app would record (an action
/// said done closes, one still open updates) and the confidence. The evaluation scores it
/// against the truth: a link counts when the recorded item matches the truth item that
/// should be linked, so an item the extraction missed loses its link. `input` says so
/// (`recorded`); `new` is how many items the step looked at (the kept decisions and
/// actions) and `known_left_out` how many known items did not fit the request. A step
/// that failed has `ok: false` and its error.
pub fn linking_line(
    before: &Curation,
    after: &Curation,
    run: &CopiesRun,
    known: &CaseLinking,
    result: &Result<Linked, JobError>,
    base: &Value,
) -> Value {
    let mut line = base.clone();
    line["task"] = json!("linking");
    line["input"] = json!("recorded");
    line["prompt_version"] = json!(before.prompt_version);
    line["parts"] = json!(before.parts);
    line["known"] = json!(known.known.len());
    line["new"] = json!(
        after
            .candidates
            .iter()
            .filter(|c| c.kept() && matches!(c.kind, ItemKind::Decision | ItemKind::Action))
            .count()
    );
    let linked = match result {
        Ok(linked) => linked,
        Err(err) => {
            line["ok"] = json!(false);
            line["error"] = json!(format!("{}: {}", err.code, err.detail));
            return line;
        }
    };
    let Some(places) = places_before(before, after, run) else {
        line["ok"] = json!(false);
        line["error"] = json!("the items after the copies step do not match those before it");
        return line;
    };
    let rows: Vec<Value> = linked
        .links
        .iter()
        .map(|link| {
            let index = places[link.candidate];
            let kind = before.candidates[index].kind;
            let at = before.candidates[..index]
                .iter()
                .filter(|c| c.kind == kind)
                .count();
            json!({"new_id": format!("{}:{at}", type_name(kind)),
                   "known_id": known.known[link.known].id,
                   "relation": match link.relation {
                       linking::Relation::Closes => "closes",
                       linking::Relation::Updates => "updates",
                       linking::Relation::Replaces => "replaces",
                   },
                   "confidence": link.confidence, "reason": link.reason})
        })
        .collect();
    line["ok"] = json!(true);
    line["parsed"] = json!({"links": rows});
    line["known_left_out"] = json!(linked.known_left_out);
    line
}

/// The name of a kind in the evaluation's schema.
fn type_name(kind: ItemKind) -> &'static str {
    match kind {
        ItemKind::Decision => "decisions",
        ItemKind::Action => "actions",
        ItemKind::Requirement => "requirements",
        ItemKind::OpenQuestion => "open_questions",
    }
}

/// The line of the copies step (#235): `before` is the curation as the extraction line
/// records it, `after` the same after the step. Items are named as the filter line names
/// them: `[type, index]` in the extraction line's list of their type. `labels` gives the
/// item of each label of the request, `parsed` the reply, `applied` each copy folded away
/// with the item it went into, that item's confidence after the step and the group's,
/// `refused` each copy the checks refused with the check (`guard`) and the group's
/// confidence, and `copies` the counts. When the step made no request, the line says why
/// in `skipped` (`one_part`, `too_few`, `too_many`, or the code of a limit it could not
/// read), with `ok: false`; `None` only when the step says nothing.
pub fn copies_line(
    before: &Curation,
    after: &Curation,
    run: &CopiesRun,
    base: &Value,
) -> Option<Value> {
    if run.labels.is_empty() {
        let skipped = after.copies.skipped.as_ref()?;
        let mut line = base.clone();
        line["task"] = json!("copies");
        line["ok"] = json!(false);
        line["skipped"] = json!(skipped.as_str());
        line["prompt_version"] = json!(before.prompt_version);
        line["parts"] = json!(before.parts);
        line["labels"] = json!({});
        line["applied"] = json!([]);
        line["refused"] = json!([]);
        return Some(line);
    }
    let reference = |index: usize| {
        let kind = before.candidates[index].kind;
        let at = before.candidates[..index]
            .iter()
            .filter(|c| c.kind == kind)
            .count();
        json!([type_name(kind), at])
    };
    let labels: serde_json::Map<String, Value> = run
        .labels
        .iter()
        .enumerate()
        .map(|(at, &index)| (format!("i{}", at + 1), reference(index)))
        .collect();
    let applied: Vec<Value> = run
        .applied
        .iter()
        .map(|a| {
            json!({"copy": reference(a.copy), "into": reference(a.into), "confidence": a.confidence,
                   "group_confidence": a.group_confidence})
        })
        .collect();
    let refused: Vec<Value> = run
        .refused
        .iter()
        .map(|r| {
            json!({"copy": reference(r.copy), "into": reference(r.into), "guard": r.guard.as_str(),
                   "group_confidence": r.group_confidence})
        })
        .collect();
    let copies = &after.copies;
    let mut line = base.clone();
    line["task"] = json!("copies");
    line["ok"] = json!(run.reply.is_some());
    line["prompt_version"] = json!(before.prompt_version);
    line["parts"] = json!(before.parts);
    line["labels"] = Value::Object(labels);
    line["applied"] = json!(applied);
    line["refused"] = json!(refused);
    line["copies"] = json!({"proposed": copies.proposed, "same_kind": copies.folded.same_kind,
                            "other_kind": copies.folded.other_kind, "refused": copies.refused});
    match &run.reply {
        Some(reply) => line["parsed"] = reply.clone(),
        None => line["error"] = json!(run.error.clone().unwrap_or_default()),
    }
    Some(line)
}

/// What [`refold`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Refolded {
    /// Extractions replayed.
    pub extractions: usize,
    /// Copies folded away, of the same kind and of another kind.
    pub folded: Folded,
    /// Recorded items whose quote is no longer found in the source (left out).
    pub unsupported: usize,
}

/// Replays the lines of `calls` (a `calls.jsonl` of a run made before the fold) through
/// the fold of the copies, and writes them to `<out>/calls.jsonl`: the extraction and the
/// filter of every successful source, folded as [`curate`] folds them now; the other lines
/// as they were. The items are rebuilt from the recorded extraction (their quotes are
/// looked for in the whole source, so a phrase said twice maps to its first place) with
/// the filter's verdicts. No model is called.
pub fn refold(cases: &Cases, calls: &Path, out: &Path) -> std::io::Result<Refolded> {
    let recorded: Vec<Value> = BufReader::new(std::fs::File::open(calls)?)
        .lines()
        .map(|line| serde_json::from_str(&line?).map_err(std::io::Error::other))
        .collect::<std::io::Result<_>>()?;
    std::fs::create_dir_all(out)?;
    let mut file = std::fs::File::create(out.join("calls.jsonl"))?;
    let mut done = Refolded::default();
    let key = |line: &Value| {
        (
            line["model"].clone(),
            line["source_id"].clone(),
            line["repeat"].clone(),
        )
    };
    for line in &recorded {
        let case = cases
            .sources
            .iter()
            .find(|c| line["source_id"] == c.id.as_str());
        let ok = line["ok"] == true;
        if line["task"] == "filter" && ok && case.is_some() {
            // Written with its extraction.
            continue;
        }
        let (true, true, Some(case)) = (line["task"] == "extraction", ok, case) else {
            writeln!(file, "{line}")?;
            continue;
        };
        let filter = recorded
            .iter()
            .rev()
            .find(|l| l["task"] == "filter" && l["ok"] == true && key(l) == key(line));
        let source_type = SourceType::parse(&case.source_type).unwrap_or(SourceType::Note);
        let source = SourceText::from_text(source_type, &case.date, &case.language, &case.text);
        let (candidates, unsupported) = recorded_items(&source, &line["parsed"], filter);
        let parts = usize::try_from(line["parts"].as_u64().unwrap_or(1)).unwrap_or(1);
        let model = line["model"].as_str().unwrap_or_default();
        let (candidates, folded) = fold::fold(candidates, parts, |kind| {
            super::thresholds::review_threshold(model, super::thresholds::ReviewKind::Item(kind))
        });
        done.extractions += 1;
        done.unsupported += unsupported;
        done.folded.same_kind += folded.same_kind;
        done.folded.other_kind += folded.other_kind;
        let curation = Curation {
            model: String::new(),
            prompt_version: line["prompt_version"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            parts,
            halvings: 0,
            assignment: AssignmentProposal::default(),
            people: Vec::new(),
            candidates,
            unsupported: Vec::new(),
            folded,
            copies: super::Copies::default(),
        };
        let base = json!({"model": line["model"], "source_id": line["source_id"],
                          "repeat": line["repeat"]});
        // Without the assignment line, which is written as it was.
        for mut new in lines(&curation, &base).into_iter().skip(1) {
            if new["task"] == "extraction" {
                // The people, the tokens, the cost and the time as recorded.
                new["parsed"]["people"] = line["parsed"]["people"].clone();
                for field in ["latency_s", "tokens_in", "tokens_out", "cost_usd"] {
                    if let Some(value) = line.get(field) {
                        new[field] = value.clone();
                    }
                }
            }
            writeln!(file, "{new}")?;
        }
    }
    file.flush()?;
    Ok(done)
}

/// What [`recopy`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Recopied {
    /// Copies lines replayed through the checks as they are now.
    pub replayed: usize,
    /// Copies lines with a reply written as recorded: an item of their extraction line
    /// whose quote is no longer found in the source, a label that names no item, or no
    /// extraction line.
    pub as_recorded: usize,
    /// Over the lines replayed: the copies proposed, folded and refused.
    pub proposed: usize,
    pub folded: Folded,
    pub refused: usize,
    /// The sources of the lines replayed, each once, in order: what the counts cover. A
    /// source the step skipped (read in one part) has no reply to replay, though the
    /// evaluation's totals still sum its items.
    pub sources: Vec<String>,
}

/// Replays the `copies` lines of `calls` (a `calls.jsonl` of a run made with the copies
/// step) through the checks of the step as they are now, with no call, and writes every
/// line to `<out>/calls.jsonl`: each copies line with a reply is written again from the
/// recorded reply, the items of the extraction line of its source and repeat (the items
/// before the step) and the people of that line, with the tokens, cost and time of the
/// recorded call; every other line as it was. So the evaluation's tables of the step
/// (proposed, folded, refused by check, by the group's confidence) say what the checks of
/// now would have done with the replies of then. What a replay cannot see: the items the
/// fold folded before the step (the extraction line holds the items after the fold), which
/// the `chain` check reads; and a quote said twice in the source maps to its first place.
pub fn recopy(cases: &Cases, calls: &Path, out: &Path) -> std::io::Result<Recopied> {
    let recorded: Vec<Value> = BufReader::new(std::fs::File::open(calls)?)
        .lines()
        .map(|line| serde_json::from_str(&line?).map_err(std::io::Error::other))
        .collect::<std::io::Result<_>>()?;
    std::fs::create_dir_all(out)?;
    let mut file = std::fs::File::create(out.join("calls.jsonl"))?;
    let projects: Vec<String> = cases.projects.iter().map(|p| p.name.clone()).collect();
    let key = |line: &Value| {
        (
            line["model"].clone(),
            line["source_id"].clone(),
            line["repeat"].clone(),
        )
    };
    let mut done = Recopied::default();
    for line in &recorded {
        let replayable = line["task"] == "copies"
            && line["ok"] == true
            && line["parsed"].is_object()
            && line["labels"].as_object().is_some_and(|l| !l.is_empty());
        if !replayable {
            writeln!(file, "{line}")?;
            continue;
        }
        let of = |task: &str| {
            recorded
                .iter()
                .rev()
                .find(|l| l["task"] == task && l["ok"] == true && key(l) == key(line))
        };
        let case = cases
            .sources
            .iter()
            .find(|c| line["source_id"] == c.id.as_str());
        let replayed = case.zip(of("extraction")).and_then(|(case, extraction)| {
            replay_copies(case, extraction, of("filter"), line, &projects)
        });
        match replayed {
            Some(new) => {
                done.replayed += 1;
                let counts = &new["copies"];
                let count =
                    |field: &str| usize::try_from(counts[field].as_u64().unwrap_or(0)).unwrap_or(0);
                done.proposed += count("proposed");
                done.folded.same_kind += count("same_kind");
                done.folded.other_kind += count("other_kind");
                done.refused += count("refused");
                if let Some(id) = line["source_id"].as_str()
                    && !done.sources.iter().any(|s| s == id)
                {
                    done.sources.push(id.to_owned());
                }
                writeln!(file, "{new}")?;
            }
            None => {
                done.as_recorded += 1;
                writeln!(file, "{line}")?;
            }
        }
    }
    file.flush()?;
    Ok(done)
}

/// The copies line `line` written again by the checks of now, from its recorded reply and
/// the items of `extraction` (with the verdicts of `filter`); `None` when an item of the
/// extraction line is no longer found in the source or a label names no item.
fn replay_copies(
    case: &CaseSource,
    extraction: &Value,
    filter: Option<&Value>,
    line: &Value,
    projects: &[String],
) -> Option<Value> {
    let source_type = SourceType::parse(&case.source_type).unwrap_or(SourceType::Note);
    let source = SourceText::from_text(source_type, &case.date, &case.language, &case.text);
    let (candidates, unsupported) = recorded_items(&source, &extraction["parsed"], filter);
    if unsupported > 0 {
        return None;
    }
    // A label's `[type, index]` is the index-th item of that type in the extraction line,
    // which `recorded_items` keeps in order, type by type.
    let at = |reference: &Value| -> Option<usize> {
        let name = reference[0].as_str()?;
        let index = usize::try_from(reference[1].as_u64()?).ok()?;
        candidates
            .iter()
            .enumerate()
            .filter(|(_, c)| type_name(c.kind) == name)
            .nth(index)
            .map(|(i, _)| i)
    };
    let recorded = line["labels"].as_object()?;
    let mut labels = Vec::with_capacity(recorded.len());
    for n in 1..=recorded.len() {
        labels.push(at(recorded.get(&format!("i{n}"))?)?);
    }
    let people: Vec<String> = extraction["parsed"]["people"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p["name"].as_str().map(str::to_owned))
        .collect();
    let before = Curation {
        model: line["model"].as_str().unwrap_or_default().to_owned(),
        prompt_version: line["prompt_version"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        parts: usize::try_from(line["parts"].as_u64().unwrap_or(1)).unwrap_or(1),
        halvings: 0,
        assignment: AssignmentProposal::default(),
        people: Vec::new(),
        candidates,
        unsupported: Vec::new(),
        folded: Folded::default(),
        copies: super::Copies::default(),
    };
    let mut after = before.clone();
    let run = super::copies::replay(
        &mut after,
        labels,
        line["parsed"].clone(),
        &people,
        projects,
    )?;
    let base = json!({"model": line["model"], "source_id": line["source_id"],
                      "repeat": line["repeat"]});
    let mut new = copies_line(&before, &after, &run, &base)?;
    for field in ["latency_s", "tokens_in", "tokens_out", "cost_usd"] {
        if let Some(value) = line.get(field) {
            new[field] = value.clone();
        }
    }
    new["replayed"] = json!(true);
    Some(new)
}

/// What [`pair`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Paired {
    /// Sources (of a model and repeat) whose candidates were paired.
    pub paired: usize,
    /// Sources the copies step called on that could not be paired: an item of their
    /// extraction line whose quote is no longer found in the source, or no extraction line.
    pub left_out: usize,
    /// Pairs written, over the sources paired.
    pub pairs: usize,
    /// The sources paired, each once, in order.
    pub sources: Vec<String>,
}

/// Runs the code's pair finder of #270 ([`super::pairs::candidate_pairs`], not part of the
/// pipeline) over a recorded run with the copies step, with no call: for every source the
/// step called on, the candidates left after the step (the items of the extraction line,
/// with the filter's verdicts, without the copies the copies line folded away) are paired,
/// and one `pairs` line per source and repeat goes to `<out>/pairs.jsonl`: `candidates`
/// (the kept items), `min_similarity`, and each pair as `a` and `b` (`[type, index]` in the
/// extraction line, as the copies line names items) with its `text` and `quote`
/// similarity. `calls` is copied to `<out>/calls.jsonl`, so the folder scores as the run
/// (`evaluate.py pairs`).
pub fn pair(
    cases: &Cases,
    calls: &Path,
    out: &Path,
    min_similarity: f64,
) -> std::io::Result<Paired> {
    let recorded: Vec<Value> = BufReader::new(std::fs::File::open(calls)?)
        .lines()
        .map(|line| serde_json::from_str(&line?).map_err(std::io::Error::other))
        .collect::<std::io::Result<_>>()?;
    std::fs::create_dir_all(out)?;
    let mut copy = std::fs::File::create(out.join("calls.jsonl"))?;
    for line in &recorded {
        writeln!(copy, "{line}")?;
    }
    copy.flush()?;
    let mut file = std::fs::File::create(out.join("pairs.jsonl"))?;
    let key = |line: &Value| {
        (
            line["model"].clone(),
            line["source_id"].clone(),
            line["repeat"].clone(),
        )
    };
    // The last line of each step wins, as in the scoring (a source run again).
    let last = |task: &str, of: &Value| {
        recorded
            .iter()
            .rev()
            .find(|l| l["task"] == task && key(l) == key(of))
    };
    let mut seen = HashSet::new();
    let mut done = Paired::default();
    for line in recorded.iter().rev() {
        let called =
            line["task"] == "copies" && line["labels"].as_object().is_some_and(|l| !l.is_empty());
        if !called || !seen.insert(key(line)) {
            continue;
        }
        let case = cases
            .sources
            .iter()
            .find(|c| line["source_id"] == c.id.as_str());
        let extraction = last("extraction", line).filter(|l| l["ok"] == true);
        let (Some(case), Some(extraction)) = (case, extraction) else {
            done.left_out += 1;
            continue;
        };
        let filter = last("filter", line).filter(|l| l["ok"] == true);
        let source_type = SourceType::parse(&case.source_type).unwrap_or(SourceType::Note);
        let source = SourceText::from_text(source_type, &case.date, &case.language, &case.text);
        let (candidates, unsupported) = recorded_items(&source, &extraction["parsed"], filter);
        if unsupported > 0 {
            done.left_out += 1;
            continue;
        }
        // `[type, index]` of each candidate in the extraction line, as `recorded_items`
        // keeps them in order, type by type; then without the copies folded away.
        let reference = |index: usize| {
            let kind = candidates[index].kind;
            let at = candidates[..index]
                .iter()
                .filter(|c| c.kind == kind)
                .count();
            json!([type_name(kind), at])
        };
        let folded_away: Vec<Value> = if line["ok"] == true {
            line["applied"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|a| a["copy"].clone())
                .collect()
        } else {
            Vec::new()
        };
        let (references, left): (Vec<Value>, Vec<ProposedItem>) = candidates
            .iter()
            .enumerate()
            .map(|(i, c)| (reference(i), c.clone()))
            .filter(|(r, _)| !folded_away.contains(r))
            .unzip();
        let pairs = super::pairs::candidate_pairs(&left, min_similarity);
        let written: Vec<Value> = pairs
            .iter()
            .map(|p| {
                json!({"a": references[p.a], "b": references[p.b],
                       "text": round(p.text), "quote": round(p.quote)})
            })
            .collect();
        done.paired += 1;
        done.pairs += written.len();
        if let Some(id) = line["source_id"].as_str()
            && !done.sources.iter().any(|s| s == id)
        {
            done.sources.push(id.to_owned());
        }
        let new = json!({"model": line["model"], "source_id": line["source_id"],
                         "repeat": line["repeat"], "task": "pairs",
                         "min_similarity": min_similarity,
                         "candidates": left.iter().filter(|c| c.kept()).count(),
                         "pairs": written});
        writeln!(file, "{new}")?;
    }
    file.flush()?;
    done.sources.sort();
    Ok(done)
}

/// A similarity to four decimals, for the line.
fn round(value: f64) -> f64 {
    (value * 10_000.0).round() / 10_000.0
}

/// The items of a recorded extraction, with the verdicts of its filter line, and how many
/// were left out because their quote is not in the source.
fn recorded_items(
    source: &SourceText,
    parsed: &Value,
    filter: Option<&Value>,
) -> (Vec<ProposedItem>, usize) {
    let text = |value: &Value| value.as_str().map(str::trim).unwrap_or_default().to_owned();
    let optional = |value: &Value| value.as_str().map(|s| s.trim().to_owned());
    let mut items = Vec::new();
    let mut unsupported = 0;
    for (kind, name) in [
        (ItemKind::Decision, "decisions"),
        (ItemKind::Action, "actions"),
        (ItemKind::Requirement, "requirements"),
        (ItemKind::OpenQuestion, "open_questions"),
    ] {
        let verdicts = filter.and_then(|f| f["parsed"][name].as_array());
        for (index, row) in parsed[name].as_array().into_iter().flatten().enumerate() {
            let quote = row["evidence"].as_str().unwrap_or_default();
            let Some(found) = evidence::find(source, quote) else {
                unsupported += 1;
                continue;
            };
            let verdict = verdicts
                .and_then(|v| v.iter().find(|v| v["index"] == index))
                .map(|v| Verdict {
                    keep: v["keep"] != false,
                    reason: text(&v["reason"]),
                    confidence: v["confidence"].as_f64().unwrap_or(0.0),
                });
            items.push(ProposedItem {
                kind,
                text: text(&row["text"]),
                state: if row["status"] == "closed" {
                    ItemState::Done
                } else {
                    kind.initial_state()
                },
                owner: Owner::parse(row["owner"].as_str()),
                due_on: optional(&row["due_on"]).filter(|d| is_date(d)),
                decided_on: optional(&row["date"]),
                reason: optional(&row["reason"]),
                supersedes: optional(&row["supersedes"]),
                project: optional(&row["project"]),
                evidence: found,
                confidence: row["confidence"].as_f64().unwrap_or(0.0),
                verdict,
                also_said: Vec::new(),
                folded: Vec::new(),
                part: 0,
            });
        }
    }
    (items, unsupported)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curator::copies::Applied;
    use crate::curator::linking::{Link, Relation};
    use crate::curator::{Anchor, Evidence};

    fn item(kind: ItemKind, text: &str, span: std::ops::Range<usize>) -> ProposedItem {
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
            confidence: 0.9,
            verdict: None,
            also_said: Vec::new(),
            folded: Vec::new(),
            part: 0,
        }
    }

    fn curation(candidates: Vec<ProposedItem>) -> Curation {
        Curation {
            model: String::new(),
            prompt_version: "curator-test".into(),
            parts: 2,
            halvings: 0,
            assignment: AssignmentProposal::default(),
            people: Vec::new(),
            candidates,
            unsupported: Vec::new(),
            folded: Folded::default(),
            copies: super::super::Copies::default(),
        }
    }

    /// The copies step folds a copy said first into a fuller item said later: the item
    /// that stays takes the quote said first (`apply_groups`), so its place in the text
    /// moves while its place in the list does not. A link on it is still attributed to
    /// it, by its place in the extraction line (#177).
    #[test]
    fn a_link_on_the_item_that_stays_is_named_by_its_place_before_the_step() {
        let before = curation(vec![
            item(ItemKind::Decision, "Lancio a maggio", 0..10),
            item(ItemKind::Action, "Paola prepara il piano", 10..40),
            item(
                ItemKind::Action,
                "Preparare il piano di comunicazione di Orsa",
                900..940,
            ),
            item(ItemKind::Action, "Mandare la stima", 950..970),
        ]);
        // The fuller mention (index 2) stays, with the quote of the first one (10..40).
        let mut stays = before.candidates[2].clone();
        stays.evidence = before.candidates[1].evidence.clone();
        let after = curation(vec![
            before.candidates[0].clone(),
            stays,
            before.candidates[3].clone(),
        ]);
        let run = CopiesRun {
            applied: vec![Applied {
                copy: 1,
                into: 2,
                confidence: 0.9,
                group_confidence: 0.95,
            }],
            ..CopiesRun::default()
        };
        let known = CaseLinking {
            known: vec![CaseKnown {
                id: "S01-a1".into(),
                kind: "actions".into(),
                text: "Preparare il piano".into(),
                owner: None,
                due_on: None,
                date: "2026-09-01".into(),
            }],
        };
        let linked = |candidate| {
            Ok(Linked {
                links: vec![Link {
                    candidate,
                    known: 0,
                    relation: Relation::Updates,
                    confidence: 0.9,
                    reason: String::new(),
                }],
                known_left_out: 0,
            })
        };
        // after[1] is the fuller action: the second of the actions before the step.
        let line = linking_line(&before, &after, &run, &known, &linked(1), &json!({}));
        assert_eq!(line["ok"], true, "{line}");
        assert_eq!(line["parsed"]["links"][0]["new_id"], "actions:1");
        // after[2] is the last action.
        let line = linking_line(&before, &after, &run, &known, &linked(2), &json!({}));
        assert_eq!(line["parsed"]["links"][0]["new_id"], "actions:2");
        // Lists that do not match are not guessed at.
        let short = curation(vec![before.candidates[0].clone()]);
        let line = linking_line(&before, &short, &run, &known, &linked(0), &json!({}));
        assert_eq!(line["ok"], false);
    }

    /// The pair finder of #270 runs over the items left after the copies step: not an
    /// item the filter dropped, not a copy the step folded away, and each pair names its
    /// items by their place in the extraction line.
    #[test]
    fn pairs_are_found_among_the_items_left_after_the_copies_step() {
        let text = "Mandiamo il preventivo ad Acme. Il preventivo ad Acme lo manda Sara. \
                    Prima rinnoviamo il contratto con Acme. Acme vuole uno sconto. \
                    Quindi Sara manda ad Acme il preventivo.";
        let cases: Cases = serde_json::from_value(json!({
            "projects": [],
            "sources": [{"id": "S90", "type": "note", "date": "2026-12-01", "text": text}],
        }))
        .unwrap();
        let action = |text: &str, evidence: &str| json!({"text": text, "evidence": evidence, "owner": "Sara", "confidence": 0.9});
        let base = json!({"model": "m", "source_id": "S90", "repeat": 0});
        let line = |task: &str, rest: Value| {
            let mut line = base.clone();
            line["task"] = json!(task);
            line["ok"] = json!(true);
            for (k, v) in rest.as_object().unwrap() {
                line[k] = v.clone();
            }
            line.to_string()
        };
        let calls = [
            line(
                "extraction",
                json!({"parts": 2, "parsed": {
                    "decisions": [{"text": "Rinnovare il contratto con Acme",
                                   "evidence": "Prima rinnoviamo il contratto con Acme",
                                   "confidence": 0.9}],
                    "actions": [
                        action("Mandare il preventivo ad Acme", "Mandiamo il preventivo ad Acme"),
                        action("Sara manda il preventivo ad Acme", "Il preventivo ad Acme lo manda Sara"),
                        action("Mandare il preventivo ad Acme, scontato", "Acme vuole uno sconto"),
                        action("Sara manda ad Acme il preventivo", "Quindi Sara manda ad Acme il preventivo"),
                    ],
                    "requirements": [], "open_questions": [], "people": []}}),
            ),
            line(
                "filter",
                json!({"parsed": {"actions": [{"index": 2, "keep": false, "reason": "x",
                                               "confidence": 0.9}],
                                  "requirements": []}}),
            ),
            line(
                "copies",
                json!({"labels": {"i1": ["actions", 0], "i2": ["actions", 1]},
                       "applied": [{"copy": ["actions", 3], "into": ["actions", 1],
                                    "confidence": 0.9, "group_confidence": 0.9}],
                       "refused": []}),
            ),
        ];
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in.jsonl");
        std::fs::write(&input, calls.join("\n") + "\n").unwrap();
        let out = dir.path().join("out");
        let done = pair(&cases, &input, &out, 0.2).unwrap();
        assert_eq!((done.paired, done.left_out), (1, 0));
        assert_eq!(done.sources, vec!["S90".to_owned()]);
        let written = std::fs::read_to_string(out.join("pairs.jsonl")).unwrap();
        let line: Value = serde_json::from_str(written.trim()).unwrap();
        assert_eq!(line["task"], "pairs");
        // The decision, actions 0 and 1: action 2 was dropped, action 3 folded away.
        assert_eq!(line["candidates"], 3);
        let pairs: Vec<(Value, Value)> = line["pairs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| (p["a"].clone(), p["b"].clone()))
            .collect();
        assert_eq!(pairs, vec![(json!(["actions", 0]), json!(["actions", 1]))]);
        assert_eq!(done.pairs, 1);
        // The calls are copied, so the folder scores as the run.
        let copied = std::fs::read_to_string(out.join("calls.jsonl")).unwrap();
        assert_eq!(copied.lines().count(), 3);
    }
}
