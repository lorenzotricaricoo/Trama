# Desktop app interface (frontend).

-brand = Trama

# A message that names something of one system (the Mac, the Trash, the Keychain) selects
# on `$platform`: `macos`, `windows` or `linux`. The default branch, `*[other]`, is the
# Mac's text, so the Mac reads as it always did; `[windows]` is the Windows wording. The
# whole message is branched, not pieces of it.

## Sidebar

sidebar-label = Sidebar
sidebar-collapse = Collapse sidebar
sidebar-expand = Expand sidebar
nav-label = Main
nav-home = Home
nav-ask = Ask
nav-sources = Sources
nav-settings = Settings
record-meeting = Record meeting
record-stop-meeting = Stop recording
# Sidebar button while recording.
record-in-progress-short = Recording · { $clock }
record-show-panel = Show the recording window

## Recording window

record-panel-label = Recording window
record-in-progress = Recording
# Follows the shortcut that starts and stops a recording.
record-stop-hint = to stop
record-track-me = Me
record-track-others = Others
record-note-placeholder = Type a note: it sticks to the minute
record-note-label = Note
record-notes-label = Notes
record-note-failed = Note not saved: the text is back in the field, try again.
# A note already taken. $at is its moment in the recording, as the clock shows it (01:05).
record-note-edit = Edit the note at { $at }
record-note-delete = Delete the note at { $at }
record-note-edit-field = Note at { $at }
# In the field of a note being edited, once it is empty: an empty note is not saved.
record-note-edit-empty = Esc keeps the old text
record-note-save = Save the change
record-note-cancel = Cancel the change
record-note-edit-failed = Change not saved: your text is still here, try again.
record-note-delete-failed = Note not deleted, try again.
# Until the recording stops.
record-note-deleted = Note at { $at } deleted
record-note-undo = Undo
record-note-undo-failed = Note not restored, try again.
record-reduce = Reduce
record-expand = Expand
record-stop = Stop
record-stopping = Stopping…
record-notice-microphone-silent = No sound from the microphone: check that it is on and not muted.
record-notice-system-audio-silent = { $platform ->
    [windows] No audio from the others: check that the call plays on the default sound output in Settings › System › Sound.
   *[other] No audio from the others: check the System Audio Recording permission in System Settings.
}
record-notice-interrupted = Audio device lost: reconnecting, the recording goes on.
record-notice-frames-dropped = { $platform ->
    [windows] The computer is under load: a few moments of audio may be missing.
   *[other] The Mac is under load: a few moments of audio may be missing.
}
record-notice-write-failed = Cannot write the audio: the disk may be full.
record-notice-track-size-limit = The recording reached the longest length of a track.
# The panel after the recording stopped by itself. $clock is the time recorded, as 12:34.
record-failed-title = Recording stopped
record-failed-capture = Something went wrong while saving the audio, so the recording stopped at { $clock }.
record-failed-generic = Something went wrong ({ $code }), so the recording stopped at { $clock }.
record-failed-saved = Everything recorded until then is saved, and the meeting is being transcribed.
record-failed-kept = Everything recorded until then is kept: you can transcribe it from the meeting's page.
record-failed-again = To go on, start a new recording.
record-close = Close

## Recording errors

record-error-microphone-denied = { $platform ->
    [windows] { -brand } cannot use the microphone: turn on “Let desktop apps access your microphone” in Settings › Privacy & security › Microphone.
   *[other] { -brand } cannot use the microphone: allow it in System Settings → Privacy & Security → Microphone.
}
record-error-microphone-restricted = { $platform ->
    [windows] The microphone is blocked by a policy on this computer.
   *[other] The microphone is blocked by a policy on this Mac.
}
record-error-no-input-device = No microphone connected.
record-error-device-open-failed = Cannot open the audio device. Reconnect it and try again.
record-error-open-settings = Open Settings
record-error-system-audio-denied = { $platform ->
    [windows] { -brand } cannot record the others' audio: the sound output could not be opened.
   *[other] { -brand } cannot record the others' audio: allow System Audio Recording in System Settings → Privacy & Security.
}
record-error-system-audio-unavailable = { $platform ->
    [windows] Cannot record the computer's audio: no audio output available.
   *[other] Cannot record the Mac's audio: no audio output available.
}
record-error-write-failed = Cannot write the audio: the disk may be full.
record-error-track-size-limit = The recording went past the longest length of a track.
record-error-storage-failed = Cannot save the meeting in the library.
record-error-already-recording = A recording is already running.
record-error-capture-failed = The recording could not start. Try again.
record-error-stopped-at-start = The recording stopped as soon as it started: the recording window says what was saved.
record-error-generic = The recording failed ({ $code }).

