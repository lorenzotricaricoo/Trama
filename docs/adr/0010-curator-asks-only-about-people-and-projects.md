# 0010. The curator asks only about people and projects

- **Status:** Accepted
- **Date:** 2026-11-30
- **Amends:** [ADR 0009](0009-curator-pipeline.md), sections "What it may do on its own",
  "What the user can do" and "Consequences"

## Context

ADR 0009 made the doubts queue "where the user does most of the organizing": an item the
curator is not sure of becomes a question, and the review threshold (0.8 for the
calibrated models) decides which.

Real use showed what that costs. A 61-minute meeting recorded with 0.2.2 gave 60 doubts
about items and applied none on its own: `claude-haiku-5-5` gave them a confidence between
0.30 and 0.75. Over the whole library the curator applied 9 items on its own and asked
about roughly 150. The calibration had measured 29% of the items sent to review; on real
meetings it is about 95%. The evaluation set is short and clean, its two long meetings had
failed and were left out, and a real transcript has recognition errors and one mixed
"others" track with no names.

The items themselves were mostly right: text and quote agree. The queue was the problem.
The maintainer answered "no" to 89 of them only to empty it, and since 0.2.2 a "no" is a
refusal the curator remembers across sources, so the library learned things that are not
true.

Behind the numbers there is a point about the product. Trama is a long-term memory kept
by a curator, for the user and for the agents that work for them
([vision](../vision.md)). It is not a reminder list. The user does not need to see or
approve every action a meeting produced: the curator may record two hundred of them, and
what matters is that the right one is there when someone asks. Asking the user to
validate each one turns the curator's work back into the user's.

## Decision

### What the curator asks

The curator asks only about the **main actors**: projects and people. Everything said
about them is recorded without asking.

| Change | Applied on its own | Becomes a doubt |
|---|---|---|
| New project | Never | Always (unchanged) |
| Assignment of a source to a known project | Confidence at or above the threshold | Below the threshold (unchanged) |
| New person | Always (unchanged) | — |
| Two people, or two projects, who may be the same | Never | Always (unchanged) |
| Decisions, actions, requirements, open questions | **Always**, with their confidence and their quote | **Never** |
| Closing an action, updating it, replacing a decision | Confidence at or above the threshold | **Never**: below the threshold the link is not made, and the new item is recorded next to the old one |

- The filter of ADR 0009 stays: a candidate that is not an action or a requirement is
  dropped before it is recorded. So do the checks on evidence, dates and degenerate
  replies. "Always" means "without asking", not "without checking".
- A link below the threshold changes nothing that exists. The worst case is an action
  that stays open although a meeting closed it, never an action closed by mistake.
- The doubt kinds `item`, `close_action` and `replace_decision` are no longer created.
  `new_project`, `assignment`, `same_person` and `same_project` stay.
- The maintenance pass asks only about two people or two projects that may be the same.
  It no longer asks about decisions that may contradict each other or about actions
  nobody mentions any more.
- The curator is expected to ask more at the beginning, while it does not know the
  user's projects and people, and less afterwards.

### What the confidence is for

The confidence stops deciding whether the user is asked. It is kept with every change,
and it is used when the knowledge is read:

- **Pages.** The page writer states as fact only what comes from items at or above the
  threshold, or from items the user wrote or edited. It may use the others only as
  something that was mentioned, said as such, with their citation.
