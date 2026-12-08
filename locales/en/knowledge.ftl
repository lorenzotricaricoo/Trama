# Projects and people: the knowledge pages of phase 2 (frontend).

nav-projects = Projects
# The projects of the sidebar could not be read: the row reads them again.
nav-projects-failed = Couldn’t read the projects. Try again.
person-me = You
# Beside the user's name in the People list.
person-you-tag = you

## Projects list

projects-title = Projects
projects-desc = Created and kept up to date by the curator from your sources.
projects-empty-title = No projects yet
projects-empty-body = The curator proposes a project when your sources talk about one. Once you confirm it, it shows here and in the sidebar.
projects-load-failed = Couldn’t read the projects.
projects-reload-failed = Couldn’t read the projects again: this list may be out of date.
# Under a number on a project card.
projects-stat-decisions = { $count ->
    [one] decision
   *[other] decisions
}
projects-stat-open-actions = { $count ->
    [one] open action
   *[other] open actions
}
projects-stat-sources = { $count ->
    [one] source
   *[other] sources
}
project-archived = Archived

## Project page

project-title = Project
project-kicker = Project · created { $created } · updated { $updated }
project-name-label = Project name
project-history = History
project-copy-brief = Copy brief
project-more = More actions
project-rename = Rename
project-merge = Merge into another project…
project-overview = Overview
# Below the overview written by the curator.
project-overview-meta = written by the curator from { $sources ->
    [one] 1 source
   *[other] { $sources } sources
} · updated { $date }
project-overview-hint = a number opens its source at the minute or passage quoted
overview-updating = being updated with the latest sources
overview-versions = { $count ->
    [one] 1 version
   *[other] { $count } versions
}
# Why a project or a person has no overview yet.
overview-no-model = No overview yet: choose a model for Pages in Settings › Providers and models, and the curator writes one, with a citation for every statement.
overview-writing = The curator is writing the overview from the latest sources.
overview-empty-project = No overview yet: the curator writes one once this project's sources hold decisions, requirements or actions.
overview-empty-person = No overview yet: the curator writes one once the sources mention this person or give them actions.
# The version history of an overview.
# A page whose sources are all gone keeps its earlier versions.
overview-nothing-left = Nothing left to say for now: what this overview was written from is gone. The curator writes a new one when new sources arrive.
overview-versions-title = Versions of the overview of { $name }
overview-versions-heading = Versions of the overview
overview-versions-list = Versions
overview-version = Version { $number }
overview-version-current = current
overview-version-statements = { $count ->
    [one] 1 statement
   *[other] { $count } statements
}
overview-version-written = written by { $model } · { $date }
overview-version-gone = Every source this version cited is in the trash.
overview-version-empty = Nothing was left to say when this version was written.
overview-versions-failed = The versions cannot be read. Try again.
overview-versions-close = Close
project-decisions = Decisions
project-no-decisions = No decisions yet.
project-requirements = Requirements
project-no-requirements = No requirements yet.
project-actions = Actions
project-actions-count = { $open } open · { $closed } closed
project-no-actions = No actions for now.
# The filters of a project's actions (#356).
project-actions-filter = Show actions
project-actions-filter-all = All
project-actions-filter-mine = Mine
project-actions-filter-overdue = Overdue
project-actions-owner = Owner
project-actions-owner-any = Any owner
# Beside the filters when one narrows the list: how many actions it shows, of all of them.
project-actions-shown = { $total ->
    [one] { $shown } of 1 action
   *[other] { $shown } of { $total } actions
}
# A filter that keeps no action.
project-actions-none-mine = Nothing here is in your name.
project-actions-none-overdue = Nothing is overdue.
project-actions-none-owner = Nothing here is in the name of { $name }.
project-questions = Open questions
project-question-since = since { $date }
project-aside = People, sources and timeline
project-notes = Notes for the curator
project-note-taken = the curator takes it into account
project-note-by-you = by you · { $date }
project-people = People
project-no-people = Nobody mentioned yet.
project-sources = Sources
project-no-sources = No sources yet.
project-timeline = Timeline
project-timeline-decided = decided: { $text }
project-timeline-created = project created
project-load-failed-title = Cannot open this project
project-load-failed-body = It may have been removed. Its sources are still in Sources.
project-load-failed-error = It could not be read just now. Its sources are still in Sources.
project-load-failed-retry = Try again