## The panel that the icon opens, in the notification area of Windows and in the menu bar of macOS. Its record button, New note, what a meeting being processed is doing, the latest meetings and Settings use the messages of the app.

# The name of the panel: read by a screen reader, and the title of its window.
tray-panel-label = { -brand } quick menu
# Above the meetings being transcribed or summarized.
tray-panel-processing = Processing
# A meeting whose transcription or summary failed and waits to be tried again.
tray-panel-retrying = Will try again
tray-panel-open = Open { -brand }
tray-panel-quit = Quit { -brand }

## Top bar and notices

back = Back
forward = Forward
# The window's own buttons, drawn by the app on Windows. They say what Windows says.
window-minimize = Minimize
window-maximize = Maximize
# Back to the size the window had before it was maximized.
window-restore = Restore down
window-close = Close
notice-close = Close
job-transcribe = Transcribing
job-summarize = Summarizing
job-delete_audio = Deleting audio
job-curate = The curator is reading
job-maintain = The curator is tidying up
job-write_page = The curator is writing a page
job-embed = Indexing the library
job-queued = Waiting
# The curator's sources wait for its model (Settings › Providers and models).
job-waiting-curator-model = Curator paused: no model chosen
# The top bar's pill when nothing runs but something failed (also before a restart); it opens the list.
job-failed-count = { $count ->
    [one] One task failed
   *[other] { $count } tasks failed
}
# The list the pill opens: what runs, waits and failed in the background.
job-pop-title = Background work
# The curator reads the sources recorded before it, oldest first (read or given up on, of all).
job-backlog = Reading earlier sources: { $done } of { $total }
# The progress of the earlier sources could not be read; a button reads it again.
job-backlog-failed = Couldn’t read the curator’s progress.
# The same, paused until next month or until the budget is raised (Settings › Providers and models › Usage and budget).
job-backlog-paused-budget = Budget reached: earlier sources paused at { $done } of { $total }
# Further background jobs after the one shown.
job-more = +{ $count }

## Cancelling a job (#200)

# The button that stops a queued or running job, where the job is shown.
job-cancel-label = Cancel
# The button that queues a cancelled job again, in the place of Cancel.
job-retry-label = Try again
# Shown beside Cancel when the job could not be cancelled; the button stays to try again.
job-cancel-failed = Couldn’t cancel.
# Shown beside Try again when the job could not be queued again.
job-retry-failed = Couldn’t start it again.
# Buttons beside a failure that open the section of Settings that fixes it (#353).
failure-fix-providers = Open Providers and models
failure-fix-transcription-model = Download the model
failure-fix-budget = Raise the budget
# The technical code of a failure, quietly under its message.
failure-code = Code: { $code }
# A meeting page, once its transcription was cancelled.
job-cancelled-transcribe = Transcription cancelled
# A meeting page, once its summary was cancelled.
job-cancelled-summarize = Summary cancelled
# Under "Transcription cancelled": the recording's audio is still there to transcribe.
meeting-cancelled-audio-kept = Recording audio saved.
# The list of background work the user can stop, on Home and in Settings.
activity-title = Activity
activity-empty = Nothing is running in the background.
activity-load-failed = Couldn’t read what is running.
# A job waiting for its turn.
activity-queued = Queued
# A running job whose progress is not known yet.
activity-running = Running
# The page of a person with no name yet (the user).
activity-page-untitled = Untitled page
# What each job does, before the name of what it works on ("Transcribing · Design review").
activity-task-transcribe = Transcribing
activity-task-summarize = Summarizing
activity-task-curate = Curator reading
activity-task-write_page = Writing page
activity-task-delete_audio = Deleting audio
activity-task-maintain = Curator tidying up
activity-task-embed = Indexing the library
# The jobs that failed (also before a restart), in the list the top bar's pill opens; each has Try again.
activity-failed-title = Failed
activity-failed = Failed

