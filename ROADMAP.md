# Roadmap

This file is the plan. Milestones and issues follow it; when they disagree, this file is
right and they are fixed. It says what Trama must do next for the person who uses it,
in what order, and how we know a step is done.

Last reviewed: 8 December 2026, at 0.2.8.

## Where Trama is

Trama records a meeting, transcribes it on the computer, summarizes it and keeps pages
for projects and people. Phases 1 and 2 of the [vision](docs/vision.md) are released;
phase 3 has its first piece (Claude reads the library through MCP).

An audit of the code, the data, the curator, the interface and the last 119 pull
requests (7 December 2026) found this. The tables below say what has been done about it
since:

- **The knowledge goes in but does not come out well.** Search needs every word to
  match, so a question finds nothing. There is no list of my open actions, no chat, no
  import of documents, no export.
- **The knowledge does not converge.** A link that closes an action or replaces a
  decision needs a confidence real meetings almost never reach, so each meeting adds
  items next to the old ones. A name the transcription spells differently becomes a
  second person.
- **The data had no safety net.** No backup, while the transcript is the only copy of a
  meeting; a library that does not open was replaced by the default one without a clear
  notice.
- **Windows did not work.** The tests did not compile there. The app could not record,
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

In the tables, *done* is a step the maintainer has used; *in `main`* is one that is merged
and passes its tests on Windows and Linux, and that nobody has tried in the app yet. Most
of 8 December is the second kind: trying it, on the installed app and on a Mac, is the
next step of all three tracks.

### Safe data

*Useful when: a broken disk, a failed upgrade or a damaged database loses nothing, and
no failure passes in silence.*

| Step | Issue | State |
|------|-------|-------|
| A verified backup on demand, every day and before each migration; the copies are listed in Settings | #345 | done |
| A long meeting no longer fails for good on one malformed reply; *Try again* does not pay twice | #342 | in `main`; a paid run on the long test sources closes it |
| A library that does not open says why, and Trama never opens another one in silence; the database is checked when it opens | #368 | done |
| What stopped half way is picked up: an interrupted recording is transcribed, a failed page is written again, a stale page says so in the brief | #380 | in `main` |
| Paths are stored with `/`, and a library knows which computer wrote it last | #379 | in `main` |
| Restore a backup from the interface, from Settings and when the library is damaged | #404 | in `main` |
| What is saved stays saved through a power cut, and what is deleted is erased from the file | #398 | in `main` |
| What Trama knows can be taken out as files: a page as Markdown, the library as a folder | #388 | in `main` |

### Trama on Windows

*Useful when: on a Windows PC I install Trama, record a meeting, get the transcript,
the summary and the curation, and Claude reads the library.*

| Step | Issue | State |
|------|-------|-------|
| The tests compile and pass, a development build opens | #344 | done |
| A Windows job in CI | #359 | done |
| Provider keys in the Credential Manager | #346 | done |
| Recording on two tracks (WASAPI) | #347 | done |
| "Start over" and the Recycle Bin | #352 | done |
| Shortcut labels and window chrome that fit the platform | #355 | done |
| The app icon as large as the others in the taskbar | #410 | in `main` |
| The notification-area icon that shows on a dark taskbar | #413 | in `main` |
| A panel drawn by Trama opens from the notification-area icon, in the place of the system's menu | #416 | in `main` |
| An installer you build yourself (not signed), and build commands that run without bash | #367 | done |
| The computer kept awake while recording | #378 | in `main` |
| The local API and `trama-mcp`, on a port of this computer behind two secrets (ADR 0011) | #378 | in `main` |
| The wording that names the Mac (Keychain, System Settings, Finder), and the native menu | #384 | in `main` |
| The window's buttons on Trama's own top bar, without the system's title bar | #409 | in `main` |
| The installer run on a real PC: install, record, transcribe, curate, and Claude reads the library | to open | **the next thing to check**: nothing here was tried in the installed app |

### Useful every day

*Useful when: in the morning Home says what needs me, a question gets an answer with
its sources, and what the curator got wrong is fixed in two clicks.*

