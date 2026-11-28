//! Running the page writer over the page cases of the evaluation
//! (`evals/curator/data/pages/`), so `evaluate.py pages-score` scores the Rust writer
//! like the prompt (`docs/development/curator-eval.md`, "Page writing").
//!
//! Each case holds the input of one page, in the format the writer sends ([`PageInput`]),
//! and its ground truth, which this module ignores. [`run`] appends one line per case to
//! `calls.jsonl`: the sentences the writer kept, with the case's ids as citations.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

use serde::Deserialize;
use serde_json::{Value, json};

use super::{PAGE_PROMPT_VERSION, PageInput, write_sections};
use crate::providers::TaskModelClient;

/// A page case of the evaluation.
#[derive(Debug, Clone, Deserialize)]
pub struct PageCase {
    pub id: String,
    pub language: String,
    pub input: PageInput,
}

/// Reads every `P*.json` case of a folder, by id.
pub fn load_cases(dir: &Path) -> std::io::Result<Vec<PageCase>> {
    let mut cases = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.extension().is_some_and(|e| e == "json") {
            let text = std::fs::read_to_string(&path)?;
            let case: PageCase = serde_json::from_str(&text)
                .map_err(|err| std::io::Error::other(format!("{}: {err}", path.display())))?;
            cases.push(case);
        }
    }
    cases.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(cases)
}

/// Writes every case and appends its line to `<out>/calls.jsonl`. Returns how many
/// cases failed.
pub fn run(
    cases: &[PageCase],
    model: &TaskModelClient,
    label: &str,
    repeats: u32,
    out: &Path,
) -> std::io::Result<usize> {
    std::fs::create_dir_all(out)?;
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(out.join("calls.jsonl"))?;
    let mut failed = 0;
    for repeat in 0..repeats {
        for case in cases {
            let mut line = json!({"model": label, "case_id": case.id, "repeat": repeat,
                                  "task": "page_writing", "prompt_version": PAGE_PROMPT_VERSION});
            match write_sections(model, &case.input, &case.language) {
                Ok(written) => {
                    let sections: Vec<Value> = case
                        .input
                        .sections
                        .iter()
                        .map(|section| {
                            let sentences = written
                                .sections
                                .get(&section.key)
                                .map(|s| json!(s))
                                .unwrap_or_else(|| json!([]));
                            json!({"key": section.key, "sentences": sentences})
                        })
                        .collect();
                    line["ok"] = json!(true);
                    line["parsed"] = json!({"sections": sections});
                    line["dropped"] = json!(written.dropped);
                    line["invalid_citations"] = json!(written.invalid_citations);
                }
                Err(err) => {
                    failed += 1;
                    line["ok"] = json!(false);
                    line["error"] = json!(format!("{}: {}", err.code, err.detail));
                }
            }
            writeln!(file, "{line}")?;
        }
    }
    file.flush()?;
    Ok(failed)
}