## Command bar

command-open = Commands
command-bar-label = Command bar
command-input = Search or type a command
command-group-navigate = Go to
command-group-actions = Actions
# Opens the Actions screen on the user's own (#377).
command-my-actions = My actions
command-group-projects = Projects
command-group-people = People
command-group-items = Found by the curator
command-group-sources = In your sources
command-empty-title = No results
command-empty-body = Try the name of a project, a person or a meeting.
command-search-failed-all = Couldn’t search.
command-search-failed = Couldn’t search everything: some results may be missing.
# Above the results when nothing had every word typed and the search took any of them.
command-some-words = Results for some of your words.
# Next to a project found by the search.
command-hint-project = Project
# Under a project or a person found by another of their names.
command-also-called = also called { $name }
command-item-decision = Decision
command-item-action = Action
command-item-requirement = Requirement
command-item-question = Open question
command-hint-move = to move
command-hint-run = to run
command-hint-close = to close
# Label of the Escape key in hint chips.
key-escape = esc

## Screens

welcome-title = Welcome to { -brand }
home-empty-title = Your overview starts here
home-load-failed = Couldn’t read the library.
home-load-failed-body = Your meetings, notes and documents are still there. Try again in a moment.
home-sources-failed = Couldn’t read the latest sources.
home-curator-failed = Couldn’t read what the curator did.
home-empty-body = Your latest meetings and recent notes will appear here. Start by recording a meeting or writing a note.
sources-description = Meetings, notes and documents, kept as you brought them.
sources-empty-title = Everything you bring into { -brand } lands here
sources-empty-body = Record a meeting, write a note or drop Markdown, text, Word or PDF files here to start.
home-title = Overview
home-latest-meetings = Latest meetings
home-all-sources = All sources
home-no-meetings = No meetings yet.
home-recent-notes = Recent notes
home-no-notes = No notes yet.
home-sum-meetings = { $count ->
    [one] meeting this week
   *[other] meetings this week
}
home-sum-actions = { $count ->
    [one] open action
   *[other] open actions
}
home-sum-doubts = { $count ->
    [one] doubt to resolve
   *[other] doubts to resolve
}
# The band at the top of Home (#387): what is late or due this week, the curator's question
# that waits, the work that failed. Shown only when it has something.
home-needs = Needs you
home-needs-actions = My actions
# Under the actions the band lists, the others due: it opens the Actions screen.
home-needs-more = { $count ->
    [one] and 1 more
   *[other] and { $count } more
}
home-needs-doubt = { $count ->
    [one] The curator has a question
   *[other] The curator has { $count } questions
}
# Beside it, the source of the first question.
home-needs-doubt-source = about { $source }
# Under a meeting of the latest, what the curator found in it.
home-meeting-decisions = { $count ->
    [one] 1 decision
   *[other] { $count } decisions
}
home-meeting-actions = { $count ->
    [one] 1 action
   *[other] { $count } actions
}
# Beside Undo on a change of the curator: opens where it read it.
home-change-source = Source
home-change-source-label = Open where the curator read it: { $source }
home-doubts = Curator's doubts
home-doubts-waiting = { $count } waiting
home-doubts-skipped = { $count } skipped
home-doubts-none = none
home-doubts-more = { $count ->
    [one] See the evidence and the other doubt →
   *[other] See the evidence and the other { $count } doubts →
}
home-doubts-evidence = See the evidence →
home-doubts-done-title = That's all for now
home-doubts-skipped-body = { $count ->
    [one] 1 skipped doubt is waiting in Doubts.
   *[other] { $count } skipped doubts are waiting in Doubts.
}
home-doubts-clear-title = All in order
home-doubts-clear-body = The curator has no other questions.
home-doubt-answered = Answered: { $answer }
home-changes = Curator's changes
home-changes-meta = every change can be undone
home-changes-empty-title = No recent changes
home-changes-empty-body = When the curator files something, you see it here.
# The folded row of the changes about less certain items (ADR 0010). Separate from the
# item lists' less-certain-* so languages with gender can agree with "changes".
home-less-certain-more = { $count } more, less certain
# The folded row when no change is about a confident item.
home-less-certain-only = { $count } less certain
# The row once open, above the changes about less certain items.
home-less-certain-open = Less certain · { $count }
# Under those changes, when there are more than are listed.
home-less-certain-listed = Showing the latest { $count }
home-active-projects = Active projects
home-all-projects = All
home-no-projects = No projects yet: the curator proposes them in Doubts.
home-project-news = { $count ->
    [one] 1 new
   *[other] { $count } new
}
home-recent-people = Recent people
home-all-people = All
home-no-people = Nobody yet: the curator lists the people your sources mention.
sources-search = Search sources
sources-search-clear = Clear the search
sources-filter = Show
sources-filter-all = All
sources-filter-meetings = Meetings
sources-filter-notes = Notes
sources-filter-documents = Documents
sources-filter-without-project = Without project
sources-project-filter = Project
sources-project-any = All projects
sources-count = { $count ->
    [one] 1 source
   *[other] { $count } sources
}
sources-results = { $count ->
    [one] 1 result
   *[other] { $count } results
}
sources-results-label = Search results
sources-column-title = TITLE
sources-column-projects = PROJECTS
sources-column-when = WHEN
sources-column-length = LENGTH
sources-none-of-kind = Nothing of this kind yet.
sources-load-failed = Couldn’t read the sources.
sources-search-failed = Couldn’t search the sources.
sources-more-failed = Couldn’t read more sources.
sources-none-without-project = Every source belongs to a project.
sources-none-in-project = Nothing of this kind in this project.
# In the projects column, for a source that belongs to none.
sources-no-project = no project
# More projects than the chips shown.
sources-projects-more = +{ $count }
sources-no-results = Nothing found for “{ $query }”
sources-no-results-body = Try another word, or clear the filters.
sources-reset = Clear filters
# A timestamp button next to a passage found in a meeting.
sources-open-at = Open at { $time }: { $text }
# Before a passage found in the summary of a meeting or a note.
sources-hit-summary = In the summary
# Above the results when no source had every word typed and the search took any of them.
sources-some-words = No source has every word: these have some of them.
sources-more = Show more
# Length of a meeting in lists.
source-duration = { $minutes } min
source-status-recording = Recording
source-status-processing = Processing
source-status-failed = Failed

