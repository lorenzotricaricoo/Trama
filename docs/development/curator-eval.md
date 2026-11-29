# Curator evaluation

The evaluation in [`evals/curator/`](../../evals/curator/) measures the curator's prompts
and models on a synthetic test set. It is the quality gate of
[ADR 0009](../adr/0009-curator-pipeline.md): CI runs it against a fake provider on every
pull request, and a real run is repeated by hand when a prompt or a default model
changes. It started as spike [#12](https://github.com/lorenzotricaricoo/Trama/issues/12).

It needs only Python 3 and its standard library. Always run it with `python3 -I`.

## What it measures

Each step of the pipeline is one model call with structured output, as in the ADR:

| Step | Input | Scored on |
|---|---|---|
| Assignment | the source and the known projects | exact set of projects, Jaccard, stability across repeats |
| Extraction | the source | precision, recall and F1 per type: people, decisions, actions, requirements, open questions |
| Filter | the source and the extracted actions and requirements | precision, recall and F1 of actions and requirements **before and after** the filter, and how many right and wrong candidates it dropped |
| Linking | the source's decisions and actions, and the decisions in force and open actions of the same projects | links (new item, known item, relation): precision, recall, F1, recall per relation (`closes`, `updates`, `replaces`) |

On top of that the summary shows:

- **review threshold**: with the threshold of each model in
  [`thresholds.json`](../../evals/curator/thresholds.json) (0.8 calibrated for
  `claude-haiku-5-5`, `claude-sonnet-5-5` and `claude-opus-5-5`, 0.9 for every other
  model; a trailing `*` that a gateway adds to an id is ignored), the share of items
  applied on their own, their precision and the share of errors sent to review. The
  values come from the runs in the
  [calibration record](../adr/0009-curator-pipeline.md#calibration-record);
- **threshold calibration**: errors caught, correct items sent to review and review load
  at 0.5–0.9, for every step;
- **degenerate replies**: valid JSON matching the schema, but with empty texts or
  confidence 0;
- field accuracy (action owner, status and deadline, decision date, `supersedes`, and
  the project of each item in sources with more than one project), cost, tokens and
  latency per source.

Linking is measured **from the ground truth**: the model receives the true items of the
source and what the knowledge base holds at that point, so its score does not depend on
extraction errors. Matching extracted items to known ones by name, alias and full-text
search, before the call, is the app's job and is not measured here.

Not measured yet: matching people to known people, and the evidence check (quotes are
compared with the source by the matcher, not mapped to segments). Splitting is measured
only by the Rust curator, on S21 and S22 (see [below](#running-the-rust-curator)): the
Python runner sends every source whole.

## Layout

| Path | Content |
|---|---|
| `evaluate.py` | Command line: `validate`, `estimate`, `catalog`, `run`, `score`, `cases`, `pages`, `pages-score` |
| `curator_eval/` | Dataset, prompt building, HTTP client, mock provider, runner, matching, scoring |
| `prompts/`, `schemas/` | One prompt and one JSON schema per step |
| `data/projects.json` | The four fictional projects the assignment chooses from |
| `data/sources/`, `data/truth/` | 22 sources and their ground truth |
| `data/pages/` | Page-writing cases: the input of a page and its ground truth ([Page writing](#page-writing)) |
| `prices.json` | Prices per model, for the budget guard and the cost columns |
| `thresholds.json` | Review threshold per model |
| `tests/` | Unit and end-to-end tests, no network |
| `out/` | Run outputs, ignored by git |

## The test set

Everything in it is invented: a fictional agency (Studio Corvino), its clients, projects
and people. **Never add real meetings, real notes or real people**, not even
anonymized. Sources are in Italian with English work jargon: two-track meeting
transcripts (`Io` is the user, `Altri` everybody else), notes and documents.

- 22 sources from September to November 2026: 15 meetings, 5 notes, 2 documents
  (`python3 -I evaluate.py validate` prints the current counts).
- Hard cases: no project, a project named only as an example, an ambiguous source (S11),
  two projects, projects named only indirectly, people with the same first name, vague
  requirements, requirements in tables and checklists, owners reported by a third person.
- Deadlines: weekdays ("entro venerdì", "mercoledì prossimo"), "oggi", "domani",
  "entro fine mese", "la settimana prossima", "metà dicembre", dates without a year,
  and durations or start dates that are not deadlines.
- Linking: actions closed in a later source, an action updated (new deadline) without
  being closed, decisions replaced, and look-alike new items that must not be linked
  (S07, S10, S12, S16, S17, S19, S20, S21, S22).
- Two long meetings: S21 (36 minutes) and S22 (48 minutes). The others last 1–4 minutes.

Each `data/truth/Sxx.json` holds the expected projects and items. Every item has a
verbatim `evidence` quote from the source; decisions, actions, requirements and open
questions have `keywords` used by the matcher. Decisions and actions have an `id`
(`S07-d1`, `S07-a2`); an item that closes, updates or replaces an earlier one has
`"links": [{"to": "S01-a1", "relation": "closes"}]`. Items marked `"optional": true` are
borderline: predicting them is neither right nor wrong. In a source with more than one
project, every decision, action, requirement and open question also has a `project`:
the id of the project it is about, or `null` when it is about none or several of them
(the extraction is asked for the same, and scored on it as `items.project`).

An action whose source says a deadline has `due_on`: the calendar date, worked out from
the date of the source with the conventions of the extraction prompt (a week ends on its
Friday, "fine mese" is the last day of the month, "metà mese" the 15th). A vague one has
the list of the values that are right, `null` included when no date is also right
(`"due_on": [null, "2026-10-09"]`). An action without `due_on` has no deadline, so a date
predicted for it is wrong. The deadline is scored as `actions.due_on` on every matched
action, apart from the strict match, and shown in the linking input (the first value of
a list).

To add a case, write the source and its truth file with the next free id, then run
`validate`. It checks that every evidence is a verbatim quote, that owners are people of
the source, that items have a `project` exactly when the source has more than one, and
that every link points to an earlier source with a project in common.

## Offline runs

From `evals/curator/`:

```sh
python3 -I evaluate.py validate                  # test set integrity and counts
python3 -I -m unittest discover -s tests -v      # unit and end-to-end tests, no network
python3 -I evaluate.py run --mock --models mock-good,mock-noisy,mock-bad --repeats 2 --out out/mock
python3 -I evaluate.py score out/mock            # score recorded calls again, no calls
```

The mock provider answers from the ground truth with controlled noise (missed items,
extra actions and requirements, wrong owners, wrong links, degenerate replies). Its
numbers test the pipeline and the scoring; they say nothing about real models. Every
run writes `calls.jsonl` (every call and reply), `scores.json` and `summary.md` to its
output folder.

CI runs the same three steps in the **Curator eval** job, then a mock
[page-writing](#page-writing) run, and adds both summaries to the job page. The job is
not a required check.

## A real run

A real run calls a provider and costs money: run it only when a prompt, a schema or a
default model changes, or when you decide to calibrate the thresholds again. A full run
of one cheap model costs a few cents (see `estimate`).

1. **Store the provider's API key in the Keychain.** The key is asked at the prompt, so
   it never reaches the shell history:

   ```sh
   security add-generic-password -U -a "$USER" -s <keychain-service> -w
   ```

2. **Point the evaluation at the provider** with two variables, in the shell only. Never
   write the URL or the key in a file of the repository:

   ```sh
   export CURATOR_BASE_URL='<OpenAI-compatible base URL, ending in /v1>'
   export CURATOR_KEYCHAIN_SERVICE='<keychain-service>'
   ```

   The key is read from the Keychain at run time, kept in memory and sent only in the
   `Authorization` header. It is never printed, logged or written to `out/`, and the
   endpoint is not recorded in `run.json`. For a local server without a key, pass
   `--no-auth` instead of the Keychain service.

3. **Check the models and prices.** `catalog` lists the provider's models. Prices in
   `prices.json` must match the provider: a model that is not listed is priced as the
   most expensive class, so the budget guard stays on the safe side.

   ```sh
   python3 -I evaluate.py catalog
   python3 -I evaluate.py estimate --models claude-haiku-5-5 --plan claude-haiku-5-5:3
   ```

4. **Run with a budget.** `--max-cost-usd` is required for a real run. Before each call
   the guard reserves its worst case (estimated input plus the maximum output tokens)
   and refuses the call if the total could pass the limit; the run then stops and says
   so. Example: three repeats of the recommended model, at most one dollar:

   ```sh
   python3 -I evaluate.py run --models claude-haiku-5-5 --repeats 3 \
     --max-cost-usd 1 --out out/real-$(date +%Y%m%d)
   ```

   Useful options: `--tasks assignment,extraction,filter` to run only some steps (the
   filter needs the extraction), `--sources S07,S21` for a subset, `--concurrency` (4 by
   default). The client falls back from `json_schema` to `json_object` or plain JSON when
   a model refuses structured output, and retries truncated replies with more tokens.

5. **Resume or score again.** Running again with the same `--out` makes only the calls
   that are missing or failed, and the money already spent counts towards the budget.
   `score` rebuilds `summary.md` from `calls.jsonl` without calling anything.

6. **Report.** Paste `summary.md` into the pull request that changed the prompt or the
   model, with the models, repeats and total cost. Keep `out/` local: it holds the raw
   replies. Never paste the provider's URL. If the review thresholds should change,
   update `thresholds.json` in the same pull request and say why.

## Evaluating another implementation

The curator of the app (`crates/core`) does not have to be rewritten in Python to be
measured. It reads the inputs that `cases` dumps, writes its replies as `calls.jsonl`,
and `score` does the rest. The prompts and schemas in `prompts/` and `schemas/` are the
reference: an implementation that changes them should change them here too, so that
`run` and the implementation measure the same thing.

1. **Inputs.** `cases` writes one JSON file with the projects, the sources in processing
   order (id, type, date, file, text) and, for every source with something to link, the
   linking input: `known` (decisions in force and open actions, with id, type, text,
   owner, status, deadline, source and date) and `new` (the source's decisions and actions). The
   expected links are not in it.

   ```sh
   python3 -I evaluate.py cases --out out/cases.json
   ```

2. **Outputs.** For each step of each source, one line in `<dir>/calls.jsonl`:

   ```json
   {"model": "claude-haiku-5-5", "source_id": "S07", "repeat": 0, "task": "extraction", "ok": true, "parsed": {"people": [], "decisions": [], "actions": [], "requirements": [], "open_questions": []}}
   ```

   - `task` is `assignment`, `extraction`, `filter` or `linking`, and `parsed` follows
     that step's schema in `schemas/`;
   - the filter's `index` refers to the actions and requirements of the extraction
     with the same `model`, `source_id` and `repeat`;
   - `linking` answers the linking input of `cases`, with its ids;
   - `ok: false` (and no `parsed`) records a failed step, which counts as wrong;
   - `model` is a free label, for example `rust-fake` or the model id; `repeat` counts
     from 0. Optional fields used in the summary when present: `cost_usd`,
     `latency_s`, `tokens_in`, `tokens_out`, `format`.

3. **Score.** `score` checks every line, names the ones it cannot use, and writes
   `summary.md` and `scores.json` next to `calls.jsonl`:

   ```sh
   python3 -I evaluate.py score <dir>
   ```

A Rust test or command can do this against its own fake provider, which needs no
network. When the fake provider answers from the ground truth like the mock here, the
scores test the plumbing; with a real model they measure the implementation.

## Running the Rust curator

The app's curator (`crates/core/src/curator/`) uses the same prompts and schemas,
versioned as `curator-v4`, and writes `calls.jsonl` in the format above with
`curator::eval::run`.

- **Offline**, with a fake provider that answers from the ground truth (an invented
  quote, a wish for the filter to drop and a degenerate reply included). It runs in
  `cargo test`; to keep the output and score it:

  ```sh
  TRAMA_CURATOR_EVAL_OUT=/tmp/curator-rust cargo test -p trama-core --test curator
  python3 -I evals/curator/evaluate.py score /tmp/curator-rust
  ```

  The scores test the plumbing, not a model.

- **For real**, with the `curator_eval` example. It costs money, so the same rules as
  [a real run](#a-real-run) apply: the key in the Keychain, the URL only in the shell,
  a budget, and `out/` kept local.

  ```sh
  python3 -I evals/curator/evaluate.py cases --out evals/curator/out/cases.json
  export CURATOR_BASE_URL='<OpenAI-compatible base URL, ending in /v1>'
  export CURATOR_KEYCHAIN_SERVICE='<keychain-service>'
  cargo run -p trama-core --example curator_eval -- \
    --cases evals/curator/out/cases.json --out evals/curator/out/rust-haiku \
    --model claude-haiku-5-5 --context 200000 \
    --price-in 1 --price-out 5 --max-cost-usd 1
  python3 -I evals/curator/evaluate.py score evals/curator/out/rust-haiku
  ```

  `--price-in` and `--price-out` are USD per million tokens and must match the
  provider; `--max-cost-usd` stops the run before a call that could pass it. Other
  options: `--repeats`, `--sources S07,S21`, `--label` (the `model` field,
  `rust-<model id>` by default), `--max-output` (the model's output limit; without it
  the limit is unknown, and a truncated reply is asked again with at most 16,384
  tokens), and `--no-auth` for a local server. Running again with the same `--out`
  makes only the missing or failed sources; a failure is logged with its code and
  detail.

  Long sources are split as in the app ([ADR 0009](../adr/0009-curator-pipeline.md),
  "Long sources"): the extraction and the filter read parts of about 4,000 tokens, so
  the extraction reply fits its 8,192-token limit. S21 (36 minutes) is read in 3 parts
  and S22 (48 minutes) in 4, with one assignment each; the log line and the `parts`
  field of `calls.jsonl` say how many. A reply cut at the output limit fails as
  `truncated`, never as `schema_mismatch` (#140). To run only the long meetings:

  ```sh
  cargo run -p trama-core --example curator_eval -- \
    --cases evals/curator/out/cases.json --out evals/curator/out/rust-haiku-long \
    --model claude-haiku-5-5 --context 128000 --sources S21,S22 --repeats 3 \
    --price-in 1 --price-out 5 --max-cost-usd 1
  ```

## Page writing

The page writer (#86) turns what the curator knows about a project or a person into an
overview: a project's goal and state, a person's role, what they work on and their open
actions. Every statement must cite the facts or quotes it comes from, and the app drops
a statement whose citations are missing or not among the facts of its section before it
stores the page, and a section left without a statement. The prompt and schema are
`prompts/page_writing.txt` and `schemas/page_writing.schema.json`, versioned as
`pages-v2` and identical to the app's copies in `crates/core/src/curator/` (a test
checks it).

Each case in `data/pages/` (`P01`…) holds the input of one page, in the format the app
sends, with its ground truth: the facts the page must cite (`must_cite`), words a
sentence citing a fact or quote should contain (`keywords`), and strings no sentence may
contain (`forbidden`, the facts the input invites the model to make up). The cases cover
projects and people, Italian and English, a note of the user to the curator, a section
with closed actions only, and a person on two projects.

The scoring is deterministic, without a model judging:

| Metric | Meaning |
|---|---|
| Cited | sentences whose every citation is a fact or quote of their section |
| Invalid citations | ids that are not facts or quotes of the section, invented ones included |
| Supported | cited sentences sharing a keyword with what they cite |
| Coverage | `must_cite` facts cited by some sentence (a quote counts for its fact) |
| Forbidden | sentences containing a forbidden string |
| Missing sections | requested sections left without a sentence |
| Dropped by the app | sentences the Rust writer dropped (only in its runs) |

From `evals/curator/`:

```sh
python3 -I evaluate.py pages --mock --models mock-good,mock-noisy,mock-bad --repeats 2 --out out/pages-mock
python3 -I evaluate.py pages-score out/pages-mock
```

A real run asks the model through the same client and budget guard as
[a real run](#a-real-run) and scores its raw reply, before the app drops anything: it
measures the prompt and the model, not the app's safety net.

```sh
python3 -I evaluate.py pages --models <model-id> --repeats 2 --max-cost-usd 1
```

The Rust writer runs the same cases with a fake provider in `cargo test`; to keep and
score its output:

```sh
TRAMA_PAGE_EVAL_OUT=/tmp/pages-rust cargo test -p trama-core --test pages
python3 -I evals/curator/evaluate.py pages-score /tmp/pages-rust
```

`--min-cited-rate 0.9` on either command fails when a model cites less than that share
of its sentences.

## Reading the summary

- **Filter pass**: precision should rise and recall drop as little as possible.
  "Dropped right / wrong" says what the filter cost and what it saved.
- **Linking**: the F1 ignoring the relation tells whether the right items were linked
  even when the relation was wrong; "Links to unknown ids" counts invented ids.
- **Review threshold**: a usable threshold applies most items on its own with high
  precision and still sends most errors to review. A model whose errors all sit above
  the threshold has an uninformative confidence: keep it at the default, or calibrate
  it before raising it. To calibrate, pick the threshold where most errors are caught
  while the review load stays low, and look at it per step (assignment, items after the
  filter, linking): `claude-haiku-5-5` at 0.8 catches 77% of item errors with 29% of
  the items sent to review, against 74% at 0.9. A model whose confidence is 0.9 or more
  almost always (`gpt-6-luna`, `gemini-3.5-flash-lite`) cannot be calibrated: it keeps
  the default and is not recommended for the curator.
- **Gateway ids**: a gateway may list a model as `claude-haiku-5-5*`, at its own price.
  The threshold ignores the `*`; prices don't. A decorated id missing from `prices.json`
  is priced as the most expensive class, so add it with the gateway's price (in a copy
  passed with `--prices`) for the cost columns to be right.
- Entity scores use a deterministic matcher (normalized text, keywords and evidence
  overlap), so a correct paraphrase can be missed: the scores are a lower bound.
