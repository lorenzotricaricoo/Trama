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
| content words, any of them | one search per word, merged and ranked by the rarity of the words each result has. It is not a function of the core: it stands in for an `OR` query, which the core does not offer (it turns every word it is given into a prefix term and requires all of them) |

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
the baseline with the links. These were measured before S27 and S28 were added
([#336](https://github.com/lorenzotricaricoo/Trama/issues/336)); with them the library holds
28 sources, 262 items and 31 people, and the `report` test prints the new numbers.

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

## What is not measured

Wording of items by a real model, a library of real size, the reading of the first results
by a model (the measure is the position of the expected results, not whether an agent
answers right), and the summaries of meetings, which no search reads today.