| Step | Issue | State |
|------|-------|-------|
| Contrast, focus ring, error notices that stay | #354 | done |
| A project page that says first what is open, who owes it and what is late | #356 | done |
| A failure always offers the next action, and the pill is the place for background work | #353 | done |
| Search answers a question: any word when all words find nothing; summaries searched | #369 | done |
| What the curator took from this meeting can be closed and corrected from the meeting | #405 | in `main` |
| My open actions across projects, by due date | #377 | in `main` |
| Home says first what needs me: my late actions, the curator's questions, what failed | #387 | in `main` |
| An item corrected by hand: text, owner, due date, project | #386 | in `main` |
| Back and Forward, also with the mouse | #397 | in `main` |
| On the Mac, the panel drawn by Trama opens from the menu-bar icon, as on Windows | #418 | in `main`; written on Windows and never built or run on a Mac: trying it there closes it |

## Next

### A curator that converges

*Useful when: after ten meetings a project page has one item per fact: actions done are
closed, replaced decisions say so, a person has one page.*

In `main` since 8 December 2026, **none of it measured on a real model yet**: a paid run
on the real test sources is what closes each one.

- Links decide on the link's confidence, with a floor on the item's (#373, with #273).
- A name the transcription spells differently raises a doubt, not a second person
  (#374). Giving the extraction the people already known comes after, with a paid run.
- "Check this model" in Settings: a few bundled sources through the real steps, with
  the result said in plain words (#375). Not yet tried on a real provider.
- Results of runs kept as files a command compares, and a runner that asks as the app
  does (#376). The thresholds are measured again with them.
- How much a model reasons, chosen per model in Settings (#415). Tried on a local model,
  not on a paid one.

Then:

- Read every source again after a prompt or a model changes, keeping what the user
  changed.

### Use the knowledge

- Ask about your meetings, notes and documents and get an answer with its sources (#432).
  The screen *Ask* is in `main` (#451), with conversations that are kept; the model is the
  task *Answers*. Its prompt has not been run on a real model yet (#438): the maintainer
  chose on 8 December 2026 to merge the screen before that run. With a model for the task
  *Embeddings*, the library is indexed in the background (#470) and a question is found
  by its meaning too, in one ranking with its words (#471); no real embedding model has
  been called yet, so how well it finds and how long a library takes to index are not
  measured. Then: a row in the command bar, *Check this model* for *Answers*.
- What changed this week, on one page that can be copied.
- Documents (#433). Text files become notes (#435). Word files and PDFs become documents,
  sources of a kind of their own that keep the original file (#459, #460, #465, in `main`):
  a page of their own, *Open the original*, the export, and a citation that says the page
  of a PDF. On Windows the scanned pages of a PDF are read by the system's text
  recognition, the first 50 of a file (#462); macOS has none yet. Still to do: read real
  Word files and PDFs (every file so far was generated for the tests, and the app was not
  started on one); the curator's rules for a document (its date, a draft, a long one) with
  documents in the evaluation set; the document's page saying which pages were read from
  their image.
- A summary that fits the kind of meeting (a 1:1, a client call, a project review).

### One library, two computers

*Useful when: I record on one computer and go on from the other, and Trama refuses
rather than overwrite.*

It stands on the backup (#345) and on Windows. The proposal is a hand-over by snapshot:
each computer keeps its library on its own disk and passes a verified copy through a
folder the user syncs. The database is never opened inside a synced folder. It needs an
ADR.

The groundwork is done (#379): a library stores its paths with `/` on every platform
and reads either separator, has an identifier of its own, keeps its backups in a folder
named after it under `Backups`, and records which computer opened it last (an identifier
made on that computer, never its name), when, with which version of Trama and on which
platform. The hand-over itself is not started.

## Later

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
| How two computers share a library | Hand-over by snapshot first; synchronization later. Not started: the curator comes first |
| A view of my actions (the vision leaves a to-do view out of the MVP) | **Decided, 8 December 2026:** yes, an Actions screen (#377) |
| What a link's confidence is | **Decided, 8 December 2026:** the link's own, with a floor on the item's (#373) |
| The default global shortcut on Windows | `Ctrl+Alt+R` (the Xbox Game Bar holds `Win+Alt+R`) |
| The title bar on Windows | **Decided, 8 December 2026:** none of the system's: Trama's top bar carries the window's buttons (#409) |
| "Doubts" in English | "Questions"; Italian stays "Dubbi" |
| The review after every release and a milestone per patch | Drop both: a review per stage, a milestone per stage |
| The Wiki | Fold what is not in the repository into `docs/`, then remove the rest |
| The local API on Windows is a port of `127.0.0.1` behind two secrets, not the named pipe of ADR 0007 | In `main` (#378), with its reasons in ADR 0011: a pipe only the user can open needs `unsafe` code. To confirm or to send back |
| Does moving an item to a project confirm it, as correcting its text or owner does? | No, as today (#386): a move says nothing about whether the item is right |
| How many copies taken before a restore are kept | The newest three, apart from the daily ones (#404) |
| A sync to the disk at every commit on macOS (`fullfsync`) | Not set (#398): only when the log is folded into the database. Stricter means slower on a Mac, and it was not measured there |
| Telling the other speakers apart (who said what) | Yes: it is what people miss most in this kind of product, and the transcription library already has the models. One more download |
| The calendar: the meeting's name, who was there, starting the recording | Yes, reading the computer's calendar first |
| The people already known given to the extraction; one call per meeting instead of parts and a filter; confidence computed from evidence instead of asked to the model | Each needs a paid run on real meetings to be judged: try them in that order |
| Cheaper pages: they are about 85% of what a meeting costs | Try the small model and a smaller edit of the previous text, measured on the same run |
| The model's hidden reasoning in the curator's calls | **Decided, 8 December 2026:** a reasoning level per model, set by the user (#415). Measured on a local model: 80% of the output tokens at its default; on the cloud models it is still to measure |
| Vectors and a chat over the library | **Decided, 8 December 2026:** together, and now, without waiting for the curator (#432): a screen *Ask*; conversations kept; a statement the model cannot cite is left out; a task *Answers* and a task *Embeddings*, each chosen like any other model, from a provider or on this computer; vectors in a SQLite extension; nothing asked before a cloud provider embeds the library, and no estimate before a library is indexed |
| Documents as sources | **Decided, 8 December 2026** (#433): a kind of source of their own, not a note with a file beside it; text files stay notes; Word first, then PDF read by a pure Rust library in a process of its own, with the system's reading of scanned pages from the start; the original kept in the library beside the database, as audio is; no estimate of the spending before a long document is read. Scanned pages (#462): the first 50 of a file, in the user's Windows languages, and a scan on a computer with no text recognition says so |
| Which SQLite extension holds the vectors | **Decided, 8 December 2026:** sqlite-vec. The build was tried (#443): it compiles with the SQLite Trama ships and a table of vectors survives a backup and a restore, on Windows and on Linux; macOS was not built, and is built on the maintainer's Mac before it is released. Registering it needs `unsafe`, which the workspace denies: one exception, in one file, with its reasons, accepted with the decision |
| The chat's smaller choices: what is embedded, a change of embedding model, the answers that cite a source deleted for good, conversations in the export, deleting a conversation, how the two searches are merged | The proposals N2, N4 and N6 to N10 in #432 |
| The index's numbers: a piece of about 600 characters, a 15-minute wait after a failed indexing, the 30 nearest pieces for a question with no distance beyond which one is left out (so a question always reaches the *Answers* model once the library is indexed) | As built (#470, #471). Proposal: keep them until a real embedding model has been run on a real library, then set them from what is seen |
| Which library reads PDF | **Decided, 8 December 2026** ([ADR 0012](docs/adr/0012-pdf-reader.md)): `pdf_oxide`, in a child process with a deadline and a memory limit, with checks of its own (protected, damaged, pages with no text); `lopdf` if real files show it is not good enough. The try was on generated files: real files of the maintainer's before it is released |
