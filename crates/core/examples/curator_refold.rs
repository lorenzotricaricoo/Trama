//! Replays a recorded run of the Rust curator through the fold of the copies (#235),
//! with no model call: what `curator_eval` would have written had the run been made with
//! the fold. See `docs/development/curator-eval.md`, "Replaying a run through the fold".
//!
//! ```sh
//! python3 -I evals/curator/evaluate.py cases --out evals/curator/out/cases.json
//! cargo run -p trama-core --example curator_refold -- \
//!   --cases evals/curator/out/cases.json \
//!   --calls evals/curator/out/rust-haiku/calls.jsonl --out evals/curator/out/rust-haiku-folded
//! python3 -I evals/curator/evaluate.py score evals/curator/out/rust-haiku-folded
//! ```

use std::path::PathBuf;

use trama_core::curator::eval::{self, Cases};

const USAGE: &str = "usage: curator_refold --cases <cases.json> --calls <calls.jsonl> --out <dir>";

fn main() {
    if let Err(message) = run() {
        eprintln!("curator_refold: {message}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let (mut cases, mut calls, mut out) = (None, None, None);
    while let Some(flag) = args.next() {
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
