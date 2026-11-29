# Changelog

All notable changes to Trama are listed here. Versions follow
[Semantic Versioning](https://semver.org/); the notes are written from the
[Conventional Commits](https://www.conventionalcommits.org/) merged since the previous
release ([releasing](docs/development/releasing.md)).

## [0.2.1] - 2026-11-29

A patch release for the curator and the trash: fixes from the review of 0.2.0, with no
new features. Installing it over 0.2.0 keeps the library, and nothing in it needs to be
migrated.

### Fixed

- The curator on a second read of a source no longer undoes your answers. A change you
  refused with "no" is not applied later, even reworded: when it is not sure the new
  change is the same, it asks. A name that two known people go by no longer makes a new
  person on every read, and a recurring action ("send the weekly report") is asked again
  when another meeting brings it up. A person you removed stays removed when the model
  gives a different role or aliases
  ([#154](https://github.com/lorenzotricaricoo/Trama/issues/154)).
- A meeting or note trashed while the curator was reading it is curated after you restore
  it, including those you restored under 0.2.0. The pass over the earlier sources goes
  on when some of them are trashed
  ([#154](https://github.com/lorenzotricaricoo/Trama/issues/154)).
- Trash: _Delete for good_ tries again to delete the audio it could not delete, a meeting
  stuck in processing can be moved to the trash, and a trashed meeting no longer opens as
  a live page. The trash list shows a failed read with _Try again_ instead of an empty
  trash, and each row stays busy until its own request ends. Sources keeps its filters
  when the project you picked has no sources
  ([#155](https://github.com/lorenzotricaricoo/Trama/issues/155)).

## [0.2.0] - 2026-11-29

Phase 2 complete: the curator. After each meeting or note, Trama finds the projects, the
people, the decisions, the actions, the requirements and the open questions, and keeps
them on pages that cite where each thing was said. What it is not sure of becomes a
question for you, and every change it makes can be undone. It is not notarized: see
[Install](README.md#install) for the first launch. Installing it over 0.1.0 keeps the
library, and the meetings and notes recorded before are processed in the background.

### Added

- **The curator** runs after the summary of every meeting and note: it assigns the
  source to its projects, links the people, and extracts decisions, actions (with owner
  and due date), requirements and open questions, each with a quote from the source.
  It uses the model chosen for the task in Settings › Providers and models
  ([#78](https://github.com/lorenzotricaricoo/Trama/issues/78),
  [#79](https://github.com/lorenzotricaricoo/Trama/issues/79),
  [#128](https://github.com/lorenzotricaricoo/Trama/issues/128)).
- **Projects and people**: a project page with an overview, its items, people, sources
  and timeline; a person page with role, projects, actions and where they are
  mentioned. The overview is written by the provider and every statement cites its
  source; a citation opens the meeting at that minute
  ([#81](https://github.com/lorenzotricaricoo/Trama/issues/81),
  [#82](https://github.com/lorenzotricaricoo/Trama/issues/82),
  [#86](https://github.com/lorenzotricaricoo/Trama/issues/86)).
- **Doubts**: what the curator is not sure of (a new project, the same person under two
  names, an item, closing an action) waits in a queue, one question at a time, with the
  evidence and its proposal. A new project can be accepted with another name, icon or
  colour ([#83](https://github.com/lorenzotricaricoo/Trama/issues/83)).
- **History and undo** on every project and person page, for the curator's changes and
  yours. You can close an action by hand and write a **note to the curator**, which it
  takes into account from then on; a later run never overrides what you did
  ([#84](https://github.com/lorenzotricaricoo/Trama/issues/84)).
- **Review thresholds** from calibration runs: with Claude Haiku, Sonnet and Opus the
  curator applies on its own what it is confident about and asks for the rest. Settings
  marks the models that were calibrated and recommends one for each task
  ([#94](https://github.com/lorenzotricaricoo/Trama/issues/94)).
- **Maintenance**: the curator looks for duplicate people and items and for stale
  actions, and proposes merging or closing them
  ([#88](https://github.com/lorenzotricaricoo/Trama/issues/88)).
- **Home, meeting and note pages** show the curator's work: pending doubts, active
  projects, recent changes and people; what was extracted from each source, with its
  projects and people ([#85](https://github.com/lorenzotricaricoo/Trama/issues/85),
  [#116](https://github.com/lorenzotricaricoo/Trama/issues/116)).
- **Search** finds projects, people and items too, and Sources shows the projects of
  each source, with a filter for those without one
  ([#93](https://github.com/lorenzotricaricoo/Trama/issues/93)).
- **Earlier sources**: the meetings and notes recorded before the curator are processed
  in the background, oldest first, and Settings shows the progress and can start it
  ([#87](https://github.com/lorenzotricaricoo/Trama/issues/87),
  [#117](https://github.com/lorenzotricaricoo/Trama/issues/117)).
- **Personal profile**: your name and role, so the curator knows who "I" is, and a
  welcome to phase 2 that sets up the curator
  ([#91](https://github.com/lorenzotricaricoo/Trama/issues/91)).
- **Trash**: meetings and notes are moved to the trash from their page, from Sources or
  with ⌫, can be restored, and are deleted for good after 30 days or on request. What
  only they backed leaves the pages and comes back on restore
  ([#92](https://github.com/lorenzotricaricoo/Trama/issues/92),
  [#115](https://github.com/lorenzotricaricoo/Trama/issues/115)).

### Fixed

- The system audio no longer plays sped up when Bluetooth headphones change their rate
  during a recording, for example when their microphone opens
  ([#129](https://github.com/lorenzotricaricoo/Trama/issues/129)).
- Long meetings no longer fail curation because the reply was cut off
  ([#140](https://github.com/lorenzotricaricoo/Trama/issues/140)).
- Bugs found by the review of 0.1.0
  ([#122](https://github.com/lorenzotricaricoo/Trama/issues/122),
  [#123](https://github.com/lorenzotricaricoo/Trama/issues/123)), and the spacing of
  the collapsed sidebar ([#134](https://github.com/lorenzotricaricoo/Trama/issues/134)).

## [0.1.0] - 2026-11-28

Phase 1 complete: record, transcribe and summarize meetings, write notes and find
everything again, all on the Mac. It is not notarized: see [Install](README.md#install)
for the first launch. Installing it over 0.1.0-alpha.1 keeps the library.

### Added

- **Onboarding** on a new install: accent, meeting language, microphone and system audio
  permissions, AI provider, transcription model, menu bar and shortcut. Every step can be
  postponed, and ⌘K › _Set up Trama_ opens it again
  ([#38](https://github.com/lorenzotricaricoo/Trama/issues/38)).
- **Menu bar item**: record and stop, new note, what is being processed and the latest
  meetings. Closing the window leaves Trama running in the menu bar, recording and
  processing included; the Mac does not go to sleep meanwhile. A **global shortcut**
  (⌥⌘R, configurable) starts and stops a recording from any app, Trama can **open at
  login**, and quitting during a recording or while a meeting is processed asks first
  ([#32](https://github.com/lorenzotricaricoo/Trama/issues/32)).
- **Sources and search**: every meeting and note in one list, filtered by kind;
  full-text search across transcripts, summaries, notes taken during the call and
  notes, which opens a meeting at the minute something was said. The command bar
  searches too ([#35](https://github.com/lorenzotricaricoo/Trama/issues/35)).
- **Home** with the latest meetings, the recent notes and what is being processed.
- **Import Markdown files** as notes: drop them on the window, ⌘O, the File menu or the
  command bar ([#57](https://github.com/lorenzotricaricoo/Trama/issues/57)).
- **Audio retention**: meeting audio is deleted after the period chosen in Settings ›
  Data; the transcript, summary and notes stay
  ([#37](https://github.com/lorenzotricaricoo/Trama/issues/37)).
- **Native menu bar** listing the app's commands with their shortcuts
  ([#56](https://github.com/lorenzotricaricoo/Trama/issues/56)).
- **App icon** _Ordito_; while Trama is open the Dock icon follows the accent colour
  ([#62](https://github.com/lorenzotricaricoo/Trama/issues/62)).

### Fixed

- Install steps for the Gatekeeper block on the `.dmg`.

## [0.1.0-alpha.1] - 2026-11-28

First pre-release of phase 1, for trying Trama on real meetings. It is not notarized:
see [Install](README.md#install) for the first launch. Search, the Home, onboarding,
the menu bar and audio retention are not there yet.

### Added

- **Meeting recording** on two aligned tracks, the microphone and the system audio, with
  a recording window showing the timer, the levels and notes taken during the call
  ([#31](https://github.com/lorenzotricaricoo/Trama/issues/31)).
- **Local transcription** of both tracks into one timeline, in the background with
  progress; the model (about 2.5 GB) is downloaded from the settings, with resume and
  checksum.
- **Title and summary** generated by the AI provider chosen for the task, with key
  points tied to the moment they were said.
- **Meeting page**: the summary and its key points, editable; the transcript; a player
  for both tracks that jumps to a key point or a line; rename, copy the summary, retry
  a failed transcription ([#33](https://github.com/lorenzotricaricoo/Trama/issues/33)).
- **Markdown notes** with automatic saving.
- **Settings**: language, appearance, recording devices, transcription model, AI
  providers (keys kept in the macOS Keychain) and data.
- **App shell** with sidebar and command bar, in Italian and English.

[0.2.1]: https://github.com/lorenzotricaricoo/Trama/releases/tag/v0.2.1
[0.2.0]: https://github.com/lorenzotricaricoo/Trama/releases/tag/v0.2.0
[0.1.0]: https://github.com/lorenzotricaricoo/Trama/releases/tag/v0.1.0
[0.1.0-alpha.1]: https://github.com/lorenzotricaricoo/Trama/releases/tag/v0.1.0-alpha.1
