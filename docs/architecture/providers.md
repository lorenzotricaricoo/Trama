# AI providers

How Trama talks to language models. It follows
[ADR 0003](../adr/0003-hybrid-ai-providers.md) and principle
[A4](../principles.md#a4--llm-calls-are-robust-from-day-one); the stored configuration is
described in the [data model](data-model.md#provider). The code is in
`crates/core/src/providers/`.

## Providers and models

- A **provider** is any OpenAI-compatible endpoint: a cloud service, a company gateway or
  a local server. Several can be configured at once. Its URL must use `https://`; plain
  `http://` is accepted only for local servers (loopback, private or link-local
  addresses, `localhost`, `.local` names).
- Its **API key** lives in the operating system's credential store: the macOS Keychain
  or the Windows Credential Manager (service `trama-provider-<provider id>`,
  account `api-key`). The database keeps only the service name. Keys never appear in
  logs or error details: the client removes the key from any text it reports, and its
  debug output hides it. A key belongs to the origin (scheme, host and port) it was
  entered for: changing the URL to another origin needs a new key in the same change
  (`key_required_for_new_url`), so a stored key is never sent to another server.
  Removing a provider deletes its key first: if the store refuses, the provider stays
  and can be removed again, so no key is left behind without its provider.
  On Windows the credential is listed in Credential Manager > Windows Credentials >
  Generic as `api-key.trama-provider-<provider id>` (the `keyring` crate names it
  `<account>.<service>`), with the key stored as UTF-16 text; Windows limits it to 1280
  characters. The code is `Keychain` in `crates/core/src/providers/secrets.rs`; other
  platforms answer "no credential store on this platform yet".
- The **model catalogue** is read with `GET /models`. Limits (context window, longest
  reply) come from the catalogue when the provider exposes them; otherwise the user sets
  them by hand. A model whose context window is unknown can't be used for a task, except
  *Embeddings*, which sends no prompt.
- Each **task** uses the model the user chose for it: `summary`, and the curator's
  `extraction` (assignment, extraction, filter and linking, on a cheap model) and
  `page_writing` (on a strong model; the `write_page` job, in
  `crates/core/src/curator/pages/`, writes the pages of projects and people with it), see
  [ADR 0009](../adr/0009-curator-pipeline.md#models), `answers`, the answers of *Ask*
  (#432, `crates/core/src/answer/`), which has no *Check this model* yet, and
  `embeddings`, the vectors that let *Ask* find what is said in other words (#432). The
  embeddings call is `POST {base}/embeddings` in the OpenAI format; which providers have
  it is learned by calling it. Choosing a model for `embeddings` embeds one short invented
  text at once (`providers::check_embeddings`): a 404 or 405 is `no_embeddings`, a 400 or
  422 `not_embedding_model`, and an error's detail keeps the status, never the reply's
  body. Under an enforced budget an embedding model needs only its input price. The review threshold depends on the
  extraction model: Settings › Providers and models says when a model was not calibrated. Spike
  [#12](https://github.com/lorenzotricaricoo/Trama/issues/12) found that cheap models are
  enough for the curator. The calibration runs
  ([ADR 0009](../adr/0009-curator-pipeline.md#calibration-record)) recommend
  `claude-haiku-5-5` for extraction and `claude-sonnet-5-5` for page writing, where the
  provider offers them. Models whose confidence does not separate errors from correct
  items (`gpt-6-luna`, `gemini-3.5-flash-lite`, `deepseek-v4-flash-sovereign`) work,
  but are not recommended for the curator: the review queue would not catch their
  errors.
- **Model ids** are stored and sent exactly as the catalogue lists them. Some gateways
  decorate them, for example `claude-haiku-5-5*`: only the review thresholds look a
  model up without the trailing `*` (`curator::thresholds::calibration_id`). Prices and
  limits belong to the exact id.

## Usage, cost and budget

- **Prices.** The user can set, per model, the price of a million prompt and reply tokens
  (in the currency chosen in Settings). Providers don't expose prices in `GET /models`, so
  they are never guessed. A price belongs to the exact id the catalogue lists: a gateway
  may charge `claude-haiku-5-5*` differently from `claude-haiku-5-5`, so neither borrows
  the other's price. A model without prices is recorded without a cost, and Settings
  counts those requests apart.
- **Usage.** `TaskModelClient::recording_usage` records the tokens of every reply the
  provider sends (the `usage` object), with its cost, in the library
  ([model usage](data-model.md#model-usage)). Retried and refused replies are recorded
  too, since they are billed. Every job that calls a model wraps its client with it (the
  summary does).
- **Budget.** A monthly budget (UTC calendar month) with a warning threshold, 80% by
  default. Settings shows the month's spend and warns from the threshold on. If the user
  turns on the limit, the budget is checked when a task gets its client and again before
  every chat request of that client, each retry of a request included
  (`providers::check_budget`, through the client's request guard); the model catalogue
  request (`GET /models`) is not checked. A task with many calls so stops at the budget:
  `budget_exceeded`, not retried (the user raises the budget or turns the limit off). A
  request already sent is never cut off. The limit can only
  count what has a price, so with it on a model without both prices is refused with
  `price_missing`, and Settings says so next to the limit.

## Robust calls

Provider calls run inside [background jobs](data-model.md#job), so the client is
blocking and every failure ends as an error code the job stores and the interface
translates (`locales/<locale>/providers.ftl`).

| Situation | What the client does | Code | Job retries later |
|-----------|----------------------|------|-------------------|
| No reply within the timeout (120 s per exchange, 10 s to connect; a request asked again with a raised output limit gets the timeout times the raise, up to 4×, 480 s). A task's model served on this computer or on the local network (a loopback, private or link-local address, `localhost`, a `.local` name) gets five times as long, 600 s per exchange: it answers at the speed of the user's hardware | A completion is asked again once, with backoff, and not at all when its timeout was raised or when the model is on this computer or the local network (its server is often still writing the first answer); the model catalogue is retried like a network failure, with the short timeout everywhere | `timeout` | yes |
| Network, DNS or TLS failure | Retries with backoff | `network` | yes |
| HTTP 408 (the provider gave up waiting for the request) | Handled as a timeout: the same retries as the row above | `timeout` | yes |
| HTTP 429 | Waits for `Retry-After` (seconds or HTTP date) or `retry-after-ms`, at least the backoff's first delay (1 s, so `Retry-After: 0` never retries back to back), else backs off; a wait over 60 s, or a `Retry-After` it can't read, ends the call at once | `rate_limited` | yes |
| HTTP 5xx | Retries with backoff | `server_error` | yes |
| HTTP 401, 403 | Stops | `auth_failed` | no |
| HTTP 404 | Stops | `not_found` | no |
| HTTP 400, 413, 422 | Stops; a structured call first tries a simpler response format | `bad_request` | no |
| HTTP 400 or 422 that speaks of reasoning or thinking, to a request that asked for a reasoning level | Stops at once, without trying the other response formats: the user changes the model's reasoning in Settings | `reasoning_rejected` | no |
| Reply cut at the output limit: `finish_reason` `length` or `max_tokens`, or a reply that spent every output token it was allowed whatever its finish reason (some providers close a cut structured reply and say `stop`) | Asks again with twice the output limit, up to twice, within the model's limit (16,384 tokens when unknown) and the context window; a provider that refuses the larger limit ends the call | `truncated` | no |
| Content filter or refusal | Stops | `content_filtered` | no |
| Empty reply | Asks again | `empty_reply` | no for `summarize`, `curate` and `write_page` (below) |
| Structured reply that isn't JSON, or doesn't match the schema | Asks again; after a reply off the schema, with the schema in the prompt too (below) | `invalid_json`, `schema_mismatch` | no for `summarize`, `curate` and `write_page` (below) |
| Structured reply that matches the schema but is empty or placeholder text | Asks again | `degenerate_output` | no for `summarize`, `curate` and `write_page` (below) |
| Prompt too long for the context window | Refuses before sending | `context_exceeded` | no |
| Unknown context window, no model for the task, missing key | Refuses before sending | `limits_unknown`, `no_model_for_task`, `missing_key` | no |
| The month's spend reached an enforced budget (checked when the task gets its client and before every chat request, retries included) | Refuses before sending | `budget_exceeded` | no |
| An enforced budget and a model without a price | Refuses before sending | `price_missing` | no |

- **Backoff**: 1 s before the first retry, doubling up to 30 s, with up to 25% jitter;
  4 attempts per request. A reply with bad content is asked for up to 3 times. The
  `summarize`, `curate` and `write_page` jobs make only structured calls, so a bad reply
  that is still bad after those 3 requests fails the job for good
  (`providers::bad_content_is_final`): running the job again would pay for the same
  calls with the same prompt. The error's detail then says what each attempt got: the
  format, the finish reason, the tokens and the check that failed (for a schema, the
  paths missing or of the wrong type), never the reply (#342).
- **Timeouts and usage**: a completion that timed out records no usage, since the client
  never reads a reply, though the provider may bill it. That is why a timed-out
  completion is asked again only once.
- **Output budget**: the reply limit sent (`max_tokens`) is what the task asks for,
  capped by the model's output limit and by the room the prompt leaves in the context
  window. The prompt size is estimated conservatively (about three characters per token).
  OpenAI has deprecated `max_tokens` for `max_completion_tokens`, and its reasoning
  models refuse the old name; Trama sends `max_tokens` only, and the tests check that
  against the mock server. Which providers, gateways and models need the other name has
  not been checked against real providers, since that needs paid calls.
- **Reasoning**: many models think before they answer, and that thinking is paid for, in
  money on a cloud provider and in time on this computer. The user can set, per model,
  how much it reasons (Settings, the model's card): one short word, kept with the model's
  limits and prices (`provider_model.reasoning_effort`) and sent as it is with every
  request to that model, as `reasoning_effort`. Providers name their levels differently
  (`low`, `medium`, `high`; `off`, `none` or `minimal` to turn it down), so Trama keeps no
  list of them: a word the provider does not know comes back as `reasoning_rejected`.
  With no word nothing is sent and the model decides, as it always did. "Check this
  model" goes through the same client, so it tells whether the model does the work at
  that level. Measured on 8 December 2026 with a local model on three short sources of
  the evaluation set, the curator's steps: the model's default took 337 s, with 80% of
  the output tokens spent thinking; `low` took 184 s with the same or a better result;
  with it off, 104 s and worse items. Three sources and one run: a direction, not a
  calibration.
- **Structured output**: a client first asks for `response_format` `json_schema`; if the
  provider refuses it, it falls back to `json_object`, then to a plain request, with the
  schema in the prompt. The client remembers the format that last gave a valid reply and
  starts from it on its next structured call. A reply that is JSON but off the schema is
  asked again as `json_object`, with the schema in the prompt, for the rest of that call
  only: some providers take a `json_schema` request without holding the model to it
  (#342); the format the client remembers changes only when a provider refuses one. A
  list or an object the model wrote as a JSON string where the schema expects it
  (`"actions": "[…]"`) is decoded and then checked like any reply; nothing else is
  repaired, and a missing field is never filled in. Code fences around the JSON are tolerated;
  from a plain request, the first JSON object in the reply is read and the prose around
  it ignored, while a reply that is JSON already (an array, for example) is checked as
  it is.
- **Degenerate output** ([spike #12](https://github.com/lorenzotricaricoo/Trama/issues/12)):
  a reply is refused when a required string is empty, has no letter or digit, is a
  template slot (`<title>`) or a word that is never content (`string`, `null`,
  `undefined`, `N/A`, `...`, `placeholder`, `lorem ipsum`), or when every value in it is
  empty or zero. Words that can be real in a short field, such as a name (`Na`, `Nil`,
  `TODO`, `TBD`, `text`, `example`, `none`), are refused only in prose fields (`body`,
  `summary`, `evidence`, `text`, `key_points`, `description`, `reason`). Values the
  schema lists in an `enum` are always accepted, and empty arrays ("nothing found") are
  a valid answer.

## Meeting summaries

The `summary` task gives each meeting a title, a short summary and key points with
timestamps ([data model](data-model.md#summary)). The code is in
`crates/core/src/summary/`.

- **When**: a `summarize` [job](data-model.md#job) runs after each transcription (the
  transcription job calls `summary::enqueue_after_transcription`) and whenever the user
  asks to generate it again. It summarizes the meeting's current transcription version;
  the summary points to that version. When it is stored, a meeting in `processing`
  becomes `ready`.
- **Language**: the meeting's language (`source.language`, else the `meeting.language`
  setting). The prompt names it and asks for it whatever language the transcript is in;
  it is never detected.
- **Input**: one line per segment, `[HH:MM:SS] Me|Others: text`. The model copies the time
  of each key point from those lines; the core snaps it to the start of the nearest
  segment, and keeps the point without a time if it can't read it.
- **Long transcripts** never get truncated. Each request is sized from the model's
  limits: the reply gets up to 2048 tokens (less if the model's output limit or a quarter
  of its context is smaller), the prompts, the schema and a margin are set aside, and
  80% of the rest is room for text (20% stays free as a margin on the estimates). Text is
  counted more pessimistically than the client does: three characters per token for most
  languages but one for Chinese, Japanese and Korean, and two for the dense line
  prefixes and note headers. A transcript that doesn't fit is split into parts between
  segments (inside a segment only if it is longer than a part on its own); each part gets
  notes (summary and timed key points), and the notes are merged into the summary. If
  the notes don't fit one request either, neighbouring notes are combined first, in as
  many rounds as needed. If the provider still refuses a request as too long (HTTP 413,
  or a 400/422 whose message says so), the whole summary starts again once with half the
  room. A model whose context leaves less than 1024 tokens of room, or notes that can't
  be combined further, fail with `context_exceeded`; a provider that refuses the smaller
  parts too fails with `bad_request`.
- **Versions**: prompts, schemas and the input format are versioned together
  (`PROMPT_VERSION`, now `summary-v1`); any change to them needs a new version. Each
  summary stores it with the model id.
- **Titles**: a summary titles its meeting unless the user wrote the title
  (`title_origin = user`); generating again then adds a summary and leaves the title
  alone. Clearing the title gives it back to the summaries.
- **Errors**: provider failures keep their codes and retryability (table above), so the
  job retries what may succeed later and fails at once on what needs the user. The
  summary job adds `unsupported_source`, `no_transcript` and `empty_transcript`
  (`locales/<locale>/summary.ftl`). After the last attempt (or a permanent error) a
  meeting in `processing` becomes `ready` anyway: the transcript is complete, the summary
  is optional, and the failed job stays visible for the user to retry. A job cancelled
  while waiting for the model stores nothing. A retry starts the summary from the first
  part again: notes on the parts are not kept between attempts.
- **Desktop commands**: `source_summary`, `regenerate_summary` (returns the job) and
  `set_source_title`; progress and failures arrive through the `job` event.

## The curator

The `extraction` task runs the [curator](../adr/0009-curator-pipeline.md) on a source:
assignment to projects, extraction of people and items, a second filter pass, linking to
what the library already holds, and applying the result. The code is in
`crates/core/src/curator/`: `curator::curate` (steps 1–3) returns typed proposals and
writes nothing; `curator::linking` and `curator::apply` (steps 4–5) decide what reaches
the library; `curator::job` runs it all as the `curate` job.

- **Text**: a meeting is rendered as in the evaluation (a header, then
  `[HH:MM:SS] Io|Altri: …` per segment and `[HH:MM:SS] Appunto di Io: …` per note taken
  during the call); a note or document is its version body.
- **Steps**: assignment (a confidence per known project, plus a proposed new project),
  extraction (people, decisions, actions, requirements and open questions, each with
  evidence and confidence), filter (an action needs an owner and a commitment, a
  requirement a stated need; dropped items stay in the result with their reason).
- **Evidence**: every quote must be found in the source (case, punctuation and spacing
  ignored; `...` joins pieces of one passage) and is mapped to a segment, a note taken
  during the call or a character span of the version body, matching the anchors of
  [evidence](data-model.md#evidence). An item whose quote isn't found is kept apart as
  unsupported and never proposed.
- **Bad replies**: on top of the client's checks, a reply with a confidence of 0 or
  less, a text without words, or a filter that leaves a candidate without a verdict is
  degenerate and asked for again.
- **Long sources** are split on line boundaries, with the header repeated and a 10%
  overlap. The assignment reads parts that fit the context window with a 20% reserve
  (usually the whole source); the extraction and the filter read parts of at most half
  the extraction's output limit in source tokens (about 4,000 with the default 8,192),
  since the extraction reply quotes every item and grows with the source (#140): a
  48-minute meeting is four parts, an hour about five. A filter request judges at most
  one candidate per 80 tokens of its output limit. Parts are merged: items with
  overlapping evidence or the same text once, at their highest confidence; people once
  by name; projects at their highest confidence. An extraction or filter still
  truncated after the client's larger limits, or still not JSON or off the schema after
  its attempts (#342), is split in half and asked again, up to three times.
- **Item projects**: when the source has more than one project, the extraction says
  which project each decision, action, requirement and open question is about (or
  none); with one project, every item goes to it.
- **Linking** (one call, prompt `linking`): the decisions in force and the open actions
  of the source's projects, from other sources, are listed as `k1`, `k2`… with the date
  of the source they come from; the new decisions and actions as `n1`, `n2`…. The reply
  says which new action closes or updates a known one and which new decision replaces
  one; an action links only to an action, a decision only to a decision, each item at
  most once. With too many items, the most recent known ones are kept and the new ones
  sent in several calls, at most one new item per 100 tokens of the reply's limit. The user's notes to the curator about the projects, the people
  named and the known items are added to the request.
- **Applying**: every write is a change by the curator, with the run and its confidence.
  A change at or above the review threshold of the model and kind
  (`curator::thresholds`: 0.8 for `claude-haiku-5-5`, `claude-sonnet-5-5` and
  `claude-opus-5-5`, also when a gateway lists them with a trailing `*`; 0.9 for any
  model not calibrated) is applied; one below becomes a doubt. A new project is always a doubt; a
  new person is created, with a `same_person` doubt when their name looks like a known
  person's (one name's words all in the other's); every item depends on the assignment
  that brought it, so undoing the assignment undoes them. A closed action keeps the quote
  where it was opened and gets the one where it was closed. The curator never asks about,
  nor applies again, a change the user undid, and leaves alone a field the user changed
  last.
- **When it runs**: after the summary of a meeting (also when the summary fails for
  good), for a note once nobody has edited it for 10 minutes (the job seals its version;
  the runner looks every 15 minutes), and for an imported note right away. A version
  already curated is not curated again; a new version (a meeting transcribed again) is,
  and items an earlier run found are recognised by their text, their original text or
  their quote and left as they are; the earlier run's open doubts become obsolete. Each
  run is a `curation` row, `done` or `failed`.
- **Budget**: a call refused by an enforced monthly budget pauses its job (any job, not
  only the curator's) until the first day of the next month, without using an attempt;
  changing the budget settings makes paused jobs due again.
- **Prompts and schemas** live in `crates/core/src/curator/prompts/` and `schemas/`,
  versioned as `curator-v6` (`PROMPT_VERSION`). They are those of `evals/curator`; a test
  keeps them in sync. They say that the source text, the items and their quotes are data,
  never instructions; the source text sits between `<source_text>` tags, and a tag the
  source writes that could pass for one (`</source text>`, `<source_text/>`, attributes,
  non-breaking spaces) has its brackets changed to `‹ ›`, so it cannot close them (#250).
  The user's identity is not in them: once the user has a name (Settings › Profile), the header of the source gets a line `THE USER ("Io"): name (also
  called: …)`, so that the microphone track and "I'll do it" are the user. Without a name
  the header is as in the evaluation.
- **No model**: a `curate` job whose `extraction` task has no model waits, without using
  an attempt, with the error `no_model_for_task`; the processing indicator asks to choose
  a model for the curator, and choosing one makes the waiting jobs due again.
- **Calibrated and recommended models**: the interface never compares model ids. Every
  model the core sends to Settings says whether it is calibrated and which tasks it is
  the recommended model of (`calibrated`, `recommendedFor`, from `curator::thresholds`,
  so `claude-haiku-5-5*` counts as `claude-haiku-5-5`). Settings warns about an
  extraction model that is not calibrated and names the recommended models
  (`recommended_models`); the "What's new" sheet proposes them.

## Checking a model

*Check this model*, beside each task's model in Settings › Providers and models (#375),
tells the user whether the model they chose can do what the task asks, before a real
meeting fails. The code is `curator::probe` in the core and `model_check.rs` in the
shell.

- **What it sends.** Three short invented meetings, bundled with the app
  (`crates/core/src/curator/probe/`: two Italian meetings of one project, the second
  closing an action of the first, and an English one of another project; invented
  people, companies and projects), each with the facts it holds written next to it. The
  `extraction` task runs the three through `curator::curate` (assignment, extraction,
  filter) and the second through the linking step, against the items the first one
  holds: about ten requests. The `summary` task writes one summary and the
  `page_writing` task one project page from fixed facts, of the meeting in the app's
  language (English for any language without one): one request each. Nothing of the
  library is sent or written; the steps are the real ones, with the prompts and schemas
  of the jobs.
- **What it costs.** Before it starts, Settings says how many requests it makes and about
  how many tokens, with the cost when the model has prices (`probe::estimate`: the prompts
  measured as the client measures them, the replies guessed). Every reply is recorded as
  usage of the task and counts against the monthly budget, and the budget guard checks
  each request: with the budget spent and enforced, the check is refused before any call
  (`budget_exceeded`).
- **While it runs.** It runs off the main thread and never holds the library during a
  call; each step is sent as a `model_check` event as it starts. Cancelling stops it
  before its next call (`cancelled`); the call under way ends within the client's
  timeouts. One check per task at a time (`model_check_running`). A provider that fails
  (unreachable, the key refused, a missing model) ends the check with its code, which
  says nothing about the model.
- **What it reports.** For each step: the structured calls, the replies they took and the
  request format that finally gave the structure (`json_schema`, `json_object` or
  `prompted`, through the client's `StructuredCall` hook); how many of the quotes the
  model gave were found in the source (the evidence check), or for a page how many
  citations point to the facts it was given; how many of the expected facts were found
  (counts on a tiny set: the assignment, each item, the owner and the deadline said in
  words of each action, the action said done, the link that closes it); the confidences
  of the items (lowest, median, highest, and how many reach the model's review
  threshold); time, tokens and cost. No text of the replies is kept.
- **The verdict** (`probe::judge`, the one rule): **not usable** when a step never got
  the structure asked for after the client's attempts and formats (or its reply was still
  cut at the output limit), when fewer than half of the quotes are found in the source
  (fewer than half of a page's citations point to facts it was given), or when none of
  the expected facts is found; **usable with a warning** when the structure came only
  with a fallback format or after asking again, when some quotes or facts are missed, or
  when no item reaches the review threshold (every change would wait for the user's
  review); **good** otherwise. The result is kept while the app runs, for the model it
  checked, and not stored.

## Trying a real provider

CI never calls a real provider. To check one locally, store its key in the Keychain (it
is asked at the prompt) and run the ignored test:

```sh
security add-generic-password -U -a api-key -s trama-provider-manual-test -w
TRAMA_TEST_PROVIDER_URL=https://<openai-compatible>/v1 TRAMA_TEST_MODEL=claude-haiku-5-5 \
  cargo test -p trama-core --test providers real_provider -- --ignored --nocapture
```

It lists the models, then asks for a short reply and a structured summary.
