//! Asking a model "same fact, yes or no" about the candidate pairs the code finds (#270),
//! for the evaluation only: nothing in the app calls this, and its prompt and schema are
//! not the curator's ([`super::super::prompt::PROMPT_VERSION`] does not cover them).
//!
//! [`ask`] reads a recorded run with the copies step (its `calls.jsonl`), takes for every
//! source and repeat the step called on the items left after the step, as
//! [`super::pair`] does, and the pairs [`super::super::pairs::candidate_pairs`] finds among
//! them at a cut. Each source and repeat is one request with all its pairs (split in
//! batches when a request would not fit, [`plan`]): the items of the pairs as the copies
//! step lists them (label, type, text, project, quote; an action also its owner, status
//! and deadline), the pairs by id and labels, and the [`SAME_FACT_PROMPT`]. The reply
//! ([`SAME_FACT_SCHEMA`]) answers each pair once, `same_fact` true or false with a
//! confidence; [`check_answers`] refuses a reply that leaves a pair out, answers one twice
//! or names an id the request does not have, and the client asks it again as any bad reply.
//! One `same_fact` line per request goes to `<out>/answers.jsonl`, with its tokens, cost
//! and time; a request already answered there is not asked again, so a run is resumed with
//! the same `--out` (and the same version, `--context` and `--max-output`: a folder asked
//! otherwise is refused). Before each request, the run stops if its cost could pass the
//! budget, which counts what the folder's earlier requests cost too.
//!
//! [`fold_answers`] then folds, with no call, each "yes" through the checks of the copies
//! step (`copies::replay`, as `curator_refold --copies` replays them): the
//! pairs answered yes are joined into groups (two pairs that share an item are one group),
//! each group with the lowest confidence of its yes answers; a group with two items that
//! were answered "no" is not folded (`conflicting`), since each pair is judged alone. The
//! other groups go through the checks as a reply of the copies step would, over the items
//! left after the step. One
//! `same_fact_fold` line per source and repeat whose requests were all answered goes to
//! `<out>/folds.jsonl`: the groups, the copies folded and those a check refused, with the
//! check. `evaluate.py same-fact` scores both files against the truth.
//!
//! What the fold cannot see, as the replay of the copies step: the items the fold and the
//! copies step folded into an item before (so the `chain` check sees none), and a quote said
//! twice in the source maps to its first place.

