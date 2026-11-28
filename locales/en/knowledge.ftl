# Projects and people: the knowledge pages of phase 2 (frontend).

nav-projects = Projects
person-me = You

## Projects list

projects-title = Projects
projects-desc = Created and kept up to date by the curator from your sources.
projects-empty-title = No projects yet
projects-empty-body = The curator proposes a project when your sources talk about one. Once you confirm it, it shows here and in the sidebar.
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
project-copy-brief = Copy brief for Claude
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
project-decisions = Decisions
project-no-decisions = No decisions yet.
project-requirements = Requirements
project-no-requirements = No requirements yet.
project-actions = Actions
project-actions-count = { $open } open · { $closed } closed
project-no-actions = No actions for now.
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
people-empty-body = The curator adds the people your meetings and notes mention. They show here, with their actions and where they were mentioned.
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

## Actions

action-open = open
action-dropped = dropped
action-closed-by-you = closed by you
action-closed-by-curator = closed by the curator
action-due = due { $date }

## Citations

# A numbered chip after a statement; { $hint } names the source and what it opens.
cite-label = Citation { $n }: { $hint }
cite-opens-at = { $source } · opens at { $at }
cite-opens-passage = { $source } · opens the quoted passage

## Changes

change-undo = Undo
change-undone = Change undone
change-undo-failed = Cannot undo the change.

## Brief (Markdown copied for an assistant)

brief-aliases = Also called: { $aliases }
brief-due = due { $date }
brief-meeting = meeting
brief-note = note
