# Data model

How Trama stores what the user records and writes. This document covers **phases 1
and 2** of the [MVP](../vision.md#mvp): the sources, and the
[knowledge](#phase-2-knowledge) the curator builds on them. The index and the chat of
phase 3 are added later. It follows principles
[A2](../principles.md#a2--one-owner-of-the-data) and
[A3](../principles.md#a3--the-data-model-is-designed-up-front),
[ADR 0004](../adr/0004-layered-knowledge-model.md) and [ADR 0007](../adr/0007-tech-stack.md).

## The library

All of a user's data lives in one folder, the **library**:

```
Library/
├── trama.db          SQLite database (with trama.db-wal and trama.db-shm while open)
├── trama.lock        held by the process that owns the library
└── audio/
    └── <meeting id>/ the audio tracks and timing files of one meeting
```

- **Default location**: `~/Library/Application Support/io.github.lorenzotricaricoo.trama/Library`.
  It is outside `~/Documents` on purpose: folders synced by iCloud can corrupt an open
  SQLite database. Time Machine backs it up.
- **Moving the library** (with the [settings](https://github.com/lorenzotricaricoo/Trama/issues/36)):
  the location is stored in a small configuration file next to the default location,
  never inside the database, so the app can find the library before opening it (see
  [App configuration](#app-configuration)). A new location applies at the next start;
  the open library is never moved or copied behind the user's back.
- **One owner** ([A2](../principles.md#a2--one-owner-of-the-data)): opening a library takes
  an exclusive lock on `trama.lock`. A second process (a second copy of the app, a
  CLI opening the file directly) is refused; the MCP server and the CLI go through the
  owner's API.
- **The lock while the library moves** (*Delete the library*, see
  [`storage::start_over`](../../crates/core/src/storage/start_over.rs)): the database is
  closed first, then the folder moves to the system trash in one step, and a new library
  is made in its place. On macOS (the Trash) the lock is held through the move, so no
  other process can open the library at any point; elsewhere off Windows there is no
  system trash, and the library is never deleted. Windows refuses to move a
  folder that holds an open file, and `trama.lock` is one: there the lock is released
  right before the move to the Recycle Bin. The move is all or nothing and Windows
  refuses it while another process has a file of the library open, so another Trama
  that opens the library in that moment keeps it, whole and in place, and the move
  fails (the library that asked is closed, and says to restart); one that comes after
  the move finds no library and makes its own, which *Delete the library* then leaves
  alone, as on macOS. A crash at any point leaves the old library either in its folder
  or whole in the trash, never half moved; the next start opens what is in the folder,
  or makes a new library. The Recycle Bin never deletes for good: a drive without one,
  or a folder too large for it, is a refused move, and the library stays where it was.
- **Backups** ([#345](https://github.com/lorenzotricaricoo/Trama/issues/345),
  `crates/core/src/storage/backup.rs`): verified copies of the database in `Backups`, in
  the app data folder next to `Library`, `Models` and `settings.json`, never inside the
  library folder (deleting the library moves that folder to the Trash). `Backups` holds
  one folder per library, named after the [library's identifier](#the-librarys-identifier)
  (#379):

  ```
  Backups/
  ├── <library id>/   the copies of one library: listed, counted and pruned on their own
  │   └── library-before-restore-<time>/   a damaged database a restore replaced (#404)
  ├── <library id>/   another library's, untouched by the first one's
  └── legacy/         copies from before #379 whose library can't be known; never pruned
  ```

  A copy is taken:
  - before a migration, when a library at an older schema is opened: if it can't be
    written, no migration runs and opening fails (`MigrationBackupFailed`), so the
    database stays at its old version. A new library, or one already up to date, takes
    none;
  - at most once a day while the app runs, decided from the newest daily copy's name, so
    it holds across restarts: the job runner checks when it is idle, at most every 15
    minutes. Never while a meeting records;
  - when asked for (*Back up now* in Settings › Data and privacy › Backups);
  - before a backup is restored over the open library (`before_restore`, see Restoring
    below).

  Each copy is written with `VACUUM INTO` to a temporary name, opened again read-only and
  checked (`integrity_check`, the foreign keys, the schema version), then synced and
  renamed to its final name; a copy that fails the check is deleted. A crash leaves at
  most a temporary file, which the next backup removes. The daily and asked-for copies
  read the database through a read-only connection of their own: in WAL mode it sees one
  snapshot, the committed transactions still in the log included, and the app goes on
  writing meanwhile (the library is locked only to prepare the copy). The copy is one file
  in rollback-journal mode: it opens without a `-wal`.

  The name sorts by time and carries the schema version and the reason:
  `trama-backup-20261207T153012.345Z-schema13-daily.db` (UTC; `daily`,
  `before_migration`, `manual` or `before_restore`). After each copy, the old ones of the
  same library are pruned: the newest 7 daily or asked-for copies, the newest 3 taken
  before a migration and the newest 3 taken before a restore are kept, each group counted
  on its own, the copy just written always, and files in the folder that are not Trama
  backups are never touched. A restore prunes nothing. The daily decision, the list in Settings › Data and privacy
  › Backups and the backup named when a library is damaged also read that library's
  folder only.

  **The copy before a migration of a library from before #379**, which has no identifier
  yet: the library is given its identifier first (one row in its `setting` table, which
  every schema has and older builds ignore), then the copy is taken, so it lands in the
  folder of its own library and carries the identifier itself, at its old schema; the
  migrations that follow keep the identifier.

  **Copies written flat in `Backups` before #379** are moved when a library opens
  (`adopt_flat_backups`, logged with counts only): each copy whose name is a backup's is
  opened read-only, and one that holds an identifier goes to that library's folder (this
  one's or another's). One that holds none (every copy from before #379) goes to the
  folder of the library being opened only when it is the only library the app has used:
  the default one, with no other location chosen in Settings and no `TRAMA_LIBRARY`.
  Otherwise it goes to `legacy/`, which nothing lists, counts or prunes. Nothing is ever
  deleted, and nothing but Trama's own backups moves: other files, and a copy cut short
  (`.partial`), stay where they are, and a copy whose name is already taken where it
  would go stays too. Each move is a rename inside `Backups`, so the step is safe to
  repeat at every start.

  A backup holds the database only: **not** the audio files, the copies of documents'
  files (`documents/`), the provider keys (in the
  system's credential store) nor the app configuration (`settings.json`). A copy renamed
  `trama.db` in an empty folder opens as a library. Copying the library folder by hand is
  safe with the app closed.

  **Restoring** ([#404](https://github.com/lorenzotricaricoo/Trama/issues/404),
  `crates/core/src/storage/restore.rs`) puts one of the library's backups in place of its
  database, from Settings › Data and privacy › Backups (*Restore…* on each copy) or, for a
  damaged library Trama did not open, from the notice at start (the newest copy). The
  audio files are never touched. Before anything is touched the copy is checked, and
  refused with nothing changed when it is not one of this library's backups by name, fails
  `integrity_check` or its foreign keys, holds another library's identifier, or has a
  schema newer than this Trama's; an older one is restored and upgraded when the library
  opens it, after its own backup before the migration. A copy from before #379, which
  holds no identifier, is given the library's. It is refused too while a meeting records,
  a job runs (it would write into the library it started on) or a backup is being
  written; a job only queued runs on the restored library's queue.

  Nothing of the user's is deleted. The order, for an open library: (1) the library as it
  is is kept as a `before_restore` backup, written and checked as any other; (2) the
  backup is copied to `trama.db.restoring` beside the database, checked again and synced;
  (3) the database is closed as *Delete the library* closes it, the lock still held and
  any backup reading it waited for; (4) any `-wal`, `-shm` or `-journal` SQLite left
  beside it (normally none after a clean close) is copied into
  `library-before-restore-<time>/`; (5) those are removed and the copy takes the
  database's place with one rename; (6) the library is opened again on it, with the
  repairs of a start (a job left running in the backup is queued again). A stop before
  (5) leaves the old database in place, exactly as it was, and at most the copy beside it,
  which the next restore replaces and which *Delete the library* counts as Trama's own; a
  stop after (5) leaves the restored database whole. If the restored database does not
  open, the copy kept at (1) goes back the same way and is opened (`RestoreFailed`).

  For a damaged library the database can't be copied with `VACUUM INTO`. Under the
  library's lock the backup is copied beside it as in (2); its files (`trama.db`, `-wal`,
  `-shm`) are copied as they are, checked to be whole, into
  `library-before-restore-<time>/` in the library's folder of backups (the one of the
  identifier read from the damaged file; without one nothing is restored); then (5), and
  the app opens the library as at start. A stop before (5) leaves every damaged file where
  and as it was. That folder is not a backup: nothing lists, counts or prunes it.
- **Paths** to audio files are stored relative to the library, so the folder can be
  moved or restored elsewhere, and with `/` between their parts on every platform (#379):
  `audio/<meeting id>/me.wav`, also on Windows. They are read with either separator
  (`storage::library_path`), and migration 0015 rewrote the `\` a Windows build stored
  before. That covers `track.audio_path`, `track.timing_path` and the list in
  `trash.pending_audio`; no other path is stored in the library. A path that is not
  relative (absolute, a drive, `..`) is refused when written and never touched when read.
  No part of a stored path holds a `\` of its own (refused when written), so a Windows
  path and a macOS path of the same file are the same text.
- **Paths outside the library**, stored in the [app configuration](#app-configuration),
  not in the library: `libraryDir`, the absolute location of the library on this
  computer. Nothing else stored holds an absolute path.

### The library's identifier

A UUID (`setting` key `library.id`, `Library::library_id`), made once: when a library
is created, or the first time a build with #379 opens it (before the backup that precedes
its migration, see Backups above). It never changes for the life of the library: a copy
of the database restored by hand keeps it. *Delete the library* makes **another**
library: the new one gets an identifier of its own (it is not among the carried settings),
so its backups go to a folder of their own, and the old library keeps its identifier and
its backups. A library therefore never shares the backups folder of another one, and a
backup's folder says which library it came from.

### The last opener

When the app opens a library for work, it records in it which computer did
(`library.last_opener`, `Library::last_opener`), as JSON:

| Field | Meaning |
|-------|---------|
| `computer_id` | The computer's identifier, from the app configuration (`computerId`): a UUID made once on that computer, never its name |
| `opened_at` | When (UTC milliseconds) |
| `app_version` | The version of Trama |
| `platform` | `macos`, `windows` or `linux` |

Only the app records it, with the library open for work (`OpenOptions::opener`); the
check at open, a backup and the tools that open a library without an opener record
nothing. The library made by *Delete the library* records the computer that made it.
When the last opener was another computer, the log says so in one line, with the two
identifiers only. Nothing in the interface shows it yet: it is the groundwork for handing
a library over from one computer to another.

## Knowledge change events

When the knowledge changes, the desktop shell sends every window one `knowledge` event
(#197). Its payload is `{ revision, kinds }`: `revision` only grows while the app runs,
and `kinds` lists the read models that changed (`sources`, `items`, `people`,
`projects`, `pages`, `doubts`, `trash`).

**One place emits it.** The core watches the library's database connection
(`Library::observe_knowledge`): SQLite's update hook notes which tables a write touched,
and its write-ahead-log hook publishes them once the transaction commits. The shell
registers the only observer when it opens the library (`jobs::observe_knowledge`), and
no command or job sends the event itself. So the same event follows, with nothing more
to write:

- every change the user makes (an edit, an undo, an answer to a doubt, the trash);
- a curator run, the maintenance pass and the page writer, each commit as it lands;
- the daily purge of the trash;
- starting over (#153). *Clear what the curator knows* says it changed every kind, with
  its commit; *Delete the library* says it after the database is replaced, whatever came
  of it, and the observer goes on with the new connection.

The event is conservative: it may name a kind in which nothing changed, never miss one.
A rolled-back `Library::transaction` sends nothing, and a nested one that is rolled back
drops only what it wrote. Other failed writes (a rusqlite savepoint rolled back as the
outermost transaction) may send an extra event, or add their kinds to the next one: an
extra read, never stale data. A write that SQLite's update hook would not see (a `DELETE` without a `WHERE` on a
table no foreign key or trigger involves) says what it changed with
`Library::knowledge_changed`.

The observer runs inside the commit, with the library locked, so it must never block nor
lock. The shell's only queues `(revision, kinds)`; a thread of its own sends the events,
in order (`emit` may wait for the main thread, which may be waiting for the library).

**No screen has its own reload rule.** A screen reads through
`useCoreQuery(fn, deps, { kinds })`, which listens for the event itself: it reads again
when `deps` change, when one of `kinds` changes (all of them when omitted), and on
`retry`. Its first read waits until the listener is in place, so no commit falls between
them. The query is `loading`, `ready` or `failed`. While a change of the knowledge is read
again it keeps the data it had; when `deps` change it has none until the new read is in,
so a screen never shows another key's data. A failed read shows as failed, never as an
empty list or as the old data, and nothing of the old data shows while it is tried
again. One read is in flight at a time, with one queued after it: the changes that come
meanwhile are read once, when it returns, so a burst of events costs at most two reads,
and the later one is shown; a change of `deps` reads at once and drops the old reads.
`useKnowledgeRevision(kinds?)` is for what must react to a change without reading.

Every read of the knowledge goes through them (#198); each says which kinds it shows:

| Read | `kinds` |
|------|---------|
| Project and person pages (`useKnowledgePage`) | `projects`, `items`, `people`, `sources`, `pages` |
| People list | `people` |
| Projects (sidebar and list) | `projects`, `items`, `trash` |
| History drawer | `projects`, `people`, `items`, `sources` |
| Versions of an overview | `pages` (one version, once) |
| Home: latest meetings and notes | `sources` |
| Home: counts, curator's changes, projects, people | `sources`, `items`, `people`, `projects` |
| Doubts (queue, Home tile) | `doubts`, `people`, `projects`, `sources`, `items` |
| Doubts counter in the sidebar | `doubts` |
| Sources list and search | `sources`; the counts also `trash` |
| Trash list | `trash` |
| Meeting page | `sources` |
| Curator's extraction from a source (meeting, note) | `items`, `projects`, `people` (1) |
| Command bar search | `sources`, `projects`, `people`, `items` |
| Curator's backlog progress (top bar) | `sources`, and a `curate` job starting or ending |
| Settings › Profile | `people` |
| Settings › Data: audio held | `sources` |

(1) Also when the curator's job on the meeting starts or ends, and when the note is saved
after the curator read it.

What no knowledge change touches reads once, and again on *Try again* (`READ_ONCE`): the
note's text (the editor owns it), the notes in the recording window, the settings, the
providers, the budget, the login item, the startup notices, the transcription model
(whose progress comes from its own event), and the first launch. Two hooks stay stores
of their own events, read once when they start listening: the jobs (`job` events over
`active_jobs`) and the recording (`recording-state` over `recording_status`); they show
no knowledge.

A read again never takes the place of what the user is writing: the note's text and
title, the note to the curator being written on a project or person page (it is kept
above the page, so a failed read and *Try again* find it there), the open doubt card (an
answer being edited keeps its card), a Settings form that has changes not saved
(Profile), a summary draft on the meeting page, and a note being edited in the recording
window (the notes read when it opens go under those added, changed or deleted there
meanwhile). A fold open on a page stays open
across reads (#215). A list read again that fails keeps what it showed, with a line that
says so: the people, the projects, the doubts, and the pages of Sources already shown
when *Show more* fails. A project or person page read again that fails is replaced by
the failure: a name or detail being edited on it is lost, and so is what was typed or
chosen in its *Add another name* or *Merge into another…* dialog, which opens again
empty after *Try again* (the note to the curator is not lost).

**The daily purge** of the trash runs from the job runner's idle sweep, not from a
thread of its own: at the first moment the runner has nothing to do, then once a day of
library time, which goes on while the Mac sleeps (TA-18). The rows go under the library
lock; the audio folders are deleted after it is released. A purge that fails is logged
and tried again 30 seconds later, then once an hour until it works.

## Principles of the model

- **Sources are immutable.** What the user recorded or wrote is kept as it was. A change
  creates a new **version**; old versions are never rewritten. Everything Trama derives
  later (summaries, index, entities, wiki pages) points to a specific version, so a
  citation keeps pointing at the text it was made from.
- **Derived data can be rebuilt.** The search index is maintained by the database
  itself and can be rebuilt from the sources; summaries can be generated again.
- **Identifiers** are [UUIDv7](https://www.rfc-editor.org/rfc/rfc9562#name-uuid-version-7),
  stored as text. They are unique without coordination (export, import, a future sync)
  and sort by creation time. Transcript segments, which are numerous and never change,
  use an integer key that is stable once written.
- **Timestamps** are UTC milliseconds since the Unix epoch (`INTEGER`). Times *inside* a
  meeting (a segment, a note pinned to a minute) are milliseconds from the start of the
  recording. Formatting is the interface's job ([A5](../principles.md#a5--foundations-from-day-one)).
- **Text** is stored as the user or the engine produced it. Search ignores case and
  accents.
- **Deleting** moves a source to the **trash** for 30 days; after that it is removed
  for good, with its audio.

## Entities

```mermaid
erDiagram
    SOURCE ||--|{ SOURCE_VERSION : "has versions"
    SOURCE ||--o| MEETING : "is a"
    SOURCE ||--o{ JOB : "is worked on by"
    MEETING ||--|{ TRACK : "records"
    MEETING ||--o{ RECORDING_NOTE : "has"
    SOURCE_VERSION ||--o{ TRANSCRIPT_SEGMENT : "contains"
    SOURCE_VERSION ||--o{ SUMMARY : "is summarized by"
    PROVIDER ||--o{ PROVIDER_MODEL : "offers"
    PROVIDER_MODEL ||--o{ TASK_MODEL : "is chosen for"
    PROVIDER_MODEL ||..o{ MODEL_USAGE : "is billed in"
```

### Source

A meeting, a note or a document.

| Field | Meaning |
|-------|---------|
| `id` | UUIDv7 |
| `kind` | `meeting`, `note` or `document` (since migration 0017, #433) |
| `title` | Shown everywhere; empty until a summary or the user gives one |
| `title_origin` | `auto` (from the summary) or `user`. A user title is never overwritten |
| `language` | Language of a meeting (BCP 47, for example `it`), from the `meeting.language` setting when the meeting is created; it also decides the language of the summary. Empty for notes |
| `occurred_at` | When the meeting started, or when the note was created; for a note imported from a file, when the file was last modified |
| `created_at`, `updated_at` | Bookkeeping |
| `deleted_at` | Set while the source is in the trash |

### Source version

One state of a source's content. The **current version** is the one with the highest
number.

| Field | Meaning |
|-------|---------|
| `id` | UUIDv7; what derived data points to |
| `source_id`, `number` | Versions are numbered 1, 2, … per source |
| `origin` | `transcription` (a meeting transcribed by an engine), `editor` (a note) or `file` (the text read from a document's file) |
| `engine` | The transcription engine and model, for example `parakeet-ultra-fp32`. Empty for a document |
| `body` | The text of a note (Markdown) or of a document. Empty for transcriptions, whose text is in segments |
| `created_at`, `edited_at` | When the version was started and last changed |
| `sealed_at` | Once set, the version and its segments can no longer change |

**Meetings** get a sealed version for each transcription: the first one after the
recording, another one if the user transcribes it again with a better engine while
the audio still exists.

**Notes** are saved automatically while the user types. Saving every keystroke as a
version would bury the history, so a note has at most one **open** version, updated in
place, which is **sealed** when either:

- the user starts typing again after a pause of **10 minutes** or more (the new text
  starts a new version), or
- the curator (phase 2) reads the note, so what it cites can no longer change.

The database refuses changes to a sealed version.

**Imported notes** come from Markdown and plain text files (`.md`, `.markdown`, `.txt`,
`.text`, dropped on the window or chosen with ⌘O): the title is the file name without the
extension, the text is the file as it is (without its byte order mark), and the first
version is sealed at once, so the imported text stays in the history once the note is
edited. A file is skipped, with the reason shown to the user, when it is of another
format, not text (UTF-8, or UTF-16 with its byte order mark; no other encoding is
guessed), larger than 2 MB, or matches a note with the same title and current text (the
same file imported again).

**Documents** (#433) are files someone else wrote, a Word document or a PDF, read into
text. A document has one version, of origin `file`, sealed when it is written: its body
is the text read from the file, blocks separated by a blank line, so evidence points into
it by characters as into a note. It is not edited.

### Document

The file a document was read from (migration 0017).

| Field | Meaning |
|-------|---------|
| `source_id` | The document |
| `format` | `docx` or `pdf` |
| `file_name` | The file's name, as it was |
| `file_bytes` | Its size |
| `sha256` | The hash of its bytes: the same file loaded again is found by it, whatever its name |
| `page_count` | For a PDF; empty otherwise |
| `original_path` | Trama's copy of the file, relative to the library and with `/` (`documents/<source id>/original.<format>`: named after its format, so the path is valid on every system; the user's name is in `file_name`), kept beside the database like audio and not in its backup; empty when there is none |
| `imported_at` | When it was loaded |

**Document page**: `version_id`, `page`, `char_start`: where each page of a PDF starts in
the version's text, so a citation can say the page. Written at import with the text, one
row per page of the file; a page read with OCR starts where its recognised text does, and
a page with no text (a scan OCR did not read) starts at the blank line
before the next page's text, so no passage is ever placed on it. A citation's page is the
last page that starts at or before its `char_start`; it is computed when read, never
stored with the evidence.

A PDF is read from Trama's copy of it, not from the user's file: the copy is written from
the bytes that were hashed, then a child process of Trama reads it (ADR 0012), so the
text, the hash and the kept file are the same bytes.

### Meeting

The recording side of a meeting source.

| Field | Meaning |
|-------|---------|
| `source_id` | The source it belongs to |
| `status` | `recording`, `processing` (transcription and summary), `ready` or `failed` |
| `duration_ms` | Length of the recording |
| `audio_deleted_at` | When the audio was removed by the retention rule; empty while it exists |
| `audio_on_hold` | Audio recorded before audio retention existed: the setting leaves it alone until the user confirms that it applies to it too ([trash and audio](#trash-and-audio)) |
| `error_code` | Why the meeting failed, as a code the interface translates; for example `recording_interrupted` when the app stopped during a recording, `recording_interrupted_no_audio` when it stopped before a second of audio was saved, or `model_missing` when it could not be transcribed ([transcription](transcription.md#the-background-job)). On a meeting `processing` or `ready` it can only be `recording_interrupted`: the recording was cut short and what it captured is transcribed (#380). Changing the status keeps that mark and clears any other code |

### Track

One audio track of a meeting: the user's microphone and the other participants
(system audio), recorded separately ([spike #11](https://github.com/lorenzotricaricoo/Trama/issues/11)).

| Field | Meaning |
|-------|---------|
| `id` | UUIDv7 |
| `meeting_id` | The meeting |
| `role` | `me` or `others`; one track per role |
| `audio_path` | Relative to the library, for example `audio/<meeting id>/me.wav` |
| `timing_path` | Optional file that aligns the two tracks ([timing sidecar](audio-capture.md#timing-sidecar)) |
| `device` | Name of the input device, for diagnostics |

### Transcript segment

A stretch of speech in a transcription version.

| Field | Meaning |
|-------|---------|
| `id` | Integer, stable once written |
| `version_id` | The transcription version |
| `seq` | Order within the version |
| `role` | `me` or `others`: who spoke, from the track it came from |
| `start_ms`, `end_ms` | Position in the recording |
| `text` | The words |

### Recording note

A note the user types while recording, pinned to a minute of the meeting. These notes
are the user's annotations rather than part of the recording, so they stay **editable**
after the meeting; they are not versioned. While recording, the recording window changes
the text of a note of that meeting (never its `at_ms`) or deletes it; the note deleted
last is kept in memory and can be put back with the same row (#201) until the recording
stops, and is forgotten when a change finds another meeting recording. Each change locks
the library first and then reads which meeting is recording, in the same order as
*Start over*: a change and a stop never hold the two locks the other way round, and a
change either lands before the stop finishes the meeting or fails with nothing written.
The window's own *Stop* tries to save a note being edited first, waiting for it at most
about 1.5 s (a second press doesn't wait); a save that fails or takes longer is lost, and
one that comes back after the stop is ignored. The global shortcut stops at once. Another recording in the same window starts with
none of the previous one's notes, edit or *Undo*. The curator reads the notes as they are
when it runs, after the transcription.

| Field | Meaning |
|-------|---------|
| `id` | UUIDv7 |
| `meeting_id` | The meeting |
| `at_ms` | Position in the recording |
| `text` | The note |
| `created_at`, `updated_at` | Bookkeeping |

### Summary

The title, summary and key points generated for a version. Generating again (another
model, a better prompt) adds a summary; the newest one is shown.

| Field | Meaning |
|-------|---------|
| `id` | UUIDv7 |
| `version_id` | The version that was summarized |
| `title`, `body`, `key_points` | Generated content. Key points are a JSON array of objects `{"text": …, "at_ms": …}`, where `at_ms` is the start of the segment where the point is discussed, or `null` when unknown. Plain strings (the first shape of the column) are still read, as points without a time |
| `language` | Language it was written in (the meeting language) |
| `model`, `prompt_version` | The model id as the provider names it, and the version of the prompts and schemas (for example `summary-v1`), to compare and regenerate |
| `created_at` | When it was generated |

How summaries are written (long transcripts, prompt versions, errors) is described in
[AI providers](providers.md#meeting-summaries).

### Settings

A key/value table for preferences that belong to the library, read and written as one
typed set (`LibrarySettings`). A value that can't be read gives its default, so a damaged
row never stops the app. Secrets are never stored here: provider keys live in the macOS
Keychain and the database keeps only a reference.

| Key | Value | Default |
|-----|-------|---------|
| `meeting.language` | Language of new meetings and of their summaries (BCP 47, for example `it`) | `en` |
| `audio.retention` | How long audio is kept after a successful transcription: `never`, `7_days`, `30_days` or `always` ([audio retention](#trash-and-audio)) | `never` |
| `usage.currency` | Currency of model prices and of the budget (ISO 4217), for display only: nothing is converted | `USD` |
| `budget.monthly_micros` | Monthly budget for language models, in millionths of the currency unit; absent for no budget. A value that can't be read counts as no budget, unless `budget.enforce` is on: then it reads as a budget of zero and every model call is refused (`budget_exceeded`, the detail says the stored budget is damaged) until the user sets a budget again. Saving the other settings leaves the damaged value as it is | absent |
| `budget.warn_percent` | Share of the budget (1–100) from which the interface warns | `80` |
| `budget.enforce` | `true` to refuse model calls once the month's spend reaches the budget | `false` |
| `curator.backlog_ready` | `true` once the user has answered or skipped the phase 2 welcome (#91), or has chosen a model for `extraction` in Settings (#117). From then on the sources the library had before the curator may be queued for it (#87); they still wait while `extraction` has no model. Not part of `LibrarySettings` | absent |
| `curator.since` | When a build with the curator first opened the library (UTC milliseconds), written once when the library is opened. The live sources created before are the curator's backlog ([phase 2](#jobs-tasks-and-settings-of-phase-2)): every source of a library upgraded from 0.1.0, none of a new one. Not part of `LibrarySettings` | set on open |
| `library.id` | The [library's identifier](#the-librarys-identifier), a UUID made once (#379). Not part of `LibrarySettings`, and not carried to a library made by *Delete the library* | set on open |
| `library.last_opener` | The [computer that opened the library for work last](#the-last-opener), as JSON. Not part of `LibrarySettings` | absent until the app opens it |
| `trash.pending_audio` | The audio of purged meetings not deleted from disk yet: a JSON list of paths relative to the library, with `/` ([trash and audio](#trash-and-audio)). Not part of `LibrarySettings` | absent |
| `curator.backlog_reread` | Written once, when the backlog is over and the curator starts reading again the sources it read before the backlog was over (#117): an id taken at that moment (UUIDv7, so it sorts after the curations and jobs created before it). After *Clear what the curator knows* (#153) it holds the nil id, so that pass has nothing to read; a later upgrade that wants a real pass again must delete or replace the key. Not part of `LibrarySettings` | absent |

Preferences of the app on one Mac (interface language, theme, microphone, global
shortcut, library location) are not library settings: they live in the
[app configuration](#app-configuration).

| Key | Meaning |
|-----|---------|
| `meeting.language` | Language of new meetings and of their summaries (BCP 47, for example `it`): one language, never detected. `en` until the user chooses one in [Settings](https://github.com/lorenzotricaricoo/Trama/issues/36). A meeting keeps the language it was recorded in (`source.language`); the setting is used only for meetings without one |

### Job

Background work on a source: transcription, summary, removal of audio. Jobs are stored,
so they survive a restart, and run one at a time.

| Field | Meaning |
|-------|---------|
| `id` | UUIDv7 |
| `kind` | `transcribe`, `summarize` or `delete_audio`; phase 2 adds `curate`, `write_page` and `maintain` ([phase 2](#jobs-tasks-and-settings-of-phase-2)), and `embed` ([vectors](#vectors)) |
| `target_id` | The source the job works on; for `write_page` a page, and empty for `maintain` and `embed` |
| `state` | `queued`, `running`, `done`, `failed` or `cancelled`. At most one queued or running job of each kind per source |
| `attempts`, `max_attempts` | Attempts started so far, and the limit (5) |
| `run_after` | A queued job doesn't start before this time |
| `error_code`, `error_detail` | The last error: a code the interface translates, and technical detail for diagnostics |
| `created_at`, `updated_at`, `finished_at` | Bookkeeping |

- A **retryable** error (a busy resource, a network error) puts the job back in the
  queue after 30 seconds, doubling at each attempt up to one hour; after the last
  attempt, or on a permanent error, the job is `failed` and the interface shows why
  ([A4](../principles.md#a4--llm-calls-are-robust-from-day-one)). The user can retry it.
- The user can **cancel** a queued or running `transcribe`, `summarize`, `curate` or
  `write_page` job from the interface. The job is `cancelled` at once; a running one
  stops at its next check and stores nothing of what it did: a curation applies nothing
  (it ends `failed`), a page keeps no new version, a summary is not stored. A cancelled
  transcription keeps the audio and marks the meeting `failed` with
  `transcription_cancelled`. A cancelled job does not count as running (quitting does
  not ask for it), and its start or progress events that arrive after the cancel are
  ignored until it is queued again; progress is not sent once it is cancelled.
  A cancelled summary, running or queued, queues the curator's reading of the meeting,
  as a summary that failed for good does. A note whose reading was cancelled is not
  picked by the idle-note sweep until it is edited again (its version stays open).
- **Retrying** a failed or cancelled job queues it again with no attempts and clears
  its `error_code` and `error_detail`: a code left from before (waiting for a source in
  the trash, paused by the budget) would hide it or show it as paused. A job retried on
  a source in the trash gets `source_in_trash` instead, cleared by the restore.
- **Closing the window** does not stop anything: Trama stays in the menu bar and jobs
  go on until the user quits. While a meeting is recorded or processed the Mac does not
  go to sleep, and quitting asks for confirmation.
- **Quitting the app** stops the running job and leaves it in the queue, without
  counting the attempt; it resumes at the next start in the same place.
- **After a crash**, opening the library puts running jobs back in the queue (or marks
  them `failed` with `interrupted` if that was their last attempt), marks meetings
  that were recording as failed with `recording_interrupted`, and marks the
  [curations](#curation) still `running` as `failed`: they wrote nothing.
- **A recording cut short** (#380) is picked up right after, before the runner starts
  (`capture::pick_up_interrupted_recordings`, called by the shell): the headers of its
  tracks are repaired from the length of the files, since they count only up to the
  recorder's last checkpoint. When its registered tracks hold at least a second of audio
  (the longest one), the meeting becomes `processing` with that duration and its
  transcription is queued in the same transaction, as a stop would; it keeps
  `recording_interrupted` as the mark that it was cut short, through the transcription,
  and its page says so. With no track or less than a second it stays `failed`, with
  `recording_interrupted_no_audio`. A meeting whose audio cannot be repaired or read
  stays as the opening left it, and the page offers to transcribe it again.
- **An outcome that cannot be stored** (the database busy, the disk briefly unavailable)
  is tried again three times over about three seconds, with the library unlocked
  meanwhile (#380). Each write changes only a job still `running`, so a cancel made
  meanwhile stays. If it still fails, the job stays `running` and the next start puts it
  back in the queue, as after a crash: its work may then be done again.
- **Failures after a restart** (#380): the interface reads, with the queued and running
  jobs, the failures still worth trying again: for each kind and target the latest job
  when it `failed` (no later job of that kind on that target, done or not), failed in the
  last seven days, on no source in the trash, the 20 newest. So a page and the top bar's
  pill say why and offer *Try again* as before the restart. The source's read model
  (`SourceKnowledge`) also carries `curatorErrorCode` (the code of the curator's last
  job, when its reading failed) and `summaryErrorCode` (the code of the latest summary
  job, when it failed); codes only, never a model's text.
- Jobs on a source in the trash wait until it is restored, and are removed with it.
- Progress (for example "transcribing 62%") is not stored: the core sends it to the
  interface as an event, together with every state change.
- Some jobs fall due with time instead of being asked for, like `delete_audio`: the
  runner asks each job kind which sources are due when it starts, every 15 minutes, and
  right after the retention setting changes, and queues a job for each. A deletion that
  failed or was cancelled is not queued again on its own; the user can retry it.
- Some work only fills the time the queue is idle, like the curator's backlog: whenever
  no job is due, the runner asks each job kind for one more target and queues it. Jobs
  queued meanwhile go first.

### Provider

An OpenAI-compatible endpoint for language models
([ADR 0003](../adr/0003-hybrid-ai-providers.md)). Several can be configured at once.

| Field | Meaning |
|-------|---------|
| `id` | UUIDv7 |
| `name` | Chosen by the user |
| `base_url` | Base URL of the API without a trailing slash, for example `https://api.example.com/v1`. Plain `http://` is accepted only for local servers (loopback, private or link-local addresses, `localhost`, `.local` names), so keys and text never travel in clear |
| `key_ref` | Name of the Keychain item that holds the API key; `NULL` for a provider that needs no key (a local server) |
| `catalog_fetched_at` | Last successful read of the model catalogue |
| `created_at`, `updated_at` | Bookkeeping |

**The API key is never in the database** (nor in logs or error details). It is a generic
password in the user's macOS Keychain with service `trama-provider-<provider id>` and
account `api-key`; `key_ref` holds the service name. Removing a provider removes its
Keychain item.

### Provider model

A model offered by a provider, read from its catalogue (`GET /models`) or added by hand.

| Field | Meaning |
|-------|---------|
| `provider_id`, `model_id` | The provider, and the model id as the provider names it |
| `listed` | Listed at the last catalogue read. A model that disappears is kept, with its overrides, so a task that uses it fails with a clear error |
| `context_tokens`, `max_output_tokens` | Limits read from the catalogue, when the provider exposes them |
| `context_tokens_override`, `max_output_tokens_override` | Limits set by the user; they win over the catalogue |
| `input_price_micros`, `output_price_micros` | Prices set by the user, per million prompt and reply tokens, in millionths of the currency unit (3 dollars per million tokens is `3000000`); empty when unknown. Reading the catalogue again never touches them |
| `reasoning_effort` | How much the user asks the model to reason (#415): one short word in the provider's own vocabulary, sent with every request to the model; `NULL` sends nothing and the model decides ([AI providers](providers.md)) |
| `updated_at` | Bookkeeping |

Limits are never hard-coded ([A4](../principles.md#a4--llm-calls-are-robust-from-day-one)):
the core reads them from the catalogue under the field names providers use
(`context_length`, `context_window`, `max_context_length`, `max_output_tokens`,
`max_completion_tokens`, …). When the provider doesn't expose them, the user sets them;
a model whose context size is unknown is refused for tasks (`limits_unknown`). Reading
the catalogue again updates the catalogue limits and never touches the overrides.

### Task model

The model chosen for each task.

| Field | Meaning |
|-------|---------|
| `task` | The task: `summary` in phase 1, `extraction` and `page_writing` in phase 2, `answers` in phase 3. New tasks need no migration, because the core checks the names |
| `provider_id`, `model_id` | The model; removing it (or its provider) leaves the task without a model |
| `updated_at` | Bookkeeping |

A task without a model fails with `no_model_for_task`, which the interface translates.
The user's choice goes through `Library::choose_task_model`: choosing the model of
`extraction` also sets `curator.backlog_ready` when it is not set (#117), in the same
transaction.

### Model usage

One row per reply a provider sent, with the tokens it reported, so the user can follow
what language models cost against a monthly budget.

| Field | Meaning |
|-------|---------|
| `id` | Integer |
| `at` | When the reply arrived |
| `provider_id`, `model_id` | The model that answered. Not foreign keys: usage stays when the provider or the model is removed, so the month's spend stays right |
| `task` | The task the call was made for, if any |
| `input_tokens`, `output_tokens` | Tokens reported by the provider (`usage.prompt_tokens` and `usage.completion_tokens`, or `input_tokens` and `output_tokens`) |
| `cost_micros` | Cost from the model's prices at the time of the call, in millionths of the currency unit; empty when a price was unknown |

- Every reply is recorded, retried and refused ones included, since they are billed too.
  A reply without a `usage` object is not recorded.
- The **month** runs from midnight UTC on the first day. The spend is the sum of
  `cost_micros` since then; calls of unpriced models are counted apart, so the interface
  can say the real spend is higher.
- Changing a price does not change the cost of calls already recorded.

## App configuration

What belongs to one computer rather than to the library lives in `settings.json`, next to the
default library location (`~/Library/Application Support/io.github.lorenzotricaricoo.trama/`),
because some of it is needed before the library is opened. The file is JSON, written
atomically; a value that can't be read gives its default, and keys written by a newer
version are kept. A file that can't be read at all is renamed `settings.json.corrupt`
before anything is saved, and Trama starts with the defaults and tells the user
(`settings_reset`); if it can't even be renamed, changes are not saved, so it is never
overwritten (`settings_unreadable`).

| Key | Value | Default |
|-----|-------|---------|
| `libraryDir` | Absolute path of the library, stored with links and `..` resolved; it must be empty, new or an existing library, writable, and not inside iCloud Drive or another synced folder (checked on the resolved path) | the default location |
| `interfaceLanguage` | `en` or `it` | follows macOS |
| `theme` | `system`, `light` or `dark` | `system` |
| `accent` | One of the accents of the [visual direction](../design/visual-direction.md#accent) | `lime` |
| `microphone` | Input device id | the system default |
| `globalShortcut` | Shortcut to start and stop recording, as modifiers (`Control`, `Alt`, `Shift`, `Super`) and a `KeyboardEvent.code`, for example `Alt+Super+KeyR` | `Alt+Super+KeyR` (⌥⌘R) on macOS, `Control+Alt+KeyR` (Ctrl+Alt+R) elsewhere |
| `onboarding` | Where the [first launch](../design/information-architecture.md#first-launch) stands: the step to resume at, or `done`. Written as `welcome` only for a new install (no `settings.json` and no library database) | absent: done |
| `computerId` | This computer's identifier (#379): a UUID made at the first start and saved at once, never a name. A library records it as its [last opener](#the-last-opener). While the file can't be saved (`settings_unreadable`) a new one is made at each start | made at start |

`TRAMA_LIBRARY` and `TRAMA_LOCALE` still override the library location and the language
in development. Debug builds also read `TRAMA_FAKE_PERMISSIONS=<microphone>,<system audio>`
(for example `not_determined,unknown`), so the onboarding can be tried without touching
the real macOS permissions.

### When a library does not open

A library that can't be opened at start never stops Trama, and Trama never opens another
one in silence ([#368](https://github.com/lorenzotricaricoo/Trama/issues/368)). The core
tells the reasons apart (`StorageError::open_failure`, from the kind of error and SQLite's
result code, never from a message), and each has a startup notice that says what happened
and what to do:

| Reason | Notice | What Trama does | What the user is told to do |
|--------|--------|-----------------|-----------------------------|
| The folder or its disk is not there, or can't be read or written | `library_unavailable` | Opens the default library instead; the notice names both libraries, so the user knows where new meetings go | Connect the disk or check the permissions, then restart |
| A newer Trama wrote it (`NewerSchema`, with both versions) | `library_newer` | Opens no library | Update Trama |
| Another Trama has it open (`Locked`) | `library_locked` | Opens no library | Close the other Trama, then restart |
| The backup before a migration could not be written (`MigrationBackupFailed`) | `library_backup_failed` | Opens no library; the database stays at its old version | Free some space or check the backups folder, then restart |
| The database failed its quick check (`Damaged`) | `library_damaged` | Opens no library, and writes nothing to it | Restore the newest backup, named with its folder, from the notice itself (see Restoring in [Backups](#the-library)) |
| Anything else, or the default library is not there either | `library_failed` | Opens no library | Check the disk, then restart |

Only a library that is not there is swapped for the default: the user can't do anything
about it from Trama, and the default library is where the user's meetings went before a
location was chosen. For every other reason the user must act on *that* library, and
working in another one meanwhile would scatter meetings across two libraries (their
backups no longer mix since #379: each library has a folder of its own). With no library open nothing can be
recorded (every command answers `storage`), so recording can't start anywhere the user
has not seen. When the default library is the one chosen, or is the fallback and does not
open either, its own reason is shown the same way.

The notices stay above the screens until the user closes them, unlike the short notices
at the bottom of the window, and Settings shows them again at the top, even when no
library is open. The chosen location stays saved and is tried again at the next start.
With `TRAMA_LIBRARY` there is no fallback, so development never touches the real library.

**The quick check at open**: before anything writes to the database (the switch to WAL,
the backup before a migration, the migrations, the repairs of a start), SQLite's
`PRAGMA quick_check` runs on it through a read-only connection of its own, which can't
change the file nor fold the write-ahead log into it when it closes. A database that fails
it, or is not a database at all, is `Damaged`: nothing is migrated nor written, the lock is
released, and the error names the newest backup **of that library**: the one in the folder
of the identifier read from the damaged database, through a read-only connection (every
backup there passed its own `integrity_check` when it was written). When the identifier
can't be read (the damage reached it, or the library is from before #379), no backup is
named, never another library's: the notice points to the backups folder. `quick_check` checks every page,
table and index but not that each index matches its table, which the full
`integrity_check` adds; on a library of 120 MB, mostly text and its search index, both took
about half a second, and a library of ordinary size takes milliseconds.

**How the database is written** (#398): in WAL mode with `synchronous=FULL`, so a commit
is on the disk when it returns and a power cut or a crash of the system loses nothing that
was saved (`NORMAL`, until then, kept the database whole but could lose the last commits).
A commit costs a sync: about 1.4 ms against 0.015 ms on the solid-state drive it was
measured on, which Trama's short bursts of writes do not notice. On macOS, where an
ordinary sync stops at the drive's own cache, `checkpoint_fullfsync` asks for the real one
when the log is folded into the database; `fullfsync` at every commit is not set.
`secure_delete` overwrites what is deleted with zeros instead of leaving it in the file's
free pages (not the words of the search index, which SQLite keeps until it merges that
part of the index), `journal_size_limit` cuts the write-ahead log back to 32 MB after a
burst, and the file's header carries `application_id` `0x5452414D` (`TRAM`), written once.

## Search

A full-text index (SQLite FTS5) covers transcript segments, note bodies and recording
notes. It is kept up to date by the database itself, through triggers, so nothing can
forget to update it.

- The tokenizer ignores case and accents (`unicode61 remove_diacritics 2`): `perche`
  finds `perché`.
- Each word typed is matched as a prefix, so results appear while typing.
- Only the **current version** of each source is searched, and sources in the trash are
  left out.
- Each result points to the source and to the exact segment, note or recording note,
  with a highlighted excerpt.

Summaries have their own index (`summary_search`, migration `0014`, #369): the title, the
text and each key point of the **newest summary of each version**, one row per part, a
key point with its time. A summary generated again or edited replaces the one indexed for
its version (an insert trigger), and its rows go with it when the source is removed for
good (a delete trigger); the migration indexes the summaries a library already holds. The
search reads the summary of the current version only, leaves out a source in the trash,
and skips the summary's title while it is the source's title (the title search already
finds it). A hit in a summary is a hit of its source (`summary`), and a key point with a
time opens the meeting there.

| Table | Rows | Kept by |
|-------|------|---------|
| `segment_search` | transcript segments (external content) | triggers on `transcript_segment` |
| `text_search` | note bodies, recording notes | triggers on `source_version`, `recording_note` |
| `summary_search` (0014) | title, text and key points of the newest summary of each version | triggers on `summary`; backfilled by the migration |
| `knowledge_search` (0007) | project and person names and aliases, item text | triggers on the knowledge tables |

The search box (the command bar and Sources) and the local API's `search` first need
every word typed. When that finds nothing and more than one word was typed, they search
again with any of the words of three letters or more, and rank the results by how many of
the words one place has (a title, a line, a note, a part of a summary, an item), then by
relevance (`bm25`, rarer words first); the answer says it (`matched: some`) and the
interface shows one line about it. A single word, a name or a prefix is searched as typed.
No stop words, no stemming: see the [search evaluation](../development/search-eval.md).

From phase 2 a second index (`knowledge_search`, migration `0007`) covers the
[knowledge](#phase-2-knowledge): project and person names, their other names (aliases)
and the text of items. It works the same way (triggers, case and accents ignored, word
prefixes) and feeds the command bar:

- Removed records are left out, and a merged one is read as the record it was merged
  into, so a person's old name still finds them.
- A project or a person found by its name shows the name; found by another name, it
  shows that name too ("also called …").
- An item opens highlighted on its project's page; an action without a project on its
  owner's page; an item no page lists (a replaced decision, an answered question) at its
  quote in the source.

Sources can also be listed by project: those of one project (merges followed) or those
of none, where an assignment to a removed project counts as none.

Search by meaning (vectors with sqlite-vec) arrives with the chat in phase 3
([ADR 0009](../adr/0009-curator-pipeline.md#scope-of-phase-2)) and records the embedding model of each vector ([ADR 0003](../adr/0003-hybrid-ai-providers.md)).

## Trash and audio

- **Trash**: a deleted source disappears from lists and search and can be restored for
  30 days. After that it is removed with its versions, segments, summaries, notes and
  tracks; the core returns the audio files to delete. A source in the trash does not
  open as a live one. `Library::live_source` answers "`meeting <id>` not found" or
  "`note <id>` not found" for it, as for an id it does not know ("`source <id>` not
  found"); the shell's commands that read or change a source by its id (meeting, note,
  title, summary, transcribing again, recording notes, links to projects) check with
  it first. Some keep their own form: `get_source_knowledge` and the links answer
  `source_not_found`, saving a note is checked by the storage layer itself, and the
  recording-note writes take the meeting being recorded, which can't be in the trash.
  `Library::trash` refuses a meeting that records or is transcribed (`SourceBusy`).
- **Audio retention** ([information architecture](../design/information-architecture.md#audio-retention)):
  the audio of a meeting is removed according to the setting (`audio.retention`), and
  `audio_deleted_at` records it. The transcript is the source, so removing audio loses nothing the curator
  needs.
  - Audio is removed only after a **successful transcription** (the meeting is `ready`
    with a sealed transcription version), once the chosen period has passed since that
    transcription: right away for "never", after 7 or 30 days, never for "always".
  - The removal is a `delete_audio` job, queued by the runner when it falls due. The job
    checks the rule again before removing anything, and every removal is logged.
  - When the user changes the setting, it also applies to existing meetings, counted
    from their transcription. If the change would remove audio the user already has
    (now, or later where it would otherwise have been kept), the interface first asks
    for a confirmation that says how many recordings are affected and that it cannot be
    undone.
  - Audio recorded before audio retention existed (`audio_on_hold`, set by migration 5)
    is kept until the user confirms, in Settings › Data, that the setting applies to it
    too, or changes the setting (which asks the same confirmation). Updating the app
    never removes audio on its own.

## Export

What the library holds can be taken out as files that stay readable without Trama
([#388](https://github.com/lorenzotricaricoo/Trama/issues/388); `trama_core::export`).
The core reads and writes them; the app only asks where they go, in the system's own save
or folder panel.

**One page as Markdown** (*Save as Markdown…* on the meeting, note, project and person
pages): the file says what the page says, read through the same views
(`source_knowledge`, `project_page`, `person_page`).

- A **meeting**: its title, date, length, projects and people; the summary of its current
  version with the key points and their times; what the curator took from it (decisions,
  requirements, actions, open questions, each with its state and its quotes from this
  meeting, the less certain ones apart); then the transcript, each line with its time and
  who spoke ("Me", "Others", as the app labels them), and the notes typed while recording.
- A **note**: its text as the user wrote it, and what the curator took from it.
- A **project page**: the overview with numbered citations, the items in force by list
  (the less certain ones apart, as on the page), the people, and the numbered sources the
  citations point to. A **person page**: their overview, their actions, where they are
  mentioned, the sources.

The headings are in the interface language (`locales/<locale>/export.ftl`), dates are
`YYYY-MM-DD` in the computer's time zone, lines end with `\n`, and the same library gives
the same file. Text written by a model (titles, summaries, items, quotes) is written so
that a link, an image or HTML in it stays text. File names are ASCII in lowercase, a
meeting's or note's prefixed by its day (`2027-01-15-atlas-kickoff.md`); a name Windows
reserves (`con`, `lpt1`, …) or one already given in the folder gets a short suffix from
the record's id.

**The whole library** (*Export the library…* in Settings › Data and privacy) is a folder,
`Trama export <date>`, never written into when it exists (the new one is
`Trama export <date> (2)`), and refused inside the library folder:

| Path | What it holds |
| --- | --- |
| `meetings/*.md`, `notes/*.md` | One file per source not in the trash, as above, linking to the project and person files. |
| `projects/*.md`, `people/*.md` | One file per project (archived ones included) and per person not removed nor merged. |
| `data/sources.json` | Each source: id, kind, title, times, status and length, its projects and people, its file, the summary with its key points, the transcript (speaker, start, end, text) or the note's text. |
| `data/items.json` | Each item not removed nor merged: its fields, whether it is confident, and its evidence (source id, role, quote, the time in a meeting or the characters in a note). |
| `data/projects.json`, `data/people.json` | Each project and person in the bundle, with their overview's statements and the sources they cite. |
| `data/changes.json` | The history: each change (undos and redos included) with its fields before and after, unless a source in the trash caused it or what it changed is not in the bundle. |
| `manifest.json` | `formatVersion` (now `1`), when, the app and schema versions, the language of the Markdown, the counts, and every other file with its size and SHA-256. |

It leaves out the **audio**, the **provider keys** and the **settings**, the sources in
the **trash** with what comes only from them (their quotes, the changes they caused), and
removed or merged records, as the pages do. `formatVersion` changes when a field is
renamed or removed, not when one is added.

The export is written into a hidden folder beside the destination and renamed once the
manifest is written: one that fails or is cancelled removes it and leaves nothing. It
does not hold the library for the whole export: it reads it in steps, each under the
library's lock for one record (a meeting, a project, a person) or one page of 500
changes, so recording and the jobs go on between them. The files are therefore not one
snapshot of the library: what changes while an export runs may be in some files and not
in others.

## Schema changes

The schema is created and changed by **migrations**: numbered SQL scripts embedded in
the core and applied in order, each in a transaction, when the library is opened. The
database records the last one applied (`PRAGMA user_version`).

- A library written by a newer version of Trama is refused rather than damaged.
- Tests run every migration on a fresh database and upgrade an older one.
- Foreign keys are enforced; a migration that breaks them fails.

Most migrations add tables or columns. Those that also rewrite data already stored:

| Migration | What it rewrites |
|-----------|------------------|
| `0005_audio_retention` | Puts the audio recorded before audio retention on hold (`audio_on_hold`) |
| `0012_retired_doubts` | Marks the open and skipped doubts of retired kinds `obsolete` |
| `0015_portable_paths` | Paths inside the library with `/` (#379): `track.audio_path`, `track.timing_path` and each path of `trash.pending_audio`, where they hold `\` and are relative (not starting with `/` or `\`, no drive). After it, a Trama older than 0015 refuses the library (`library_newer`) |
| `0017_documents` | Rebuilds `source` and `source_version` to add the kind `document` and the origin `file` (#433), copying every row and writing their indexes and triggers again; the search index is not touched. The rename runs with `legacy_alter_table` on, since the triggers of other tables name the two tables and the modern rename would refuse them while the old table is gone |

## Phase 2: knowledge

Phase 2 adds the layers above the sources ([ADR 0004](../adr/0004-layered-knowledge-model.md))
without changing the tables above. They are written by the curator
([ADR 0009](../adr/0009-curator-pipeline.md)) and by the user.

- The **index** (text chunks with embeddings) arrives in phase 3, together with the chat.
- **Terms** and **topic pages** come after phase 2.

```mermaid
erDiagram
    SOURCE ||--o{ ASSIGNMENT : "belongs to projects through"
    PROJECT ||--o{ ASSIGNMENT : "has"
    PROJECT ||--o{ ITEM : "has"
    PERSON ||--o{ ITEM : "owns actions"
    SOURCE_VERSION ||--o{ CURATION : "is processed by"
    CURATION ||--o{ CHANGE : "proposes"
    CURATION ||--o{ DOUBT : "asks"
    CURATION ||--o{ CURATION_REPLY : "keeps for a retry"
    ITEM ||--|{ EVIDENCE : "is backed by"
    PERSON ||--o{ EVIDENCE : "is mentioned in"
    EVIDENCE }o--|| SOURCE_VERSION : "quotes"
    CURATOR_NOTE }o--o| PROJECT : "is about"
    PAGE ||--|{ PAGE_VERSION : "has versions"
    PAGE_VERSION ||--o{ PAGE_CITATION : "cites"
```

### How the tables work together

- **Rows hold the current state; changes hold the history.** A project, a person or an
  item is a row that the interface reads directly. Every write to those rows, by the
  curator or by the user, goes through a [change](#change), which records the values
  before and after. Undoing a change writes the values before back, and is itself a change.
- **Nothing is deleted while a change points to it.** Removing a record or merging two
  sets `removed_at` or `merged_into_id`, so an undo can bring it back. Every table a
  change can write (project, person, item, assignment, curator note) has `removed_at`:
  undoing a creation sets it.
- **Merges are followed when reading.** The items of a project merged into another one
  are read as the other project's, and so are the actions of a merged person. The merge
  itself only sets `merged_into_id`, so undoing it is one field.
- **Purging a source** from the trash removes what quotes it (its evidence,
  assignments, curations and their doubts). Items left without evidence are removed by
  the curator; projects, people and changes stay. A change of a purged run keeps its
  values and its `source_id`, and loses only its `curation_id`
  ([sources that change](#sources-that-change)).
- **Items belong to sources, and through them to projects.** An item has the project of
  the source it was found in. When a source has more than one project, the extraction
  says which one, and when it can't tell, the item has no project. An item can also come
  before the project: accepted from a doubt while the new project was still a doubt, or
  found before the source was linked. When the source ends up with exactly one project
  (it is assigned, its new project is accepted, or two of its projects are merged), its
  items without a project go there, each with a change that depends on that assignment
  (or merge), so undoing it takes them out again. An item the user took out of a project
  by hand stays out.
- **Everything the curator says points to a version** ([source version](#source-version)),
  so a source transcribed again is processed again and the two runs can be compared.
- **The user's edits follow the core's rules** (`trama_core::knowledge::edits`, #229):
  renaming and restyling a project, renaming a person and adding a name of theirs,
  merging two projects or two people, closing an action by hand or opening it again,
  the notes for the curator, linking a source to a project or taking it out, and the
  user's profile. Each is a change by the user, returned so the interface can offer
  *Undo*; a refusal is an `EditError` whose text is the code the interface translates
  (`project_not_found`, `empty_name`, …). A merge and the aliases it gives the target
  are one transaction, and so is taking a source out of a project and of those merged
  into it. The desktop shell only turns the command arguments into these calls;
  `knowledge::live_project` and `knowledge::live_person` follow a chain of merges for
  every client.
- **What the knowledge screens show is read by the core** (`trama_core::knowledge::views`,
  #230): the Projects and People lists (`lists`), the page of a project or a person with
  its cited overview and past versions (`pages`), the history drawer (`history`), the
  knowledge tiles of Home (`home`), what the curator made of a source (`source`), what
  the command bar finds (`search`), the Trash filter and the counts of the Sources
  filters (`trash`). Each view is a serialisable struct whose fields are the JSON the
  frontend reads; the desktop shell returns it as it is, and a refusal is a `ViewError`
  whose text is the code the interface translates (`project_not_found`,
  `source_not_found`, …). A view reads its records in bulk (every project and person
  once, then the items, quotes, sources and changes it needs by id lists) and builds the
  payload in memory: the statements it runs do not grow with the library
  (`knowledge::views::tests` counts them on a library of 13 meetings and again on 74,
  the subject project, person and meeting of each view growing with it). A page whose
  overview can't be read is the code `storage`. `crates/core/tests/views.rs` pins every
  payload on a fixture with merged, removed, archived, trashed, confident and less
  certain records. The doubt cards are a view too (`doubts`, pinned by
  `tests/views_doubts/`); answering a doubt or taking the answer back
  (`knowledge::doubts::{answer, unanswer}`) returns the ids of every doubt it touched,
  the one answered and those answered with it; each card names the waiting doubts an
  answer to it settles too (`together`), so the screen sets them aside while the answer
  is on its way and none of them can be answered meanwhile. The screens' small rules are fields of
  the payloads, never recomputed by the frontend: a project page's `lists` (ids of the
  decisions, requirements, actions and questions in force, split into `sure` and
  `unsure`) and `counts`; a history row's `tag` and `shownFields`; a source's
  `trashBlocked` (`recording`, `transcribing` or null); a meeting's `canRetranscribe`; a
  note's `name`; a stale action's `quietDays` (`tests/views_rules.rs`).
- **Names are sorted by one collation**, `trama_name` (`storage::compare_names`): by
  their Unicode lowercase, where SQLite's `NOCASE` folded only ASCII. SQL (`ORDER BY … COLLATE
  trama_name`) and Rust sort the same way: the Projects and People lists, the people of
  a page, the sidebar, other names, the projects of a source. Equal names are left to
  the next key, usually the id.

### Project

| Field | Meaning |
|-------|---------|
| `id` | UUIDv7 |
| `name` | Shown everywhere |
| `description` | One line on what the project is about. The curator writes it, the user can edit it, and it is sent to the model with the name and aliases for the assignment |
| `icon`, `color` | A Phosphor icon name and one of the six project colours ([visual direction](../design/visual-direction.md#reserved-colours)), stored as `pc1` … `pc6` like the tokens |
| `merged_into_id` | Set when the project was merged into another one |
| `archived_at` | Set when the user archives the project: it leaves the sidebar, and the curator no longer assigns sources to it |
| `removed_at` | Set when the project was removed, or its creation undone |
| `created_at`, `updated_at` | Bookkeeping |

A project exists only once the user confirms it: before that, it is a
[doubt](#doubt) of kind `new_project`.

**Project alias**: `project_id`, `alias`. Other names of the project as they are said in
meetings (an abbreviation, a client's name, a code name). The curator adds them, and so
can the user. Aliases ignore case. A change writes them as a whole list, `aliases`, like
a field of the project.

### Person

| Field | Meaning |
|-------|---------|
| `id` | UUIDv7 |
| `name` | The fullest name known |
| `role` | Role or company, as found in the sources; empty when unknown |
| `is_me` | `true` for the user, whose voice is the microphone track. There is exactly one: the core creates it when it opens a library that has none, with an empty name until the user gives one. It can't be merged or removed. The user edits it in Settings › Profile, the onboarding step "Who are you" or the phase 2 welcome, as a change by the user; it is listed on the People page once it has a name. The curator reads its name and other names, so that "Io" in a meeting is the user |
| `merged_into_id` | Set when the person was merged into another one |
| `removed_at` | Set when the person was removed (a name that is not a person), or its creation undone |
| `created_at`, `updated_at` | Bookkeeping |

**Person alias**: `person_id`, `alias`. A first name, a nickname or another spelling.
Two people with the same first name are told apart by their projects and their role. When
the curator can't tell, it asks with a doubt of kind `same_person`. The
[maintenance pass](#maintenance-pass) also looks for people created twice, and asks the
same way.

**Names spelled alike** (#374, `curator::names`). The transcription writes a name as it
hears it, so the curator also asks, at reading time, about a new name that is not a known
name, an alias, or one inside the other, but is spelled like one known person's. Two
words are alike when they are the same (accents and case aside), one is the other's
initial, they sound the same to a transcriber of Italian or English (`c`, `ch`, `ck`,
`k` and `q` as one hard sound, `y` and `j` as `i`, `w` as `v`, `ph` as `f`, a silent `h`,
a double letter as one, a final vowel dropped), or they are spelled alike (words of at
least four letters, at most 30% of the longer one changed, written or heard). A name read
is close to a known name when:

- both have as many words, each alike in order, at least one not the same and not all of
  them initials. When every word is the same or sounds the same and the names have two
  words or more ("Marko Bellini" for Marco Bellini, "Giulia Bianki" for Giulia Bianchi),
  it is a **sound** match; otherwise ("Federica Neri" for Federico Neri, "Luca B." for
  Luca Bianchi) it is **at the limit**;
- or one is a single word alike to the other's first word, not the same ("Federica" for
  Federico Neri): at the limit.

The curator asks about the one known person the name is close to, or else the only one
of them who shares a project with the source (assigned to it, or proposed by the run);
one at the limit only when they share a project. Several close and not one of the
source's, or one at the limit of no project of the source: no question, a new person as
before, and the maintenance pass may still pair them. Left out: people the run names by a
name of theirs or created (two people named in one source are two people), and people
the user said the name is not (a `same_person` doubt answered otherwise, a merge undone).
The question is the usual one: the name is a new person who keeps what the source says
(quotes, actions), with a `same_person` doubt that proposes merging them into the known
person, with the quote. "Yes" merges them; later sources that say that name, spelled like
theirs, find the known person without asking. "No" keeps both, and the name is no longer
asked about with that person. "Marco Rossi" and "Marta Rossi", "Luca B." and "Luca C."
are not close; "Anna" and "Hanna" are (the same sound), so a new Anna is asked about once
when only Hanna is known.

### Assignment

A source belongs to zero, one or more projects.

| Field | Meaning |
|-------|---------|
| `id` | UUIDv7, so a change can point to it |
| `source_id`, `project_id` | The pair is unique: assigning a source again to the same project brings the row back |
| `confidence` | The curator's confidence; empty when the user made the assignment |
| `removed_at` | Set when the source was unassigned |
| `created_at`, `updated_at` | Bookkeeping |

### Item

A decision, an action, a requirement or an open question.

| Field | Meaning |
|-------|---------|
| `id` | UUIDv7 |
| `kind` | `decision`, `action`, `requirement` or `open_question` |
| `text` | The item alone in one sentence, in the language of the source, without remarks about the source |
| `project_id` | The project, or empty |
| `state` | For actions `open`, `done` or `dropped`; for decisions `active` or `replaced`; for open questions `open` or `answered`; for requirements `active` or `dropped` |
| `owner_id` | For actions: the person who committed to it |
| `due_on` | For actions: the deadline the source says, as a calendar date (`YYYY-MM-DD`), worked out from the date of the source ("entro venerdì"); empty when none was said. A later source with a new deadline updates it, unless the user changed it last |
| `decided_on` | For decisions: when it was taken (the date of the source, unless the source says otherwise) |
| `replaced_by_id` | For a decision that was replaced: the decision that replaces it |
| `closed_by` | For an action that is `done` or `dropped`: `curator` (with evidence) or `user` ("closed by you") |
| `merged_into_id` | Set when the item was merged into another one (the same action said twice) |
| `removed_at` | Set when the item was removed, or its creation undone |
| `created_at`, `updated_at` | Bookkeeping |

### Evidence

What backs an item or a person: a quote from a source version.

| Field | Meaning |
|-------|---------|
| `id` | UUIDv7 |
| `item_id` or `person_id` | What the evidence is for (exactly one of the two) |
| `change_id` | The change that added it. The quote is shown while that change is applied, so undoing the change hides it and redoing it shows it again |
| `role` | `opened` (the item was first said here), `updated`, `closed` (an action done, a question answered, a decision replaced) or `mentioned` |
| `version_id` | The source version quoted |
| `segment_id` | For a meeting: the transcript segment that contains the quote |
| `recording_note_id` | Or the note taken while recording. Recording notes stay editable: deleting one empties this field and keeps the quote |
| `char_start`, `char_end` | For a note: the stretch of text, in characters of the version |
| `quote` | The quote as the model returned it, found in the text before it is stored ([ADR 0009](../adr/0009-curator-pipeline.md#what-it-does-with-a-source)) |
| `created_at` | Bookkeeping |

A citation in the interface opens the source at the segment's minute or at the stretch
of the note.

A citation always shows what the source said, not what the item says now. When the user
corrects an item by hand (its text, an action's owner or due date, its project: #386),
its evidence stays attached unchanged: the quote is the source's words that the item came
from, and the item's text is the user's reading of them. Undoing the correction changes
nothing in the evidence either.

### Curation

One run of the curator on a source version.

| Field | Meaning |
|-------|---------|
| `id` | UUIDv7 |
| `version_id` | The version processed |
| `job_id` | The `curate` job that ran it |
| `model`, `prompt_version` | The extraction model, and the version of the curator's prompts and schemas (for example `curator-v4`) |
| `state` | `running`, `done` or `failed`. A run writes its changes and doubts and becomes `done` in one transaction (#174): a run that fails, panics or stops writes nothing and is `failed`. The usage of its model calls is recorded as they are made, and stays |
| `started_at`, `finished_at` | Bookkeeping |

**Curation reply** (migration 11, #174): a reply the curator was paid for in a run that
did not finish, so that a retry of the same version does not pay for it again.

| Field | Meaning |
|-------|---------|
| `curation_id` | The run that paid for it |
| `key` | A hash of the provider (its id and address), the model, the prompt version, the messages and the schema of the request. A changed source (a new version), provider, model, prompt version, list of projects or of known items makes another key, so it is asked again |
| `reply` | The JSON reply, as it passed its checks. Checked again before it is used |
| `cut_at` | Instead of a reply: the reply was still cut at this output limit after the client's raises, so a retry asks for the halves of the request at once; unless the request may now reach a larger limit (the model's limit was raised), then it is asked again |
| `created_at` | Bookkeeping |

A retry uses the replies kept by the runs of the same version that did not end `done`.
They are derived from the source, which is personal data, so they are kept no longer
than they can serve:

- they are deleted with their run, so with the source when it is purged;
- they are deleted when a run of any version of the source ends `done`, in that run's
  transaction, and when a `curate` job of the source fails for good (also after a crash
  on its last attempt): those of the runs of earlier jobs too, since a retry would reuse
  them. Not when it failed on a bad reply of the model (`empty_reply`, `invalid_json`,
  `schema_mismatch`, `degenerate_output`, #342): that reply is never kept, the others
  are checked again before use, so *Try again* pays only for what failed and what was
  not asked yet; if nobody tries again they go a week later, as below;
- opening the library deletes those older than seven days whose run has no queued or
  running job: a job cancelled and never retried, a run of no job, or keys no request
  makes any more after a new prompt version;
- they stay while the source is in the trash, and they are in the backups of the library
  like every table;
- they are never logged.

Reading or keeping a reply that fails is logged, without the reply, and the request is
simply asked: it never stops a run. Deleting them is part of the step that deletes them,
so a failed delete fails that step: a run that ends done is rolled back (and retried, as
any storage error while applying), a job failed for good stays `running` (once the runner's few tries to store
it are over, see [Job](#job)) until the
library is next opened, and the repairs on opening fail with the open, as any of their
writes would. The weekly cleanup on opening only logs a failure.

Only the curate job keeps replies. The [maintenance pass](#maintenance-pass) has no run of
its own, so its replies are not kept.

### Change

One entry in the history.

| Field | Meaning |
|-------|---------|
| `id` | UUIDv7 |
| `at` | When it was applied |
| `actor` | `curator` or `user` |
| `operation` | What was done: `create`, `update`, `remove`, `merge`, `assign`, `unassign`, `close` or `note` |
| `target_kind`, `target_id` | `project`, `person`, `item`, `assignment` or `curator_note`, and its id |
| `before`, `after` | The values of the fields that changed, as JSON objects keyed by column (projects and people also have `aliases`); `before` is empty for a creation |
| `curation_id` | The run that proposed it; empty for a change by the user |
| `confidence` | The curator's confidence |
| `model` | The model of the run that proposed it, copied from the run when the change is written (#213). It stays when purging the source removes the run (`curation_id` becomes empty), so whether an item is [confident](#confident-items) does not change with a purge. Empty for a change by the user, and for a change whose run was purged before 0.2.3 |
| `doubt_id` | The doubt whose answer applied it |
| `depends_on_id` | The change it depends on: undoing a change also undoes the changes that depend on it (the items brought to a project by a wrong assignment) |
| `undoes_id` | For an undo: the change it reverts. Undoing an undo is a redo |
| `state` | `applied` while the change's effect is in place, `undone` while it is not |
| `fingerprint` | A hash of the target, the operation and the values after; empty for undos and redos. For a creation the target is left out (a new record has a new id each time), and so are the confidence and the time of a removal, which differ from one run to the next |
| `source_id` | The source that caused the change: the one its run read (also for a change applied by answering one of its doubts), or the one that changed state. No foreign key: it stays when the source is purged, and the history shows a deleted source. Empty for the other changes by the user |
| `reason` | Why the curator made the change outside a run on the text: `source_trashed`, `source_restored`, `source_purged` or `source_edited` ([sources that change](#sources-that-change)); empty otherwise |

How undo works:

- **Undo** writes the values before back, but only for the fields that still hold the
  values after: a field changed since keeps its newer value. Undoing a creation sets
  `removed_at`. The undo is a new change by the user, and the undone change becomes
  `undone`.
- **Redo** is the undo of the undo. The changes of one chain (a change, its undo, its
  redo…) alternate in state, so the first one says whether its effect is in place.
- **Cascade.** Undoing a change also undoes the changes that depend on it that are in
  place, newest first, and so on down; their undos depend on the first undo. Redoing it
  redoes only what that undo took away: a dependent the user had undone on its own stays
  undone.

- **Undo by the curator.** The curator can take back one of its own changes, when the
  source behind it was moved to the trash or no longer says it. That undo works like
  the user's, with the cascade, but its actor is `curator` and it records the source
  and the reason, so it is not a refusal by the user.

What the curator may not do (the user's decisions win, [ADR 0009](../adr/0009-curator-pipeline.md#what-it-may-do-on-its-own)):

- apply again a change whose fingerprint the user undid (an undo by the curator does
  not count), or whose record (an item, an assignment…) the user removed. A mention of a
  person (a quote, and a role they had none) is the same change in every source, so
  undoing it refuses it from that source only: another source still quotes them;
- create again, from a later read of the same source, a person a run on it created and
  the user removed or whose creation they undid: not for the name the curator gave
  them, whatever role or alias the model gives this time, nor for a shorter form of it
  ("Giulia" or "Ferri" for "Giulia Ferri") that no known person goes by, given as a
  person or as an action's owner, where the removed person was said (#171). Where is
  told by the quote of the name (for an owner, the quote of the action) against the
  quotes the removed person's creation added: by position, overlapping, for a quote of
  the creation found in the text read now; by words, one holding the other, for one no
  longer found. When none of the creation's quotes is in the text read now (the source
  transcribed again, the text edited away), or the creation had none, or the name's own
  quote is in the text more than once (a bare "Giulia"), the name cannot be placed and is
  refused: people have no doubt kind, and bringing back a removed person is the worse
  error. Said elsewhere in the source, a shorter form may be someone else,
  and is a new name like any other (a new person, with a `same_person` doubt when it
  looks like a known one). Another source that names the person creates them again;
- change a field the user changed last. The other fields of the same change are still
  applied.

What counts as the user's edit of a field: the last change that wrote it, or the
creation of the record, is a change by the user made

- by hand: creating, editing, closing, removing or merging. A record the user created
  counts as changed by the user in every field. Correcting an item from its "…" menu
  (#386: its text, an action's owner or due date, a decision's date, its project) is one
  `update` by the user with the fields corrected, so each of them is theirs: a second
  read of the same source finds the item again by its quote and leaves it as it is,
  another source that updates the action leaves the text, owner and date the user set
  (and still adds its quote), and one that closes the action or replaces the decision
  changes only the state, which the user did not set. No path of the curator writes an
  item's project but placing an item that has none, which leaves alone an item whose
  project the user chose or took away; the maintenance pass writes no item;
- by undoing or redoing a change, the curator's or their own.

Answering a doubt is also a change by the user (it has `doubt_id`), and it stays a
refusal or an answer the curator respects: what the user answered "no" to, took back or
undid is not applied again ([ADR 0009](../adr/0009-curator-pipeline.md#what-it-may-do-on-its-own)).
But **on an item it is not an edit**: accepting a doubt takes the curator's proposal, so
an item that exists, was closed or was marked replaced because the user accepted a doubt
is still the curator's to update (text, owner, deadline) and close from later sources,
like one it made on its own (decision of 2026-11-29, #178). A field the user then edits
by hand is theirs again. A project created or an assignment made by answering a doubt
stays the user's, as before, and so does an item the user accepted when its source no
longer says it: the curator does not take it back.

The curator no longer asks about items (0.2.3, ADR 0010), but the answers given to the
`item`, `close_action` and `replace_decision` doubts of earlier releases keep holding.
A "no" to a new item about a source keeps the curator from making it again from that
source; a later read that may say it (other words where it was said, the same item for
another owner) leaves it out rather than make what the user may have refused.

A "no" to changing an item writes nothing on the item, so the field guard does not see
it. The curator remembers it from the doubt instead. Every answered doubt (`item`,
`close_action` or `replace_decision`, from any source or from the maintenance pass of
earlier releases) whose proposal closes or updates a known item, and whose answer is
another option ("no", "still open", "dropped" for "done"…), keeps the curator from making
the same kind of change to that item on its own: closing the item, whatever the state;
marking the decision replaced, whichever decision replaces it; updating the action with
the same fields set to the same values, the text compared without case, punctuation or
spacing. Such a change is not made, and the source's own item is recorded next to the
old one, as for a link below the threshold, so what the source says is not lost. A "no"
to updating an item (an action's text, owner or deadline, a decision's new wording)
covers only the fields the update would have changed on the item as it is now (the
text compared without case, punctuation or spacing): a later update that changes none
of them, such as a deadline said in the action's own words after a "no" to a new text,
is applied as usual; one that changes any of them, such as another deadline after a
"no" to a deadline, is not (#171). An update never rewrites a text that differs from the
item's only in case, punctuation or spacing; one that then changes nothing writes
nothing, not even the source's quote (a quote-only change would not match an update the
user undid, and would bring its quote back). An update the field guard leaves with no
field still attaches its quote, as news of the item from that source (it shows the
source under the item), unless the user undid a change of that same source on the item:
that took its quote away on purpose, and it is not brought back. Such a text is also
left out when telling whether an update is the change the user declined (which always
set the text). Closings and replacements are declined whole. The curator still makes on
its own what it is sure of about other items, and the same source's refusals still drop
a change outright. This holds for every item, also one the curator made on its own.

Purging a source from the trash deletes its doubts, and the changes made by answering
them lose their `doubt_id`. An item the user accepted from a purged source then counts
as made by hand: its fields are the user's, and the curator no longer changes them (the
conservative side). A "no" to a doubt of a purged source no longer makes the curator
ask.

**Items changed by mistake in 0.2.0 and 0.2.1.** When the known items of a source's
projects did not all fit in the linking request, a link could go to the wrong known item
([#186](https://github.com/lorenzotricaricoo/Trama/issues/186), fixed in 0.2.2), or be
lost. It takes many open actions and decisions in force: hundreds with a large context,
a few tens with a small one. An item changed by mistake shows it in its history: an
action closed or updated, or a decision marked `replaced`, by the curator (or by the
user, answering its doubt) for a source that does not talk about that item. The quote of
the change, opened from the history, is about another item. Undoing the change puts the
item back, and the curator does not make it again. A lost link leaves as it was the item
the source did talk about: an action said to be done stays open, a decision replaced
stays in force. The user closes or updates it by hand.

### Doubt

A question the curator asks about people and projects instead of applying a change it is
not sure of ([ADR 0010](../adr/0010-curator-asks-only-about-people-and-projects.md)).

| Field | Meaning |
|-------|---------|
| `id` | UUIDv7 |
| `kind` | `new_project`, `assignment`, `same_person` or `same_project`. Up to 0.2.2 the curator also asked `item`, `close_action` and `replace_decision` doubts: migration 0012 marked the open and skipped ones `obsolete`, and the answered ones stay in the history and keep their effect |
| `curation_id` | The run that asked it; empty for a doubt of the [maintenance pass](#maintenance-pass) |
| `question` | The options, as JSON: `{"proposal": <option key>, "confidence": …, "options": [{"key": "yes", "changes": […]}, {"key": "no", "changes": []}]}`. Each proposed change has an `operation`, a `target_kind`, a `target_id` (the id a new record will get, so later changes can point to it), the values `after`, its `evidence`, and `depends_on`, the index of an earlier change of the same option |
| `evidence` | The quotes, as JSON, with their version and segment, so the card shows them with their minute |
| `state` | `open`, `answered`, `skipped` or `obsolete` (the question no longer applies, for example because the user already merged those people) |
| `answer` | The chosen option, as JSON: `{"option": <key>}`. For `new_project` it can carry `"project": {"name", "icon", "color"}`, applied to the project it creates ("yes, but"). The answer "another person or project" (#148) is `{"option": "other", "other": {"ids": […], "new_name": …, "created_id": …}}`: the records chosen, the name of the one to create, and the id it got. Old answers read as before: no migration |
| `created_at`, `answered_at` | Bookkeeping |

Answering applies the chosen changes as changes by the user, with `doubt_id` set and
the doubt's confidence. A skipped doubt can still be answered.

- The review queue leaves out the doubts of a source in the trash until it is restored.
- When several sources propose the **same new project** (the same name, ignoring case
  and punctuation), each run keeps its own `new_project` doubt, and the queue lists only
  the oldest. Answering it answers the others the same way. When the project is
  accepted, every other source is assigned to it at the confidence of its own run, and
  its items move with it: changes by the curator, with that run and that doubt, which
  depend on the creation of the project.

**Another person or project** (#148). Besides its options, a doubt can be answered with
records the curator did not propose, existing or created by the answer (at most one, by
name; it is a change by the user, `with_id`, and the other changes of the answer depend
on it). A new name that a live person or project already has, as its name or an alias
(archived projects too, compared as the curator compares names), is refused: that record
is chosen instead.

- `same_person`, `same_project`: one record. The person or project asked about is merged
  into it, and its name and aliases become aliases of that record, so later sources that
  say the wrong name find it (the curator matches names and aliases). A name another
  live person or project already goes by is not added. Choosing the record an option
  already proposes is that option.
- `assignment`, `new_project`: one or more projects. The source is assigned to each, in
  one go: with exactly one project its items follow it, with several they stay without a
  project. The proposed project of a `new_project` is not created, and other sources
  that proposed it keep their doubts. For an `assignment` the proposed project can be one
  of those chosen ("it belongs to both"); left out, it is a refusal, so the curator does
  not assign the source to it again. Choosing only the proposed project is "yes".

A chosen record merged meanwhile stands for the record it joined; a removed one refuses
the answer and the doubt stays open. When the record asked about is gone (merged or
removed meanwhile), the answer is refused and the doubt becomes `obsolete`, so it leaves
the queue. An `assignment` whose proposed project was merged before the answer counts
the project it joined as the proposed one.

Undo takes back the changes of the answer that are still in place, with the field rule
of every undo, except for aliases, which are a set: the names the answer added go if
they are still there, and names added since stay. A person or project created by any
answer of the doubt (this one, or an earlier one whose undo kept it) is removed last,
and only if nothing uses it once the rest is taken back: quotes, items, assignments,
records merged into it, notes to the curator, a change the user made to it apart from
these answers (a name, a role, a description, a style), or another doubt waiting that
names it. A page the writer wrote on its own is not a use: the record is removed as by
hand, and its page stays in the table but is shown nowhere. A record kept this way stays, and the doubt opens again.

### Curator note

A correction or some context the user writes for the curator.

| Field | Meaning |
|-------|---------|
| `id` | UUIDv7 |
| `target_kind`, `target_id` | `project`, `person` or `item`, and its id |
| `text` | What the user wants the curator to know, for example "Marco left the project in October" |
| `removed_at` | Set when the user removes it |
| `created_at`, `updated_at` | Bookkeeping |

The curator sends the notes of every project, person and item it touches with its
requests. Writing, editing and removing a note are changes, so they appear in the page's
history.

### Page

The written overview of a project or a person.

| Field | Meaning |
|-------|---------|
| `id` | UUIDv7 |
| `subject_kind`, `subject_id` | `project` or `person`, and its id. One page per subject |
| `stale_since` | Set when an item of the page changed after the current version was written: a `write_page` job is queued |
| `created_at` | Bookkeeping |

A change that touches a project or a person creates its page if it has none (the user
gets none) and marks it stale. With a model chosen for `page_writing`, it also queues a
`write_page` job two minutes later, or moves a queued one back to two minutes from now,
but never further than fifteen minutes after the page went stale: a burst of curations
writes the page once. Without a model nothing is queued and nothing fails; the pages
stay stale, and choosing a model queues them. A write that failed or was cancelled is not
tried again later, by the runner's sweep (at start and every 15 minutes), a few times
(#380): one hour after its last failed or cancelled write, then two, then four. After the
fourth failure since the page went stale it waits until a change touches it again, which
marks it stale anew and starts the count over; the user can also try it again from the
list of failures. The count is the page's `write_page` jobs `failed` or `cancelled` since
`stale_since`, so nothing else is stored. No page is tried again without a model for
`page_writing`, or while the monthly budget refuses calls.

The project brief and the local API's `person` say when the overview is stale: the
field `overviewStaleSince` (the page's `stale_since`, absent when the overview is up to
date or is the project's description) and one sentence after the overview, "The overview
was written before the latest changes (since <date>); the lists below are current."

**Page version**: `id`, `page_id`, `number`, `body` (Markdown, one section per heading),
`language` (the app's language when it was written), `model`, `prompt_version`
(`pages-v4`), `sections` (JSON: the fingerprint of each section's input), `created_at`. A
new version rewrites only the sections whose fingerprint changed and copies the others; a
different language rewrites them all. A version never changes once written. A page
whose facts are all gone (every item removed) gets an empty version, with no body,
sections or citations, written without the model; the versions before it stay (#178).
The next version is planned against the latest one that is not empty, so facts back
from the trash copy their old sections, again without the model.

The body has a `## <section>` heading per section (`goal` and `state` for a project;
`role`, `work` and `actions` for a person), then one statement per line, ending with its
citations: `[item:<id>]` or `[evidence:<id>]`. A statement that would read back as
something else, one starting with `#` or holding a literal `[item:` or `[evidence:`, is
dropped before the version is written (#250). The prompt version is not part of a
section's fingerprint: a new one (`pages-v4`, #250) rewrites no page on its own.

The writer is given every item with whether it is [confident](#confident-items) (#213): a
fact that is not carries `"uncertain": true`, and the page may say it only as something
that was mentioned, with its citation, never as a decision, a commitment or the state of
things. A confident fact's input is the same as before, so its fingerprint did not change
with `pages-v3` and no page was rewritten for it: a section is rewritten with the new rule
when its facts change. When a section has more facts than the writer is given, the latest
confident ones go first and the less certain ones fill the room left; a request too large
drops the oldest less certain fact first.

**Page citation**: `id`, `page_version_id`, `item_id` or `evidence_id`. The body marks each
statement with the ids of its citations. A statement without a citation, or citing
something the writer was not given for its section, is not stored, and a section left
without a statement is left out of the version (a person who is only mentioned may have a
`role` and no `work`). When no section is left, no version is written and the
`write_page` job fails for good (`degenerate_output`), like any failed write.

### Sources that change

The knowledge follows its sources. Every write is a change by the curator with the
source and a `reason`, so the history says which source caused it, and can be undone.

- **Moved to the trash** (`source_trashed`):
  - items backed only by sources in the trash are removed;
  - the source's assignments are unassigned;
  - what its runs did to items first said elsewhere (closing an action, replacing a
    decision, updating an action) is undone;
  - its quotes, mentions of people included, are not shown, and its doubts wait.
- **Restored** (`source_restored`): those changes are undone, and so is the hiding of
  items the source backs that another source in the trash hid.
- **Purged** (`source_purged`), after 30 days or by hand ("delete for good" in the
  trash): what quotes it is deleted with it, and items left without evidence are
  removed. Projects and people stay unless the user removes them. The changes stay and
  keep working: undoing a change whose record went with the source changes nothing but
  its state.
- **Processed again** (`source_edited`), when a note edited after the curator read it is
  sealed, or a meeting is transcribed again. The new run is compared with the earlier
  ones:
  - an item found again is left as it is;
  - an item not found again whose quote the new version still has is kept;
  - an item whose quote is gone is **held** when the user acted on it, or when another
    source closed, updated or replaced it (one of that source's changes to it is in
    place). A held item is never reworded nor taken back because this source stopped
    saying it: the other source, or the user, still backs it;
  - an item whose quote is gone is updated to the new wording when the new version says
    something close (same kind, at least half the words in common), with a quote
    `updated` from the new version, if the item is not held and the new wording is at or
    above the threshold (see *Review thresholds* below). Only the closest such item is
    reworded; every other one close to a new wording is kept as it is, and the new
    wording is a new item next to them;
  - an item whose quote is gone, not held, with nothing close in the new version, is
    taken back: its creation is undone by the curator;
  - what earlier runs did to items of other sources is undone when its quote is gone,
    except a replacement whose new decision is still there (held, reworded or kept as
    close): the older decision stays replaced;
  - an open or skipped doubt of an earlier run that the new run asks again stays as it
    is; the others become `obsolete`.
- **The user wins.** An item the user created (also by answering a doubt), edited,
  closed by hand, brought back, or wrote a curator note about is never removed because of
  a source; it only loses the quote. The same holds for an item another source closed,
  updated or replaced, when the source that first said it no longer does. The change API leaves alone every field the user
  changed last.
- **Pages.** Every change marks for rewriting (`stale_since`) the pages of the projects
  and people it touches, and so do the trash, restore and purge for the people a source
  mentions.

### Jobs, tasks and settings of phase 2

- **Job kinds**: `curate` (on a source: it processes the current sealed version, which
  the [curation](#curation) records), `write_page` (on a page, so `target_id` is a page
  id) and `maintain` (the periodic pass that looks for people and projects created twice,
  with no target, so `target_id` is empty). Since the target is no longer always a source,
  `target_id` has no foreign key: deleting a source or a page removes its jobs with a
  trigger.
- **Tasks**: `extraction` and `page_writing` ([AI providers](providers.md)).
- **Review thresholds** are part of the core, per model id and kind of change, from the
  calibration runs ([ADR 0009](../adr/0009-curator-pipeline.md#what-it-may-do-on-its-own)).
  There is no setting for them in phase 2. Since 0.2.3 the curator asks only about
  people and projects ([ADR 0010](../adr/0010-curator-asks-only-about-people-and-projects.md),
  #212), and the thresholds decide:
  - **items** (decisions, actions, requirements, open questions) that pass the filter and
    the checks: none. They are recorded whatever their confidence, with that confidence
    and their quote, and nothing is asked about them;
  - **links** (closing a known action, updating one, replacing a known decision): made
    when the link's own confidence is at or above the threshold and the new item's is at
    or above a floor of 0.4 (#373); the change records the link's confidence. Otherwise
    the link is not made, nothing that exists changes, and the new item is recorded next
    to the old one. A closed action with no named owner that the filter dropped only
    closes: when its link is not made it is not recorded either. An action the user
    opened again is not closed again by the curator (its state is a field the user
    changed last), and a closing that would not close adds no quote either;
  - **assignments** to a known project: applied at or above the threshold, a doubt below
    it. A new project is always a doubt, and so are people or projects that may be the
    same, as before. A new person is created on its own; only a name like a known
    person's (one inside the other, or [spelled alike](#person), #374) raises a
    `same_person` doubt;
  - **rewording** an item of an earlier run whose quote the new version no longer has:
    only an item that is the curator's alone (the user did not create, accept, edit or
    otherwise act on it, and no other source closed, updated or replaced it), at or above
    the threshold. Otherwise nothing that exists
    changes: the old item is kept as it is, and the new wording is recorded as a new item
    next to it.
- <a id="confident-items"></a>**Confident items** (#213). One rule, in the core
  (`curator::confidence`), read by the pages, the lists, Home and search: an item is
  confident when the user wrote it or changed what it says, or when the curator created
  it at or above the threshold of the model that ran the curation (`change.model`, copied
  from the run, so a purge that removes the run changes nothing; an unknown or lost model
  gets the uncalibrated threshold, the conservative one, so an item never becomes
  confident because its run is gone).
  - The user's: a creation by the user (accepting a doubt that proposed the item counts,
    since the user chose it), or an edit of its text, kind, owner, due date, date of
    decision or state (closing an action by hand is an edit; so is a correction from the
    item's "…" menu, #386) that is in force. An undone edit no longer counts.
  - Not the user's: moving the item to a project, merging, removing it or writing a
    curator note about it. They do not say the item is right.
  - A curator item whose creation has no confidence counts as confident: there is no
    number to doubt it by. Items made before 0.2.3 were applied only at or above the
    threshold, or accepted by the user, so they read as confident.
  The item read models carry the rule as a boolean (`confident`). The counts (open
  actions, decisions, the timeline, Home) read only confident items; the others stay in
  the lists, folded under the confident ones, or open when the list has no confident
  item. Beside each count the read models give the less certain items in force, under the
  same rules, in separate fields (#336): `lessCertainDecisions` and `lessCertainOpenActions`
  on a project row, `lessCertainOpenActions` on a person row, a person page and Home, and
  `lessCertainDecisions`, `lessCertainRequirements`, `lessCertainOpenActions`,
  `lessCertainClosedActions` and `lessCertainQuestions` in the counts of a project page
  (a person page has `lessCertainClosedActions` too: the tile of the actions counts open
  and closed together, as its fold row does). The read-only API and MCP list
  them as "(+N less certain)" in the `list_projects` text, only when above zero.
- **Phase 1 sources** are queued for curation, oldest first (`occurred_at`), once
  `curator.backlog_ready` is set: a library upgraded from 0.1.0 (sources, no name for the
  user, no `extraction` model) shows a "What's new" sheet once, which asks for the name
  and the curator's models, and sets the flag when it is answered or skipped. Choosing a
  model for `extraction` in Settings sets it too, if it is not set yet (#117), so a
  library whose sheet was never shown still gets its backlog read; a new library has no
  backlog, so there it changes nothing. How the **backlog** works (#87):
  - It is the live sources created before `curator.since`. Nothing else is stored: a
    backlog source waits while it never had a `curate` job, is read once one is `done`,
    and is given up on when its jobs failed or were cancelled with none done. So the
    progress survives a restart, and nothing is queued twice.
  - It is fed **one source at a time**, and only when no other job is due. A source
    recorded meanwhile goes first, behind at most the backlog job already queued; the
    next backlog source is queued only once the previous job is over, so within the
    backlog an older source is always read before a newer one.
  - A backlog job that waits (the monthly budget reached, no `extraction` model) holds
    the rest. Budget pauses end the next month or when the budget changes, also after a
    restart. A job given up on does not: the backlog goes on, and the source can be
    retried.
  - Notes of the backlog are left out of the idle-note sweep until the backlog has
    queued them; after that an edited note is curated again as usual.
  - Sources in the trash are left out, and their jobs do not hold the backlog; restored,
    they join it again.
  - A `curate` job waits while its source is in the trash: one queued (also one paused
    by the budget, waiting for a model or to retry) is not started, and one the runner
    started before the job read anything (no curation yet) goes back to the queue,
    without counting the attempt and without asking the provider anything (#171).
    Restored, the source is read by that job, once.
  - A source that goes to the trash while its `curate` job reads it gets nothing from
    that run: the curation is `failed` and the job `done`. Restoring it queues a `curate` job
    again, in the same transaction, when its last job ended that way and its current
    version has no finished curation, or the pass below was reading it again. A source whose
    last job finished a curation, read nothing, failed for good or was cancelled, or that
    never had one, gets nothing queued. A source in that state that 0.2.0 already
    restored is queued when no other job is due, one at a time, while no other `curate`
    job is queued or running. A restored backlog source may run next to the current
    backlog job.
  - A source is linked only to items first said in sources that took place at or before
    it: an older source read after a newer one never closes an action or replaces a
    decision that did not exist yet.
  - A source read before an older one could not see that one's items. So once the
    backlog is over, the curator **reads again** the sources not from the backlog whose
    last finished curation was created before then (#117):
    - once, recorded in `curator.backlog_reread` when the pass starts. A source leaves
      the pass when a curation of it finishes after that, or when its job for the pass
      failed or was cancelled;
    - oldest first, one at a time, when no other job is due. A job of the pass that
      waits (the monthly budget reached, no `extraction` model) holds the rest, as in
      the backlog;
    - once started, it goes on when the backlog sources are trashed or deleted. A
      backlog source restored after it started is read, but nothing is read again for
      it (that would mean reading again every source recorded since the upgrade);
    - the run reads the version already read and is compared with the earlier runs, as
      for a [source processed again](#sources-that-change): items found again are left
      as they are, the user's changes stay, and a doubt it asks again stays the same
      doubt. What it adds is what the older sources make possible, like closing an
      action they opened.
  - Progress (read, given up on, total, and why it waits) is read with the
    `curator_backlog_progress` command and shown by the processing indicator.

### Maintenance pass

The `maintain` job looks over the whole knowledge for what single runs can't see. It
never changes anything on its own: everything it finds becomes a doubt with an empty
`curation_id`, answered like any other.

- **When it runs.** The runner asks at start and every 15 minutes whether a pass is due:
  after the first curation, then once a day if a curation finished since the last pass,
  or sooner after 20 curations. It waits while a job is due or running, or a meeting is
  being recorded. There is at most one queued or running pass, with an empty `target_id`.
- **What it looks for.** Candidates are found without a model, then checked with the
  `extraction` model, at most 10 per request:
  - **people created twice** (`same_person`): names that match word by word (the same
    words, an initial, a close spelling or sound as [at reading time](#person), an
    alias), helped by shared projects and the same role, and ruled out when both appear
    in the same source. Proposing the merge keeps
    `is_me`, then the person with more sources;
  - **projects created twice** (`same_project`): names or aliases that match, helped by
    shared people. Options: `project:<id>` merges the other project into it, `no`.

  Up to 0.2.2 it also asked about decisions that may contradict each other
  (`replace_decision`) and actions nobody mentions any more (`close_action`). Since 0.2.3
  it does not (ADR 0010): items are recorded with their confidence.
- **Limits per pass**: 8 pairs of people and 4 of projects, the strongest first. A pair
  the model already found different, with what it would read now, takes no place: the
  next one does (#178). A pair that is nearly certain (the same name, or a close name
  backed by shared projects or people and the same role) is asked without the model.
- **Without an extraction model** only those certain pairs are asked; the rest waits for
  a model, without an error.
- **What it never asks again**: a merge the user refused (answered "no", skipped, or
  undone), a merge already asked, and a pair the model found different until one of the
  two records changes. The open doubts of an earlier pass whose records changed become
  `obsolete`.

**Maintenance check**: `subject` (the check and the two sorted ids, for example
`same_person <id> <id>`), `basis` (a hash of the model, the prompt version and what the
model saw), `model`, `confidence`, `checked_at`. One row per pair the model found
different, so it is not sent again while nothing changed.

The same table remembers the read that places the items of a source with several
projects (#335, `crate::curator::placement`): subject `place_items <source id>`, basis the
source's projects (merges followed, sorted, space-separated), the model, no confidence.
It is written whatever the read placed. A run of the curator that leaves the source with
several projects writes it too, but only when every item still to place was created by
that run: an item found again keeps its project, none included, whatever the extraction
said. The source is read again only once its projects differ from the basis. Archived
projects of the source are among those the read chooses from. A source is due when it is not in the trash, has two or more projects,
its current version was read (a curation `done`), it has items first said in it without
a project that the user did not set or take away, and its last `curate` job is not
queued, running, failed or cancelled. The read runs in that `curate` job; each item it
places is an `update` by the curator with `model` and `confidence`, the source as
`source_id`, and the assignment of the project as `depends_on_id`.

Because derived data points to versions, the curator can process a phase 1 source
again (after a new transcription, or with a better model) and compare its results with
the previous ones.

### Diagnostic logs

The bundled app shows stderr nowhere, so what the core and the shell used to print
goes to one daily text log outside the library (#195, `trama_core::diagnostics`): what
Trama did (routine lines such as a maintenance pass's counts) and what went wrong.

- **Where.** `~/Library/Logs/Trama/trama-YYYY-MM-DD.log` for the installed app;
  `~/Library/Logs/Trama Dev` for the development build (`Trama Dev`), so a development
  run never writes into the installed app's log. `TRAMA_LOGS` overrides the folder: tests
  and scripted runs point it at a scratch folder. Without the app and without
  `TRAMA_LOGS` (the core's tests, the evaluation tools) nothing is written to disk and
  lines go to stderr; a debug build also echoes every line to stderr. Off macOS, where
  the app is not shipped but the core builds, the folder is
  `$XDG_STATE_HOME/Trama/logs` (or `~/.local/state/Trama/logs`).
- **How long.** One file per UTC date. The files dated before the last seven dates are
  removed at start and again whenever the date of the line written changes, so an app
  that runs for days keeps seven dates too. Only files named `trama-YYYY-MM-DD.log` are
  touched.
- **A line.** `2026-12-01T10:25:53.921Z WARN trama_core::jobs: job <id> (curate) failed:
  bad_request`: the UTC time, the level (`INFO`, `WARN`, `ERROR`), the Rust module and
  the event. One event is one line. A panic in the app logs where it happened in
  Trama's source code (the source file and line, a path inside the code, not one on the
  user's Mac) and the thread, not its message.
- **What a line may hold.** Operation names, ids (sources, meetings, jobs, pages,
  curations), kinds, counts and error codes: a job's error code, a provider error's
  code, `StorageError::code` (its kind, SQLite's result code or the I/O error kind),
  a capture code such as `format_changed` or `stream_rate_mismatch` with the meeting id.
- **What it never holds.** The text of a source, a quote, a title or a name, a key, a
  provider's reply body, a device name, file paths and file names, and the `Display`
  text of an error (it can hold any of these). The one exception: after a failed
  *Delete the library* whose new library could not be created and whose old library
  could not be put back, the line gives the path of the old library in the Trash,
  because it is how the user finds it again. When the
  library folder holds files that are not the library's, the log gives how many, not
  their names.

A test reads the log of a curator run through the runner (two meetings, then a
provider that fails and echoes what it was sent) and checks, word by word, that no word
of four or more letters from the fixtures (sources, titles, project and person names,
quotes), the key or the reply reached it, apart from a short allowlist of words the log
uses itself (`curator_job.rs`); the maintenance pass has the same check
(`tests/maintenance/`). Settings › Data and privacy › Diagnostic logs shows
the folder, with *Show in Finder*.

## Phase 3: conversations

Conversations with Trama are kept (#432, migration `0018_conversations`). The chat that
writes them is not built yet; the tables and their rules are.

| Table | What a row is |
|-------|---------------|
| `conversation` | A conversation: its scope (`scope_project_id`, NULL for the whole library, set to NULL if the project goes), its title (the first question, at most 120 characters), created and updated |
| `conversation_turn` | A question and how it was answered: whether the sources answered it, how many sentences were left out for want of a citation, how many items and passages the model was given, the provider, model and prompt version (NULL when nothing was found and no model was asked) |
| `conversation_sentence` | A sentence of an answer, in order |
| `conversation_citation` | Where a sentence was said: the source (`ON DELETE CASCADE`), the minute of a meeting or the characters of a note, the item when an item was cited (`ON DELETE SET NULL`) |

- **Not stored**: the passages given to the model (read again from the sources when a
  citation is opened), the text of the sentences left out (their count only), the reply
  as the model sent it.
- **A source deleted for good** takes its citations, and the trigger
  `conversation_sentence_without_citation` deletes a sentence left without one, in the
  same transaction: nothing the model wrote from a deleted source stays in the file. The
  turn keeps its question. A source in the trash keeps its citations.
- **Deleting a conversation** deletes its turns, sentences and citations for good.
- **Backups** hold the tables as they hold the rest of the database.

### Vectors

The pieces of the library an embedding model reads, and the vector each model made of
each piece (#432, migration `0019_vectors`, `crates/core/src/storage/vectors.rs`). The
`embed` pass cuts and embeds them (`crates/core/src/embed`).

| Table | What a row is |
|-------|---------------|
| `embedding_piece` | A piece: its source or its item (exactly one, `ON DELETE CASCADE`), its kind (`transcript`, `note`, `document`, `summary`, `recording_note`, `item`), where its text is (the first and last segment of a transcript, or characters of the current version, the minute in a meeting) and a hash of that text. The text is not copied |
| `embedding` | A vector of a piece by one model: the provider (`ON DELETE CASCADE`), the model and its number of dimensions, when it was made. One per piece and model |
| `embedding_stale` | A source or an item (exactly one, `ON DELETE CASCADE`) whose text was written since it was last cut into pieces. Triggers fill it: a version inserted, its body changed or sealed, a summary, a note typed while recording, an item's text or kind. The migration marks everything the library holds |
| `vec_embedding_<dimensions>` | sqlite-vec's table (`vec0`) of the numbers of the vectors of that length, as 32-bit floats, partitioned by provider and model, searched by cosine distance. Made with the first vector of that length, with the trigger `vec_embedding_<dimensions>_deleted` that deletes a vector with its `embedding` row |

- **sqlite-vec** is compiled into Trama and registered on every connection that reads the
  library or a copy of it (`storage::sqlite_vec`, the storage's one `unsafe`). A program
  without it reads every other table, but not the vectors, and any change that would
  delete one (a source deleted for good) fails with SQLite's "no such module: vec0",
  leaving the file as it was. A Trama older than this schema refuses the library as
  newer, as for any migration.
- **A piece whose text is unchanged** (same kind, place and hash) keeps its vectors when
  the pieces of its source are stored again; the others are deleted with theirs.
- **The search** reads only the vectors of the model asked for, and leaves out the pieces
  of a source in the trash and of an item removed or merged. A source in the trash keeps
  its pieces and vectors until it is purged.
- **Deleted with**: a source deleted for good, an item (*Clear what the curator knows*
  deletes them all; the sources' pieces stay), a provider removed (its models' vectors).
  `secure_delete` erases them, and sqlite-vec also zeroes the numbers of a vector it
  deletes. *Delete the library* starts a library without them.
- **Backups** hold them, and a restore brings them back, as for the rest of the database.
- **A question kept** says whether its search went by meaning too
  (`conversation_turn.searched_by_meaning`); the ones asked before this schema searched
  their words only.
- **The job `embed`**, a pass with no target like `maintain`, keeps them up to date.
  The migration rebuilds `job` to accept it, as 0006 did, with the legacy rename of
  0017. With a model chosen for *Embeddings*, the runner queues it when the queue is
  idle and there is work (`JobHandler::pass_when_idle`): it cuts what `embedding_stale`
  marks (a transcript in stretches of whole segments of about 600 characters, the last
  segment shared; a note or a document in stretches of about 600 characters at white
  space, 100 shared; a summary the same way; a note typed while recording and an item
  whole), then embeds the pieces with no vector of the model, 64 a call, newest first,
  with the library unlocked during the call. It gives the queue back when another job
  is due or a meeting is being recorded, and is not queued for 15 minutes after a pass
  that failed. Once the model has a vector for every piece, the vectors of the other
  models are deleted (N4). With no model chosen nothing is queued.
- **A question** is embedded with the model whose vectors serve: the chosen one once its
  vectors cover the library, until then the one with the most vectors, while its provider
  is configured; with neither, or when the call fails, Ask searches by words only. Its 30
  nearest pieces (N9) become passages and items as its words would give them, and the two
  rankings are merged by reciprocal rank fusion (k = 60) in `answer::gather`; a passage
  found both ways is given once.