use std::collections::{BTreeMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::time::Instant;

use serde::Deserialize;
use serde_json::{Value, json};

use super::super::copies::{self, CopiesRun};
use super::super::prompt::{self, CopyView};
use super::super::{
    Asker, AssignmentProposal, Copies, Curation, Folded, NoReplies, SourceText, SourceType,
};
use super::{Cases, Left, Meter, copies_called, left_after_copies, round};
use crate::providers::{
    ErrorKind, JsonSchema, Message, OutputLimit, ProviderError, TaskModelClient, budget,
    estimate_prompt_tokens, estimate_tokens, reply_tokens,
};
use crate::storage::ModelLimits;

/// The system prompt of the question (evaluation only).
pub const SAME_FACT_PROMPT: &str = include_str!("same_fact.txt");
/// The schema of its reply.
pub const SAME_FACT_SCHEMA: &str = include_str!("same_fact.schema.json");
/// The version of the prompt, the schema and the request, written on every line.
pub const SAME_FACT_VERSION: &str = "same-fact-v1";
/// The similarity a pair needs to be asked about, when no cut is given.
pub const DEFAULT_CUT: f64 = 0.4;
/// Most pairs in one request. An answer takes some 20 tokens of reply, so this many fit
/// [`OUTPUT_TOKENS`] about twice. The recorded runs of 6 December 2026 have at most 43
/// pairs at 0.4 on a source and repeat.
pub const MAX_PAIRS: usize = 80;
/// Longest reply asked for first, in tokens; the client raises it when a reply is cut.
pub const OUTPUT_TOKENS: u32 = 4096;
/// Characters a token, as the budget counts them ([`Batch::tokens_in`]).
const CHARS_PER_TOKEN: usize = 2;
/// The name of the answers file in the output folder.
pub const ANSWERS: &str = "answers.jsonl";
/// The name of the folds file.
pub const FOLDS: &str = "folds.jsonl";

/// What to ask and what it may cost.
#[derive(Debug, Clone)]
pub struct AskOptions {
    /// The `model` field of the lines written: the model asked.
    pub label: String,
    /// The lowest similarity of a pair asked about.
    pub cut: f64,
    /// Only these sources; all when empty.
    pub only: Vec<String>,
    /// Most pairs in one request ([`MAX_PAIRS`]).
    pub max_pairs: usize,
    /// USD per million tokens, in and out, and the most the run may spend: the run stops
    /// before a request whose estimated cost would pass it. `None` asks with no cap (tests).
    pub budget: Option<Budget>,
}

/// The prices of the model and the cap of the run, in USD.
#[derive(Debug, Clone, Copy)]
pub struct Budget {
    pub price_in: f64,
    pub price_out: f64,
    pub max_cost: f64,
}

impl Budget {
    /// The cost of `tokens_in` and `tokens_out`.
    pub fn cost(&self, tokens_in: u32, tokens_out: u32) -> f64 {
        (f64::from(tokens_in) * self.price_in + f64::from(tokens_out) * self.price_out) / 1e6
    }
}

/// One pair asked about: its id in the requests of its source and repeat, its items as
/// `[type, index]` in the extraction line, and its similarities.
#[derive(Debug, Clone, PartialEq)]
pub struct Question {
    pub id: String,
    pub a: Value,
    pub b: Value,
    pub text: f64,
    pub quote: f64,
}

/// One request: some or all of the pairs of a source and repeat of the recorded run.
#[derive(Debug, Clone)]
pub struct Batch {
    /// The `model` of the recorded run.
    pub run_model: Value,
    pub source_id: Value,
    pub repeat: Value,
    /// Its place among the requests of its source and repeat, from 0, and how many there are.
    pub batch: usize,
    pub batches: usize,
    pub questions: Vec<Question>,
    pub messages: Vec<Message>,
    /// The reply asked for first, in tokens.
    pub output: u32,
    /// The tokens of the request as the budget counts them: a character in two, the
    /// schema included. The copies requests of 6 December 2026 took a token for about 2.25
    /// characters, more than the client's own estimate of 3 counts, so this is above them.
    pub tokens_in: u32,
}

/// The requests of a recorded run ([`plan`]).
#[derive(Debug, Clone, Default)]
pub struct Plan {
    pub batches: Vec<Batch>,
    /// Sources and repeats the copies step called on with no pair at the cut: no request.
    pub without_pairs: usize,
    /// Sources and repeats whose items could not be rebuilt, or whose single pair does not
    /// fit a request: no request.
    pub left_out: usize,
}

/// The schema of the reply.
pub fn schema() -> JsonSchema {
    JsonSchema {
        name: "curator_same_fact".to_owned(),
        schema: serde_json::from_str(SAME_FACT_SCHEMA).expect("the same-fact schema is JSON"),
        strict: true,
    }
}

/// The system prompt.
pub fn system(language: &str) -> String {
    prompt::system_prompt(SAME_FACT_PROMPT, language)
}

/// The requests for the pairs at `cut` of every source and repeat the copies step of
/// `recorded` called on (the last copies line of each, as in [`super::pair`]), in the order
/// of the file, for a model with `limits`. A source and repeat with more than `max_pairs`
/// pairs, or whose request would not fit the context, is split in batches of about the same
/// size, the pairs in their order.
pub fn plan(
    cases: &Cases,
    recorded: &[Value],
    cut: f64,
    only: &[String],
    max_pairs: usize,
    limits: ModelLimits,
) -> Result<Plan, ProviderError> {
    let context = budget::context_tokens(limits)?;
    let output = reply_tokens(limits, OUTPUT_TOKENS)?;
    let schema = schema();
    let mut done = Plan::default();
    for line in copies_called(recorded) {
        let chosen = only.is_empty() || only.iter().any(|s| line["source_id"] == s.as_str());
        if !chosen {
            continue;
        }
        let Some(left) = left_after_copies(cases, recorded, line) else {
            done.left_out += 1;
            continue;
        };
        let questions: Vec<Question> = super::super::pairs::candidate_pairs(&left.items, cut)
            .iter()
            .enumerate()
            .map(|(n, p)| Question {
                id: format!("p{}", n + 1),
                a: left.references[p.a].clone(),
                b: left.references[p.b].clone(),
                text: round(p.text),
                quote: round(p.quote),
            })
            .collect();
        if questions.is_empty() {
            done.without_pairs += 1;
            continue;
        }
        let language = left.case.language.clone();
        let system = system(&language);
        let overhead =
            estimate_tokens(&schema.schema.to_string()).saturating_add(budget::allowance::CURATOR);
        let request = |chunk: &[Question]| -> Vec<Message> {
            prompt::messages(system.clone(), user(&left, chunk))
        };
        let fits = |messages: &[Message]| {
            estimate_prompt_tokens(messages).saturating_add(overhead)
                <= super::super::input_room(context, 0, output)
        };
        let mut count = questions.len().div_ceil(max_pairs.max(1));
        let chunks = loop {
            let size = questions.len().div_ceil(count);
            let chunks: Vec<&[Question]> = questions.chunks(size).collect();
            if chunks.iter().all(|c| fits(&request(c))) {
                break Some(chunks);
            }
            if size == 1 {
                break None;
            }
            count += 1;
        };
        let Some(chunks) = chunks else {
            done.left_out += 1;
            continue;
        };
        let batches = chunks.len();
        for (batch, chunk) in chunks.into_iter().enumerate() {
            let messages = request(chunk);
            let chars: usize = messages
                .iter()
                .map(|m| m.content.chars().count())
                .sum::<usize>()
                + schema.schema.to_string().chars().count();
            let tokens_in = u32::try_from(chars.div_ceil(CHARS_PER_TOKEN)).unwrap_or(u32::MAX);
            done.batches.push(Batch {
                run_model: line["model"].clone(),
                source_id: line["source_id"].clone(),
                repeat: line["repeat"].clone(),
                batch,
                batches,
                questions: chunk.to_vec(),
                messages,
                output,
                tokens_in,
            });
        }
    }
    Ok(done)
}

/// The user message of a request: the header of the source, the items of its pairs as the
/// copies step lists them (labelled in the order the source says them), and the pairs.
fn user(left: &Left<'_>, questions: &[Question]) -> String {
    let case = left.case;
    let source_type = SourceType::parse(&case.source_type).unwrap_or(SourceType::Note);
    let source = SourceText::from_text(source_type, &case.date, &case.language, "");
    let header = prompt::source_header(&source, None);
    let index_of = |reference: &Value| left.references.iter().position(|r| r == reference);
    let asked: HashSet<usize> = questions
        .iter()
        .flat_map(|q| [index_of(&q.a), index_of(&q.b)])
        .flatten()
        .collect();
    let labels: Vec<usize> = copies::labelled(&left.items)
        .into_iter()
        .filter(|i| asked.contains(i))
        .collect();
    let views: Vec<CopyView<'_>> = copies::views(&left.items, &labels);
    let label_of = |reference: &Value| {
        index_of(reference)
            .and_then(|i| labels.iter().position(|&l| l == i))
            .map(|at| format!("i{}", at + 1))
    };
    let pairs: Vec<Value> = questions
        .iter()
        .map(|q| json!({"pair": q.id, "a": label_of(&q.a), "b": label_of(&q.b)}))
        .collect();
    format!(
        "{header}\n\nITEMS (in the order the source says them)\n{}\n\nPAIRS (two items of the same type each)\n{}",
        indented(&views),
        indented(&pairs)
    )
}

/// JSON indented by one space, as the curator's requests write it.
fn indented<T: serde::Serialize + ?Sized>(value: &T) -> String {
    let mut out = Vec::new();
    let formatter = serde_json::ser::PrettyFormatter::with_indent(b" ");
    let mut serializer = serde_json::Serializer::with_formatter(&mut out, formatter);
    value.serialize(&mut serializer).expect("views serialize");
    String::from_utf8(out).expect("JSON is UTF-8")
}

/// The reply.
#[derive(Debug, Clone, Deserialize)]
pub struct Answers {
    pub answers: Vec<Answer>,
}

/// The answer to one pair.
#[derive(Debug, Clone, Deserialize)]
pub struct Answer {
    pub pair: String,
    pub same_fact: bool,
    pub confidence: f64,
}

/// Every pair of `ids` answered exactly once, no other id, and each confidence between 0
/// and 1. A reply that fails is a degenerate one, which the client asks again.
pub fn check_answers(value: &Value, ids: &[String]) -> Result<(), ProviderError> {
    let reply: Answers = serde_json::from_value(value.clone())
        .map_err(|err| ProviderError::new(ErrorKind::SchemaMismatch, err.to_string()))?;
    let mut problems = Vec::new();
    let mut seen = HashSet::new();
    for (i, answer) in reply.answers.iter().enumerate() {
        let id = answer.pair.trim();
        if !ids.iter().any(|known| known == id) {
            problems.push(format!("$.answers[{i}].pair: no pair {id}"));
        } else if !seen.insert(id) {
            problems.push(format!("$.answers[{i}].pair: {id} answered twice"));
        }
        if !(0.0..=1.0).contains(&answer.confidence) {
            problems.push(format!("$.answers[{i}].confidence"));
        }
    }
    for id in ids {
        if !seen.contains(id.as_str()) {
            problems.push(format!("$.answers: no answer for {id}"));
        }
    }
    if problems.is_empty() {
        return Ok(());
    }
    Err(ProviderError::new(
        ErrorKind::Degenerate {
            fields: problems.clone(),
        },
        format!("same-fact reply: {}", problems.join(", ")),
    ))
}

/// What [`ask`] did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Asked {
    /// Requests asked, of them failed, and already answered in the folder.
    pub asked: usize,
    pub failed: usize,
    pub done_before: usize,
    /// Requests left because their cost could pass the budget.
    pub left_for_budget: usize,
    /// Pairs in the requests asked.
    pub pairs: usize,
    /// The cost of the requests asked, as the meter read it.
    pub spent: f64,
    /// The cost of the requests of earlier runs on the folder (the `cost_usd` of its
    /// lines): the budget covers the folder, not one run.
    pub spent_before: f64,
    /// What [`plan`] left without a request.
    pub without_pairs: usize,
    pub left_out: usize,
    /// What [`fold_answers`] did after.
    pub folds: Folds,
}