## Less certain items (ADR 0010): what the curator recorded below its threshold, folded
## under the confident items of a list.

# The folded row under the confident items of a list.
less-certain-more = { $count } more, less certain
# The folded row of a list with no confident item.
less-certain-only = { $count } less certain
# The row once open, above the less certain items.
less-certain-open = Less certain · { $count }
# Next to a search result that is less certain.
less-certain-hint = less certain
# Beside a count of confident items (a card, a tile, the header of Home), when the
# list also holds some that are less certain (#336). Never shown for none.
less-certain-count = +{ $count } less certain
# The same for a count of requirements (masculine in Italian).
less-certain-count-requirements = +{ $count } less certain

## Editing a project

project-style-title = Icon and colour · { $name }
project-style-open = Change the icon and colour of { $name }
project-style-icon = Icon
project-style-color = Colour
project-icon-globe = Globe
project-icon-cloud = Cloud
project-icon-handshake = Handshake
project-icon-rocket = Rocket
project-icon-compass = Compass
project-icon-cube = Cube
project-icon-lightning = Lightning
project-icon-flask = Flask
project-icon-shield = Shield
project-icon-chart = Chart
project-icon-book = Book
project-icon-puzzle = Puzzle
project-color-coral = Coral
project-color-azure = Azure
project-color-violet = Violet
project-color-green = Green
project-color-amber = Amber
project-color-pink = Pink
project-renamed = Project renamed “{ $name }”
project-restyled = Icon and colour of “{ $name }” changed
project-merged = “{ $name }” merged into “{ $into }”
project-edit-failed = The change was not saved. Try again.
project-merge-title = Merge “{ $name }” into another project
project-merge-body = Its decisions, actions and sources move to the project you choose, and “{ $name }” becomes one of its other names. You can undo it.
project-merge-into = Into
project-brief-copied = Brief of { $name } copied: paste it into Claude
project-brief-failed = Cannot copy the brief.
merge-choose = Choose…
merge-confirm = Merge

## People

nav-people = People
people-title = People
people-desc = Who shows up in your sources, with what you said to each other.
people-list = People
people-empty-title = Nobody yet
people-load-failed = Couldn’t read the people.
people-reload-failed = Couldn’t read the people again: this list may be out of date.
people-empty-body = The curator adds the people your meetings, notes and documents mention. They show here, with their actions and where they were mentioned.
person-name-label = Name of the person
person-aliases = Also called { $aliases }
# A number above each label, in the header of a person.
person-stat-meetings = { $count ->
    [one] meeting together
   *[other] meetings together
}
person-stat-open-actions = { $count ->
    [one] open action
   *[other] open actions
}
person-projects = Projects
person-no-projects = Not in a project yet.
person-actions = Actions
person-actions-count = { $open } open
person-no-actions = No actions in their name.
person-mentions = Recent mentions
person-no-mentions = No quotes mention them yet.
# The link of a mention: where it opens.
person-mention-open-at = Open { $source } at { $at }
person-mention-open-passage = Open the passage in { $source }
person-mention-passage = passage
person-rename = Rename
person-add-alias = Add another name…
person-merge = Merge into another person…
person-renamed = Renamed “{ $name }”
person-alias-added = “{ $alias }” added to the names of { $name }
person-merged = “{ $name }” merged into “{ $into }”
person-edit-failed = The change was not saved. Try again.
person-alias-title = Another name for { $name }
person-alias-body = A first name, a nickname or another spelling: the curator recognises { $name } by it in the next sources.
person-alias-field = Name
person-alias-confirm = Add
person-merge-title = Merge “{ $name }” into another person
person-merge-body = Their actions and mentions move to the person you choose, and “{ $name }” becomes one of their other names. You can undo it.
person-merge-into = Into
person-load-failed-title = Cannot open this person
person-load-failed-body = They may have been merged or removed.
person-load-failed-error = They could not be read just now.

