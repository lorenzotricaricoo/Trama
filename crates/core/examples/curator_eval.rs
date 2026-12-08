//! Runs the Rust curator over the evaluation cases against a real provider and writes
//! `calls.jsonl` for `evaluate.py score`: assignment, extraction, filter, the copies step
//! and the linking step (#177), the last two as the app runs them after the extraction;
//! `--no-linking` leaves linking out. It costs money: see
//! `docs/development/curator-eval.md`, "Running the Rust curator".
//!
//! ```sh
//! python3 -I evals/curator/evaluate.py cases --out evals/curator/out/cases.json
//! export CURATOR_BASE_URL='<OpenAI-compatible base URL, ending in /v1>'
//! export CURATOR_KEYCHAIN_SERVICE='<keychain-service>'
//! cargo run -p trama-core --example curator_eval -- \
//!   --cases evals/curator/out/cases.json --out evals/curator/out/rust-haiku \
//!   --model claude-haiku-5-5 --context 200000 \
//!   --price-in 1 --price-out 5 --max-cost-usd 1
//! python3 -I evals/curator/evaluate.py score evals/curator/out/rust-haiku
//! ```
//!
//! The key is read from the Keychain and only sent to the provider; the URL is never
//! written to the output. The start of each reply that failed its checks goes to
//! `bad_replies.jsonl` in the output folder, with its source, part and attempt (#342).

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use trama_core::curator::eval::{self, Cases, Meter};
use trama_core::providers::{
    Client, ClientConfig, ErrorKind, Keychain, ProviderError, RequestGuard, SecretStore,
    TaskModelClient, TokenUsage, UsageHook,
};
use trama_core::storage::{Id, ModelLimits, ModelPrices, ModelTask, Provider, ProviderModel};

const USAGE: &str = "usage: curator_eval --cases <cases.json> --out <dir> --model <id> \
--context <tokens> [--max-output <tokens>] [--repeats <n>] [--sources S01,S07] \
[--label <name>] [--no-auth] [--no-linking] --price-in <USD per 1M> --price-out <USD per 1M> \
--max-cost-usd <USD>

Linking runs by default, after the copies step, over the items the curator recorded and \
the known items of the case; --no-linking leaves it out (a run comparable with the \
earlier ones, which had none).

Environment: CURATOR_BASE_URL (the provider), CURATOR_KEYCHAIN_SERVICE (the Keychain item \
with its API key, unless --no-auth).";

struct Args {
    cases: PathBuf,
    out: PathBuf,
    model: String,
    context: u32,
    max_output: Option<u32>,
    repeats: u32,
    sources: Vec<String>,
    label: Option<String>,
    no_auth: bool,
    linking: bool,
    price_in: f64,
    price_out: f64,
    max_cost: f64,
}

