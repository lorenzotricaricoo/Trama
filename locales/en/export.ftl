# The Markdown files of an export (#388): a meeting, a note, a project page and a person
# page, saved one at a time or in the export of the library. The core writes them, so
# these are the headings and the words inside the files, not the interface.

export-date = Date
export-duration = Duration
export-projects = Projects
export-people = People
export-role = Role
export-also-called = Also called
export-archived = Archived project.
export-summary = Summary
export-key-points = Key points
export-from-meeting = Found in this meeting
export-from-note = Found in this note
export-from-document = Found in this document
export-transcript = Transcript
export-no-transcript = No transcript yet.
export-text = Text
export-original = Original file
export-overview = Overview
export-description = Description
export-decisions = Decisions
export-requirements = Requirements
export-actions = Actions
export-questions = Open questions
export-less-certain = Less certain (mentioned, not confirmed)
export-mentions = Where they are mentioned
export-sources = Sources
export-you = You
export-due = due { $date }
export-decided = decided { $date }
# The page of a PDF a quote is on.
export-page = p. { $page }
export-owner = owner: { $name }
export-item-kind = { $kind ->
    [decision] Decision
    [action] Action
    [requirement] Requirement
   *[openQuestion] Open question
}
export-item-state = { $state ->
    [open] open
    [done] done
    [dropped] dropped
    [active] in force
    [replaced] replaced
   *[answered] answered
}
export-source-kind = { $kind ->
    [meeting] meeting
    [document] document
   *[note] note
}
export-untitled-meeting = Meeting of { $date }
export-untitled-note = Untitled note