/// Asks `model` about the pairs at the cut of the recorded run `calls` (see the module
/// documentation), appends the answers to `<out>/answers.jsonl`, then folds them
/// ([`fold_answers`]). `calls` is copied to `<out>/calls.jsonl`, so the folder scores as
/// the run; a folder that holds another run, or answers at another cut, is refused.
/// `meter` reads the tokens and cost of each request; `log` gets one line per request.
pub fn ask(
    cases: &Cases,
    calls: &Path,
    out: &Path,
    model: &TaskModelClient,
    options: &AskOptions,
    meter: Option<&dyn Meter>,
    log: &dyn Fn(&str),
) -> std::io::Result<Asked> {
    let text = std::fs::read_to_string(calls)?;
    let recorded = read_lines(&text)?;
    std::fs::create_dir_all(out)?;
    let copy = out.join("calls.jsonl");
    match std::fs::read_to_string(&copy) {
        Ok(existing) if existing != text => {
            return Err(std::io::Error::other(format!(
                "{} holds another run: use a new folder",
                copy.display()
            )));
        }
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => std::fs::write(&copy, &text)?,
        Err(err) => return Err(err),
    }
    let earlier = read_file_lines(&out.join(ANSWERS))?;
    if let Some(other) = earlier
        .iter()
        .find(|l| l["cut"].as_f64() != Some(options.cut))
    {
        return Err(std::io::Error::other(format!(
            "{} holds answers at the cut {}: use a new folder",
            out.join(ANSWERS).display(),
            other["cut"]
        )));
    }
    let plan = plan(
        cases,
        &recorded,
        options.cut,
        &options.only,
        options.max_pairs,
        model.limits(),
    )
    .map_err(std::io::Error::other)?;
    check_resume(&earlier, &plan, &options.label, &out.join(ANSWERS))?;
    let mut done = Asked {
        without_pairs: plan.without_pairs,
        left_out: plan.left_out,
        spent_before: spent(&earlier),
        ..Asked::default()
    };
    let answered: HashSet<String> = last_lines(&earlier)
        .into_iter()
        .filter(|l| l["ok"] == true)
        .map(batch_key)
        .collect();
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(out.join(ANSWERS))?;
    let schema = schema();
    let halvings = std::cell::Cell::new(0);
    let asker = Asker {
        model,
        replies: &NoReplies,
        halvings: &halvings,
    };
    for batch in &plan.batches {
        let mut line = json!({"model": options.label, "run_model": batch.run_model,
                              "source_id": batch.source_id, "repeat": batch.repeat,
                              "task": "same_fact", "version": SAME_FACT_VERSION,
                              "cut": options.cut, "batch": batch.batch,
                              "batches": batch.batches, "pairs": questions_json(&batch.questions)});
        if answered.contains(&batch_key(&line)) {
            done.done_before += 1;
            continue;
        }
        if let Some(cap) = options.budget {
            let could_cost = cap.cost(batch.tokens_in, batch.output);
            let spent = done.spent_before + done.spent;
            if spent + could_cost > cap.max_cost {
                done.left_for_budget += 1;
                log(&format!(
                    "{} {} repeat {} batch {}: left, it could cost {could_cost:.4} USD and {spent:.4} of {} are spent in the folder",
                    batch.run_model, batch.source_id, batch.repeat, batch.batch, cap.max_cost
                ));
                continue;
            }
        }
        let ids: Vec<String> = batch.questions.iter().map(|q| q.id.clone()).collect();
        if let Some(meter) = meter {
            meter.reset();
        }
        let started = Instant::now();
        let reply = asker.ask::<Value>(
            batch.messages.clone(),
            &schema,
            OutputLimit::new(batch.output),
            &|value| check_answers(value, &ids),
        );
        line["latency_s"] = json!(round(started.elapsed().as_secs_f64()));
        if let Some(meter) = meter {
            let (tokens_in, tokens_out, cost) = meter.read();
            line["tokens_in"] = json!(tokens_in);
            line["tokens_out"] = json!(tokens_out);
            if let Some(cost) = cost {
                line["cost_usd"] = json!(cost);
                done.spent += cost;
            }
        }
        done.asked += 1;
        done.pairs += ids.len();
        match reply {
            Ok(value) => {
                line["ok"] = json!(true);
                line["parsed"] = value;
            }
            Err(err) => {
                done.failed += 1;
                line["ok"] = json!(false);
                line["error"] = json!(format!("{}: {}", err.code(), err.detail));
            }
        }
        log(&format!(
            "{} {} repeat {} batch {} of {}: {} pairs, {}",
            batch.run_model,
            batch.source_id,
            batch.repeat,
            batch.batch + 1,
            batch.batches,
            ids.len(),
            if line["ok"] == true {
                "answered".to_owned()
            } else {
                line["error"].as_str().unwrap_or_default().to_owned()
            }
        ));
        writeln!(file, "{line}")?;
        file.flush()?;
    }
    done.folds = fold_answers(cases, out)?;
    Ok(done)
}