## Notes

note-new = New note
note-title = Note
note-editor-label = Note text
note-placeholder = Start writing. Markdown works: # for a heading, - for a list.
# Shown next to the editor; notes save on their own.
note-status-idle = Saved automatically
note-status-saving = Saving…
note-status-saved = Saved
note-status-error = Not saved yet: trying again.
note-untitled = Untitled note
note-title-label = Note title
note-title-placeholder = Untitled
note-status-saved-at = Saved at { $time }
note-mode-label = View
note-mode-write = Write
note-mode-split = Side by side
note-mode-read = Preview
note-format-label = Formatting
note-format-heading = Heading
note-format-bold = Bold
note-format-italic = Italic
note-format-bullets = Bulleted list
note-format-numbers = Numbered list
note-format-todo = To-do
note-format-quote = Quote
note-format-code = Code
note-format-link = Link
note-preview-empty = Nothing to preview yet. Switch to Write to start.
note-stats = { $count ->
    [one] 1 word
   *[other] { $count } words
} · { $minutes } min read
note-stats-empty = No words yet
note-front-matter = Properties
note-link-failed = This link can't be opened.
note-load-failed-title = This note can’t be opened
note-load-failed-body = It may have been moved to the trash.
note-load-failed-error = It could not be read just now.

## A document (#433): the text read from a file someone else wrote, and the file.
document-title = Document
document-title-label = Document title
document-title-failed = The title wasn’t saved ({ $code }).
document-load-failed-title = This document can’t be opened
document-load-failed-body = It may have been moved to the trash.
document-load-failed-error = It could not be read just now.
# $format: `docx` or `pdf`.
document-format = { $format ->
    [pdf] PDF
   *[docx] Word document
}
document-size-kb = { $size } KB
document-size-mb = { $size } MB
document-pages = { $count ->
    [one] 1 page
   *[other] { $count } pages
}
document-open-original = Open the original
document-original-failed = The original file can’t be opened.
document-read-only = The text read from the file. It can’t be edited here.
document-text-label = Text of the document
# $date: the day the document was imported.
document-imported = Imported on { $date }
document-passage-gone = This passage is no longer in the document.
# The button of a read that failed: reads again.
read-retry = Try again
sources-list-label = Sources
# Shown when quitting is cancelled because a note could not be saved.
quit-unsaved = A note is not saved yet, so { -brand } stayed open. Quit again within 30 seconds to quit anyway.

