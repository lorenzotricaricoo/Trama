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
//!   source are merged, in the evaluation's schema;
//! - `filter`: one verdict per action and requirement of that extraction, by index.
//!
//! A source that fails records `ok: false` for its steps. The example
//! `curator_eval` runs this against a real provider; the tests run it against a fake one.

use std::collections::HashSet;
use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::time::Instant;

use serde::Deserialize;
use serde_json::{Value, json};

use super::{Curation, KnownProject, Owner, SourceText, SourceType, curate};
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
                    // Tokens, cost and time of the whole source go on its extraction line,
                    // so the totals per source are right.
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
                    log(&format!(
                        "{} r{repeat}: {} parts, {} candidates, {} kept, {} unsupported",
                        case.id,
                        curation.parts,
                        curation.candidates.len(),
                        curation.items().count(),
                        curation.unsupported.len()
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
    out.push(line(
        "extraction",
        json!({"people": people, "decisions": decisions, "actions": actions,
               "requirements": requirements, "open_questions": open_questions}),
    ));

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
