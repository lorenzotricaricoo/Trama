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
//!   copies before and after it.
//!
//! A source that fails records `ok: false` for its steps. The example
//! `curator_eval` runs this against a real provider; the tests run it against a fake one.
//!
//! [`refold`] replays recorded lines through the fold of the copies (#235) without calling
//! anything: the extraction and the filter of a run made before the fold, folded as the
//! pipeline folds them now (the example `curator_refold`).

use std::cell::Cell;
use std::collections::HashSet;
use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::time::Instant;

use serde::Deserialize;
use serde_json::{Value, json};

use super::copies::{CopiesRun, fold_copies};
use super::{
    Asker, AssignmentProposal, Curation, Folded, KnownProject, NoReplies, Owner, ProposedItem,
    SourceText, SourceType, Verdict, curate, evidence, fold, is_date,
};
use crate::providers::TaskModelClient;
use crate::storage::{ItemKind, ItemState};

/// The file `evaluate.py cases` writes.
#[derive(Debug, Clone, Deserialize)]
pub struct Cases {
    pub projects: Vec<CaseProject>,
    /// In processing order.
    pub sources: Vec<CaseSource>,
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
}

impl Default for Options {
    fn default() -> Self {
        Self {
            label: "rust".into(),
            repeats: 1,
            only: Vec::new(),
        }
    }
}

/// What a run did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    pub sources_ok: usize,
    pub sources_failed: usize,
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
/// resumed.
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
    let done = done_sources(&path, &options.label)?;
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
                    log(&format!(
                        "{} r{repeat}: {} parts, {} candidates, {} kept, {} unsupported, {} copies folded, {} by the copies step ({} proposed, {} refused{})",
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
                    ["assignment", "extraction"]
                        .iter()
                        .map(|task| {
                            let mut line = base.clone();
                            line["task"] = json!(task);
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

/// (source, repeat) pairs whose extraction is already recorded as successful.
fn done_sources(path: &Path, label: &str) -> std::io::Result<HashSet<(String, u32)>> {
    let mut done = HashSet::new();
    let Ok(file) = std::fs::File::open(path) else {
        return Ok(done);
    };
    for line in BufReader::new(file).lines() {
        let Ok(value) = serde_json::from_str::<Value>(&line?) else {
            continue;
        };
        if value["model"] == label
            && value["task"] == "extraction"
            && value["ok"] == true
            && let (Some(id), Some(repeat)) =
                (value["source_id"].as_str(), value["repeat"].as_u64())
        {
            done.insert((id.to_owned(), u32::try_from(repeat).unwrap_or(u32::MAX)));
        }
    }
    Ok(done)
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