## Import of Markdown and text files as notes

import-notes = Import notes…
import-dialog-title = Import notes and documents
import-dialog-filter = Markdown, text, Word and PDF files
# Shown over the window while files are dragged onto it.
import-drop-title = Drop to import as notes
import-drop-body = Each Markdown or text file becomes a note, each Word file or PDF a document. Folders work too.
# $kind: `note` or `document`.
import-done-one = Imported “{ $title }”.
# $list: what arrived, counted (import-count-*); $documents: how many documents.
import-done = Imported { $list }.
import-count-notes = { $count ->
    [one] 1 note
   *[other] { $count } notes
}
import-count-documents = { $count ->
    [one] 1 document
   *[other] { $count } documents
}
import-count-both = { $notes } and { $documents }
import-none = No notes imported.
# A few file names, then how many others: “a.md, b.md and 3 more”.
import-files-more = { $names } and { $count } more
import-skip-unsupported = { $count ->
    [one] { $files } can't be imported: { -brand } imports Markdown, text, Word (.docx) and PDF files.
   *[other] { $files } can't be imported: { -brand } imports Markdown, text, Word (.docx) and PDF files.
}
import-skip-not_text = { $count ->
    [one] { $files } isn't text { -brand } can read (UTF-8 or UTF-16).
   *[other] { $files } aren't text { -brand } can read (UTF-8 or UTF-16).
}
import-skip-too_large = { $count ->
    [one] { $files } is larger than { $limit }.
   *[other] { $files } are larger than { $limit }.
}
import-skip-document_too_large = { $count ->
    [one] { $files } is larger than { $limit }.
   *[other] { $files } are larger than { $limit }.
}
import-skip-too_long = { $count ->
    [one] { $files } has more text than { -brand } reads at once.
   *[other] { $files } have more text than { -brand } reads at once.
}
import-skip-encrypted = { $count ->
    [one] { $files } is protected by a password: save a copy without it, and import that.
   *[other] { $files } are protected by a password: save a copy without it, and import that.
}
import-skip-no_text = { $count ->
    [one] { $files } has no text in it.
   *[other] { $files } have no text in them.
}
import-skip-damaged = { $count ->
    [one] { $files } is damaged, or isn't really a Word document.
   *[other] { $files } are damaged, or aren't really Word documents.
}
import-skip-pdf_damaged = { $count ->
    [one] { $files } is damaged, or isn't really a PDF.
   *[other] { $files } are damaged, or aren't really PDFs.
}
import-skip-pdf_no_text = { $count ->
    [one] { $files } has no text in it that could be read, only images of pages.
   *[other] { $files } have no text in them that could be read, only images of pages.
}
import-skip-pdf_no_ocr = { $count ->
    [one] { $files } is made of scanned pages, and this computer has no text recognition to read them.
   *[other] { $files } are made of scanned pages, and this computer has no text recognition to read them.
}
import-skip-pdf_reader_failed = { $count ->
    [one] { $files } can't be read: reading it stopped halfway, so the file may be damaged.
   *[other] { $files } can't be read: reading them stopped halfway, so the files may be damaged.
}
import-skip-pdf_timed_out = { $count ->
    [one] { $files } took too long to read and was left out.
   *[other] { $files } took too long to read and were left out.
}
# After the import notice: a PDF imported with some pages that are only images (scans).
import-empty-pages = { $count ->
    [one] One page of “{ $title }” has no text that could be read: the rest was imported.
   *[other] { $count } pages of “{ $title }” have no text that could be read: the rest was imported.
}
import-ocr-pages = { $count ->
    [one] One page of “{ $title }” was read from its image, so its text may have mistakes.
   *[other] { $count } pages of “{ $title }” were read from their image, so their text may have mistakes.
}
import-skip-unreadable = { $count ->
    [one] { $files } can't be read.
   *[other] { $files } can't be read.
}
import-skip-duplicate = { $count ->
    [one] { $files } is already in { -brand }.
   *[other] { $files } are already in { -brand }.
}
import-skip-too_many = { $count ->
    [one] 1 more file was left out: at most { $max } at a time.
   *[other] { $count } more files were left out: at most { $max } at a time.
}
import-failed = The notes couldn't be imported ({ $code }).

