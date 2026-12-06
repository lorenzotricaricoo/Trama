//! Replays a recorded run of the Rust curator with no model call (#235): through the fold
//! of the copies, or, with `--copies`, the copies step's recorded replies through its
//! checks as they are now; or, with `--pairs`, runs the code's pair finder of #270 over the
//! items each source has left after the copies step (`--min`, the lowest similarity
//! written, 0.2 by default). See `docs/development/curator-eval.md`, "Replaying a run
//! through the fold", "Replaying the copies step" and "Candidate pairs found by code".
//!
//! ```sh
//! python3 -I evals/curator/evaluate.py cases --out evals/curator/out/cases.json
//! cargo run -p trama-core --example curator_refold -- \
//!   --cases evals/curator/out/cases.json \
//!   --calls evals/curator/out/rust-haiku/calls.jsonl --out evals/curator/out/rust-haiku-folded
//! python3 -I evals/curator/evaluate.py score evals/curator/out/rust-haiku-folded
//!
//! cargo run -p trama-core --example curator_refold -- --copies \
//!   --cases evals/curator/out/cases.json \
//!   --calls evals/curator/out/copies-haiku/calls.jsonl --out evals/curator/out/copies-haiku-now
//! python3 -I evals/curator/evaluate.py score evals/curator/out/copies-haiku-now
//!
//! cargo run -p trama-core --example curator_refold -- --pairs \
//!   --cases evals/curator/out/cases.json \
//!   --calls evals/curator/out/links-haiku/calls.jsonl --out evals/curator/out/pairs-haiku
//! python3 -I evals/curator/evaluate.py pairs evals/curator/out/pairs-haiku
//! ```

use std::path::PathBuf;

use trama_core::curator::eval::{self, Cases};

const USAGE: &str = "usage: curator_refold [--copies | --pairs [--min <similarity>]] \
     --cases <cases.json> --calls <calls.jsonl> --out <dir>";

/// The lowest similarity `--pairs` writes when `--min` is not given: below the cuts the
/// scoring reads.
const MIN_SIMILARITY: f64 = 0.2;

fn main() {
    if let Err(message) = run() {
        eprintln!("curator_refold: {message}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let (mut cases, mut calls, mut out, mut copies, mut pairs) = (None, None, None, false, false);
    let mut min = MIN_SIMILARITY;
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--copies" => copies = true,
            "--pairs" => pairs = true,
            "--min" => {
                min = args
                    .next()
                    .and_then(|v| v.parse::<f64>().ok())
                    .filter(|v| (0.0..=1.0).contains(v))
                    .ok_or_else(|| USAGE.to_owned())?;
            }
            "--cases" => cases = args.next().map(PathBuf::from),
            "--calls" => calls = args.next().map(PathBuf::from),
            "--out" => out = args.next().map(PathBuf::from),
            _ => return Err(USAGE.to_owned()),
        }
    }
    if copies && pairs {
        return Err(USAGE.to_owned());
    }
    let (Some(cases), Some(calls), Some(out)) = (cases, calls, out) else {
        return Err(USAGE.to_owned());
    };
    let cases: Cases = serde_json::from_str(
        &std::fs::read_to_string(&cases).map_err(|err| format!("{}: {err}", cases.display()))?,
    )
    .map_err(|err| format!("{}: {err}", cases.display()))?;
    if pairs {
        let done = eval::pair(&cases, &calls, &out, min)
            .map_err(|err| format!("{}: {err}", calls.display()))?;
        eprintln!(
            "{} sources paired ({} left out) on {}: {} pairs at or above {min}",
            done.paired,
            done.left_out,
            done.sources.join(", "),
            done.pairs
        );
        return Ok(());
    }
    if copies {
        let done = eval::recopy(&cases, &calls, &out)
            .map_err(|err| format!("{}: {err}", calls.display()))?;
        eprintln!(
            "{} copies replies replayed ({} written as recorded) on {}: {} copies proposed, {} folded ({} of another kind), {} refused",
            done.replayed,
            done.as_recorded,
            done.sources.join(", "),
            done.proposed,
            done.folded.total(),
            done.folded.other_kind,
            done.refused
        );
        return Ok(());
    }
    let done =
        eval::refold(&cases, &calls, &out).map_err(|err| format!("{}: {err}", calls.display()))?;
    eprintln!(
        "{} extractions replayed: {} copies folded ({} of another kind), {} items whose quote is not in the source left out",
        done.extractions,
        done.folded.total(),
        done.folded.other_kind,
        done.unsupported
    );
    Ok(())
}