## Actions

action-open = open
action-dropped = dropped
action-closed-by-you = closed by you
action-closed-by-curator = closed by the curator
action-due = due { $date }
# An open action past its due date, and one due today (#356).
action-overdue = Overdue · { $date }
action-due-today = Due today
# The row that folds the closed actions of a list (#356), and the same row once open.
actions-closed = { $count } closed
actions-closed-open = Closed · { $count }

## The Actions screen: the actions across projects (#377)

nav-actions = Actions
# The sidebar item with the user's overdue actions, for VoiceOver: "Actions, 2 overdue".
nav-count-overdue = { $label }, { $count } overdue
actions-title = Actions
actions-desc = What is owed across your projects, by due date.
actions-whose = Whose actions
actions-mine = Mine
actions-everyone = Everyone
# The groups of the open actions, by due date.
actions-group-overdue = Overdue
actions-group-week = Due this week
actions-group-later = Later
actions-group-none = No date
actions-load-failed = Couldn’t read the actions.
actions-reload-failed = Couldn’t read the actions again: this list may be out of date.
actions-closed-failed = Couldn’t read the closed actions.
actions-empty-mine-title = Nothing is in your name
actions-empty-mine-body = The curator puts an action in your name when a meeting says you will do it.
# Mine, before the user said who they are in the profile.
actions-empty-me-body = The curator puts an action in your name when a meeting says you will do it. Tell it who you are, so it recognises you.
actions-empty-me-profile = Open your profile
actions-empty-everyone-title = No open actions
actions-empty-everyone-body = The curator lists an action when a meeting or a note says someone will do something.
# The dialog of the "…" menu's *Note for the curator* on this screen.
actions-note-title = Note for the curator
actions-note-body = About the action “{ $text }”. The curator takes it into account from now on, and it goes into the history as “by you”.

## Citations

# A numbered chip after a statement; { $hint } names the source and what it opens.
cite-label = Citation { $n }: { $hint }
cite-opens-at = { $source } · opens at { $at }
cite-opens-passage = { $source } · opens the quoted passage
cite-opens-page = { $source } · opens the quoted passage, page { $page }
# The page of a PDF a quote is on, short.
cite-page = p. { $page }

## Changes

change-undo = Undo
change-undone = Change undone
change-undo-failed = Cannot undo the change.
change-redo = Redo
change-redone = Change redone
change-redo-failed = Cannot redo the change.

## History (the drawer of a project or person page)

history-title = History
history-close = Close the history
# Under the title: the page, how many changes, how many by you.
history-subtitle = { $name } · { $count ->
    [one] 1 change
   *[other] { $count } changes
} · { $mine } by you
history-filter = Show
history-filter-all = All
history-filter-curator = By the curator
history-filter-mine = Yours
history-today = Today
history-yesterday = Yesterday
history-undone = undone
history-by-curator = curator
history-by-you = by you
history-by-you-doubt = by you · answering a doubt
history-open-source = Open { $source }
history-open-source-at = Open { $source } at { $at }
history-passage = passage
history-undo = Undo
history-redo = Redo
history-undo-label = Undo: { $what }
history-redo-label = Redo: { $what }
history-empty-title = Nothing here
history-empty-body = No changes with this filter.
history-footer = Undoing takes the change off the page and the curator does not make it again. The undo stays here too: it can be redone.
history-load-failed = Cannot read the history.
# The kind of change, in the chip of a row.
history-tag-added = { $kind ->
    [decision] New decision
    [action] New action
    [requirement] New requirement
    [openQuestion] New open question
   *[other] Added
}
history-tag-updated = { $kind ->
    [decision] Decision changed
    [action] Action changed
    [requirement] Requirement changed
    [openQuestion] Question changed
   *[other] Changed
}
history-tag-removed = { $kind ->
    [decision] Decision removed
    [action] Action removed
    [requirement] Requirement removed
    [openQuestion] Question removed
   *[other] Removed
}
history-tag-closed = Action closed
history-tag-reopened = Action reopened
history-tag-project-created = Project created
history-tag-project-renamed = Project renamed
history-tag-project-changed = Project changed
history-tag-person-added = Person added
history-tag-person-changed = Person changed
history-tag-merged = Merged
history-tag-assigned = Source added
history-tag-unassigned = Source removed
history-tag-note = Note for the curator
history-tag-note-edited = Note edited
history-tag-note-removed = Note removed
# The name of a field, before its old and new value.
history-field-text = Text
history-field-state = State
history-field-owner = Owner
history-field-project = Project
history-field-dueOn = Due
history-field-decidedOn = Decided
history-field-name = Name
history-field-role = Role
history-field-description = Description
history-field-icon = Icon
history-field-color = Colour
history-field-aliases = Other names
history-field-mergedInto = Merged into
history-field-replacedBy = Replaced by
history-field-closedBy = Closed by
history-none = none
history-state-open = open
history-state-done = done
history-state-dropped = dropped
history-state-active = in force
history-state-replaced = replaced
history-state-answered = answered
history-closed-by-user = you
history-closed-by-curator = the curator
history-note-about = on: { $text }