fn questions_json(questions: &[Question]) -> Vec<Value> {
    questions
        .iter()
        .map(|q| json!({"id": q.id, "a": q.a, "b": q.b, "text": q.text, "quote": q.quote}))
        .collect()
}

/// The cost of `lines` (their `cost_usd`; a line with none counts nothing).
fn spent(lines: &[Value]) -> f64 {
    lines.iter().filter_map(|l| l["cost_usd"].as_f64()).sum()
}

/// What the requests of `<out>/answers.jsonl` cost, for a budget that covers the folder.
pub fn spent_in(out: &Path) -> std::io::Result<f64> {
    Ok(spent(&read_file_lines(&out.join(ANSWERS))?))
}

/// Refuses to resume a folder whose answers were asked with another version of the prompt
/// and schema, or with another batching of a source and repeat than `plan` makes now
/// (another `--context` or `--max-output`): its old requests would never be answered again,
/// and their pairs would be counted twice.
fn check_resume(earlier: &[Value], plan: &Plan, label: &str, path: &Path) -> std::io::Result<()> {
    if let Some(other) = earlier.iter().find(|l| l["version"] != SAME_FACT_VERSION) {
        return Err(std::io::Error::other(format!(
            "{} holds answers of the version {}, not {SAME_FACT_VERSION}: use a new folder",
            path.display(),
            other["version"]
        )));
    }
    for line in earlier.iter().filter(|l| l["model"] == label) {
        let planned: Vec<&Batch> = plan
            .batches
            .iter()
            .filter(|b| {
                b.run_model == line["run_model"]
                    && b.source_id == line["source_id"]
                    && b.repeat == line["repeat"]
            })
            .collect();
        if planned.is_empty() {
            continue;
        }
        let same = planned.iter().any(|b| {
            line["batches"] == b.batches
                && line["batch"] == b.batch
                && line["pairs"] == json!(questions_json(&b.questions))
        });
        if !same {
            return Err(std::io::Error::other(format!(
                "{} holds requests of {} repeat {} split otherwise than now (another --context \
                 or --max-output): use the same options or a new folder",
                path.display(),
                line["source_id"],
                line["repeat"]
            )));
        }
    }
    Ok(())
}