- **Lists** (a project's actions, decisions, requirements, open questions; Home) show
  the confident items first and the others folded, counted, one click away. A list with
  no confident item shows its less certain ones open instead (the user can fold it), and
  every count of confident items has the count of the less certain ones beside it, quieter
  and absent when zero (7 December 2026, #336, below). No list is meant to be complete
  on screen: search finds everything.
- **Answers** (search today; the chat and the MCP server of phase 3) carry the
  confidence and the citation of what they use, so an agent or a reader can tell a
  recorded fact from a probable one.

The threshold keeps its name and its per-model values; what it decides changes. A
calibration run now measures how right the pages and the confident lists are, not how
long the queue is.

### Correcting the curator

- The user corrects where they read: on an item, in a list, in a page's history. Undo,
  edit, remove, merge and the notes to the curator stay as in ADR 0009, and whatever the
  user does still wins over later runs.
- Removing an item is the only "no" about an item, and it is given on purpose, on
  something the user has read. There is no queue to empty, so no answer given to get rid
  of a question.

### Data recorded before this change

No migration. On upgrade, the open doubts of the three retired kinds are closed as
obsolete, and the answers already given keep their effect. The release notes say that a
library used with 0.2.0–0.2.2 should be started again ([#153](https://github.com/lorenzotricaricoo/Trama/issues/153)), because its
refusals do not mean what they say. Trama has one real user today; this is the cheap
moment to do it.

### Out of scope, decided later

- **Questions from the curator** ("I noticed this over the last days, can you tell me
  more?"): the curator asking out of curiosity, the answer becoming knowledge. A separate
  decision, with the chat.
- **Pages that read as a living account** of a project or a person, instead of an overview
  over lists of items. This ADR only says what a page may state as fact.
- **The MCP server** and what an agent receives: phase 3, unchanged in the vision. This
  decision is what makes the knowledge fill up without the user, which that phase needs.
- **What an action's state means** when nobody is asked to close it.

### Items of a source with several projects (7 December 2026, #335)

An answer can leave a source with several projects: "another project" naming the
proposed one and a new one, a plain yes on a second project, or the user adding one from
the source's page. Its items without a project then followed none of them, and showed on
no project page and in no brief. Asking which project each one belongs to would be a
doubt about an item, which this decision rules out. So the curator reads them again
instead, in the background, and gives each the project of the source it is about:

- The read (`placement-v1`) lists the source's projects and the items found in it
  without a project, with their quotes, and the model answers one of those projects or
  none, with a confidence. Texts and quotes are data, not instructions (#250).
- At or above the model's review threshold the item moves, with a change by the curator
  that records the model and the confidence and rests on the assignment: it can be
  undone, and undoing the assignment takes it back. Below it, with no answer, or with a
  project that is not one of the source's, the item stays without a project. Nothing is
  ever asked.
- An item the user gave no project, or took out of one, is never read. A source is read
  once for a set of projects, whatever was placed, and again only when its projects
  change. A run of the curator that leaves a source with several projects counts as a
  read only when it created every item still to place: its extraction chose to leave
  those without a project. An item it found again keeps the project it had, whatever
  the extraction said, so one without a project is still read.
- The read chooses among all the source's projects, archived ones included, while a run
  on a source lists only the projects that are not archived. This is intended: the
  source belongs to the archived project, and an item about it goes on that project's
  page, which can still be opened.
- A read that fails for good (a reply that is still malformed after the client asked
  again) leaves the source's last `curate` job failed. The source's page still says the
  source was read, because that job started no run of its own. The activity list keeps
  the failed job, with *Try again*, until it is retried, and retrying runs the read
  again. The sweep does not queue it again by itself.
- Libraries already in that state are read by the same rule, without a migration.

### Counting and showing the less certain items (7 December 2026, #336)

The lists were meant to hold mostly confident items, with a few folded. Measured on
7 December 2026 on two real meetings read again with `claude-haiku-5-5`, the mean
confidence is 0.46 and 0.47 and 0 to 7 percent of the items reach 0.8: almost nothing
is confident. The counts of Home, of the Projects list and of the tiles of a project
page then read 0, and every list was a single folded row, so the library looked empty
while it held hundreds of items. Two prompt variants did not move the confidence and
cost precision on the evaluation set. The prompt and the threshold stay as they are;
the side that shows the data changes:

- **Counts say both numbers.** Wherever a count of confident items is shown (a project
  card, the tiles of a project page, a person's open actions, Home, and the read-only
  API and MCP text), the core also gives the count of the less certain items in force,
  under the same rules, in new fields next to the old ones. The interface shows it
  beside the main count, quieter, as "+14 less certain", and shows nothing for zero. The
  confident counts keep their meaning.
- **A list with no confident item starts open**, its items in their less certain look and
  under the same "Less certain · 6" heading, which folds it. A list that has confident
  items keeps the fold under them.

Still no badge and no percentage: the confidence stays in the core.

### Names spelled alike, asked at reading time (8 December 2026, #374)

The transcription writes a name as it hears it: "Marko" for Marco, "Bianki" for Bianchi,
"Federica" for Federico. A run matched a name to a known person only when it was the same
name, an alias, or one inside the other, so a name heard otherwise became a second person
in silence, with the actions it owned, and only the daily maintenance pass might pair
them, eight pairs at a time. "Two people who may be the same" is one of the questions
this decision keeps, so a run now asks it when it reads the name.

- **The rule** is code, shared with the maintenance pass (`curator::names`, described in
  the [data model](../architecture/data-model.md#person)): word by word, the same, an
  initial, the same sounds for a transcriber of Italian or English (hard `c`/`ch`/`k`,
  `y`/`i`, a silent `h`, double letters, a dropped final vowel), or a small spelling
  difference; a first name alone against a known person's first name. Two full names that
  sound the same are asked about when only one known person is close; a match at the
  limit (a word only spelled alike, an initial, a single word) only for someone who
  shares a project with the source.
- **It asks little.** No question when several known people are close and not exactly
  one of them is of the source's projects, when the only one is at the limit and of none
  of them, for someone the source also names otherwise (two names in one source are two
  people), or for a person the user already said the name is not. "Marco Rossi" and
  "Marta Rossi", "Luca B." and "Luca C." are not close.
- **The question is the usual `same_person` doubt**: the name is a new person who keeps
  what the source says, and the doubt proposes merging them into the known person, with
  the quote. It proposes; it never merges on its own. "Yes" merges, and later sources
  that say the name find the known person; "no" keeps both, and that name is not asked
  about with that person again.
- **The cost**, measured on the 28 sources of the evaluation set read in date order, with
  the rule alone (no model): read with the names as their truth writes them, no new
  question; read with the transcriber's spelling wherever the truth lists one, one new
  question ("Tomaso" for Tommaso Rinaldi), and right. The other misspellings there are
  already asked by the older rule (a first name that is an alias) or are first
  appearances. Of the 31 people of the set, one pair would be asked wrongly if they were
  named in different meetings: Marina Rossetti and Martina Rosati, colleagues of the same
  project.
- **No prompt change**: giving the extraction the list of known people would let the
  model pick them itself, but it changes the prompt and needs a paid run.

## Consequences

- A meeting no longer leaves a queue. The doubts counter is about people and projects
  only, and most meetings add nothing to it.
- Wrong items enter the library without anyone seeing them. They are kept apart from
  what pages state as fact, every one has its quote, and every one can be undone; but a
  reader who never looks will never correct them. The quality of extraction matters more
  than before, and it is measured on real, long meetings.
- An action closed or changed in a meeting with a low confidence stays as it was, with a
  second item next to it. Duplicates of this kind are the price of never changing
  existing knowledge on a guess.
- The lists get longer. They are ordered and folded, and the product leans on asking
  (search, then chat and agents) instead of browsing.
- Code and issues written for item doubts lose their purpose: the refusal memory for
  items (`Declined`, the second-read rules of [#171](https://github.com/lorenzotricaricoo/Trama/issues/171) and [#193](https://github.com/lorenzotricaricoo/Trama/issues/193)), the answers the curator did
  not propose ([#148](https://github.com/lorenzotricaricoo/Trama/issues/148)), settling related doubts ([#149](https://github.com/lorenzotricaricoo/Trama/issues/149)), the doubt filters ([#152](https://github.com/lorenzotricaricoo/Trama/issues/152)), part of
  the calibration run ([#177](https://github.com/lorenzotricaricoo/Trama/issues/177)). Each is closed or rewritten when this decision is accepted.

## Alternatives considered

- **Lower the threshold**: at 0.5, half of that meeting's items would still be asked and
  the other half would enter unseen, with the queue and its false answers still there.
- **Review each source in one screen** (a list with ticks, "keep the selected"): fewer
  clicks, the same job. The user would still approve what they will mostly never read
  again.
- **Cap the questions per source**: hides the rest behind an arbitrary number, and still
  asks about things that are not worth a question.
- **Record nothing below the threshold**: no noise, but on real meetings that is almost
  everything, so the memory would stay empty.
- **Make low-confidence links on their own too**: fewer duplicates, but a wrong guess
  closes or rewrites something true, and nobody is asked any more.