## Actions on an item

action-close = Mark as closed
action-reopen = Reopen the action
action-closed-notice = Action closed by you
action-reopened-notice = Action reopened
action-edit-failed = The action was not changed. Try again.
# The checkbox of an action, for screen readers.
action-check-label = Closed: { $text }
# The "…" button of an action, for screen readers.
action-menu = More on “{ $text }”
action-menu-untitled = More on this action
action-note = Note for the curator…
action-open-source = Open the source
action-has-note = Has a note for the curator

## Correcting an item by hand (#386)

item-edit-text = Edit text
item-edit-owner = Owner…
item-edit-due = Due date…
item-edit-project = Move to project…
item-edit-cancel = Cancel
# The field of an item's text, in place of the text, for screen readers.
item-text-label = Text of the item
item-text-hint = Enter saves, Escape cancels.
item-text-edited = Text changed
item-owner-title = Who owns “{ $text }”?
item-owner-search = Search people
item-owner-list = People
item-owner-none = No one
item-owner-failed = Cannot read the people right now.
item-owner-set = Now { $name }’s
item-owner-cleared = Owned by no one
item-due-title = When is “{ $text }” due?
item-due-label = Due date
item-due-none = No date
item-due-save = Save the date
item-due-set = Due { $date }
item-due-cleared = No due date
item-project-title = Move “{ $text }” to…
item-project-search = Search projects
item-project-list = Projects
item-project-none = No project
item-project-failed = Cannot read the projects right now.
item-project-moved = Moved to { $name }
item-project-cleared = Taken out of its project
item-edit-failed = The item was not changed. Try again.
item-edit-empty-text = The text cannot be empty.
item-edit-invalid-date = That date does not exist.
item-edit-project-archived = That project is archived: restore it first.
item-edit-project-gone = That project is no longer there.
item-edit-person-gone = That person is no longer there.
item-edit-gone = This item is no longer there.

## Notes for the curator

note-write = Note for the curator
note-write-short = Write
note-composer-target = For the curator, on
note-composer-whole-page = Write on the whole page instead
note-placeholder-project = What should the curator know about { $name }? A correction, a name, some context…
note-placeholder-person = What should the curator know about { $name }? A role, a nickname, who they work with…
note-placeholder-item = What should the curator know about this? It is wrong, it is already done, it is someone else's…
note-hint = It takes it into account from now on, in every source that touches { $scope }. It goes into the history as “by you”.
note-label = Note for the curator
note-scope-item = this item
note-cancel = Cancel
note-save = Save the note
note-save-edit = Save the change
note-edit = Edit
note-remove = Remove
note-edit-label = Edit the note: { $text }
note-remove-label = Remove the note: { $text }
note-saved = Note for the curator saved
note-edited = Note edited
note-removed = Note removed
note-failed = The note was not saved. Try again.
note-empty = The opposite of a doubt: here you tell the curator something. A correction, a nickname, some context it can't know.
note-item-chip = { $kind ->
    [decision] Decision
    [action] Action
    [requirement] Requirement
    [openQuestion] Question
   *[other] Item
} · { $text }