/// A request's line, by what makes it the same request: the model asked, the run, the
/// source, the repeat, the batch and its pairs.
fn batch_key(line: &Value) -> String {
    json!([
        line["model"],
        line["run_model"],
        line["source_id"],
        line["repeat"],
        line["batch"],
        line["batches"],
        line["pairs"]
    ])
    .to_string()
}

/// The last line of each request, in the order of their first line.
fn last_lines(lines: &[Value]) -> Vec<&Value> {
    let mut last: BTreeMap<String, (usize, &Value)> = BTreeMap::new();
    for (at, line) in lines.iter().enumerate() {
        let key = batch_key(line);
        let first = last.get(&key).map_or(at, |(first, _)| *first);
        last.insert(key, (first, line));
    }
    let mut out: Vec<(usize, &Value)> = last.into_values().collect();
    out.sort_by_key(|(at, _)| *at);
    out.into_iter().map(|(_, line)| line).collect()
}

fn read_lines(text: &str) -> std::io::Result<Vec<Value>> {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).map_err(std::io::Error::other))
        .collect()
}

/// The lines of a JSONL file; none when it does not exist.
fn read_file_lines(path: &Path) -> std::io::Result<Vec<Value>> {
    match std::fs::File::open(path) {
        Ok(file) => BufReader::new(file)
            .lines()
            .filter(|l| l.as_ref().map_or(true, |l| !l.trim().is_empty()))
            .map(|l| serde_json::from_str(&l?).map_err(std::io::Error::other))
            .collect(),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(err) => Err(err),
    }
}

