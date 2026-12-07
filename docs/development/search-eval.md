# Search evaluation

The test in [`crates/core/tests/search_eval.rs`](../../crates/core/tests/search_eval.rs)
measures what the full-text search of the core (SQLite FTS5) finds when it is asked the
questions an AI agent would ask, on the synthetic sources of the
[curator evaluation](curator-eval.md). It was written before any vector search exists
([#287](https://github.com/lorenzotricaricoo/Trama/issues/287), part of
[#256](https://github.com/lorenzotricaricoo/Trama/issues/256)), so that the case for vectors
rests on what full-text misses and not on a guess. It needs no model and no network, and it
never opens the user's library: everything lives in a temporary folder.

## What it measures

**The library.** The 26 sources of `evals/curator/data/` go into a temporary library: the
meetings as transcripts (one segment per line), the notes and documents as notes. On top
of them goes the knowledge a right curator would have kept, written from the ground truth
and through the same storage calls the curator uses: 4 projects, 29 people, and 216 items
(decisions, actions, requirements and open questions, each with its quote). The links are
there as the curator makes them: an action closed in a later source is `done`, one updated
has its new text and deadline, a decision replaced is `replaced` and points at its
replacement. What the curator may get wrong is not measured here: the optional items of
the truth are left out, the wording of the items is the truth's, and a person named by a
first name alone is not a person (the app asks about it).

**The questions.** [`evals/curator/data/questions.json`](../../evals/curator/data/questions.json)
has 39 questions, written by reading the sources, in Italian with a few in English:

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

Each question lists what a good answer needs, by the ids of the truth: items (`S19-d2`),
people, projects and sources. A decision or an action has its id; a requirement or an open
question is named by its position in the truth's list (`S03-r1`, `S03-q1`). The sources
of the expected items are expected too. An unanswerable question expects nothing, and lists
words that no source contains. `python3 -I evaluate.py validate` checks all of it against
the truth (an id that does not exist, an item the curator would not keep, a word that is
in a source), and the test checks that each expectation is in the library.

**The searches.** The questions are asked in three forms, because the search of the app
needs every word of the input, and a question has many words that say nothing:

| Form | How |
|---|---|
| question as typed | the whole question to `search_knowledge` and `search_sources`, as the command bar sends it: every word must be there, as the start of a word |
| content words, all of them | the question without its question and function words (a list in the test, Italian and English), to the same two functions |
| content words, any of them | one search per word, merged and ranked by the rarity of the words each result has. It is not a function of the core: it stood in for an `OR` query, which the core did not offer before [#312](https://github.com/lorenzotricaricoo/Trama/issues/312), and it stays as the point of comparison |
| core, any word | the whole question to `search_knowledge_any` and `search_sources_any` ([#312](https://github.com/lorenzotricaricoo/Trama/issues/312)): any of its words, ranked by FTS5 `bm25`, with the options of [Any word in the core](#any-word-in-the-core) |

A search returns four lists: items, people, projects and sources. **Recall** is, of what a
question expects, the share in the first 5 or 10 results of its kind. **Noise** is, of the
first 5 or 10 results of the kinds the question expects, the share it does not expect. A
question that gets nothing back has a recall of 0 and no noise, and is counted under
"nothing back". The tables average the questions of a kind, not the results. For an
unanswerable question the measure is how often nothing comes back, and how often nothing
has at least half of the words searched in one place (one line of a transcript, one note,
one item).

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
unanswerable ones bring back. It takes a few seconds.

## Numbers

39 questions on 26 sources, 216 items, 29 people and 4 projects. The last four columns are
the baseline with the links.

### Question as typed

| kind | questions | recall@5 | recall@10 | noise@5 | noise@10 | nothing back | links: recall@5 | links: recall@10 | links: noise@10 |
|---|---|---|---|---|---|---|---|---|---|
| fact | 5 | 0% | 0% | - | - | 5 | 0% | 0% | - |
| decision | 4 | 0% | 0% | - | - | 4 | 0% | 0% | - |
| change_over_time | 7 | 0% | 0% | - | - | 7 | 0% | 0% | - |
| owner | 5 | 0% | 0% | - | - | 5 | 0% | 0% | - |
| open_question | 4 | 40% | 40% | 0% | 0% | 1 | 52% | 52% | 0% |
| person | 3 | 0% | 0% | - | - | 3 | 0% | 0% | - |
| paraphrase | 5 | 0% | 0% | - | - | 5 | 0% | 0% | - |
| unanswerable | 6 | - | - | - | - | 6 | - | - | - |
| all with an answer | 33 | 5% | 5% | 0% | 0% | 30 | 6% | 6% | 0% |

### Content words, all of them

| kind | questions | recall@5 | recall@10 | noise@5 | noise@10 | nothing back | links: recall@5 | links: recall@10 | links: noise@10 |
|---|---|---|---|---|---|---|---|---|---|
| fact | 5 | 40% | 40% | 33% | 33% | 2 | 40% | 40% | 33% |
| decision | 4 | 0% | 0% | - | - | 4 | 0% | 0% | - |
| change_over_time | 7 | 14% | 14% | 0% | 0% | 6 | 14% | 14% | 0% |
| owner | 5 | 7% | 7% | 0% | 0% | 4 | 20% | 20% | 0% |
| open_question | 4 | 45% | 45% | 0% | 0% | 1 | 57% | 57% | 0% |
| person | 3 | 36% | 36% | 25% | 25% | 1 | 56% | 56% | 25% |
| paraphrase | 5 | 0% | 0% | - | - | 5 | 0% | 0% | - |
| unanswerable | 6 | - | - | - | - | 6 | - | - | - |
| all with an answer | 33 | 19% | 19% | 15% | 15% | 23 | 24% | 24% | 15% |

### Content words, any of them

| kind | questions | recall@5 | recall@10 | noise@5 | noise@10 | nothing back | links: recall@5 | links: recall@10 | links: noise@10 |
|---|---|---|---|---|---|---|---|---|---|
| fact | 5 | 80% | 80% | 84% | 90% | 0 | 80% | 80% | 90% |
| decision | 4 | 94% | 100% | 77% | 88% | 0 | 94% | 100% | 88% |
| change_over_time | 7 | 75% | 86% | 70% | 82% | 0 | 75% | 89% | 82% |
| owner | 5 | 75% | 75% | 77% | 88% | 0 | 95% | 95% | 86% |
| open_question | 4 | 95% | 95% | 75% | 86% | 0 | 95% | 95% | 86% |
| person | 3 | 47% | 64% | 44% | 40% | 0 | 67% | 83% | 43% |
| paraphrase | 5 | 30% | 55% | 94% | 93% | 0 | 30% | 65% | 92% |
| unanswerable | 6 | - | - | - | - | 0 | - | - | - |
| all with an answer | 33 | 71% | 79% | 76% | 83% | 0 | 76% | 87% | 83% |

### By kind of result

Of what the 33 answerable questions expect (43 items, 8 people, 44 sources), how much is in
the first results of its kind:

| form | kind of result | in the first 5 | in the first 10 | links: first 10 |
|---|---|---|---|---|
| as typed | items | 2 | 2 | 2 |
| as typed | people | 0 | 0 | 0 |
| as typed | sources | 3 | 3 | 4 |
| all words | items | 8 | 8 | 10 |
| all words | people | 2 | 2 | 3 |
| all words | sources | 7 | 7 | 9 |
| any word | items | 29 | 32 | 35 |
| any word | people | 3 | 3 | 6 |
| any word | sources | 36 | 42 | 43 |

### Unanswerable questions

| form | nothing comes back | nothing with half of the words in one place |
|---|---|---|
| as typed | 6 of 6 | 6 of 6 |
| all words | 6 of 6 | 6 of 6 |
| any word | 0 of 6 | 2 of 6 |

### How to read them

- The library is small. With 26 sources, the first 10 are 38% of them by chance, so the
  recall of sources at 10 says little; the first 5 and the items say more. A real library
  has hundreds of sources and thousands of items, and noise there will be higher.
- With 1 to 3 expected results in a list of 10, noise cannot be low: the 83% of "any word"
  mostly says that 10 results were returned, not that the right ones are far down. Recall
  at 5 says more about it.
- The wording of the items is that of the truth, short and clean. A model records them
  with its own wording, and the numbers say nothing about that.
- Meetings have no title (the summary writes it, and no summary runs here), and the
  summaries, the bodies of pages and the quotes of items are not indexed by the core, so
  the search reads transcripts, notes, item texts and names.
- One run is the whole evaluation: it is deterministic, and there is nothing to average.

## What full-text misses

Each example is a question of the set; its id is in the by-question list that the test
prints.

**A question as typed finds nothing.** 30 of 33 questions with an answer return nothing,
and the 3 that do are open questions worded like the source. The search
requires every word, and a question has words that no item has: Q01 "Dopo quante ore scade
il magic link?" has "quante". The same question without its function words finds the item
(`S19-d2`) first. This is a property of the query form, not of the index.

**All the content words still find little.** 23 of 33 questions return nothing, because a
word of the question is not in the text of the item. Q06 asks what was decided about the
push notifications "dell'app Ghianda": the decision is "Le notifiche push si inviano solo con
consenso esplicito (opt-in), mai attive di default", and Ghianda is the project, not a word of
the item. Q10 asks when the freeze of the legacy reports of Marea "è previsto": neither
"previsto" nor "Marea" is in the three decisions. The search reads the text of an item and
the name of a project apart; it does not combine them.

**Any word finds the item, among others.** The recall at 10 is 100% for the decisions and
86% for the changes over time, with 88% and 82% noise, and 71% of what is expected is in
the first 5: the item is there, with results that share a common word. Q17 finds the
action first and a requirement about "la nuova piattaforma" second. Some expected items
are only just out of reach: `S01-d1` (Q11) and `S23-d6` (Q21) are the 11th item, `S21-d1`
(Q15) the 12th, `S18-d1` (Q14) the 18th.

**Word forms.** The search matches the start of a word, so "punti" does not find "punto"
and "stimava" does not find "stima". Q15 asks how the points of the app work today: the two
decisions are one point per euro (`S04-d1`, "un punto") and one point per two euros
(`S21-d1`, "regola dei punti"). The first is not among the items found at all, the second
is the 12th; the first results are other items on "app" and "punti" (`S12-r1`, `S15-r1`).
Q03 asks how long Marco Bellini estimated the pilot: the transcript of S07 says "la stima"
and "circa otto settimane", no item records it, and S07 is not among the first 10
sources.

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

**Paraphrases.** With few shared words, "any word" finds 55% of what is expected, with 93%
noise. Q33 asks how long passes between the payment at the till and the update of the
loyalty balance; the item (`S15-r1`, "il cliente deve vedere i punti nell'app entro pochi
secondi dall'acquisto") has no word in common, and the first results are about the tracking
of the foreign courier ("tempi di aggiornamento"). Q32, an English question about an Italian
source, does not find `S23-d1` ("poi gli esteri a gennaio") at all, and Q30, which asks if the
app holds when the shop has no signal, finds the Italian requirement (`S12-r1`) as the 8th
item and the English one (`S24-r1`, "keep working offline at the till") as the 22nd.

**Unanswerable questions.** The two forms that need every word return nothing, which is
right here and is also what they do for the questions with an answer. "Any word" returns
something for all 6, and for 4 of them a result has at least half of the words in one place:
Q35 asks the salary of Davide Longo and returns the person; Q37 asks the price of the new
push provider and returns `S24-q1` and `S24-d1`, the question about Android and the decision
to move to it, which have 3 of the 4 words.
The cut of half the words does not tell these from a real answer.

## What the numbers say

- Most of what full-text fails to find in this set is a matter of how the question becomes a
  search, not of meaning: from 5% (as typed) to 19% (all content words) to 79% (any word) of
  what is expected in the first 10, with the same index. Stop words, `OR` and ranking are
  decisions about the query, and none of them needs a model.
- With the query decided, what remains missing is of four kinds: word forms ("punti" and
  "punto"), words that live in another record (the project of an item, the role of a
  person), links the data does not have (a decision that changes a requirement), and wording
  with nothing in common (Q33, the English question). The set has 5 paraphrases; with any
  word they get 55% at 10 against 79% for the questions with an answer, and the group is
  too small to say more.
- The links add 8 points of recall at 10 (79% to 87%) and none of noise. They help the
  owners (95% against 75% at 5), the questions about a person (83% against 64%) and, once, a change over
  time (89% against 86%); they cannot bring what the data does not link.
- A question with no answer gets results from every form that is not as strict as the
  command bar. What would tell them apart (a cut on the score, on the words, on a distance)
  is not in these numbers.
- This evaluation does not measure vectors, and nothing here says how many of these misses
  they would fix.

## Any word in the core

[#312](https://github.com/lorenzotricaricoo/Trama/issues/312) adds to the core a search for
a question in plain words, next to the one of the search box, which does not change:
`Library::search_knowledge_any` and `Library::search_sources_any`. The question is split
into words as the index splits text (at anything that is not a letter or a digit, an
apostrophe too), each word is quoted and matched as the start of a word, and the words are
joined with `OR`, so any of them is enough. FTS5 ranks what it finds with `bm25`: a result
with more of the rarer words, in a shorter text, comes first. Nothing typed reaches FTS5 as
query syntax: `OR`, `NEAR(`, quotes, `*`, `^`, `:` and `-` become words or are split away.
A source keeps its best 3 hits and is ranked by its best one. No schema, no tokenizer and
no dependency changed.

The variants, each measured as its own row. (b) is the default; (c) is an option of the
core (`AnyWord::word_forms`), off by default; (d) was tried and removed:

| | variant | what it does |
|---|---|---|
| (a) | none | every word of the question, `bm25` |
| (b) | stop words left out | (a) without the words of one character and those of a list of 166 Italian and English articles, prepositions, pronouns, question words and forms of the auxiliary verbs (in the code, no dependency); a word typed in capitals with two letters or more ("IT", "HR", "SSO") is never left out |
| (c) | word forms | (b), and a word of 4 characters or more loses one final vowel (`punti` → `punt`, `città` → `citt`), then is cut to at most 5 or 6 characters (`stimava` → `stima` with 5, `stimav` with 6), never under 3; it still matches as the start of a word. Tried with no cut, 6 and 5 |
| (d) | titles first (removed) | (b), and a source whose title has words of the question comes before the others, the one with more of them first, as the search box does with a title that has every word |

What (d) stood for: the issue asked for `bm25` weights for names and titles over the body
text, and the tables have no such columns. Each FTS5 table indexes one column, `text`. In the
index of the knowledge, names, other names and item texts are rows told apart by a column
that is not indexed, and the results are already split by kind (projects and people match
on names only, items on text only), so a weight between them would change no list. The
titles of sources are not in any FTS5 table: the search box matches them with `LIKE`. A
weight on titles would need a title column in the index, which is a schema change; (d)
measured what putting titles first does without one. It made things worse and was removed
from the core and from the test; its row can be reproduced at commit `4edd120` (the option
is in the core at `906c61e`).

### Numbers

The 33 questions with an answer, the same denominators as above. The first three rows are
those of #287; "links" is the baseline with the links.

| form | recall@5 | recall@10 | noise@5 | noise@10 | items in first 5 | items in first 10 | links: recall@10 | unanswerable: nothing back | unanswerable: nothing with half the words |
|---|---|---|---|---|---|---|---|---|---|
| question as typed (every word) | 5% | 5% | 0% | 0% | 2 of 43 | 2 of 43 | 6% | 6 of 6 | 6 of 6 |
| content words, all of them | 19% | 19% | 15% | 15% | 8 of 43 | 8 of 43 | 24% | 6 of 6 | 6 of 6 |
| content words, any of them (merged in the test) | 71% | 79% | 76% | 83% | 29 of 43 | 32 of 43 | 87% | 0 of 6 | 2 of 6 |
| (a) core, any word, `bm25` | 68% | 80% | 82% | 89% | 28 of 43 | 31 of 43 | 86% | 0 of 6 | 1 of 6 |
| **(b) (a) without stop words, the default** | **70%** | **82%** | **76%** | **83%** | **30 of 43** | **33 of 43** | **89%** | **0 of 6** | **2 of 6** |
| (c) (b) + word forms, final vowel only | 71% | 81% | 77% | 85% | 29 of 43 | 33 of 43 | 89% | 0 of 6 | 2 of 6 |
| (c) (b) + word forms, cut to 6 | 73% | 81% | 77% | 85% | 30 of 43 | 33 of 43 | 89% | 0 of 6 | 2 of 6 |
| (c) (b) + word forms, cut to 5 | 76% | 81% | 76% | 85% | 30 of 43 | 33 of 43 | 89% | 0 of 6 | 2 of 6 |
| (d) (b) + titles first, removed (commit `4edd120`) | 70% | 82% | 75% | 82% | 30 of 43 | 33 of 43 | 86% | 0 of 6 | 2 of 6 |

The default (b), by kind of question:

| kind | questions | recall@5 | recall@10 | noise@5 | noise@10 | nothing back | links: recall@5 | links: recall@10 | links: noise@10 |
|---|---|---|---|---|---|---|---|---|---|
| fact | 5 | 70% | 90% | 86% | 89% | 0 | 70% | 100% | 88% |
| decision | 4 | 94% | 100% | 77% | 88% | 0 | 94% | 100% | 88% |
| change_over_time | 7 | 75% | 89% | 70% | 82% | 0 | 75% | 93% | 81% |
| owner | 5 | 68% | 75% | 79% | 88% | 0 | 88% | 95% | 86% |
| open_question | 4 | 95% | 95% | 75% | 86% | 0 | 95% | 95% | 86% |
| person | 3 | 64% | 64% | 38% | 41% | 0 | 83% | 83% | 43% |
| paraphrase | 5 | 30% | 55% | 94% | 93% | 0 | 30% | 55% | 93% |
| unanswerable | 6 | - | - | - | - | 0 | - | - | - |
| all with an answer | 33 | 70% | 82% | 76% | 83% | 0 | 75% | 89% | 83% |

Of what the 33 questions expect, with (b): items 30 of 43 in the first 5 and 33 in the first
10 (36 with the links), people 3 and 3 of 8 (6), sources 34 and 42 of 44 (43).
The row (d) is as measured at its commit, before Q26 was corrected: its noise is one point
lower than it would be now.

What each variant changes, question by question (recall at 5, then at 10). A change carried
by one or two questions of 33 is within what a different wording of the same questions
would move, and is read as noise here:

| variant | against | better | worse |
|---|---|---|---|
| (b) | the merge in the test (#287) | 4: Q03, Q12, Q15, Q28 | 4: Q02, Q13, Q14, Q20 |
| (b) | (a) | 4: Q06, Q09, Q11, Q30 | 1: Q23 |
| (c) final vowel only | (b) | 2: Q20, Q30 | 2: Q13, Q15 |
| (c) cut to 6 | (b) | 4: Q06, Q20, Q30, Q32 | 2: Q13, Q15 |
| (c) cut to 5 | (b) | 5: Q03, Q06, Q20, Q30, Q32 | 2: Q13, Q15 |
| (d), removed | (b) | 1: Q14 | 2: Q12, Q15 |

### What the numbers say

- **The core's `bm25` does what the merge in the test did.** With the same words, (b) and the
  stand-in of #287 are within 3 points everywhere (70% against 71% at 5, 82% against 79% at
  10, the same noise), and they differ on 8 questions, 4 each way. The 79% that #287
  measured was not an artefact of the merge.
- **Stop words matter for the ranking, not for what is found.** (a) finds about as much at 10
  (80%) but ranks worse: the noise at 10 goes from 83% to 89%, and 4 questions lose an
  expected result from the first 5 or 10. `bm25` gives a common word a small weight, not
  none, and a short text that has only "di" and "il" still comes up. (b) is the default.
- **Word forms move results into the first 5, and cost a little at 10.** Cut to 5, they raise
  recall at 5 from 70% to 76% and lower it at 10 from 82% to 81%, with 2 points more noise
  at 10; the items found do not change (30 and 33 of 43), the gain is in sources (34 to 38
  in the first 5). Q03 ("stimava") brings the transcript that says "la stima" into the
  first 5; Q15
  ("punti") does not find `S04-d1` ("un punto") any better, because "punt" also matches
  every other item about points, and loses a source from the first 5. Q13 loses a source
  from the first 10 (`segue` → `segu`, `tempo` → `temp` match more). What the cut breaks:
  a short prefix matches unrelated words (`portale` → `porta`: porta, portare, portafoglio;
  `move` → `mov`: movie), words of 3 characters are not touched (`ore` does not find `ora`),
  and the rule knows nothing of irregular forms or of English (`stimava` is reached only
  with a cut of 5). **Word forms are off by default**, for three reasons: their gain is in
  the first 5 only and none in the first 10, the cut was picked among three tried on this
  set, and the noise a short prefix adds in a library of real size is not measured. They stay
  an option of the core (`AnyWord::word_forms`), as the one variant that moves the first 5.
- **Titles first makes things worse, and was removed.** One question better (Q14), two worse
  (Q12, Q15), and the links lose 3 points at 10: in this set the titles of notes and
  documents repeat words that their text has anyway, and putting them first pushes down
  sources that the ranking had right. `search_sources_any` does not read titles.
- **Unanswerable questions still get results.** No variant returns nothing for any of the 6,
  and the cut of half the words separates them no better than before (2 of 6 for (b)).
  Telling "no answer" from a weak answer needs a cut on the score or a reading by a model,
  and neither is here.

### Honesty notes

- The set is synthetic: 26 sources and 39 questions written for the evaluation, with items
  worded as the truth words them. The numbers are measured on the same questions the
  options were chosen on: the list of stop words was written by someone who had read them,
  the rule that keeps a word in capitals came from reading Q28 ("IT" dropped as the
  pronoun "it"), and the cuts of the word forms were picked after seeing the first results. Read the
  choice of default as tuned on this set, not as proof on other questions.
- With 33 questions, one question is 3 points of recall. Differences under about 5 points
  ((b) against the merge, (c) at 10, (d)) say nothing either way.
- Not checked: a library of real size (the noise of the word forms and of common words grows
  with it), the speed of an `OR` query with many words on a large library (`bm25` ranks
  every row that has any word), questions in other languages than Italian and English
  (the stop words cover those two only), and the wiring of these functions into the local
  API (`task_brief`, `search`), which comes after #285.

### What is still missed

With the default (b), 16 of 33 questions miss something in the first 10. By cause:

- **Words that live in another record.** The owner of an action (Q17, Q19: Tommaso Rinaldi;
  Q18: Federico) is found only through the action, which the links do; the role of a
  person (Q28: who follows the IT of Valmora) is not indexed at all; Q23 finds the decision
  that names Luca Galli and not the person, whose name is not in the question.
- **Links the data does not have.** Q14 finds the requirement on the languages and not the
  decision that took German away (`S18-d1`); Q21 does not find `S23-d6`.
- **Different words for the same thing.** Q11 ("login") and the old decision "l'accesso al
  portale avviene in SSO" (`S01-d1`, found only through the links); Q29 ("si collegano da
  casa", "presentarsi in ufficio") and `S25-d2`; Q33 (payment at the till, loyalty balance)
  finds nothing it expects.
- **Another language.** Q32, in English, does not find `S23-d1` ("poi gli esteri a
  gennaio"), and Q30 finds the Italian requirement (`S12-r1`, 8th) but not the English one
  (`S24-r1`).
- **Word forms.** Q15 does not find `S04-d1` ("un punto") among the items, with or without
  the word forms.
- **Found through the links only.** The person questions (Q26, Q27) miss an action the
  person owns, and Q02 finds the decision (2nd) but not the meeting it was said in (`S13`);
  the links bring all three into the first 10.

Of these, only the word forms are a matter of the index. A stemming tokenizer would match
them without the noise of a short prefix, but FTS5 ships only `porter`, which is English;
an Italian one would be a tokenizer written in Rust and registered with SQLite, a stemmer
crate (a new dependency), and a migration that rebuilds the three FTS5 tables of every
library. The numbers do not ask for it: the crude cut finds nothing more in the first 10,
moves 5 questions up into the first 5 and 2 down, and a stemmer would act on the same
questions (Q03, Q15 and the like). The rest is
paraphrase, another language, or knowledge kept in another record: what vectors would be
measured against, and what the links already recover in part.

### Queries written by a model

An MCP client does not send the question as the user asked it: the agent writes its own
query. To measure the first half of that, two models were given the 39 questions and
nothing else (no sources, no expected answers, no tools), the description of the search
("matches any word of the query, each as the start of a word; ranked by relevance; no
synonyms, no stemming, no translation") and the hint that the library is mostly in
Italian, and each wrote 1 to 3 key-word queries per question, best first:
[`evals/curator/data/queries/`](../../evals/curator/data/queries/) (Claude Haiku 5.5, 117
queries; Claude Sonnet 5.5, 78 queries; written on 7 December 2026). The test runs them
through the core three ways: the first query to the search box (every word), the first
query to the any-word search (b), and every query to (b), reading the first 10 of each kind
of each and keeping the union, as a client that searches up to three times and reads
everything. For the union, recall and noise are over every result read, not the first 10.
The same 33 questions with an answer and 43 items; "results to read" counts results of
every kind (items, people, projects, sources).

| queries | form | recall@5 | recall@10 (union: all read) | noise@5 | noise@10 (union: all read) | items found of 43 | results to read per question | answerable with nothing back | unanswerable: nothing back |
|---|---|---|---|---|---|---|---|---|---|
| the question | every word (search box) | 5% | 5% | 0% | 0% | 2 | 0.2 | 30 of 33 | 6 of 6 |
| the question | any word (b) | 70% | 82% | 76% | 83% | 33 | 18.5 | 0 of 33 | 0 of 6 |
| Haiku | first query, every word (search box) | 24% | 24% | 35% | 35% | 10 | 1.0 | 18 of 33 | 6 of 6 |
| Haiku | first query, any word (b) | 79% | 85% | 74% | 82% | 34 | 17.7 | 0 of 33 | 0 of 6 |
| Haiku | all queries, any word (b), union | - | 86% | - | 87% | 35 | 22.1 | 0 of 33 | 0 of 6 |
| Sonnet | first query, every word (search box) | 18% | 18% | 33% | 33% | 8 | 0.7 | 20 of 33 | 5 of 6 |
| Sonnet | first query, any word (b) | 78% | 84% | 74% | 83% | 33 | 18.1 | 0 of 33 | 0 of 6 |
| Sonnet | all queries, any word (b), union | - | 92% | - | 83% | 39 | 22.0 | 0 of 33 | 0 of 6 |

- **Key words move results into the first 5.** The first query of either model, with any
  word, has 78% to 79% of what is expected in the first 5, against 70% for the question
  itself, with a little less noise (74% against 76%). In the first 10 the gain is 2 to 3
  points (84% and 85% against 82%), about one question: noise.
- **Key words are not enough for the search box.** Every word of the first query must
  match, and 18 (Haiku) and 20 (Sonnet) of the 33 questions get nothing back: 24% and 18%
  of what is expected, against 5% for the question as typed. An agent's key words still
  include words the record does not have.
- **More queries find more, and cost more reading.** Reading the first 10 of every query
  raises what is found to 86% (Haiku) and 92% (Sonnet), 35 and 39 of 43 items, for about 22
  results per question instead of 18. Part of that is reading more, not searching better:
  this measure does not say what the question itself would find if read to 22 results.
  Sonnet's one extra query adds more than Haiku's two (several of Haiku's are the first
  query in another order, as "Walsh Kevin").
- **Unanswerable questions still get results** from every any-word form; only the search
  box returns nothing for them, as it does for most answerable ones.

Expected results that no form finds, in what each form reads (without the links), and why:

- Q15: `S04-d1` ("un punto per ogni euro"). Every query says "punti"; a word form, the one
  miss of the index.
- Q17, Q19 (Tommaso Rinaldi), Q18 (Federico): the owner of an action. No query names a
  person, since the question asks who; the person is not in the text of the action, and
  the links find them.
- Q21: `S23-d6` ("L'invito lo manda il customer care di Valmora"). It shares "invito" with
  the queries, and the items about the portal and its customers rank above it.
- Q26 (`S21-a7`), Q27 (`S22-a5`): an action owned by the person asked about, whose name is
  not in the text of the action; the links find them.
- Q28: Elena Sartori, who follows the IT of Valmora. The role of a person is not indexed.
  "IT" was first dropped as the English stop word "it"; a word in capitals is now kept,
  which finds nothing more here and brings in "italiano" (the search matches the start of
  a word), so the rows above moved by a few tenths of a result to read and at most one point of
  noise.

What the misses have in common: six of the eight ask who owns an action (Q17, Q18, Q19,
Q26, Q27) or who a person is (Q28), and the owner's name and the role are not in what the
index holds, so no query finds them. In the MCP server of ADR 0011 those are questions
for `person` and for the actions of `project_brief`, not for `search`; that is not
measured here. Making `search` find them would mean indexing the owner's name with the
item: a change to what `knowledge_search` stores (today one row per item, its text), with
new rows or a new column, triggers that follow the owner and a renamed person, and a
migration that fills it for every library. Not done.

### What it means for `task_brief`

For the `task_brief` and `search` of the MCP server ([ADR 0011](https://github.com/lorenzotricaricoo/Trama/blob/docs/adr-0011-mcp-server/docs/adr/0011-mcp-server.md)):

- The any-word search is the mode to wire. On the question as asked it finds what the
  merge by hand of #287 found (82% in the first 10 against 79%, the same noise), in one
  query instead of one per word. On a model's key words the search box fails one question
  in two.
- An agent that writes its own key words does better than the question itself in the first
  5 (78% to 79% against 70%), and about the same in the first 10. Searching two or three
  times and reading everything reaches 86% to 92%, at about 22 results to read per
  question, with 83% to 87% of them noise.
- What remains missed by every form is mostly knowledge kept in another record (the owner
  of an action, the role of a person), which the links recover in part, and one word form.
- Limits: two models, one run each, one prompt; no second round in which the agent reads
  the results and searches again; a synthetic set of 26 sources, on which the stop words
  were chosen. Whether vectors are needed is not decided by these numbers.

## An agent in front of the tools

[#324](https://github.com/lorenzotricaricoo/Trama/issues/324) puts an agent in front of
`trama-mcp` and asks it the 39 questions. It was run once on 7 December 2026, with Haiku on
both forms of `search` and Sonnet on one: the numbers are in
[What the runs say](#what-the-runs-say).

### What it measures

The agent is the `claude` CLI with the six tools of `trama-mcp` and nothing else, on the
library of this evaluation (the 26 sources and the knowledge of the truth). Each question is
one run of the agent. For each run the harness records the tools called, in order, with
their arguments; the size of each result; the items, people, projects and sources each
result held; the answer; the turns and the time. Then:

- **Without a model.** Of what a question expects (its items, people and projects, and the
  sources of its items), how much was in something the agent read, and how many of the 33
  answerable questions had all of it. A record counts as read when its id is in a tool's
  result: an item in a search, a person as the owner of an action, a source cited by an
  item. Also the tool calls per question (median and maximum) and which tools, the
  characters read and the seconds.
- **Verdicts without a model.** A question with no answer is right when the answer says it
  does not know (the instruction asks for "Non lo so" or "I don't know"; a list of other
  ways to say it is accepted). A question that expects a person it does not name (Q17,
  Q18, Q19, Q23, Q28) is right when the full name is in the answer. The rest of the answer
  is not read.
- **Verdicts by a judge.** For the other 28 answerable questions, one call to a model with
  no tools: the question, the texts of the expected items from the truth (with owner, date
  and state), the people and their role, the note of the question when it has one, and the
  answer. It replies `right`, `partly` or `wrong` and one line of reason. Its verdicts are
  counted apart from the others.

The question is sent as written in the set, after one fixed instruction
([`agent_prompts/question.txt`](../../evals/curator/agent_prompts/question.txt)): answer from
the trama tools only, in the language of the question, briefly, and say plainly when the
library does not say. The judge's prompt is
[`agent_prompts/judge.txt`](../../evals/curator/agent_prompts/judge.txt).

### Two forms of `search`

The example serves `search` in one of two forms, chosen when it starts; the client and the
tool's schema do not change:

- `--search every`: every word must match, as in the search box and in the app today.
- `--search any`: any word, ranked by `bm25`, with the default options of
  [Any word in the core](#any-word-in-the-core).

The switch is `trama_core::api::Options` (`handle_with`, `serve_connection_with`), which only
the example sets; the app serves the default. If the numbers favour any word, the real
change is to make it what `methods::search` does, not an option: the app has no reason to
offer both. The tool's description still says "every word must match" in both forms, so an
agent of the any-word run is told something false and may write shorter queries than it
could.

Through the API, with the question as typed: Q01 ("Dopo quante ore scade il magic link?"),
Q17 (who creates the service account) and Q33 (payment at the till and loyalty balance)
return nothing with every word. With any word, Q01 has `S19-d2` first among 10 items, Q17
has `S03-a2` first (its owner, Tommaso Rinaldi, comes with it), and Q33 has 10 items and 10
sources, none of them expected. Q35, with no answer, returns nothing with every word, and
the person Davide Longo and 3 items with any word.

### Running it

It needs the `claude` CLI, logged in: the harness uses the CLI's own login and reads no key.
From the repository root, in one terminal per library (each serves until Enter):

```sh
cargo build -p trama-mcp --bins --examples
cargo run -p trama-mcp --example demo_library -- --eval --search every /tmp/trama-eval-every
cargo run -p trama-mcp --example demo_library -- --eval --search any /tmp/trama-eval-any
```

`--eval` fills the new folder with the library of this evaluation, built by the same code
as the test ([`crates/core/tests/eval_library`](../../crates/core/tests/eval_library/mod.rs)),
and writes `eval-keys.json` there: the ids of the library by the keys the questions use,
and the form of `search`. Then, in `evals/curator`:

```sh
python3 -I agent_answers.py run --library /tmp/trama-eval-every --out out/agent/haiku-every.jsonl --model haiku --dry-run
python3 -I agent_answers.py run --library /tmp/trama-eval-every --out out/agent/haiku-every.jsonl --model haiku --limit 3
python3 -I agent_answers.py run --library /tmp/trama-eval-every --out out/agent/haiku-every.jsonl --model haiku
python3 -I agent_answers.py run --library /tmp/trama-eval-any --out out/agent/haiku-any.jsonl --model haiku
python3 -I agent_answers.py run --library /tmp/trama-eval-<better> --out out/agent/sonnet-<better>.jsonl --model sonnet
python3 -I agent_answers.py judge out/agent/haiku-every.jsonl --dry-run
python3 -I agent_answers.py judge out/agent/haiku-every.jsonl     # and the other two runs
python3 -I agent_answers.py report out/agent/*.jsonl
```

- `run` refuses a folder without `eval-keys.json`, so it cannot be pointed at a real
  library. Each question runs in a new empty folder, with only `HOME`, `USER`, `PATH` and
  `TMPDIR` (`env -i`), `--strict-mcp-config`, `--setting-sources project` and the six
  tools allowed. Options: `--model` (default `haiku`), `--parallel` (default 4),
  `--timeout` in seconds per question (default 180), `--limit N` for the first N questions,
  `--questions Q01,Q02`, `--dry-run` to print the commands and call nothing. A question
  that fails or times out is asked again once. The first usage-limit or login error stops
  the run; running the same command again skips the questions already recorded. The raw
  stream of each try is kept next to the JSONL, in `<run>.streams/`.
- `judge` writes `<run>.verdicts.jsonl`: the verdicts without a model first, then one call
  per remaining answer (`--model`, default `sonnet`), asked again once if it gives no
  verdict. Answers already judged are skipped.
- `report` calls nothing: it prints the measures of each run file, with its verdicts.

The tests are in `evals/curator/tests/test_agent.py` and run with the others
(`python3 -I -m unittest discover -s tests`).

### What the runs say

One run of each, on 7 December 2026, with the `claude` CLI 2.1.337 and its own login:
Haiku 5.5 on both forms of `search`, then Sonnet 5.5 on every word, the form that did
better for Haiku. The judge was Sonnet 5.5. The files of the runs are not in the repository
(`out/` is ignored). Q26 was corrected after the runs (it expected `S15-a1`, an action that
`S21-a5` closes, and now expects `S21-a7`, the one still open): its three answers were
judged again and the records read were counted again, with no new run of the agent.

| measure | Haiku, every word | Haiku, any word | Sonnet, every word |
|---|---|---|---|
| questions recorded / failed | 39 / 0 | 39 / 0 | 39 / 1 (Q16, timed out twice) |
| answers right (both kinds of verdict) | 38 of 39 | 35 of 39 | 36 of 38 |
| ... without a model: right / partly / wrong | 11 / 0 / 0 | 10 / 0 / 1 | 11 / 0 / 0 |
| ... by the judge: right / partly / wrong | 27 / 1 / 0 | 25 / 2 / 1 | 25 / 2 / 0 |
| unanswerable: says it does not know | 6 of 6 | 6 of 6 | 6 of 6 |
| expected records in what the agent read | 91 of 95 (96%) | 88 of 95 (93%) | 89 of 93 (96%) |
| ... items | 41 of 43 | 38 of 43 | 39 of 42 |
| ... people | 6 of 8 | 6 of 8 | 7 of 8 |
| ... sources | 44 of 44 | 44 of 44 | 43 of 43 |
| answerable questions fully covered | 29 of 33 | 27 of 33 | 28 of 32 |
| tool calls per question, median / max | 3 / 9 | 2 / 6 | 4 / 12 |
| `search` / `read_source` / `project_brief` calls | 83 / 12 / 18 | 60 / 10 / 7 | 52 / 60 / 22 |
| `list_projects` / `person` calls | 28 / 5 | 26 / 4 | 21 / 5 |
| tool calls that failed | 2 | 0 | 0 |
| characters read per question, median / max | 9181 / 38234 | 12890 / 63110 | 26580 / 68443 |
| seconds per question, median / max | 5.5 / 10.2 | 5.2 / 12.0 | 64.7 / 156.0 |

No run called a tool outside `trama-mcp`. The calls made: 120 agent runs (117 and 3 second
tries, all of Sonnet) and 86 judge calls (83, and 3 for Q26 again).

- **The agent answers with the search of today.** Asked as typed, the search box finds 5%
  of what the questions expect ([Question as typed](#question-as-typed)); an agent
  does not type the question. Haiku searched 83 times for 39 questions, with its own words
  and more than once, and read 96% of the expected records.
- **Any word gives no advantage that one run can show.** It saves about one call per
  question and reads more text (12890 characters at the median against 9181), and the
  answers are not better: 35 right against 38. With one run of each, 35 against 38 is
  within what a second run could reverse. Nothing here asks to change `methods::search`.
- **No answer was made up.** On the 6 questions the library cannot answer, every run says
  it does not know. An agent also says it does not know on some answerable questions (8, 7
  and 10 of them): most are questions the library records as still open (Q22, Q24, Q25),
  where that is the right answer, and the judge counts them right.
- **Sonnet reads more and does not answer better here.** It called `read_source` 60 times
  against 12 and read about three times the text; 36 right of 38. Its seconds do not
  measure the model: the API answered "overloaded" 157 times during the run (36 of its 42
  streams hold at least one retry, none of Haiku's do), and Q16 timed out at 180 seconds on
  both tries while retrying.
- **Q26 was a defect of the set, not of the agent.** "Chi è Kevin Walsh?" expected the
  action `S15-a1` (the sandbox credentials), which `S21-a5` closes. All three runs reported
  the action that is open, `S21-a7`, and the judge, given `S15-a1` as open, said `partly`.
  With the question corrected, the judge says `right` for all three. The text given to
  the judge still calls an action open when a later source closes it; the two questions
  that expect such an action today (Q17, Q19) are decided by the name, without a model.
- **The name check is strict.** Q17 in the any-word run answers "Tommaso", the right
  person, and is counted wrong because the full name is not there.
- **Owner and role outside the index do not show here.** People are the records least read
  (6 or 7 of 8), and the questions about who does what are still answered right: the agent
  reaches the person through the action that names them, or through `person`.
- **`person` and `project_brief` take an id.** The two failed calls are Haiku passing a
  name ("Kevin Walsh", "Ghianda Loyalty"). For the person it called again with the id; for
  the project it went back to `search`.

### Limits

- The set is synthetic: 26 sources and 39 questions written for these evaluations, and the
  stop words of the any-word search were chosen on them.
- One run per model and form: a model's answer varies between runs, and nothing is
  averaged.
- The judge is a model, and its verdicts are kept apart from those decided without one. The
  name check does not read the rest of the answer, and a wrong extra name passes.
- The knowledge of this library is the truth's, complete and well worded. A real library
  holds what the curator kept, with its misses and its wording.
- The tool's description of `search` says "every word" in both forms.

## What is not measured

Wording of items by a real model, a library of real size, the reading of the first results
by a model (the measure is the position of the expected results, not whether an agent
answers right), and the summaries of meetings, which no search reads today.