fn parse_args() -> Result<Args, String> {
    let mut args = std::env::args().skip(1);
    let mut map = std::collections::HashMap::new();
    let mut no_auth = false;
    let mut linking = true;
    while let Some(flag) = args.next() {
        if flag == "--no-auth" {
            no_auth = true;
            continue;
        }
        if flag == "--no-linking" {
            linking = false;
            continue;
        }
        if flag == "--help" || flag == "-h" {
            return Err(USAGE.to_owned());
        }
        let value = args.next().ok_or(format!("{flag} needs a value"))?;
        map.insert(flag, value);
    }
    let required = |name: &str| {
        map.get(name)
            .cloned()
            .ok_or(format!("{name} is required\n\n{USAGE}"))
    };
    let number = |name: &str, text: String| -> Result<f64, String> {
        text.parse().map_err(|_| format!("{name}: not a number"))
    };
    Ok(Args {
        cases: required("--cases")?.into(),
        out: required("--out")?.into(),
        model: required("--model")?,
        context: required("--context")?
            .parse()
            .map_err(|_| "--context: not a number")?,
        max_output: map
            .get("--max-output")
            .map(|v| v.parse().map_err(|_| "--max-output: not a number"))
            .transpose()?,
        repeats: map
            .get("--repeats")
            .map_or(Ok(1), |v| v.parse().map_err(|_| "--repeats: not a number"))?,
        sources: map
            .get("--sources")
            .map(|v| {
                v.split(',')
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default(),
        label: map.get("--label").cloned(),
        no_auth,
        linking,
        price_in: number("--price-in", required("--price-in")?)?,
        price_out: number("--price-out", required("--price-out")?)?,
        max_cost: number("--max-cost-usd", required("--max-cost-usd")?)?,
    })
}

/// Tokens and cost, per source and in total, from the usage of every reply.
struct Usage {
    price_in: f64,
    price_out: f64,
    source_in: AtomicU64,
    source_out: AtomicU64,
    total_cost: Mutex<f64>,
}

impl Usage {
    fn cost(&self, tokens_in: u64, tokens_out: u64) -> f64 {
        (tokens_in as f64 * self.price_in + tokens_out as f64 * self.price_out) / 1e6
    }
}

impl Meter for Usage {
    fn reset(&self) {
        self.source_in.store(0, Ordering::SeqCst);
        self.source_out.store(0, Ordering::SeqCst);
    }

    fn read(&self) -> (u64, u64, Option<f64>) {
        let (tokens_in, tokens_out) = (
            self.source_in.load(Ordering::SeqCst),
            self.source_out.load(Ordering::SeqCst),
        );
        (
            tokens_in,
            tokens_out,
            Some(self.cost(tokens_in, tokens_out)),
        )
    }
}

fn main() {
    let args = match parse_args() {
        Ok(args) => args,
        Err(message) => {
            eprintln!("{message}");
            std::process::exit(2);
        }
    };
    if let Err(message) = run(args) {
        eprintln!("curator_eval: {message}");
        std::process::exit(1);
    }
}

fn run(args: Args) -> Result<(), String> {
    let base_url = std::env::var("CURATOR_BASE_URL").map_err(|_| "set CURATOR_BASE_URL")?;
    let key = if args.no_auth {
        None
    } else {
        let service = std::env::var("CURATOR_KEYCHAIN_SERVICE")
            .map_err(|_| "set CURATOR_KEYCHAIN_SERVICE")?;
        Some(
            Keychain
                .get(&service)
                .map_err(|err| err.code().to_owned())?
                .ok_or("no key in that Keychain item")?,
        )
    };
    let cases: Cases = serde_json::from_str(
        &std::fs::read_to_string(&args.cases)
            .map_err(|err| format!("{}: {err}", args.cases.display()))?,
    )
    .map_err(|err| format!("{}: {err}", args.cases.display()))?;

    let usage = Arc::new(Usage {
        price_in: args.price_in,
        price_out: args.price_out,
        source_in: AtomicU64::new(0),
        source_out: AtomicU64::new(0),
        total_cost: Mutex::new(0.0),
    });
    let hook_usage = Arc::clone(&usage);
    let hook: UsageHook = Arc::new(move |tokens: TokenUsage| {
        hook_usage
            .source_in
            .fetch_add(tokens.input_tokens, Ordering::SeqCst);
        hook_usage
            .source_out
            .fetch_add(tokens.output_tokens, Ordering::SeqCst);
        let cost = hook_usage.cost(tokens.input_tokens, tokens.output_tokens);
        *hook_usage.total_cost.lock().unwrap() += cost;
    });
    // Stops before a request once the run has spent the budget.
    let guard_usage = Arc::clone(&usage);
    let max_cost = args.max_cost;
    let guard: RequestGuard = Arc::new(move || {
        let spent = *guard_usage.total_cost.lock().unwrap();
        if spent >= max_cost {
            return Err(ProviderError::new(
                ErrorKind::BudgetExceeded,
                format!("spent {spent:.4} of {max_cost} USD"),
            ));
        }
        Ok(())
    });
    // The start of every reply that fails its checks goes to `bad_replies.jsonl` (#342):
    // the sources are invented, so it may be kept.
    let bad_replies = eval::BadReplies::default();
    let client = Client::new(&base_url, key, ClientConfig::default())
        .with_usage_hook(hook)
        .with_request_guard(guard)
        .with_bad_reply_hook(bad_replies.hook());
    let limits = ModelLimits {
        context_tokens: Some(args.context),
        max_output_tokens: args.max_output,
    };
    let model = TaskModelClient {
        task: ModelTask::Extraction,
        provider: Provider {
            id: Id::nil(),
            name: "evaluation".into(),
            base_url: String::new(),
            key_ref: None,
            catalog_fetched_at: None,
            created_at: 0,
            updated_at: 0,
        },
        model: ProviderModel {
            provider_id: Id::nil(),
            model_id: args.model.clone(),
            listed: true,
            catalog: limits,
            overrides: ModelLimits::default(),
            prices: ModelPrices::default(),
            reasoning_effort: None,
            updated_at: 0,
        },
        client,
    };
    let options = eval::Options {
        label: args.label.unwrap_or_else(|| format!("rust-{}", args.model)),
        repeats: args.repeats,
        only: args.sources,
        linking: args.linking,
        bad_replies: Some(bad_replies),
    };
    let summary = eval::run(
        &cases,
        &model,
        &options,
        &args.out,
        Some(usage.as_ref()),
        &|line| println!("{line}"),
    )
    .map_err(|err| format!("{}: {err}", args.out.display()))?;
    println!(
        "{} sources curated, {} failed, {} already done; spent {:.4} USD",
        summary.sources_ok,
        summary.sources_failed,
        summary.skipped,
        *usage.total_cost.lock().unwrap()
    );
    if summary.linking_failed > 0 {
        println!(
            "{} sources curated with their linking failed: run again with the same --out to do \
             them again (the failed lines are replaced; their cost stays in the spent total above)",
            summary.linking_failed
        );
    }
    println!(
        "score: python3 -I evals/curator/evaluate.py score {}",
        args.out.display()
    );
    Ok(())
}
