## The trash (issue #115): moving a meeting, a note or a document there, restoring it,
## deleting it for good. $kind is `meeting`, `note` or `document`.

trash-move = Move to trash
trash-moved = “{ $name }” moved to the trash
trash-undo = Undo
trash-restored = “{ $name }” is back in Sources
trash-failed = Couldn’t move it to the trash ({ $code }).
trash-restore-failed = Couldn’t restore it ({ $code }).
# A meeting that records or is transcribed can't go to the trash.
trash-refused-recording = A meeting can’t go to the trash while it’s recording. Stop the recording first.
trash-refused-transcribing = A meeting can’t go to the trash while it’s being transcribed. Wait for it to finish, or cancel the transcription.
trash-blocked-recording = Stop the recording first
trash-blocked-transcribing = Wait for the transcription

# The "…" menu of a meeting or a note, and the context menu of a row in Sources.
source-menu = More actions
source-menu-open = Open

# ⌘K, on the page of a meeting or a note.
command-trash-meeting = Move this meeting to the trash
command-trash-note = Move this note to the trash
command-trash-document = Move this document to the trash

# The Trash filter of Sources.
sources-filter-trash = Trash
sources-trash-label = Sources in the trash
# $days: how many days a source stays in the trash, as the core says.
sources-trash-note = { $days ->
    [one] Sources stay in the trash for 1 day, then they’re deleted for good. Meanwhile what only they backed is hidden from projects and people, and it comes back if you restore them.
   *[other] Sources stay in the trash for { $days } days, then they’re deleted for good. Meanwhile what only they backed is hidden from projects and people, and it comes back if you restore them.
}
# The same note while the days are not known (still reading them, or the read failed).
sources-trash-note-unknown = Sources stay in the trash for a while, then they’re deleted for good. Meanwhile what only they backed is hidden from projects and people, and it comes back if you restore them.
sources-trash-empty = The trash is empty.
sources-trash-failed = Couldn’t read the trash.
sources-trash-retry = Try again
sources-trash-column-moved = MOVED
sources-trash-column-goes = DELETED FOR GOOD
trash-goes-in = { $days ->
    [0] today
    [one] in 1 day
   *[other] in { $days } days
}
trash-row-label = { $name }, moved { $when }, deleted for good { $goes }
trash-restore = Restore
trash-restore-label = Restore “{ $name }”
trash-delete = Delete for good
trash-delete-label = Delete “{ $name }” for good
trash-delete-title = Delete “{ $name }” for good?
trash-delete-body = { $kind ->
    [meeting] The meeting, its transcript and its audio are deleted now, with what only it backed in projects and people.
    [document] The document, its text and the copy of its file are deleted now, with what only it backed in projects and people.
   *[note] The note and all its versions are deleted now, with what only it backed in projects and people.
} This can’t be undone.
trash-delete-confirm = Delete for good
trash-deleted = “{ $name }” deleted for good
trash-delete-failed = Couldn’t delete it ({ $code }).

# The history of a page: a change the curator made because a source changed state.
history-reason-sourceTrashed = source in the trash
history-reason-sourceRestored = source restored
history-reason-sourcePurged = source deleted for good
history-reason-sourceEdited = source edited
history-reason-with-source = { $reason }: { $source }
