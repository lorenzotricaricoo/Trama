//! Replays a recorded run of the Rust curator with no model call (#235): through the fold
//! of the copies, or, with `--copies`, the copies step's recorded replies through its
//! checks as they are now. See `docs/development/curator-eval.md`, "Replaying a run through
//! the fold" and "Replaying the copies step".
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
//! ```

use std::path::PathBuf;

use trama_core::curator::eval::{self, Cases};

const USAGE: &str =
    "usage: curator_refold [--copies] --cases <cases.json> --calls <calls.jsonl> --out <dir>";

fn main() {
    if let Err(message) = run() {
        eprintln!("curator_refold: {message}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let (mut cases, mut calls, mut out, mut copies) = (None, None, None, false);
    while let Some(flag) = args.next() {
        if flag == "--copies" {
            copies = true;
            continue;
        }
        let value = args.next().map(PathBuf::from);
        match flag.as_str() {
            "--cases" => cases = value,
            "--calls" => calls = value,
            "--out" => out = value,
            _ => return Err(USAGE.to_owned()),
        }
    }
    let (Some(cases), Some(calls), Some(out)) = (cases, calls, out) else {
        return Err(USAGE.to_owned());
    };
    let cases: Cases = serde_json::from_str(
        &std::fs::read_to_string(&cases).map_err(|err| format!("{}: {err}", cases.display()))?,
    )
    .map_err(|err| format!("{}: {err}", cases.display()))?;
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
