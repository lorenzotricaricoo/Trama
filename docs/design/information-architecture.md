# Information architecture

What Trama shows and how the user moves through it. This document covers the
**MVP** only and says nothing about visual style, which is described in the
[visual direction](visual-direction.md). Phases refer to the [MVP phases](../vision.md#mvp).

## Objects

| Object | What it is | Created by | Phase |
|--------|------------|------------|-------|
| **Source** | A meeting (two-track transcript), a note or a document. Stored as it is, never modified | The user: records, writes, imports | 1 (documents: 3) |
| **Summary** | A short summary, a title and key points for each source, generated through the provider | Trama | 1 |
| **Project** | The main unit of knowledge, with its own page | The curator | 2 |
| **Person** | A page with role, projects, actions and where the person is mentioned | The curator | 2 |
| **Decision, action, requirement, open question** | The items inside pages, each citing its source; the less certain ones are folded (see *Less certain items*) | The curator (the user can close an action and edit items) | 2 |
| **Doubt** | A question from the curator, with options and evidence, answered with one click | The curator | 2 |
| **Change** | An entry in the history: what changed, why and from which source, or "by you". Can be undone | The curator and the user | 2 |
| **Note to the curator** | A correction or some context the user writes on a project, a person or an item; the curator takes it into account from then on | The user | 2 |
| **Conversation** | A chat with citations | The user | 3 |
| **Settings** | Providers, model per task, transcription, recording, data | The user | 1 |

Rules:

- **No mandatory area.** A source belongs to zero, one or more projects. A source
  without a project is not lost: it stays searchable, feeds person pages and is
  available to the chat and to agents. If a matching project appears later, the
  curator links it.
- **The curator manages actions; the user can step in.** The curator opens, updates and
  closes actions from what is said in sources. The user can close an action by hand for
  work that never comes up in a meeting ("closed by you"), undo any change of the
  curator, and write a **note to the curator** to correct it or add context. A later run
  never overrides what the user did, and every change, by the curator or by the user, is
  in the page's history. The **Actions** screen gathers the actions of every project in
  one list, the user's or everyone's, by due date (#377).
- **New projects are confirmed by the user.** The curator proposes them as doubts; the
  user accepts, accepts with another name, icon or colour, or rejects.
- **Topics** (pages for subjects that cross projects) and **terms** (a glossary) come
  after the MVP.
- **Sources recorded in phase 1 are processed again** by the curator when phase 2
  arrives, so nothing recorded early is wasted.

## Navigation

The main window has a sidebar. Items that belong to a later phase are shown only
once that phase ships.

| Item | Content | Phase |
|------|---------|-------|
| **Home** | Dashboard: what needs the user, latest meetings, pending doubts, active projects, recent curator changes, recent people. See *Screens* | 1 (tiles grow with each phase) |
| **Ask** | Questions about the meetings and notes, answered with their sources; second, after Home (#432) | 3 |
| **Sources** | All sources with filters (meetings, notes, documents, without project, trash) and search | 1 |
| **Projects** | Project pages | 2 |
| **Actions** | The actions across projects, the user's or everyone's, by due date; the item shows how many of the user's are overdue, in amber | 2 |
| **People** | Person pages | 2 |
| **Doubts** | The review queue, one question at a time; the item shows how many are waiting | 2 |
| **Settings** | At the bottom of the sidebar | 1 |

Always available:

- **Record meeting** button at the top of the sidebar.
- **Command bar** (⌘K): search and commands.
- **Menu bar item**: record a meeting, new note, what is being processed, latest meetings.
  A click on the icon opens a panel drawn by Trama next to it, with the look of the app:
  the record button (Stop with the running time while recording), new note, what is being
  processed with its progress, the latest meetings, then Open Trama, Settings and Quit. The
  panel follows what happens while it is open; it closes with a click outside it, Esc, a
  second click on the icon, or after an entry that opens something, and Tab and the arrow
  keys move through it. A right click on the icon (on the Mac a click with Control held
  too) opens the same entries as a menu of the system, and so does any click until the
  panel has drawn. On the Mac the panel opens under the menu bar, on the screen the icon
  is on; closed with Esc or a second click, it gives the keyboard back to the app that had
  it.
- **Global shortcut** to start and stop recording without opening the app (⌥⌘R, set in
  Settings › Recording; one that macOS or Trama already uses is refused).
- Closing the window keeps Trama in the **menu bar**, out of the Dock, with recording
  and processing going on, until the user quits. Trama can open at login straight into
  the menu bar (Settings › General).
- **On Windows** the menu bar is the icon in the notification area, and the panel opens
  above it. The menu of the right click keeps Quit always within reach (there is no ⌘Q;
  Alt+F4 closes the window to the notification area). The window has no menu bar of its
  own: every shortcut is handled by the page, so none is lost. It has no title bar of the
  system either: Minimize, Maximize and Close end the top bar of the sheet, which moves the
  window, as the traffic lights sit over the sidebar on macOS. The messages that name the
  Mac say what Windows has instead ([wording](../development/wording.md)); system audio
  needs no permission there.
- **History** on every project and person page: every change, by the curator with its
  source or "by you", with *Undo*.

## Screens

| Screen | Content | Phase |
|--------|---------|-------|
| **Home** | Answers "what needs me today?" first (#387). Under the date and the title, **Needs you** ("Ti aspetta"), one tile across, shown only when it has something (on a day with nothing, Home looks as before, with no "all clear"): the user's own confident open actions past their date, then those due from today to the end of their week, the earliest first, at most five, each the row of a project page in a compact form (its check closes it, with *Undo*; its due date in words, amber when overdue; its project's chip), with "and 3 more" ("e altre 3") and *My actions* opening *Actions* on *Mine*; then one line when the curator has a question waiting ("The curator has 2 questions · about Atlas kickoff"), which opens *Doubts* (the question itself stays in the doubts tile, asked once); then each work that failed in this session (a summary, a curator's read, a transcription) with what it worked on (it opens it), why, and its next step: *Try again*, or the section of Settings that fixes it, as in the top bar's pill. Every count of the header opens what it counts: the week's meetings open *Sources* on *Meetings*, the open actions open *Actions* on everyone's, the doubts open *Doubts*. Each of the latest meetings the curator read says quietly what came out of it ("2 decisions · 3 actions", the less certain ones beside them as "+1 less certain"; nothing for a meeting it found none in). Each of the curator's changes opens what it is about: an item on the page that lists it (its project's, or for an action without one, its owner's), highlighted as from the command bar; a project or a person on their page; else where the curator read it. Beside *Undo*, *Source* opens that quote (the meeting at the minute, the note at the passage) | 1 |
| **Sources** | Table: title, type, date, duration, projects, status (for example "transcribing 62%"). Each row has a context menu (open, move to trash), and ⌫ moves the focused row to the trash. The **Trash** filter lists the sources in the trash, when each was moved and when it goes for good, with *Restore* and *Delete for good*. See *Trash* below | 1 |
| **Meeting** | A "…" menu with *Move to trash*. Title (generated, editable), summary and key points with timestamps, transcript with the two tracks (me / others) and the notes taken while recording. Audio player only if audio is kept. From phase 2: linked projects and people, and what the curator extracted | 1 |
| **Note** | Markdown editor with automatic saving, and a "…" menu with *Move to trash* | 1 |
| **Recording window** | Small floating window: timer, levels of the two tracks, a field for notes pinned to the current minute, stop. A note taken can be edited in place (Enter saves, Escape cancels, an empty text is not saved; its minute stays) or deleted, with *Undo* until the stop. The window's *Stop* tries to save a note being edited first, for at most about 1.5 s, then stops anyway | 1 |
| **Menu bar** | See *Navigation* | 1 |
| **First launch** | Meeting language, microphone and system audio permissions, provider, transcription model download, menu bar and shortcut. See *First launch* below | 1 |
| **Settings** | Providers and models, transcription, recording, data and privacy, Claude (MCP), general | 1 |
| **Project page** | Overview with citations; actions, decisions, requirements and open questions, each with citations; people, sources, timeline; notes to the curator; history; "copy brief". The actions come first (#356): the open ones by due date, then those with no date, an overdue one ("Overdue · 3 Dec") and one due today ("Due today") marked; the closed ones folded under "12 closed", as the less certain ones are; filters *All · Mine · Overdue* and by owner. Each list folds from its title; which ones, and the filter, are kept per project while the app runs. Every item has a "…" menu that corrects it by hand (#386): *Edit text* turns the text into a field in place (↵ saves, Esc cancels, the focus goes back to the "…" button); *Move to project…* opens a searchable list of the projects that are not archived, with *No project* first; an action's menu also has *Owner…* (a searchable list of the people, *No one* first) and *Due date…* (a date field, with *No date*). The current choice is ticked; choosing saves at once. Each correction shows a notice with *Undo*, makes the item confirmed (no longer less certain; a move does not) and stays: a later reading of any source does not change it back | 2 |
| **Actions** | The open actions of every project (#377), *Mine · Everyone* (kept while the app runs), grouped *Overdue · Due this week · Later · No date*: the week is the user's, as Home counts its meetings, and within a group the earliest date comes first. Each row is the one of a project page, with its project's chip (it opens the project), its owner under *Everyone*, its due date ("Overdue · 3 Dec", "Due today") and its citations (they open the source at the minute or the passage); its "…" menu closes or opens it again, writes the curator a note about it (in a dialog, as there is no page to hold the composer), corrects its text, owner, due date and project as on a project page (#386), and opens its source. Closing from here shows the notice with *Undo*, as on a page. The less certain ones fold below the groups, then the closed ones under "12 closed", read when the fold opens. With nothing open in the user's name it says how the curator puts an action there ("when a meeting says you will do it"), and points to Settings › Profile while the user has not said who they are. Opened from the sidebar, from Home's count of open actions (on everyone's, the ones it counts), from Home's *Needs you* (on *Mine*) and from the command bar ("Actions", "My actions"). It has no shortcut of its own: no other screen has one | 2 |
| **Person page** | Overview with citations, role, projects, actions, where the person is mentioned; notes to the curator; history. Their actions are ordered, marked and folded as a project's, and corrected from their "…" menu as there (#386) | 2 |
| **Doubts** | One question at a time: the source, the evidence quoted with timestamps, the options with the curator's proposal, "skip for now". A new project can be accepted with another name, icon or colour. "It's someone else…" and "Another project…" open a searchable list inside the card (↑↓, ↵, Esc back to the card) to answer with a person or project the curator did not propose, or a new one; projects can be several, and for an assignment the proposed one starts ticked. A doubt that changed meanwhile is read again rather than tried again. Home leaves these two out: they are answered here | 2 |
| **Ask** | A question about the meetings and notes (#432), in a scope chosen beside the field: *Everything* or a project. The answer is short sentences, each followed by the numbered chips of a project page; a sentence the model wrote without a valid citation is left out, and a line says how many ("1 statement left out: not found in your sources"). Under it, *Sources*: per number, the title, kind, day, minute and what was said there; a chip or a row opens the meeting at the minute or the note at the passage, and Back returns to the answer. A follow-up stays in the conversation and its scope, with a progress line and *Cancel* while the model writes. It says so when nothing was found (no model is asked), when the sources do not say, when no sentence had a valid citation, and when the provider failed (with *Try again*). The conversations are kept: listed on the right (first question, day, scope or number of questions), opened again after a restart, deleted for good from their row after a confirmation; *New question* at the top right. Before the first question it asks for what is missing: a source, a provider, the model of the *Answers* task. The answers come from the full-text search | 3 |

### Reading, reading again, failing

Screens follow the knowledge as it changes: a page open when the curator finishes shows
what it found, with no navigation (see *Knowledge change events* in the data model).

- **While it reads again**, a screen keeps what it shows: no blank, no spinner in place
  of the list, and the scroll stays where it was. Moving to another project, person,
  filter or search shows nothing of the previous one.
- **What the user is writing stays**: the note being typed, a note to the curator being
  written on a project or person page (also across a failed read and *Try again*), the
  doubt card open (an answer being edited, or the card on screen when the queue is read
  again), a Settings form with changes not saved, a note being edited in the recording
  window (also when its change fails). A fold opened by the user stays open.
  One case does not: when a read again of a project or person page fails, the failure
  takes the page's place, and a name or detail being edited on it is lost, like the
  name typed in *Add another name* or the choice in *Merge into another…*: that dialog
  opens again empty after *Try again*.
- **A failed read says so, with *Try again*, never as empty.** Where it stands:
  - in place of the screen, when there is nothing else to show: project and person
    pages, a note, a meeting, the Projects, People and Actions lists and the doubts read
    for the first time, Home when nothing could be read;
  - in place of the tile or the list: Sources and its search, the trash, each tile of
    Home (latest meetings, recent notes, the doubt, the curator's changes, projects,
    people), what the curator extracted from a meeting or a note, the closed actions of
    the Actions screen;
  - as one line above what is still shown: the doubts, the People, Projects and Actions
    lists read again after a change (they may be out of date), the Profile form, the startup
    notices, the providers with the models per task (one read, one line), the budget
    and the audio still kept in Settings, a search of the command bar that failed (in
    part, or all of it);
  - as one line below the sources already shown, when *Show more* fails;
  - in the chrome: a row in the sidebar below the projects read before, and a pill in
    the top bar where the curator's progress goes.
- **No count where a read failed**: a failed search of Sources shows no counts on its
  filters. The sidebar shows no count of the doubts, nor of the overdue actions, before
  it is read, then keeps the last one when a read again fails.
- **A change made with *Undo*** says so in a notice, wherever it is made: the icon and
  colour of a project, from its page or the sidebar, like a rename.

### Cancelling a background job

The work that runs in the background can be stopped by the user
([proposal](job-cancellation-proposal.svg), #200): a transcription, a summary, the
curator reading a source, and a page being written.

- **Activity.** Home and Settings show a tile with what runs or waits, running first:
  the task and what it works on ("Transcribing · Design review"), the progress or
  *Queued*, and *Cancel* at the trailing edge. The tile is not shown while nothing runs;
  once the user stopped the last job there it stays, with "Nothing is running in the
  background.". After a cancel the focus goes to the row that takes its place, else the
  row above, else the tile's heading; never to a row that came after the press (the
  curator's reading queued by a cancelled summary), which a second Return would cancel.
- **On the source.** A meeting shows *Cancel* beside the transcription's progress, and
  beside "Summarizing"; the tile of what the curator extracted shows it beside "The
  curator is reading this…". A page being written is cancelled from the activity tile.
- **Cancelled.** In the same place, the source names the stopped task and offers *Try
  again*, which gets the focus when the cancel came from there: "Transcription
  cancelled" with "Recording audio saved." while the audio is kept, "Summary
  cancelled", "Curator reading cancelled.". A cancelled curator reading applied
  nothing; a cancelled transcription keeps the audio, and the meeting can then be moved
  to the trash. The cancelled transcription and curator reading stay after a restart
  (*Try again* on the meeting then transcribes it again from its audio); a cancelled
  summary or page write is shown only until the app quits, and a new job for the same
  work replaces it. A cancelled summary does not hold back the curator, which reads the
  meeting as when no summary can be written. A reading cancelled before it started is
  not queued again on its own; a note is read again once edited.
- **Writing a summary again** over the one shown puts "Summarizing" and *Cancel* above
  it; the summary shown stays.
- **A failed cancel** (the job had just finished) says so beside the button, which keeps
  the focus; the row or the progress stay until the core says otherwise. When the row
  goes all the same, the focus moves as after a cancel.
- **A failed read** of what the jobs work on is one line above the rows, with *Try
  again*; the rows stay, named by their task alone, and can still be cancelled.
- The list emptied by the user hides again once another job came and went, or the
  focus left it.

### A failure and its next action

Every failure the core names says what happened and offers what to do next (#353), from
one mapping of the error code (`jobs/failures.ts`), on the summary tile, the meeting's
status and the curator's tile of a source:

- **Try again** for any failure, and for a code the interface does not know, with a
  generic message.
- **Open Providers and models** when no model is chosen for the task, or the provider
  refused the key, the address, the model or its price.
- **Raise the budget** when the monthly budget stopped it (Providers and models, where
  the budget is).
- **Download the model** when the transcription model is missing or damaged
  (Transcription).

Each button opens Settings on its section, as a step of the history: Back returns to the
source. The technical code is a quiet line under the message, never in the sentence. A
summary or a curator reading that waits for a model or the budget says so with the same
button, beside *Cancel*.

The pill in the top bar is the one place for background work: a button that opens what
runs and waits (the activity list) and what failed in this session, each row opening its
meeting, note or page, each failed one with *Try again*. It stays, with a warning mark,
while something failed in this session; while the curator waits for a model ("Curator
paused: no model chosen") or the budget, it opens Providers and models instead. Its text
is a live region.

## Main flows

| # | Flow | Phase | Steps |
|---|------|-------|-------|
| F1 | **First launch** | 1 | Welcome and accent → meeting language → microphone and system audio permissions → provider setup → transcription model download → menu bar, shortcut and opening at login → ready. Every step can be postponed |
| F2 | **Record a meeting** | 1 | "Record" from the sidebar, the menu bar or the global shortcut → recording window (timer, levels, notes) → stop → local transcription (progress in the menu bar) → automatic summary and title → audio handled according to the retention setting → "Meeting ready" notification → meeting page |
| F3 | **Write a note** | 1 | ⌘N → editor → automatic saving |
| F4 | **Review a meeting** | 1 | Home or Sources → meeting → summary and transcript |
| F5 | **Clear the doubts** | 2 | Counter next to "Doubts" or a notification → one question at a time, with evidence → choice → next one |
| F6 | **Read a project** | 2 | Projects → page → click on a citation → the source opens at the right minute |
| F7 | **Undo a curator change** | 2 | History of the page or Home → "Undo" → the page updates |
| F8 | **Correct the curator** | 2 | Project, person or item → close an action by hand, or write a note to the curator → logged in the history; later runs take it into account |
| F9 | **Ask a question** | 3 | Ask → answer with citations → click → the source → Back to the answer |
| F10 | **Import a document** | 3 | Drag the file onto the window or the Dock icon → processing → the document appears in Sources |
| F11 | **Connect Claude** | 3 | Settings › Claude (MCP) → *Let agents read this library* → the line that adds `trama-mcp` to Claude Code, to copy (no automatic install yet; not on Windows) |
| F12 | **Move a source to the trash** | 2 | Meeting or note page ("…" menu), Sources (context menu or ⌫) or ⌘K on the page → the source leaves the lists and a notice offers *Undo* (= restore) → Sources › Trash → *Restore*, or *Delete for good* after a confirmation |
| F13 | **Start over** | 2 | Settings › Data and privacy › Library → *Clear what the curator knows…* or *Delete the library…* → confirmation with what goes and what stays → Home, with a notice; after *Clear*, the top bar shows the sources being read again |

## First launch

The onboarding (flow F1) fills the window: the steps sit on the glass frame like the
sidebar, the current step on the sheet. Every step has *Not now*, and *Skip setup* leaves at
any time.

- **Who sees it.** Only a new install: at the first start, when `settings.json` does not
  exist and the library has no database, the app stores `"onboarding": "welcome"` in
  `settings.json`. An install made before the onboarding has no such key and never sees
  it, so an existing library is not greeted as new.
- **Resuming.** Each step reached is stored, and the next start resumes there until the
  onboarding is finished or skipped (`"done"`). ⌘K › *Set up Trama* opens it again.
- **Permissions.** Nothing is asked until the user clicks: *Allow microphone* shows the
  macOS prompt, *Allow system audio* runs the inaudible probe, which makes macOS ask the
  first time. A refusal links to the right pane of System Settings.
- **What is left for later** is explained where it matters: the last step lists it with a
  way back, Home shows a reminder (until it is set up or hidden), and starting a recording
  without the transcription model says that the meeting will be transcribed once the
  model is downloaded.

## Audio retention

The transcript is the source; audio is optional. A setting decides how long the
audio of a meeting is kept after a successful transcription:

| Option | Effect |
|--------|--------|
| **Never** (default) | Deleted as soon as the transcription succeeds |
| **7 days** / **30 days** | Deleted after that period |
| **Always** | Kept |

While the audio exists, the meeting page has a player. Without audio a meeting
cannot be transcribed again with a better engine, and a transcription error cannot be
checked by listening; the curator is not affected, since it works on transcripts.

## Trash

A meeting or a note moved to the trash leaves the lists, the search and the pages; it is
not deleted yet.

- **Where.** The "…" menu of its page, the context menu of its row in Sources, ⌫ on the
  focused row, and ⌘K › *Move this meeting (note) to the trash* on its page. Each shows a
  notice with *Undo*, which restores it; from a page, *Undo* also opens it again.
- **What the curator does.** What only that source backed is hidden from projects and
  people, and its links to projects are removed; it comes back on restore. These are changes
  by the curator, shown in the page's history with their reason ("source in the trash", and
  the source's name while it still exists).
- **Not while busy.** A meeting that is recording or being transcribed can't be moved to
  the trash: the menu item is disabled with the reason, and the core refuses it. Stopping
  the recording, or waiting for or cancelling the transcription, makes it possible.
- **Sources › Trash.** The sources in the trash, most recently moved first, with when each
  was moved and when it goes for good. *Restore* brings one back; *Delete for good* deletes
  it now, with its audio, after a confirmation that says it can't be undone.
- **After 30 days** a source in the trash is deleted for good, with its audio. The app
  checks when it is first idle after starting, then once a day while it runs (time
  asleep counts).

## Starting over

Two actions in Settings › Data and privacy › Library (flow F13) start over without
reinstalling. They are not offered from ⌘K.

| Action | Goes | Stays |
|--------|------|-------|
| **Clear what the curator knows…** | Projects, people (not the user), items, doubts, history, notes to the curator, pages | The sources with their audio and summaries, those in the trash too; the user's profile; every setting |
| **Delete the library…** | The whole library folder, moved to the Trash (the Recycle Bin on Windows); an empty library takes its place | The user's profile (name, role, other names), the library's settings (meeting language, audio retention, currency, budget), the providers with their keys (in the Keychain, or the Credential Manager on Windows) and models, the model per task, the month's spend, the app settings and the transcription model |

- **Asking first.** Each opens a confirmation with the counts of what goes (sources,
  projects, people, doubts) and what stays. *Cancel* has the focus, so Return does not
  delete. The confirmation of *Clear* says how many sources the curator will read again
  (not those in the trash), since each takes several calls to the provider.
- **Not while busy.** While a meeting is recorded or transcribed (or waits to be) both
  buttons are disabled with the reason, and the core refuses them too.
- **Reading again.** After *Clear*, every source goes back to the curator, oldest first,
  as the earlier sources do when the curator is first set up: the top bar shows *Reading
  earlier sources: X of Y* on every screen, it waits for the next month when the budget is
  reached, and it waits for a model when the extraction has none. A source added after
  the clear is read once, by its own job, not by the re-read; and unlike the first
  backlog, no pass reads sources again once it is over (#117), so every source is read,
  and paid for, once.
- **The Trash.** *Delete* moves the folder to the macOS Trash, where it can be put back
  from the Finder until the Trash is emptied (on Windows, to the Recycle Bin, where it
  can be restored from the Recycle Bin itself, and the messages say "Recycle Bin" there; a
  drive without one refuses the move, and nothing is deleted). The library stays locked through the move (on Windows, until right
  before it: see the [data model](../architecture/data-model.md#the-library)).
  It is not moved when the folder holds other files (the user is asked to move them out
  first; what the Finder adds and the `._` files macOS writes on exFAT or FAT disks don't
  count), or when the library path is a link (only the link would go). If the move fails
  nothing changes. If no new library can be made after it, what Trama made in its place
  (only its own files) is removed and the old library is put back and opened again. If
  something else took the folder's place meanwhile, it is left alone; then, or if putting
  it back fails, the app says that the old library is in the Trash.
- **Afterwards** the window starts again on Home with a notice saying what was done. The
  curator and the maintenance pass are stopped first, a job of the old library that was
  running is cancelled, and the first launch is not shown again.

## Less certain items

The curator records every item it finds, with its confidence, and asks nothing about
items ([ADR 0010](../adr/0010-curator-asks-only-about-people-and-projects.md)). The
interface reads that confidence through one rule, never as a number: an item is
**confident** when the user wrote it or edited it, or when the curator was at or above the
threshold of its model ([data model](../architecture/data-model.md#confident-items)). The
others are **less certain** (#213).

- **Lists** (decisions, requirements, actions and open questions of a project; the actions
  of a person): the confident items show as before. Under them, one quiet row folds the
  others: "12 more, less certain" (it: "Altri 12, meno certi"), with a chevron, in the
  secondary colour, with no badge and no percentage. Open, it reads "Less certain · 12"
  and the items are ordinary rows with the same controls, their text in the secondary
  colour and their state chip muted. A list with only less certain items starts open
  under "Less certain · 6" (the same heading folds it), and shows no "nothing here"
  message (#336).
- **Folded by default**, each list on its own, except a list with no confident item,
  which starts open; it then stays open while the user works through it, even when an
  edit makes one of its items confident, until they fold it. The choice is not kept. Opening an item from search or a link opens
  the fold that holds it.
- **Counts** read only confident items: the header of a project's and a person's list,
  the timeline, and on Home the open actions and a project's news. The less certain items
  in force are counted beside the confident count in these places, and only there (#336),
  quieter than it and absent when there are none:
  - a project card: "+41" right after the number of decisions and of open actions, with
    the full words ("+41 less certain") as its name and tooltip;
  - the tiles of a project page (decisions, requirements, open questions, and actions:
    open and closed together, as the fold row of the list counts them), "+4 less certain"
    beside the tile's count;
  - the header of a person (open actions only) and the tile of their actions (open and
    closed together), and Home's header (open actions).
  In Italian it agrees with the noun: "+14 meno certe" (decisioni, azioni, domande), "+1
  meno certa", "+14 meno certi" (requisiti), "+1 meno certo". The timeline, a project's
  news on Home and the rows of the People list show no such count (the list shows no
  counts at all).
  Home's changes row follows the same rule as a list: with no confident change it starts open.
- **Home**: the curator's changes about less certain items fold under the confident ones
  in the same way, each with *Undo* (in Italian the row agrees with "modifiche": "Altre
  12, meno certe"). Home reads back until it has its six confident changes, however many
  less certain ones a long meeting recorded after them; it counts every change about a
  less certain item made since the oldest of the six, lists the latest 100, and says so
  under them when there are more.
- **Search**: a less certain item is found like any other, with "less certain" after its
  kind and project.
- **Pages**: the overview states as fact only confident items; a less certain one may
  appear only as something that was mentioned, with its citation. The brief copied from a
  project lists them apart, as "Less certain (mentioned, not confirmed)", each with its kind
  and, for an action, whether it is done (`[ ]` or `[x]`).
- **Becoming confident**: editing an item, or closing an action by hand, makes it
  confident; moving it to another project or writing a note about it does not. So an
  uncertain action closed by hand leaves the fold the next time the list is read. Deleting
  a source for good does not change whether the items it found are confident.

## Wireframes

Low-fidelity wireframes of every screen above were drawn and validated by the
maintainer. Three Home variants were compared (feed of changes, dashboard, daily
brief); the **dashboard** was chosen. The wireframes are deliberately plain: the MVP
interface can stay simple, and the visual identity is designed separately in the
[visual direction](visual-direction.md).