/// What [`fold_answers`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Folds {
    /// Sources and repeats folded, and those with a request not answered (left out).
    pub folded_sources: usize,
    pub incomplete: usize,
    /// Over the sources folded: the pairs answered yes, the copies the groups proposed,
    /// those folded and those a check refused.
    pub yes: usize,
    pub proposed: usize,
    pub folded: usize,
    pub refused: usize,
    /// Groups not folded because a "no" answer joins two of their items.
    pub conflicting: usize,
}

/// Folds the "yes" answers of `<out>/answers.jsonl` through the checks of the copies step,
/// with no call, over the run of `<out>/calls.jsonl`, and writes `<out>/folds.jsonl` (see
/// the module documentation). The last line of each request counts; a source and repeat
/// with a request not answered is left out.
pub fn fold_answers(cases: &Cases, out: &Path) -> std::io::Result<Folds> {
    let recorded = read_file_lines(&out.join("calls.jsonl"))?;
    let answers = read_file_lines(&out.join(ANSWERS))?;
    let projects: Vec<String> = cases.projects.iter().map(|p| p.name.clone()).collect();
    // The requests of each model asked, run, source and repeat.
    let mut runs: Vec<(Value, Vec<&Value>)> = Vec::new();
    for line in last_lines(&answers) {
        let key = json!([
            line["model"],
            line["run_model"],
            line["source_id"],
            line["repeat"]
        ]);
        match runs.iter_mut().find(|(k, _)| *k == key) {
            Some((_, lines)) => lines.push(line),
            None => runs.push((key, vec![line])),
        }
    }
    let mut file = std::fs::File::create(out.join(FOLDS))?;
    let mut done = Folds::default();
    for (key, mut lines) in runs {
        // Only the requests of the batching last asked count (`ask` refuses to mix two).
        let last = answers
            .iter()
            .rev()
            .find(|l| json!([l["model"], l["run_model"], l["source_id"], l["repeat"]]) == key)
            .map(|l| l["batches"].clone());
        lines.retain(|l| Some(&l["batches"]) == last.as_ref());
        let first = lines[0];
        let batches = usize::try_from(first["batches"].as_u64().unwrap_or(0)).unwrap_or(0);
        let complete = lines.iter().all(|l| l["ok"] == true)
            && (0..batches).all(|b| lines.iter().any(|l| l["batch"] == b));
        let copies_line = copies_called(&recorded).into_iter().find(|l| {
            l["model"] == first["run_model"]
                && l["source_id"] == first["source_id"]
                && l["repeat"] == first["repeat"]
        });
        let left = copies_line.and_then(|l| left_after_copies(cases, &recorded, l));
        let (true, Some(copies_line), Some(left)) = (complete, copies_line, left) else {
            done.incomplete += 1;
            continue;
        };
        let Some(line) = fold_source(&left, copies_line, &lines, &projects) else {
            done.incomplete += 1;
            continue;
        };
        done.folded_sources += 1;
        let count = |field: &str| usize::try_from(line["copies"][field].as_u64().unwrap_or(0));
        done.yes += usize::try_from(line["yes"].as_u64().unwrap_or(0)).unwrap_or(0);
        done.proposed += count("proposed").unwrap_or(0);
        done.folded += count("same_kind").unwrap_or(0) + count("other_kind").unwrap_or(0);
        done.refused += count("refused").unwrap_or(0);
        done.conflicting += line["conflicting"].as_array().map_or(0, Vec::len);
        writeln!(file, "{line}")?;
    }
    file.flush()?;
    Ok(done)
}

