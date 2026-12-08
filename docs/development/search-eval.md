# Search evaluation

The test in [`crates/core/tests/search_eval.rs`](../../crates/core/tests/search_eval.rs)
measures what the full-text search of the core (SQLite FTS5) finds when it is asked
questions in plain words, on the synthetic sources of the
[curator evaluation](curator-eval.md). It was written before any vector search exists
([#287](https://github.com/lorenzotricaricoo/Trama/issues/287), part of
[#256](https://github.com/lorenzotricaricoo/Trama/issues/256)), so that the case for vectors
rests on what full-text misses and not on a guess, and it measures the search the app has
had since [#369](https://github.com/lorenzotricaricoo/Trama/issues/369): summaries are
searched, and any word is searched when every word finds nothing. It needs no model and
no network, and it never opens the user's library: everything lives in a temporary folder.

## What it measures

**The library.** The 28 sources of `evals/curator/data/` go into a temporary library: the
meetings as transcripts (one segment per line), the notes and documents as notes. On top
of them goes the knowledge a right curator would have kept, written from the ground truth
and through the same storage calls the curator uses: 4 projects, 31 people, and 262 items
(decisions, actions, requirements and open questions, each with its quote). The links are
there as the curator makes them: an action closed in a later source is `done`, one updated
has its new text and deadline, a decision replaced is `replaced` and points at its
replacement. What the curator may get wrong is not measured here: the optional items of
the truth are left out, the wording of the items is the truth's, and a person named by a
first name alone is not a person (the app asks about it).

**Summaries.** [`evals/curator/data/summaries.json`](../../evals/curator/data/summaries.json)
holds summaries of 5 of the meetings (S03, S07, S12, S18, S24), written by hand as the
summary task would write them: a title, a few sentences and two or three key points with
their time. They are new with #369. The runs that search summaries build the library a
second time with them; a summary also gives its meeting its title, as in the app. Without
them a meeting has no title.

**The questions.** [`evals/curator/data/questions.json`](../../evals/curator/data/questions.json)
has 39 questions, written by reading the sources, in Italian with a few in English, and
`summaries.json` has 4 more whose words are those of a summary rather than of the
transcript (new with #369, of the kind `summary`):

| Kind | Questions | What it asks |
|---|---|---|
| `fact` | 5 | a figure or a reason, some said only in a transcript |
| `decision` | 4 | what was decided |
| `change_over_time` | 7 | a decision or an agreement that changed, so that the answer is an item and the ones it replaced |
| `owner` | 5 | who does something, or what a person does |
| `open_question` | 4 | an open question, some answered later |
| `person` | 3 | who somebody is |
| `paraphrase` | 5 | a fact or a decision said with few of the words of the source, one in English about an Italian source |
| `unanswerable` | 6 | something no source says, some with a person or a subject that exists |
| `summary` | 4 | which meeting was about something, in the words of its summary ("Quale compromesso abbiamo accettato per non far slittare il pilota?") |

Each question lists what a good answer needs, by the ids of the truth: items (`S19-d2`),
people, projects and sources. A decision or an action has its id; a requirement or an open
question is named by its position in the truth's list (`S03-r1`, `S03-q1`). The sources
of the expected items are expected too. An unanswerable question expects nothing, and lists
words that no source contains. `python3 -I evaluate.py validate` checks the questions of
`questions.json` against the truth (an id that does not exist, an item the curator would
not keep, a word that is in a source), and the test checks that each expectation is in the
library. The 4 summary questions each expect one meeting, and are counted apart from the
33 others, so that the rows stay comparable with the numbers measured before them.

**The searches.** The questions are asked in these forms:

| Form | How |
|---|---|
| question as typed | the whole question to `search_knowledge` and `search_sources`: every word must be there, as the start of a word. This was the command bar until #369 |
| content words, all of them | the question without its question and function words (a list in the test, Italian and English), to the same two functions |
| content words, any of them | one search per content word, merged and ranked by the rarity of the words each result has. Not a function of the core: it stands for the best a list of stop words could do |
| as typed, any word when every word finds nothing | the whole question to `find_knowledge` and `find_sources`, the search of the app since #369: every word first; when that finds nothing and more than one word was typed, any word of three letters or more, ranked by how many of the words a result has in one place, then by FTS5 `bm25` (rarer words first). No list of stop words |

The last form is measured twice: on the library without summaries, and with them (the
search of the app now). The first form is measured with summaries too.

A search returns four lists: items, people, projects and sources. **Recall** is, of what a
question expects, the share in the first 3, 5 or 10 results of its kind. **Noise** is, of
the first 3, 5 or 10 results of the kinds the question expects, the share it does not
expect. A question that gets nothing back has a recall of 0 and no noise, and is counted
under "nothing back". The tables average the questions of a kind, not the results. For an
unanswerable question the measure is how often nothing comes back, and how often nothing
has at least half of the words searched in one place (one line of a transcript, one note,
one part of a summary, one item).

**The links.** The second baseline adds what the first results are tied to, one hop, with
what the data already has and without changing the core. From the first 5 items: the
decision that replaced it or that it replaced, the sources of its quotes, its project and
its owner. From the first 5 people: the actions they own, at most 5 each. The first 5
results of each kind stay first, the linked ones follow, then the rest.

## Running it

From the repository root:

```sh
python3 -I evals/curator/evaluate.py validate        # the questions against the truth
cargo test -p trama-core --test search_eval          # the library and the measure
cargo test -p trama-core --test search_eval -- --ignored --nocapture   # the numbers
```

The last one prints the tables below, the questions that miss something and what the
unanswerable ones bring back, for each form. It takes a few seconds.

## Numbers

43 questions (33 with an answer, 6 unanswerable, 4 about summaries) on 28 sources, 262
items, 31 people and 4 projects; 5 meetings have a summary in the runs that search them.

### Before and after #369

The 33 questions with an answer, then the 4 about summaries:

| form | summaries | recall@10 | noise@10 | nothing back (of 33) | summary questions: recall@5 | recall@10 | nothing back (of 4) |
|---|---|---|---|---|---|---|---|
| as typed (the search before) | no | 5% | 0% | 30 | 0% | 0% | 4 |
| as typed | yes | 5% | 0% | 30 | 0% | 0% | 4 |
| content words, all of them | no | 19% | 18% | 23 | 0% | 0% | 4 |
| content words, any of them | no | 79% | 84% | 0 | 50% | 100% | 0 |
| as typed, any word when every word finds nothing | no | 78% | 86% | 0 | 75% | 100% | 0 |
| **as typed, any word when every word finds nothing (the search now)** | yes | **79%** | **85%** | **0** | **100%** | **100%** | **0** |

The fallback ran for 32 of the 33 questions, for the 4 summary questions and for the 6
unanswerable ones: a question typed in full almost never has all its words in one place,
in the knowledge and in the sources. The one that did not need it is Q23, an open question
worded exactly like its item and said so in the meeting.

### The search now, at 3, 5 and 10

What the ranking puts first (summaries searched, any word when every word finds nothing):

| questions | recall@3 | noise@3 | recall@5 | noise@5 | recall@10 | noise@10 |
|---|---|---|---|---|---|---|
| 33 with an answer | 64% | 69% | 69% | 78% | 79% | 85% |
| 4 about summaries | 100% | 67% | 100% | 80% | 100% | 90% |

Without summaries, the same search has 62% at 3 and 67% at 5 for the 33 questions, and 75%
at 3 and at 5 for the summary questions.

### By kind of question

The search now, then the content words with any word for comparison (no summaries):

| kind | questions | now: recall@5 | now: recall@10 | now: noise@10 | now, links: recall@10 | any content word: recall@10 | any content word: noise@10 |
|---|---|---|---|---|---|---|---|
| fact | 5 | 80% | 100% | 88% | 100% | 80% | 90% |
| decision | 4 | 94% | 94% | 89% | 94% | 100% | 88% |
| change_over_time | 7 | 68% | 86% | 83% | 86% | 86% | 83% |
| owner | 5 | 75% | 75% | 89% | 95% | 75% | 88% |
| open_question | 4 | 90% | 90% | 63% | 90% | 95% | 86% |
| person | 3 | 47% | 64% | 90% | 83% | 64% | 49% |
| paraphrase | 5 | 30% | 40% | 95% | 40% | 50% | 94% |
| summary | 4 | 100% | 100% | 90% | 100% | 100% | 89% |
| all with an answer | 33 | 69% | 79% | 85% | 84% | 79% | 84% |

The two forms that need every word, as typed or with the content words, are as before #369
for every kind: 5% and 19% of what is expected in the first 10, 0% for the summary
questions.

### By kind of result

Of what the 33 answerable questions expect (43 items, 8 people, 44 sources), how much is in
the first results of its kind:

| form | kind of result | in the first 5 | in the first 10 | links: first 10 |
|---|---|---|---|---|
| as typed (before) | items | 2 | 2 | 2 |
| as typed (before) | people | 0 | 0 | 0 |
| as typed (before) | sources | 3 | 3 | 4 |
| all content words | items | 8 | 8 | 10 |
| all content words | people | 2 | 2 | 3 |
| all content words | sources | 7 | 7 | 9 |
| any content word | items | 29 | 31 | 34 |
| any content word | people | 3 | 3 | 6 |
| any content word | sources | 35 | 42 | 42 |
| the search now | items | 26 | 29 | 31 |
| the search now | people | 3 | 3 | 6 |
| the search now | sources | 36 | 42 | 42 |

### Unanswerable questions

| form | nothing comes back | nothing with half of the words in one place |
|---|---|---|
| as typed | 6 of 6 | 6 of 6 |
| all content words | 6 of 6 | 6 of 6 |
| any content word | 0 of 6 | 1 of 6 |
| the search now | 0 of 6 | 1 of 6 |

### How to read them

- The library is small. With 28 sources, the first 10 are more than a third of them by
  chance, so the recall of sources at 10 says little; the first 3 and 5 and the items say
  more. That is why the summary questions find their meeting in the first 10 even without
  summaries: what the summaries change shows at 3 and 5 (75% to 100%). A real library has
  hundreds of sources and thousands of items, and noise there will be higher.
- Noise has a floor. A question expects 1 to 3 results of a kind; in a list of 10 at least
  7 are then noise, and a summary question, which expects one meeting, has at least 67%
  noise at 3. The 85% of the search now mostly says that a full list came back, not that
  the right results are far down. Recall at 3 and 5 says more about the ranking.
- The wording of the items is that of the truth, short and clean, and the summaries were
  written by hand for this set. A model records items and writes summaries with its own
  wording, and the numbers say nothing about that.
- Only 5 meetings have a summary here; in the app every meeting has one. The summary
  questions are 4, written after the summaries: they show that the index works and what it
  does to the ranking, not how much a user gains.
- One run is the whole evaluation: it is deterministic, and there is nothing to average.

## What the search now does

**It finds what the content words find, without a list of stop words.** 79% of what the
33 questions expect is in the first 10, as with the content words and any of them (79%), up
from 5% as typed. It costs a little at the top: 69% at 5 against 70%, because the words of
three letters or more of a question include some that say nothing ("stato", "sulle",
"dell", "app") and a list in the test leaves those out. Q06 asks what was decided on the
push notifications "dell'app Ghianda": the English decision (`S24-d1`, "we move push
notifications to the new provider") shares only "push" with it and drops out of the first
10, behind items that share more of the question's words.

**It is noisy, as any word is.** 85% of the first 10 and 69% of the first 3 are not what
the question expects. The ranking by the number of words in one place helps the first
results: an item with three of the words comes before one with two, whatever their rarity,
and Q01 and Q17 have their item first. It does not tell an answer from a result that
shares the common words of the question.

**Unanswerable questions get results.** Every one of the 6 gets something, and for 5 of
them a result has at least half of the words of three letters or more in one place: Q37
asks the price of the new push provider and gets `S24-d1` and `S24-q1`, the decision to
move to it and the question about Android, with 4 of the 6 words. The interface says that
the results have only some of the words; nothing in the numbers tells a missing answer
from a found one.

**Summaries put the meeting near the top.** The 4 summary questions find their meeting in
the first 3 with the summaries, against 3 of 4 without. QS1 asks what compromise was
accepted so as not to delay the pilot: "compromesso" and "slittare" are only in the summary
of S07, which comes first. A summary is more text, and it competes with the rest: Q32, the
English question about when customers abroad get access, has `S23` in the first 10 without
summaries and not with them, behind the English summary of S24.

## What full-text misses

Each example is a question of the set; its id is in the by-question list that the test
prints.

**A question as typed finds nothing.** 30 of 33 questions with an answer return nothing
when every word must be there, and the 3 that do are open questions worded like the
source. A question has words that no item has: Q01 "Dopo quante ore scade il magic link?"
has "quante". The same question without its function words finds the item (`S19-d2`)
first, and so does the search now. This is a property of the query form, not of the
index.

**All the content words still find little.** 23 of 33 questions return nothing, because a
word of the question is not in the text of the item. Q06 asks what was decided about the
push notifications "dell'app Ghianda": the decision is "Le notifiche push si inviano solo con
consenso esplicito (opt-in), mai attive di default", and Ghianda is the project, not a word of
the item. Q10 asks when the freeze of the legacy reports of Marea "è previsto": neither
"previsto" nor "Marea" is in the three decisions. The search reads the text of an item and
the name of a project apart; it does not combine them.

**Any word finds the item, among others.** With any content word, the recall at 10 is
100% for the decisions and 86% for the changes over time, with 88% and 83% noise, and 70%
of what is expected is in the first 5: the item is there, with results that share a common
word. Some expected items are only just out of reach: `S01-d1` (Q11) is the 11th item,
`S23-d6` (Q21) the 12th, `S21-d1` (Q15) the 14th, `S18-d1` (Q14) the 18th.

**Word forms.** The search matches the start of a word, so "punti" does not find "punto"
and "stimava" does not find "stima". Q15 asks how the points of the app work today: the two
decisions are one point per euro (`S04-d1`, "un punto") and one point per two euros
(`S21-d1`, "regola dei punti"). The first is not among the items found at all, the second
is the 14th with any content word. Q03 asks how long Marco Bellini estimated the pilot: the
transcript of S07 says "la stima" and "circa otto settimane", no item records it, and S07
is the 12th source with the content words; the search now finds it in the first 10.

**The links recover the old decision when the new one is found.** Q11 asks how the
decision on the login changed. The old decision (`S01-d1`, "l'accesso al portale avviene
in SSO") shares no word with "login" and is the 11th item; the new one (`S07-d1`) is the
4th, and `replaced_by` leads from it to the old one, which the links bring into the first
10. Q14 asks in which languages the portal is available: the requirement (`S09-r5`) is
found and the decision that took German away (`S18-d1`) is not, and the data has no link
between them, because a decision that changes a requirement is not a `replaced_by`. Over
all questions the links add 3 of 43 items and 3 of 8 people in the first 10.

**A person is not found by what they do.** Q28 asks who follows the IT of Valmora. The
role of a person ("IT manager di Tessiture Valmora") is not part of what the search
reads; the sources where she says it are found by "Valmora" and the person is not.
For the owners (Q17 to Q19) the person is only found through the action: the links raise the
people found in the first 10 from 3 to 6 of 8.

**Paraphrases.** With few shared words, any content word finds 50% of what is expected,
and the search now 40%, with 95% noise. Q33 asks how long passes between the payment at the
till and the update of the loyalty balance; the item (`S15-r1`, "il cliente deve vedere i
punti nell'app entro pochi secondi dall'acquisto") has no word in common, and the first
results are about the tracking of the foreign courier ("tempi di aggiornamento"). Q32, an
English question about an Italian source, does not find `S23-d1` ("poi gli esteri a
gennaio") at all, and Q30, which asks if the app holds when the shop has no signal, finds
with any content word the Italian requirement (`S12-r1`) as the 11th item and the English one (`S24-r1`, "keep
working offline at the till") as the 26th.

## What the numbers say

- Most of what full-text fails to find in this set is a matter of how the question becomes a
  search, not of meaning: from 5% (as typed) to 19% (all content words) to 79% (any word) of
  what is expected in the first 10, with the same index. The search now gets the 79%
  without a list of stop words, by running any word only when every word finds nothing
  and ranking by the words a result has in one place.
- What it does not fix is noise: 85% of the first 10, 69% of the first 3. On a real library
  it will be higher. The interface says when the results have only some of the words, so
  that the user reads them as such.
- Summaries are found, and put the meeting the user remembers first (4 of 4 at 3, against
  3 of 4). The set has 4 such questions, too few to say more.
- With the query decided, what remains missing is of four kinds: word forms ("punti" and
  "punto"), words that live in another record (the project of an item, the role of a
  person), links the data does not have (a decision that changes a requirement), and wording
  with nothing in common (Q33, the English question). The set has 5 paraphrases; with any
  word they get 40% to 50% at 10 against 79% for the questions with an answer, and the
  group is too small to say more.
- The links add 5 points of recall at 10 (79% to 84%) and none of noise. They help the
  owners (95% against 75% at 5), the questions about a person (83% against 64%) and, once, a
  change over time (89% against 86%) with any content word; they cannot bring what the data
  does not link.
- A question with no answer gets results from every form that is not as strict as typing
  every word. What would tell them apart (a cut on the score, on the words, on a distance)
  is not in these numbers.
- This evaluation does not measure vectors, and nothing here says how many of these misses
  they would fix.

## What is not measured

Wording of items and summaries by a real model, a library of real size with a summary for
every meeting, the reading of the first results by a person or a model (the measure is the
position of the expected results, not whether the answer is read right), and how often a
user types a question rather than a few words.

## What a question to Trama is answered from (#432)

The same questions, through what the answer gives the model (`trama_core::answer`): the
items and the widened passages of the search, fitted to the cap of 6,000 tokens. *Items
given* is the share of the expected items among them; *sources given*, the share of the
expected sources a passage or a given item points to; *answer reachable*, the questions
with at least one of either. No model is called: this is the ceiling of an answer, not
its quality.

```sh
cargo test -p trama-core --test search_eval -- context --include-ignored --nocapture
```

| kind | questions | items given | sources given | answer reachable | tokens (mean) |
|---|---|---|---|---|---|
| change_over_time | 7 | 79% | 93% | 7 of 7 | 3936 |
| decision | 4 | 100% | 100% | 4 of 4 | 4037 |
| fact | 5 | 100% | 100% | 5 of 5 | 3692 |
| open_question | 4 | 88% | 100% | 4 of 4 | 2190 |
| owner | 5 | 100% | 100% | 5 of 5 | 4108 |
| paraphrase | 5 | 30% | 80% | 4 of 5 | 3889 |
| person | 3 | 50% | 100% | 3 of 3 | 3986 |
| summary | 4 | 100% | 100% | 4 of 4 | 3779 |
| **all with an answer** | **37** | **81%** | **96%** | **36 of 37** | **3729** |

The 6 unanswerable questions get a context too (about 3,700 tokens): telling them apart
is the model's work, and it is measured only with a run on a real model. Paraphrases are
the misses, as above: they are where vectors would be tried first.
