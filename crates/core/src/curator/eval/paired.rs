//! Replaying the code's pair finder of #270 over a recorded run ([`pair`]), and the items a
//! source has left after the copies step of that run, which [`super::same_fact`] asks about
//! too.

use std::collections::HashSet;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;

use serde_json::{Value, json};

use super::{CaseSource, Cases, recorded_items, round, type_name};
use crate::curator::{ProposedItem, SourceText, SourceType};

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

/// Runs the code's pair finder of #270 ([`crate::curator::pairs::candidate_pairs`], not part of the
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
    let mut done = Paired::default();
    for line in copies_called(&recorded).into_iter().rev() {
        let Some(Left {
            references,
            items: left,
            ..
        }) = left_after_copies(cases, &recorded, line)
        else {
            done.left_out += 1;
            continue;
        };
        let pairs = crate::curator::pairs::candidate_pairs(&left, min_similarity);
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

/// The copies lines of `recorded` that made a request, the last of each model, source and
/// repeat (a source run again), in the order of the file.
pub(crate) fn copies_called(recorded: &[Value]) -> Vec<&Value> {
    let mut seen = HashSet::new();
    let mut lines: Vec<&Value> = recorded
        .iter()
        .rev()
        .filter(|line| {
            line["task"] == "copies" && line["labels"].as_object().is_some_and(|l| !l.is_empty())
        })
        .filter(|line| seen.insert(run_key(line)))
        .collect();
    lines.reverse();
    lines
}

/// The model, source and repeat of a line.
fn run_key(line: &Value) -> (Value, Value, Value) {
    (
        line["model"].clone(),
        line["source_id"].clone(),
        line["repeat"].clone(),
    )
}

/// The items a source has left after the copies step of a recorded run.
pub(crate) struct Left<'a> {
    /// The case of the source.
    pub case: &'a CaseSource,
    /// Each item as `[type, index]` in the extraction line, as the copies line names items.
    pub references: Vec<Value>,
    /// The items of the extraction line, with the filter's verdicts, without the copies the
    /// copies line folded away (those the filter dropped are still there, not kept).
    pub items: Vec<ProposedItem>,
    /// The names of the people of the extraction line.
    pub people: Vec<String>,
}

/// The items left after the copies step recorded in `line` (a copies line of `recorded`
/// that made a request): the items of the last extraction line of its model, source and
/// repeat, with the verdicts of the last filter line, without the copies the copies line
/// folded away. `None` when the source is not a case, the extraction failed or an item of
/// it is no longer found in the source.
pub(crate) fn left_after_copies<'a>(
    cases: &'a Cases,
    recorded: &[Value],
    line: &Value,
) -> Option<Left<'a>> {
    // The last line of each step wins, as in the scoring (a source run again).
    let last = |task: &str| {
        recorded
            .iter()
            .rev()
            .find(|l| l["task"] == task && run_key(l) == run_key(line))
    };
    let case = cases
        .sources
        .iter()
        .find(|c| line["source_id"] == c.id.as_str())?;
    let extraction = last("extraction").filter(|l| l["ok"] == true)?;
    let filter = last("filter").filter(|l| l["ok"] == true);
    let source_type = SourceType::parse(&case.source_type).unwrap_or(SourceType::Note);
    let source = SourceText::from_text(source_type, &case.date, &case.language, &case.text);
    let (candidates, unsupported) = recorded_items(&source, &extraction["parsed"], filter);
    if unsupported > 0 {
        return None;
    }
    // `[type, index]` of each candidate in the extraction line, as `recorded_items` keeps
    // them in order, type by type; then without the copies folded away.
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
    let (references, items): (Vec<Value>, Vec<ProposedItem>) = candidates
        .iter()
        .enumerate()
        .map(|(i, c)| (reference(i), c.clone()))
        .filter(|(r, _)| !folded_away.contains(r))
        .unzip();
    let people = extraction["parsed"]["people"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p["name"].as_str().map(str::to_owned))
        .collect();
    Some(Left {
        case,
        references,
        items,
        people,
    })
}