/// The yes pairs of `lines` (the answered requests of one source and repeat) as groups, put
/// through the checks of the copies step over `left`; the `same_fact_fold` line. `None`
/// when an answer names an item that is not left.
fn fold_source(
    left: &Left<'_>,
    copies_line: &Value,
    lines: &[&Value],
    projects: &[String],
) -> Option<Value> {
    let index_of = |reference: &Value| left.references.iter().position(|r| r == reference);
    // The yes pairs, by item index, with their id and confidence, and the no pairs.
    let mut yes: Vec<(usize, usize, String, f64)> = Vec::new();
    let mut no: Vec<(usize, usize, String)> = Vec::new();
    for line in lines {
        let asked = line["pairs"].as_array()?;
        for answer in line["parsed"]["answers"].as_array()? {
            let id = answer["pair"].as_str()?.trim();
            let pair = asked.iter().find(|p| p["id"] == id)?;
            let (a, b) = (index_of(&pair["a"])?, index_of(&pair["b"])?);
            if answer["same_fact"] == true {
                yes.push((a, b, id.to_owned(), answer["confidence"].as_f64()?));
            } else {
                no.push((a, b, id.to_owned()));
            }
        }
    }
    let (groups, conflicting) = split_conflicting(groups_of(&yes), &no);
    let labels = copies::labelled(&left.items);
    let label_of = |index: usize| -> Option<String> {
        labels
            .iter()
            .position(|&l| l == index)
            .map(|at| format!("i{}", at + 1))
    };
    let mut reply_groups = Vec::new();
    for group in &groups {
        let labels: Option<Vec<String>> = group.items.iter().map(|&i| label_of(i)).collect();
        reply_groups.push(json!({"labels": labels?, "confidence": group.confidence,
                                 "reason": format!("yes to {}", group.pairs.join(", "))}));
    }
    let before = Curation {
        model: copies_line["model"].as_str().unwrap_or_default().to_owned(),
        prompt_version: SAME_FACT_VERSION.to_owned(),
        parts: usize::try_from(copies_line["parts"].as_u64().unwrap_or(2)).unwrap_or(2),
        halvings: 0,
        assignment: AssignmentProposal::default(),
        people: Vec::new(),
        candidates: left.items.clone(),
        unsupported: Vec::new(),
        folded: Folded::default(),
        copies: Copies::default(),
    };
    let mut after = before.clone();
    let run: CopiesRun = copies::replay(
        &mut after,
        labels.clone(),
        json!({"groups": reply_groups}),
        &left.people,
        projects,
    )?;
    let reference = |index: usize| left.references[index].clone();
    let first = lines[0];
    let copies = &after.copies;
    Some(json!({
        "model": first["model"], "run_model": first["run_model"],
        "source_id": first["source_id"], "repeat": first["repeat"],
        "task": "same_fact_fold", "version": SAME_FACT_VERSION, "cut": first["cut"],
        "yes": yes.len(),
        "groups": groups.iter().map(|g| json!({
            "items": g.items.iter().map(|&i| reference(i)).collect::<Vec<_>>(),
            "pairs": g.pairs, "confidence": g.confidence,
        })).collect::<Vec<_>>(),
        "conflicting": conflicting.iter().map(|(g, no_ids)| json!({
            "items": g.items.iter().map(|&i| reference(i)).collect::<Vec<_>>(),
            "pairs": g.pairs, "no": no_ids, "confidence": g.confidence,
        })).collect::<Vec<_>>(),
        "applied": run.applied.iter().map(|a| json!({
            "copy": reference(a.copy), "into": reference(a.into),
            "confidence": a.confidence, "group_confidence": a.group_confidence,
        })).collect::<Vec<_>>(),
        "refused": run.refused.iter().map(|r| json!({
            "copy": reference(r.copy), "into": reference(r.into),
            "guard": r.guard.as_str(), "group_confidence": r.group_confidence,
        })).collect::<Vec<_>>(),
        "copies": {"proposed": copies.proposed, "same_kind": copies.folded.same_kind,
                   "other_kind": copies.folded.other_kind, "refused": copies.refused},
    }))
}