## Brief (Markdown copied for an assistant)

brief-aliases = Also called: { $aliases }
brief-due = due { $date }
brief-meeting = meeting
brief-note = note
brief-document = document
# The section of the brief with the less certain items.
brief-less-certain = Less certain (mentioned, not confirmed)

## Doubts: the review queue, one card at a time

nav-doubts = Doubts
# A sidebar item with a count, for VoiceOver: "Doubts, 3 waiting".
nav-count = { $label }, { $count } waiting
doubts-title = Doubts
doubts-desc = One card at a time: right accepts the curator's proposal, left skips.
doubts-progress-label = Progress
doubts-progress = { $current } of { $total }
doubts-progress-done = { $done } of { $total } resolved
# The role of the card on top, for VoiceOver.
doubts-card = doubt { $current } of { $total }
doubts-source = Source:
doubts-source-none = Asked by the curator
doubts-source-meeting = { $when } · { $minutes } min
doubts-source-note = { $when } · note
doubts-open-passage = Open { $source } at the passage
doubts-why = Why I have a doubt
doubts-proposal = my proposal
doubts-new-project-kind = New project proposed by the curator
doubts-project-no-description = No description
doubts-project-kept = Stays
doubts-stale-quiet = { $days ->
    [one] Nobody has mentioned it for a day
   *[other] Nobody has mentioned it for { $days } days
}
doubts-stamp-skip = Skip
doubts-skip = Skip for now
doubts-undo = Undo
doubts-hint = Drag or press
doubts-accept = Accept the proposal
doubts-empty-title = All clear
doubts-empty-body = The curator has no more questions. Every answer is in the history and can be undone.
doubts-paused-title = That's all for now
doubts-paused-body = { $count ->
    [one] You skipped 1 doubt: it stays here until you decide.
   *[other] You skipped { $count } doubts: they stay here until you decide.
} The other answers are already in the history.
doubts-review = { $count ->
    [one] Go back to the skipped doubt
   *[other] Go back to the { $count } skipped
}
doubts-undo-last = Undo the last choice
doubts-announce-answered = Answered: { $answer }
doubts-announce-skipped = Skipped for now
doubts-announce-undone = Choice undone: the card is back
doubts-failed = Couldn't save the answer. Try again.
doubts-load-failed = Couldn’t read the doubts.
doubts-relist-failed = Couldn’t read the doubts again: these cards may be out of date.

## The questions. $text and $other are statements, names or actions as the curator read them.

doubt-q-generic = The curator isn't sure about this change.
doubt-q-new-project = Create the project “{ $name }”?
doubt-q-assignment = Does this source belong to “{ $project }”?
doubt-q-same-person = Are “{ $name }” and “{ $other }” the same person?
doubt-q-same-person-many = Is “{ $name }” someone you already know?
doubt-q-item = Add { $kind ->
    [action] the action
    [requirement] the requirement
    [openQuestion] the open question
   *[decision] the decision
} “{ $text }”?
doubt-q-item-update = Does “{ $text }” update “{ $other }”?
doubt-q-close-action = Is the action “{ $text }” done?
doubt-q-replace = Does “{ $text }” replace “{ $other }”?
doubt-q-same-project = Are “{ $name }” and “{ $other }” the same project?
doubt-q-stale-action = Is “{ $text }” still open?

## The answers

