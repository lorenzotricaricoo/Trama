# Roadmap

This file is the plan. Milestones and issues follow it; when they disagree, this file is
right and they are fixed. It says what Trama must do next for the person who uses it,
in what order, and how we know a step is done.

Last reviewed: 7 December 2026, at 0.2.7.

## Where Trama is

Trama records a meeting, transcribes it on the computer, summarizes it and keeps pages
for projects and people. Phases 1 and 2 of the [vision](docs/vision.md) are released;
phase 3 has its first piece (Claude reads the library through MCP).

An audit of the code, the data, the curator, the interface and the last 119 pull
requests found this:

- **The knowledge goes in but does not come out well.** Search needs every word to
  match, so a question finds nothing. There is no list of my open actions, no chat, no
  import of documents, no export.
- **The knowledge does not converge.** A link that closes an action or replaces a
  decision needs a confidence real meetings almost never reach, so each meeting adds
  items next to the old ones. A name the transcription spells differently becomes a
  second person.
- **The data has no safety net.** No backup; the transcript is the only copy of a
  meeting. A library that does not open is replaced by the default one without a clear
  notice.
- **Windows does not work.** The tests do not compile there. The app cannot record,
  save a provider key, run the local API or be installed.
- **The work turned inward.** Since 0.2.0, 9% of the pull requests added something the
  user can do and 68% were internal (refactors, file splits, tests, documents, CI).

## How we work

1. **A step is done when a sentence is true.** Every stage below has a "useful when"
   sentence. It is checked on the maintainer's real library, not on the test set.
2. **A pull request says what the user sees.** Internal work with no named blocker
   waits. A release with more than a quarter of internal pull requests needs a reason.
3. **Real use comes first.** A problem found while using Trama outranks a number on the
   synthetic test set. The curator is tuned on the test set when a real problem asks
   for it, and the measurement goes in the pull request, not in a new document.
4. **One plan.** This file. A fact lives in one place: no page that repeats another.
5. **Decisions stay with the maintainer** ([P2](docs/principles.md)). What needs one is
   listed at the end, with a proposal.
6. **Every platform is checked by CI**, or it breaks without anyone seeing it.

## Now

Three tracks run side by side. Each has one thing in progress.

### Safe data

*Useful when: a broken disk, a failed upgrade or a damaged database loses nothing, and
no failure passes in silence.*

| Step | Issue |
|------|-------|
| A verified backup on demand, every day and before each migration | #345 |
| A long meeting no longer fails for good on one malformed reply; *Try again* does not pay twice | #342 |
| A library that does not open says why, and Trama never opens another one in silence | to open |
| What stopped half way is picked up: an interrupted recording is transcribed, a failed page is written again, a stale page says so in the brief | to open |
| Paths are stored with `/`, and a library knows which computer wrote it last | to open |

### Trama on Windows

*Useful when: on a Windows PC I install Trama, record a meeting, get the transcript,
the summary and the curation, and Claude reads the library.*

| Step | Issue |
|------|-------|
| The tests compile and pass, a development build opens | #344 |
| A Windows job in CI | after #344 |
| Provider keys in the Credential Manager | #346 |
| Recording on two tracks (WASAPI) and the computer kept awake | #347 |
| "Start over" and the Recycle Bin | to open |
| The local API and `trama-mcp` | to open |
| The window, the shortcut labels and the wording that names the Mac | to open |
| An installer | to open |

### Useful every day

*Useful when: in the morning Home says what needs me, a question gets an answer with
its sources, and what the curator got wrong is fixed in two clicks.*

| Step | Issue |
|------|-------|
| A failure always offers the next action (try again, choose a model, raise the budget) | to open |
| Contrast, focus ring, error notices that stay, shortcut labels | to open |
| What the curator took from this meeting can be opened, closed and corrected from the meeting | to open |
| My open actions across projects, by due date | needs a decision |
| Search answers a question: any word when all words find nothing; summaries indexed | to open |

## Next

### A curator that converges

*Useful when: after ten meetings a project page has one item per fact: actions done are
closed, replaced decisions say so, a person has one page.*

- Links decide on the link's confidence, with a floor on the item's (#273, reworking
  the draft #298).
- The extraction knows the people already known; a name spelled alike raises a doubt.
- "Check this model" in Settings: a few bundled sources through the real steps, with
  the result said in plain words.
- Results of real runs kept as files a command compares, and the thresholds measured
  again with the prompt and the settings the app uses.
- Read every source again after a prompt or a model changes, keeping what the user
  changed.

### Use the knowledge

- Ask about a project and get an answer with its sources.
- What changed this week, on one page that can be copied.
- A meeting or a project as a Markdown file.
- Documents: PDF, DOCX and text.
- Edit an item directly: owner, due date, project, text.

### One library, two computers

*Useful when: I record on one computer and go on from the other, and Trama refuses
rather than overwrite.*

It stands on the backup (#345) and on Windows. The proposal is a hand-over by snapshot:
each computer keeps its library on its own disk and passes a verified copy through a
folder the user syncs. The database is never opened inside a synced folder. It needs an
ADR.

## Later

- Vectors next to full-text search, once a real library shows what full-text misses.
- Real synchronization (the sources and the user's decisions are the truth, the rest is
  derived again).
- An updater.
- Dictation, topic pages, telling speakers apart.

## Not doing

- Splitting files to stay under a line count (#276), unless a file blocks a change.
- More tuning of the copies step on the synthetic set (#270): the candidate finder was
  measured (#308) and does not solve it.

## Decisions for the maintainer

| Decision | Proposal |
|----------|----------|
| How two computers share a library | Hand-over by snapshot first; synchronization later |
| A view of my actions (the vision leaves a to-do view out of the MVP) | Yes: first the user's own page sorted by due date, then an Actions screen |
| What a link's confidence is | The link's own, with a floor on the item's |
| The default global shortcut on Windows | `Ctrl+Alt+R` (the Xbox Game Bar holds `Win+Alt+R`) |
| The title bar on Windows | The native one first |
| "Doubts" in English | "Questions"; Italian stays "Dubbi" |
| The review after every release and a milestone per patch | Drop both: a review per stage, a milestone per stage |
| The Wiki | Fold what is not in the repository into `docs/`, then remove the rest |
