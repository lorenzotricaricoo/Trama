# 0009. The curator pipeline

- **Status:** Accepted, amended by [ADR 0010](0010-curator-asks-only-about-people-and-projects.md)
- **Date:** 2026-11-28

## Context

[ADR 0004](0004-layered-knowledge-model.md) introduced the automatic curator that keeps
projects, people and their items up to date from the sources. Phase 2 of the
[MVP](../vision.md#mvp) builds it. Spike
[#12](https://github.com/lorenzotricaricoo/Trama/issues/12) measured cheap models on 18
synthetic sources:

- assigning sources to projects was exact and stable;
- people (F1 ≈ 0.98) and decisions (0.87–0.99) were reliable;
- actions and requirements were over-extracted (precision 54–65%), because plans, wishes
  and checklist lines became actions or requirements;
- only `claude-haiku-5-5` gave a confidence that separates errors from correct items;
- some replies were valid JSON matching the schema but empty;
- linking an item to one found in an earlier source (an action closed later, a decision
  changed later) was not measured.

What was still open: when the curator runs, what it may do on its own, how it handles
actions and requirements, how its changes are undone, and what happens to the sources
recorded in phase 1.

## Decision

### Scope of phase 2

- The curator handles **projects, people, decisions, actions, requirements and open
  questions**.
- **Terms** (a glossary) come after phase 2, together with topic pages. The spike did
  not measure them.
- The **index** (text chunks with embeddings, layer 2 of ADR 0004) and search by meaning
  move to phase 3, where the chat uses them. In phase 2 the curator finds known items by
  name, alias and full-text search.
- Pages are written in the **app's language**. Quotes and evidence stay in the language
  of the source.

### When it runs

- A **curate** job is queued for every new source version, in the same queue as the
  summary ([jobs](../architecture/data-model.md#job)):
  - meetings: right after the summary of a sealed transcription;
  - notes: when the open version has not changed for 10 minutes. The curator seals it,
    so what it cites can no longer change;
  - imported notes: right away, since their first version is already sealed.
- A source transcribed again gets a new version. The curator processes it again and
  compares the result with the previous run ([data model](../architecture/data-model.md#how-phase-2-attaches)).

### What it does with a source

Each step is a separate model call with structured output, so a failed step is retried
alone:

1. **Assignment.** The source belongs to zero, one or more projects, chosen from the
   known projects (name, aliases, a one-line description), with a confidence for each.
   It can also propose a project that does not exist yet.
2. **Extraction.** People, decisions, actions, requirements and open questions. Each
   item has a verbatim **evidence** quote and a confidence. Its text is the item alone,
   in one sentence in the language of the source, with no remarks about the source or
   the transcript (an obvious transcription error may be corrected, not commented on).
   An action also has an owner, a status and, when the source says one, a **deadline**
   (`due_on`): a calendar date the model works out from the date of the source
   ("entro venerdì", "entro fine mese"). It is never invented: no date said, no
   deadline.
3. **Filter.** A second pass with the same cheap model checks only actions and
   requirements:
   - an action needs an owner and a commitment;
   - a requirement needs a stated need, not a wish or an idea.

   Candidates that fail are dropped.
4. **Linking.** The items are compared with the open items of the same projects and with
   the known people:
   - a person matches someone already known, or is new;
   - an action may close or update an open one (a new deadline, a new owner). A deadline
     the new action does not say is left as it is;
   - a decision may replace an earlier one.
5. **Apply.** Every result becomes a **change**:
   - confident changes are applied at once;
   - uncertain ones become **doubts** in the review queue.
6. **Pages.** The project and person pages touched by the changes are marked to be
   rewritten. Page writing is a separate job ([below](#pages)).

Checks before anything is stored ([principle A4](../principles.md#a4--llm-calls-are-robust-from-day-one)):

- **Degenerate replies.** A reply with empty fields, a confidence of 0 or text that is
  not a sentence is asked again by the call, and after its last attempt the job fails
  visibly, without being run again: the same prompt would pay for the same calls once
  more. A degenerate reply is never stored.
- **Evidence.** Every quote must be found in the source text, allowing for small
  differences in spacing and punctuation. The quote is then mapped to its transcript
  segment, stretch of note text or recording note. An item whose quote is not found is
  dropped.
- **Dates.** A deadline or decision date that is not a calendar date (`2026-02-30`,
  "venerdì") is dropped; the item stays.
- **Long sources.** A source is split on segment boundaries, with some overlap, and the
  results are merged (an item found in two parts is kept once). The assignment reads as
  much as fits the model's context window (read from the catalogue). The extraction and
  the filter read smaller parts, sized so the extraction reply fits its output limit:
  the reply quotes every item, so it grows with the source, and a 36–48 minute meeting
  overflowed 8,192 tokens in one request (#140). A part holds half the extraction's
  output limit in source tokens, about 4,000 by default, so a meeting of an hour is
  about five parts. A filter or linking request takes no more candidates than its reply
  can answer within its own limit. A part halved after a cut reply (below) splits
  between its lines; a part of one line, such as a note of one long paragraph, splits
  inside it: at the end of a sentence near the middle, else between words, else between
  characters (#178). A meeting's segment is cut after its `[HH:MM:SS] Speaker:` prefix,
  which the second piece repeats.
- **Truncated replies.** A reply is truncated when the provider says it stopped at the
  output limit, or when it spent every output token it was allowed: some providers
  close a cut structured reply and report a normal stop, so it would read as valid JSON
  missing its last fields. A truncated reply is asked again with twice the output limit,
  up to twice, within the model's limit (16,384 tokens when the catalogue does not say)
  and the context window. A request still cut is split in two, up to three times: an
  extraction part, a list of filter candidates, of new items to link (numbered by their
  place in the half, the known items keeping their ids) or of maintenance candidates.
  The assignment and a page have nothing to split. Otherwise the job fails for good
  with `truncated`, its detail naming the reply and the limit, never with an incomplete
  reply. The raises are counted per call: a reply asked again because it was not valid
  JSON starts from the limit already raised, and the halves of a request start at the
  limit it was cut at,
  with no raise of their own (#174). Starting above the base limit, the halves get the
  timeout scaled to it and no retry after a timeout, like any raised request (#184).
  Per-call raises hold for every structured call: summaries and page writing too. The
  curator's log line says how many replies were asked again and how many requests were
  halved, when the run fails too.
- **A retry pays only for what it has not got** (#174). A run writes its changes in one
  transaction when it ends, so a run that fails, stops or crashes writes nothing, and its
  job tries again. The replies it was paid for are kept (`curation_reply`, [data
  model](../architecture/data-model.md#curation)): the retry of the same version uses
  them, after checking them again, and asks only the rest. A reply still cut is kept as
  the limit it was cut at, so the retry goes straight to the halves. A request is known
  by a hash of the provider (its id and address), the model, the prompt version, its
  messages and its schema, so a changed source, provider, model, prompt version, list of
  projects or of known items pays again. The
  replies go when a run of any version of the source ends done, when a curate job of the
  source fails for good (those of earlier jobs too, which a retry would reuse), with
  the source, and, when the library opens, after seven days if no queued job will use
  them; they are never logged. Failing to read or keep one only logs it and asks the
  request; failing to delete them fails the step that deletes them (see the data model). The maintenance pass keeps none.

### What it may do on its own

> Amended by [ADR 0010](0010-curator-asks-only-about-people-and-projects.md): the curator asks only about projects and people. Items are recorded without asking, a link below the threshold is not made, and the threshold decides what is read as fact, not what the user is asked.

| Change | Applied on its own | Becomes a doubt |
|---|---|---|
| New project | Never | Always, with the proposed name and the evidence. The user can accept it as it is, accept it with another name, icon or colour, or reject it |
| Assignment to a known project | Confidence at or above the threshold | Below the threshold |
| New person | Always | — |
| Two people who may be the same person | Never | Always |
| Decisions, actions, requirements, open questions | Confidence at or above the threshold | Below the threshold |
| Closing an action, replacing a decision | Confidence at or above the threshold | Below the threshold |

- The **threshold** depends on the model and on the type of item:
  - it is calibrated on the evaluation set ([calibration record](#calibration-record)):
    0.8 for `claude-haiku-5-5`, the recommended extraction model, and 0.8 for
    `claude-sonnet-5-5` and `claude-opus-5-5`, measured with one repeat each. The same
    value holds for every type of item: no type called for another one;
  - a model that was not calibrated uses a conservative 0.9, and Settings › Models says
    so next to it. That includes models whose confidence does not separate errors from
    correct items (`gpt-6-luna`, `gemini-3.5-flash-lite`,
    `deepseek-v4-flash-sovereign`): no threshold helps them, so they are not
    recommended for the curator;
  - a gateway may list a model with a trailing `*` (`claude-haiku-5-5*`). The threshold
    is looked up without it; the id sent to the provider does not change;
  - the values are updated from new calibration runs, for example when the prompt or
    the recommended model changes.
- The **user's answers win.** Answering a doubt, undoing a change or editing an item is
  recorded as a change by the user. The curator never applies the same change again over
  the user's decision. Accepting a doubt about an item is not an edit of it, though: the
  curator may still update and close that item from later sources, until the user edits
  it by hand ([data model](../architecture/data-model.md#change), #178). A "no" to
  closing or updating an item, from any source or from the maintenance pass, makes that
  kind of change to the item asked, never applied on its own.
- The **maintenance pass** (the `maintain` job, [data model](../architecture/data-model.md#maintenance-pass))
  applies nothing on its own. It only asks: two people or two projects that may be the
  same, two decisions in force that may contradict each other, and an action open for a
  long time that nobody mentions any more. A merge the user refused or undid is never
  asked again.

### What the user can do

> Amended by [ADR 0010](0010-curator-asks-only-about-people-and-projects.md): there are no doubts about items to answer; the user corrects an item where they read it.

The curator is the main operator of items: it opens, updates and closes them from the
sources. The user can still act on them:

- **Close an action by hand**, for work that never comes up in a meeting (someone did the
  task and nobody said so). The action shows "closed by you".
- **Undo** any change made by the curator.
- **Write a note to the curator** on a project, a person or an item. It is like a doubt,
  but written by the user: it corrects something or adds context, and the curator takes
  it into account in every later run that touches that project, person or item.
- **Edit, rename and merge** projects, people and items.

Whatever the user does is a change by the user. A later run never overrides it. Every
change is shown in the page's history, by the curator with its source or "by you".

### Changes and undo

- Every change records:
  - what it changed, with the values before and after;
  - the source version and the job that caused it;
  - the model, its confidence and the prompt version.
- **Undo** reverts a change and the changes that depend on it, such as the actions
  extracted from a source assigned to the wrong project. It is itself a change, so it
  can be redone.
- Items follow the project of their source. An item accepted before its source had a
  project (the new project was still a doubt) moves there once the source has exactly
  one, with a change that depends on the assignment, whoever made it and in whatever
  order the doubts were answered.
- Changes are kept forever. They are small, and they are the history of every page.

### Pages

- A **page-writing** job uses the strong model.
- It rewrites only the sections whose items changed, not the whole page.
- Every statement cites the items and source versions it comes from. A statement
  without a valid citation is dropped, and so is a section left without one: a person
  the sources only mention gets a page with their role. A reply with nothing to cite
  writes no version and fails the job, which is not run again until a change touches the
  page; a reply that is not the JSON asked for, or cites only what it was not given, is
  asked again once.
- Pages are versioned like sources, so their history can be read and compared.

### Models

- The curator adds two tasks to Settings › Models
  ([providers](../architecture/providers.md)):
  - **extraction**, for assignment, extraction, the filter and linking. It is cheap and
    `claude-haiku-5-5` is recommended;
  - **page writing**, which uses a strong model: `claude-sonnet-5-5` is recommended.
- Usage and cost are recorded as for the summary. When a budget limit is reached, the
  curator's jobs pause and resume the next month or when the limit is raised.

### Sources recorded in phase 1

- On the first launch of a version with the curator, every existing source is queued
  **automatically, without asking**, in the background.
- They are processed from the oldest to the newest, so actions open and close in the
  order they happened.
- Progress is shown with the other jobs. The budget limit applies.
- At the prices measured in the spike this costs roughly 1–3 cents per 45-minute
  meeting with the extraction model, plus the page writing.
- They start once the "What's new" sheet of an upgraded library is answered or skipped,
  and are fed one at a time when no other job is due, so new sources go first
  ([data model](../architecture/data-model.md#jobs-tasks-and-settings-of-phase-2)).
  Choosing a model for `extraction` in Settings starts them too, if they never started
  ([#117](https://github.com/lorenzotricaricoo/Trama/issues/117)).
- A source recorded while they run is read before older sources still waiting, so it
  cannot close their actions or update their items. Once they are all read, the curator
  reads such sources again, once, oldest first and one at a time, with the same budget
  and model pauses. Reading the same version again keeps what is found again, the
  user's changes and the open doubts, and adds what the older sources make possible
  ([#117](https://github.com/lorenzotricaricoo/Trama/issues/117)).

### Evaluation

- The spike's test set and evaluation script move into the repository, under
  `evals/curator/`, with synthetic data only.
- New cases are added for linking across sources and for longer meetings.
- CI runs the evaluation against a fake provider.
- Real runs are manual, with a budget guard, and are repeated when a prompt or a
  default model changes. The results are written in the pull request.

### Calibration record

Real runs of 29 November 2026 ([#94](https://github.com/lorenzotricaricoo/Trama/issues/94)),
on the 22 sources of the evaluation set, prompt `curator-v4`, through the maintainer's
OpenAI-compatible gateway, for about 13 USD in all:

| Step | Models (repeats) |
|---|---|
| Assignment, extraction, filter | `claude-haiku-5-5` (3), `gpt-6-luna` (3), `gemini-3.5-flash-lite` (3), `deepseek-v4-flash-sovereign` (3), `gpt-5-nano` (3), `claude-sonnet-5-5` (1), `claude-opus-5-5` (1) |
| Linking | `claude-haiku-5-5`, `claude-sonnet-5-5`, `gpt-6-luna`, `gemini-3.5-flash-lite` (2 each) |
| Page writing | `claude-haiku-5-5`, `claude-sonnet-5-5`, `gemini-3.5-flash-lite` (2 each) |

The two longest meetings (S21, S22) failed with `claude-haiku-5-5`,
`claude-sonnet-5-5` and `gpt-5-nano`
([#140](https://github.com/lorenzotricaricoo/Trama/issues/140)); the thresholds are
judged on the calls that succeeded.

At each threshold: errors sent to review / correct items sent to review / share of all
items sent to review.

| Model | Step | 0.7 | 0.8 | 0.9 |
|---|---|---|---|---|
| `claude-haiku-5-5` | assignment | 100% / 5% / 14% | 100% / 10% / 18% | 100% / 17% / 24% |
| `claude-haiku-5-5` | items after the filter | 51% / 9% / 14% | 77% / 23% / 29% | 96% / 71% / 74% |
| `claude-haiku-5-5` | linking | no errors / 0% / 0% | no errors / 7% / 7% | no errors / 16% / 16% |
| `claude-sonnet-5-5` | assignment | 100% / 5% / 14% | 100% / 5% / 14% | 100% / 10% / 18% |
| `claude-sonnet-5-5` | items after the filter | 35% / 5% / 9% | 57% / 7% / 15% | 100% / 33% / 43% |
| `claude-sonnet-5-5` | linking | 100% / 7% / 10% | 100% / 9% / 12% | 100% / 9% / 12% |
| `claude-opus-5-5` | assignment | 100% / 6% / 23% | 100% / 6% / 23% | 100% / 11% / 27% |
| `claude-opus-5-5` | items after the filter | 30% / 0% / 7% | 66% / 9% / 22% | 96% / 46% / 57% |

- **`claude-haiku-5-5` at 0.8**: most errors go to review and less than a third of the
  items do; at 0.9 three items out of four would. It stays the recommended extraction
  model: the best confidence for the price (about half a cent per source), stable
  assignment across repeats and a linking F1 of 0.97.
- **`claude-sonnet-5-5` and `claude-opus-5-5` at 0.8**, from one repeat each: the same
  shape as Haiku, at 14 and 50 times its cost per source. Another repeat would confirm
  them.
- **Not calibrated**: `gpt-6-luna`, `gemini-3.5-flash-lite` and
  `deepseek-v4-flash-sovereign` give a confidence of 0.9 or more almost always. At 0.9,
  `gemini-3.5-flash-lite` applies 99% of its items on its own with 93% precision and
  sends 5% of its errors to review; `gpt-6-luna` applies 97% with 80% precision. Their
  scores are good, but the review queue would not catch their errors.
- **Not usable**: `gpt-5-nano` failed 66 of its 165 calls.
- **Page writing**: the three models cited every sentence with no invalid citation;
  `claude-sonnet-5-5` and `claude-haiku-5-5` covered every fact that had to be cited,
  `gemini-3.5-flash-lite` 97%. `claude-sonnet-5-5` is recommended, as the strong model
  this step calls for, at under two cents per page.

## Consequences

> Amended by [ADR 0010](0010-curator-asks-only-about-people-and-projects.md): the doubts queue is no longer where the user does most of the organizing, and its size no longer depends on the threshold.

- Projects stay clean, because they are created only after the user confirms them.
  Everything else fills in on its own.
- Actions and requirements cost two calls instead of one, but those extra calls are
  short.
- The doubts queue is where the user does most of the organizing. Notes to the curator
  and closing an action by hand cover what the sources do not say. The size of the queue
  depends on the threshold, which can be calibrated per model.
- The first launch of phase 2 calls the provider for every source already recorded.
- Every page can be traced back to its sources and every change can be undone, so a
  wrong model reply can always be repaired.

## Alternatives considered

- **Curator only on request**: more control, but against the product goal that Trama
  organizes itself.
- **One batch a day**: fewer calls, but projects and pages would lag behind the
  meetings.
- **Creating projects on its own**: no interruptions, but a wrong or duplicate project
  spreads into assignments and pages.
- **One extraction pass with a higher threshold**: no extra call, but many more doubts
  for actions and requirements.
- **Asking before processing the phase 1 sources**: rejected by the maintainer in favour
  of automatic processing.