doubt-a-create = Yes, create the project
doubt-a-yes-but = Yes, but change the name or look…
doubt-a-not-project = No, it isn't a project
doubt-a-assign = Yes, it's { $project }
doubt-a-not-assign = No, it belongs elsewhere
doubt-a-merge = Yes, merge the two
doubt-a-two-people = No, they're two people
doubt-a-is-person = Yes, it's { $name }
doubt-a-new-person = No, someone new
doubt-a-add = Yes, add it
doubt-a-skip-item = No, leave it out
doubt-a-update = Yes, update it
doubt-a-keep-both-items = No, it's something new
doubt-a-close = Yes, close it
doubt-a-keep-open = No, it's still open
doubt-a-replace = Yes, the new one holds
doubt-a-keep-both = No, keep both
doubt-a-merge-project = Yes, merge into “{ $name }”
doubt-a-two-projects = No, they're two projects
doubt-a-still-open = Yes, still open
doubt-a-done = No, it's done
doubt-a-dropped = No, it was dropped

## "Yes, but": the new project with another name, icon or colour

doubts-edit-title = Yes, but like this
doubts-edit-group = New project with name, icon and colour
doubts-edit-name = Project name
doubts-edit-back = Back
doubts-edit-hint = They can change later too, from the sidebar
doubts-edit-create = Create “{ $name }”
doubts-edit-unnamed = untitled

## Another person or project than the ones proposed: the picker inside the card

doubt-a-someone-else = It's someone else…
doubt-a-other-project = Another project…
doubts-pick-person-title = Who is “{ $name }”?
doubts-pick-person-note = “{ $name }” stays as another name of the person you choose, so later sources find them.
doubts-pick-project-title = Which project is “{ $name }”?
doubts-pick-project-note = “{ $name }” joins the project you choose, and stays as another name of it.
doubts-pick-projects-title = Which projects does this source belong to?
doubts-pick-projects-note = A source can belong to more than one project.
doubts-pick-search-people = Search people
doubts-pick-search-projects = Search projects
doubts-pick-list-people = People
doubts-pick-list-projects = Projects
doubts-pick-create-person = Add “{ $name }” as a new person
doubts-pick-create-project = Create the project “{ $name }”
doubts-pick-empty-people = No other people yet. Type a name to add one.
doubts-pick-empty-projects = No other projects yet. Type a name to create one.
doubts-pick-no-match = Nothing matches “{ $query }”.
doubts-pick-failed-people = Couldn’t read the people.
doubts-pick-failed-projects = Couldn’t read the projects.
doubts-pick-answer-failed = Couldn’t save this answer. Your choice is still here: try again.
doubts-pick-chosen = Chosen
doubts-pick-unchoose = Remove { $name }
doubts-pick-hint-single = ↑↓ to move, ↵ to choose
doubts-pick-hint-multiple = ↵ to tick one or more
doubts-pick-assign = { $count ->
    [0] Choose a project
    [one] Assign to 1 project
   *[other] Assign to { $count } projects
}
doubts-pick-is = It's { $name }
doubts-pick-merge-into = Merge into “{ $name }”
doubts-pick-name-taken = “{ $name }” is already a name in the library: choose it from the list.
doubts-pick-archived = “{ $name }” is an archived project. Take it out of the archive to choose it.
doubts-pick-create-instead = Instead of “{ $name }”: one new project at a time.
doubts-changed = This doubt changed meanwhile, so I read it again.

## The curator's work on a source (meeting and note pages)