/// The groups no "no" answer cuts, and those one does (a–b yes, b–c yes, a–c no), each
/// with the ids of the "no" pairs inside it: those are not folded, since each pair is
/// judged alone and the answers do not say the group is one fact.
pub(crate) fn split_conflicting(
    groups: Vec<Group>,
    no: &[(usize, usize, String)],
) -> (Vec<Group>, Vec<(Group, Vec<String>)>) {
    let mut kept = Vec::new();
    let mut cut = Vec::new();
    for group in groups {
        let inside: Vec<String> = no
            .iter()
            .filter(|(a, b, _)| group.items.contains(a) && group.items.contains(b))
            .map(|(_, _, id)| id.clone())
            .collect();
        if inside.is_empty() {
            kept.push(group);
        } else {
            cut.push((group, inside));
        }
    }
    (kept, cut)
}

/// Items joined by "yes" answers: a group of two or more items, the ids of the pairs that
/// joined them and the lowest confidence of those answers.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Group {
    pub items: Vec<usize>,
    pub pairs: Vec<String>,
    pub confidence: f64,
}

/// The groups of the yes pairs `(a, b, id, confidence)`: two pairs that share an item are in
/// one group (the copies step gets groups, and an item is in one group at most). Each group's
/// items in their order, the groups by their first item.
pub(crate) fn groups_of(yes: &[(usize, usize, String, f64)]) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for (a, b, id, confidence) in yes {
        let with: Vec<usize> = (0..groups.len())
            .filter(|&g| groups[g].items.contains(a) || groups[g].items.contains(b))
            .collect();
        let mut group = Group {
            items: vec![*a, *b],
            pairs: vec![id.clone()],
            confidence: *confidence,
        };
        for &g in with.iter().rev() {
            let other = groups.remove(g);
            group.items.extend(other.items);
            group.pairs.extend(other.pairs);
            group.confidence = group.confidence.min(other.confidence);
        }
        group.items.sort_unstable();
        group.items.dedup();
        groups.push(group);
    }
    for group in &mut groups {
        group.pairs.sort_by_key(|id| {
            id.trim_start_matches('p')
                .parse::<usize>()
                .unwrap_or(usize::MAX)
        });
    }
    groups.sort_by_key(|g| g.items[0]);
    groups
}

#[cfg(test)]
mod tests;