## Meeting

meeting-title = Meeting
source-kind-meeting = Meeting
# Title of a meeting until the summary gives one.
meeting-untitled = Meeting of { $date }
meeting-missing = Meeting not found
meeting-load-failed-title = Cannot open this meeting
meeting-load-failed-body = Something went wrong while reading it.
meeting-reload-failed = Cannot read the meeting again.
meeting-minutes = { $count ->
    [one] 1 minute
   *[other] { $count } minutes
}
meeting-recording = Recording
meeting-show-panel = Show the window
meeting-queued = Waiting for transcription
meeting-transcribing = Transcribing
meeting-summarizing = Summarizing
meeting-retry = Try again
meeting-retry-failed = Cannot try again right now.
meeting-summary = Summary
meeting-summary-none = No summary.
meeting-summary-failed = The summary failed: the transcript is ready anyway.
# Why the summary failed or waits, beside the button that fixes it (#353).
failure-summary-no-model = No model is chosen for summaries: choose one in Providers and models.
failure-summary-provider = The provider refused the summary. Check its key and model in Providers and models, then try again.
failure-summary-budget = This month’s budget is used up, so the summary waits. Raise the budget to write it now.
meeting-summary-generate = Generate summary
meeting-transcript = Transcript
meeting-transcript-pending = The transcript shows here once it is ready.
meeting-note = Note
meeting-title-label = Meeting title
meeting-rename-failed = Cannot rename the meeting right now.
meeting-copy-summary = Copy summary
meeting-summary-copied = Summary copied.
meeting-copy-failed = Cannot copy the summary.
# Saving a meeting, a note, a project or a person page as a Markdown file (#388).
save-markdown = Save as Markdown…
save-markdown-title = Save as Markdown
save-markdown-filter = Markdown
save-markdown-saved = Saved as { $name }.
save-markdown-failed = Cannot save the file. Check that you can write in that folder, then try again.
meeting-summary-generated = generated · editable
meeting-summary-edited = edited by you
meeting-edit = Edit
meeting-save = Save
meeting-cancel = Cancel
meeting-summary-body-label = Summary text
meeting-key-points = Key points
meeting-key-point-label = Key point { $n }
meeting-key-point-remove = Remove the key point
meeting-key-point-add = Add a key point
meeting-summary-save-failed = Cannot save the summary right now.
meeting-jump = Go to { $time }
meeting-player = Meeting audio
meeting-play = Play
meeting-pause = Pause
meeting-position = Position
meeting-audio-failed = Cannot play the audio.
meeting-audio-deleted = audio not kept · setting “{ $setting }”
meeting-audio-deleted-plain = audio not kept
meeting-error-model-missing = The transcription model is not downloaded: download it and try again.
meeting-error-no-audio = The meeting has no audio to transcribe.
meeting-error-audio-missing = The meeting's audio is gone.
meeting-error-audio-invalid = The meeting's audio cannot be read.
meeting-error-language-unsupported = The model does not support the meeting's language.
meeting-error-cancelled = Transcription cancelled.
meeting-error-recording-interrupted = The app closed while recording: the audio may be incomplete.
meeting-error-recording-interrupted-no-audio = The app closed while recording, before it saved enough audio to transcribe.
# On a meeting transcribed after the app closed unexpectedly while recording it.
meeting-recording-cut-short = This recording was interrupted: what was captured is transcribed.
meeting-error-write-failed = The recording was not saved in full: the disk may be full.
meeting-error-storage-failed = The recording could not be saved in the library. Its audio is kept: try again.
meeting-error-storage-failed-no-audio = The recording could not be saved in the library.
meeting-error-generic = The transcription failed.