item-kind = { $kind ->
    [decision] Decision
    [action] Action
    [requirement] Requirement
   *[openQuestion] Open question
}
source-curator-aside = The curator's work
source-extracted = Extracted by the curator
source-curator-read-failed = Couldn’t read what the curator extracted.
source-curator-none = The curator hasn't read this yet.
source-curator-queued = The curator will read this soon.
source-curator-running = The curator is reading this…
source-curator-waiting-model = Waiting for a model: choose the curator's model in Settings › Providers and models.
source-curator-paused = Paused until the monthly budget allows it.
source-curator-stale = The curator read an earlier version: it reads this one once the changes settle.
source-curator-failed = The curator couldn't read this source. Try again; if it keeps failing, check its model in Settings › Providers and models.
# Why the curator's reading failed, beside the button that fixes it (#353).
failure-curator-no-model = No model is chosen for the curator: choose one in Providers and models.
failure-curator-provider = The provider refused the curator’s request. Check its key and model in Providers and models, then try again.
failure-curator-budget = This month’s budget is used up, so the curator stopped here. Raise the budget to read it now.
# The user cancelled the curator's reading of this source; Try again sits beside it.
source-curator-cancelled = Curator reading cancelled.
source-curator-empty = Nothing to extract here.
source-curator-none-note = Nothing here yet: the curator reads a note once you've let it rest for a few minutes.
source-curator-stale-note = This comes from an earlier version of the note: the curator reads the new one once you let it rest.
note-curator-show = Show the curator's work
note-curator-hide = Hide the curator's work
note-passage-gone = This passage is no longer in the note.
source-open-passage = Open the passage “{ $quote }”
source-links = Linked to
source-links-projects = Projects
source-links-people = People
source-links-no-projects = No projects yet.
source-links-no-people = Nobody mentioned.
source-project-add = Add to a project
source-project-unlink = Remove from { $name }
source-project-linked = Added to { $name }.
source-project-unlinked = Removed from { $name }.
source-project-failed = Cannot change the projects right now.

## Ask (#432)

ask-title = Ask
ask-desc = A question about your meetings, notes and documents; the answer says where it was said.
ask-new = New question
ask-hint = Ask what was decided, who does what, or what a meeting said: the answer points to where it was said.
ask-question = Question
ask-placeholder = Ask about your meetings, notes and documents…
ask-placeholder-more = Ask more…
ask-send = Send
ask-scope = What to search
ask-scope-everything = Everything
ask-scope-locked = The questions of a conversation stay in its scope. Start a new question to search elsewhere.
ask-note = Answers only with what is in your sources. A number opens the meeting at the minute, or the note or document at the passage.
ask-waiting = Searching your meetings, notes and documents…
ask-cancel = Cancel
ask-retry = Try again
ask-open-settings = Open Settings
# The last question was cancelled, but its call to the model has not ended yet.
ask-running = The last question is still stopping. Try again in a moment.
ask-left-out = { $count ->
    [one] 1 statement left out: not found in your sources.
   *[other] { $count } statements left out: not found in your sources.
}
ask-no-citation = { $count ->
    [one] No answer: its only statement pointed to nothing in your sources, so it was left out.
   *[other] No answer: none of its { $count } statements pointed to your sources, so they were left out.
}
ask-not-said = Your meetings, notes and documents don’t say.
ask-nothing-found = Nothing in your meetings, notes and documents matches this question, so no model was asked. Try other words.
ask-nothing-close = Nothing in your meetings, notes and documents is close to this question, so the model for Answers was not asked.
ask-answer-gone = The sources of this answer were deleted.
ask-sources = Sources
ask-kind-meeting = Meeting
ask-kind-note = Note
ask-kind-document = Document
# What was said at a citation, in quotation marks.
ask-quote = “{ $text }”
ask-conversations = Conversations
ask-conversations-none = Your questions are kept here.
# $date: when it was last asked in; $scope: "Everything" or a project's name; $count: its questions.
ask-conversation-meta = { $date } · { $count ->
    [one] { $scope }
   *[other] { $count } questions
}
ask-delete = Delete “{ $title }”
ask-delete-title = Delete this conversation?
ask-delete-body = Its questions and answers are deleted for good. Your meetings, notes and documents stay as they are.
ask-delete-confirm = Delete
ask-delete-failed = Couldn’t delete the conversation. Try again.
ask-read-failed = Couldn’t read this conversation.
ask-list-failed = Couldn’t read the conversations.
ask-blocked-empty-title = Nothing to ask about yet
ask-blocked-empty-body = Record a meeting, write a note or import a document: Ask answers from them.
ask-blocked-no-provider-title = Ask needs a model
ask-blocked-no-provider-body = Add a provider in Settings › Providers and models, then choose the model for Answers. Your question and the passages found are sent to it.
ask-blocked-no-model-title = Choose a model for answers
ask-blocked-no-model-body = In Settings › Providers and models, choose the model for Answers. Your question and the passages found are sent to it.
