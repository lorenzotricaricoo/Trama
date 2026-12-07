# 0009. The curator pipeline

- **Status:** Accepted, amended by [ADR 0010](0010-curator-asks-only-about-people-and-projects.md)
- **Date:** 2026-11-28

## Context

[ADR 0004](0004-layered-knowledge-model.md) introduced the automatic curator that keeps
projects, people and their items up to date from the sources. Phase 2 of the
[MVP](../vision.md#mvp) builds it. Spike
[#12](https://github.com/lorenzotricaricoo/Trama/issues/12) measured cheap models on 18
synthetic sources:

- assigning sources to projects was exact and stable;
- people (F1 ≈ 0.98) and decisions (0.87–0.99) were reliable;
- actions and requirements were over-extracted (precision 54–65%), because plans, wishes
  and checklist lines became actions or requirements;
- only `claude-haiku-5-5` gave a confidence that separates errors from correct items;
- some replies were valid JSON matching the schema but empty;
- linking an item to one found in an earlier source (an action closed later, a decision
  changed later) was not measured.

What was still open: when the curator runs, what it may do on its own, how it handles
actions and requirements, how its changes are undone, and what happens to the sources
recorded in phase 1.

## Decision

### Scope of phase 2

- The curator handles **projects, people, decisions, actions, requirements and open
  questions**.
- **Terms** (a glossary) come after phase 2, together with topic pages. The spike did
  not measure them.
- The **index** (text chunks with embeddings, layer 2 of ADR 0004) and search by meaning
  move to phase 3, where the chat uses them. In phase 2 the curator finds known items by
  name, alias and full-text search.
- Pages are written in the **app's language**. Quotes and evidence stay in the language
  of the source.

### When it runs

- A **curate** job is queued for every new source version, in the same queue as the
  summary ([jobs](../architecture/data-model.md#job)):
  - meetings: right after the summary of a sealed transcription;
  - notes: when the open version has not changed for 10 minutes. The curator seals it,
    so what it cites can no longer change;
  - imported notes: right away, since their first version is already sealed.
- A source transcribed again gets a new version. The curator processes it again and
  compares the result with the previous run ([data model](../architecture/data-model.md#how-phase-2-attaches)).

### What it does with a source

Each step is a separate model call with structured output, so a failed step is retried
alone:

1. **Assignment.** The source belongs to zero, one or more projects, chosen from the
   known projects (name, aliases, a one-line description), with a confidence for each.
   It can also propose a project that does not exist yet.
2. **Extraction.** People, decisions, actions, requirements and open questions. Each
   item has a verbatim **evidence** quote and a confidence. Its text is the item alone,
   in one sentence in the language of the source, with no remarks about the source or
   the transcript (an obvious transcription error may be corrected, not commented on).
   An action also has an owner, a status and, when the source says one, a **deadline**
   (`due_on`): a calendar date the model works out from the date of the source
   ("entro venerdì", "entro fine mese"). It is never invented: no date said, no
   deadline.
3. **Filter.** A second pass with the same cheap model checks only actions and
   requirements:
   - an action needs an owner and a commitment;
   - a requirement needs a stated need, not a wish or an idea.

   Candidates that fail are dropped.
4. **Linking.** The items are compared with the open items of the same projects and with
   the known people:
   - a person matches someone already known, or is new;
   - an action may close or update an open one (a new deadline, a new owner). A deadline
     the new action does not say is left as it is;
   - a decision may replace an earlier one.
5. **Apply.** Every result becomes a **change**:
   - confident changes are applied at once;
   - uncertain ones become **doubts** in the review queue.
6. **Pages.** The project and person pages touched by the changes are marked to be
   rewritten. Page writing is a separate job ([below](#pages)).

Checks before anything is stored ([principle A4](../principles.md#a4--llm-calls-are-robust-from-day-one)):

- **Degenerate replies.** A reply with empty fields, a confidence of 0 or text that is
  not a sentence is asked again by the call, and after its last attempt the job fails
  visibly, without being run again: the same prompt would pay for the same calls once
  more. A degenerate reply is never stored.
- **Evidence.** Every quote must be found in the source text, allowing for small
  differences in spacing and punctuation. The quote is then mapped to its transcript
  segment, stretch of note text or recording note. An item whose quote is not found is
  dropped.
- **Dates.** A deadline or decision date that is not a calendar date (`2026-02-30`,
  "venerdì") is dropped; the item stays.
- **Long sources.** A source is split on segment boundaries, with some overlap, and the
  results are merged (an item found in two parts is kept once). The assignment reads as
  much as fits the model's context window (read from the catalogue). The extraction and
  the filter read smaller parts, sized so the extraction reply fits its output limit:
  the reply quotes every item, so it grows with the source, and a 36–48 minute meeting
  overflowed 8,192 tokens in one request (#140). A part holds half the extraction's
  output limit in source tokens, about 4,000 by default, so a meeting of an hour is
  about five parts. A filter or linking request takes no more candidates than its reply
  can answer within its own limit. A part halved after a cut reply (below) splits
  between its lines; a part of one line, such as a note of one long paragraph, splits
  inside it: at the end of a sentence near the middle, else between words, else between
  characters (#178). A meeting's segment is cut after its `[HH:MM:SS] Speaker:` prefix,
  which the second piece repeats.
- **Copies across parts** (#235). The merge above catches an item found twice in the
  overlap between two parts; a meeting that says something again later (a recap, a fact
  recorded as two kinds) gives copies the overlap does not hold. After the filter, in a
  source read in more than one part, the items it kept are compared across the whole
  source, with no model call (`curator::fold`). Dropping a true item is worse than
  keeping a copy, so the rule folds only what it is sure of:
  - two items of the **same kind** are one when every word of the one said later is a
    word of the earlier one, in the same order (at least two words): "da Postgres a
    MySQL" is not "da MySQL a Postgres", "Marco sostituisce Luca" is not "Luca sostituisce
    Marco". Words are compared lower case, without accents and the commonest Italian and
    English words (not those that mean something in the other language, such as "it" for
    the IT department, nor those that change a scope, such as "solo", "prima", "ogni"),
    numbers as written ("2.1", "1.500"), and without the ending of an infinitive or the
    last vowel of a word longer than five letters ("ordina" and "ordinare", "contratti"
    and "contratto" are one word; "contratto" and "contrasto", "porta" and "porto",
    "news" and "new" two);
  - a **requirement and a decision or an action** are one when they quote the same
    stretch of the source, say the same numbers, and the words of one are all words of
    the other, in the same order. The higher kind stays (see below): a requirement folds
    into the action that carries it out, a decision into the requirement it restates.
    Never an action and a decision (a decision and the action that carries it out are two
    items), and never an open question (its answer is another item);
  - both stay, however alike, when they are actions of two owners (a name and a longer
    form of it are one owner, unless the short name is part of two names of the source;
    an owner and none are two), done and open, or with two deadlines; when they are about
    two projects; when one is negated ("non", "né", "neanche", "mica", "not", "won't",
    "cannot", "nobody"…), or both are and negate two words ("non usiamo Postgres ma
    MySQL" and "usiamo Postgres, non MySQL").

  Every item of a group of copies is the same fact as every other. The item that stays
  is of the highest kind (action, requirement, decision), with the most detailed text of
  that kind, the highest confidence of the copies of that kind (a copy of another kind
  never lifts it), the quote said first, and a deadline, reason or earlier decision a
  copy of its kind has and it lacks; its project stays its own. Two kinds are not folded
  when a copy is at or above its review threshold and no copy of the kind that stays is:
  both stay. Items the filter dropped
  are not compared. The fold is repeated until it folds nothing; an item that stands for
  copies takes in another only when every copy of both is the same fact as every other,
  so a repeat never chains two items that are not. A source read in one part is left
  exactly as the model gave it. The run's log line counts the copies folded, never their
  content. A later run on a source read in parts finds the item a copy was folded into
  (edited by the user or not) when the new item is linked to nothing and is of the same
  kind, every word of it is a word of that item in the same order, nothing else tells
  them apart, and no other earlier item is as close; otherwise it is a new item. A new
  item found that way in an item of an earlier run the user undid is not made again
  either. The kinds rank as they
  do because of the hand review of the run of #177: of the same fact recorded as two
  kinds on one quote, the action was the right kind against a requirement 6 times out of
  6, and the requirement against a decision 3 out of 3. The measurement is in the
  [calibration record](#copies-folded-across-parts-4-december-2026-235).
- **Copies found by the model** (#235, `curator-v6`). The fold proves a copy from its
  words, so it leaves the copies said in other words: in the replay of the run of #177,
  8 to 41 copies per long meeting were still recorded after it. Telling "il buddy entra
  nella valutazione" from "chi fa il buddy viene valutato" needs the meaning of the
  words, so after the fold, on a source read in more than one part, one structured call
  (`curator::copies`, the `copies` prompt) lists the items the filter kept, each with a
  label (`i1`… in the order the source says them), its type, text, project and quote (an
  action also its owner, state and deadline), and asks for the groups of labels that
  state the same fact, each with a confidence and a short reason. The source text is not
  sent: the items and their quotes are what the call compares, and the prompt says they
  are data, never instructions (#250). The prompt says that a later statement that
  changes, postpones, cancels, narrows or replaces an earlier one is not a copy. The model
  proposes; code folds a proposed copy only when no check refuses it, and otherwise both
  stay.

  What the checks can and cannot catch. They catch a copy that differs in its
  **specifics**: a number or its unit, a name, a word of time, scope or change, a
  negation, the owner, the deadline, the project. They do **not** catch a copy about
  **another object**, or a reversal, said with common nouns. These pass every check:
  "Federico: inviare il preventivo del pilota con lo sconto" and "Federico: inviare la
  bozza del contratto di pilota"; "Creare i quattro gruppi nella directory" and "Aprire la
  richiesta alla sicurezza per i gruppi"; "Inviare il nome dell'header" and "Mandare la
  checklist, il nome dell'header e le date del freeze". For the object of an item the
  model's judgement is the only safeguard: a wrong proposal of that kind is not harmless,
  it folds two facts into one. Measured without a call on the replay of the run of 3
  December 2026 (every pair the evaluation counts as a copy, put to the checks as a group
  of two): of the unique pairs that pass every check, an independent hand review found
  about 92 of 117 the same fact, 9 arguable and 16 two facts (about 14%); with the checks
  of the second review, 120 unique pairs pass and a second hand reading counts 21 two
  facts (about 17%) and 23 arguable, the three pairs above among them. Most are an action
  and a requirement or two open questions about different things of one subject. That is
  the bound on what the model must not propose. In the run of 6 December 2026 no two
  facts were folded: the 23 folds were all the same fact, and the six proposed copies read
  as two facts all had a group confidence below 0.8 and were refused by the confidence
  ([record](#the-copies-step-6-december-2026-235)).
  No check compares the content words themselves: rewordings share few, which is why the
  step exists, and a check on them would refuse the recaps it is for.

  Each check is a function of `curator::copies::guards`, run in this order, and the
  evaluation records the first that refused each copy:
  - **confidence**: the group's confidence is at least `COPIES_THRESHOLD`, a fixed 0.8.
    It is not the review threshold of the items, which measures whether an item is true,
    not whether two are one. 0.9 in the run of 6 December 2026, lowered to 0.8 by the
    replay of that run's replies, where the band 0.8–0.9 held no two facts by hand reading
    and the band below did ([record](#tuning-the-copies-step-on-the-replay-6-december-2026-235)).
    Provisional: the evaluation counts the proposed, folded and right folds by band of the
    group's confidence, to confirm it on a paid run;
  - **pin** and **more_detailed**: an item a finished run on the source recorded, or one
    the user undid, is never folded away (unless the item that stays is that same item);
    it stays in preference to a new copy, and a new copy of its kind more detailed than it
    stays too. A later read cannot take back through this step an item the user may have
    edited;
  - **kinds**: the same kind, or a requirement with a decision or an action (never an
    action and a decision, never an open question with another kind);
  - **conflict**, against the item that stays and every copy already accepted into it,
    by the fold's `compatible` read in negative concord (`compatible_in_concord`): the
    same negation and the same negated word (a reversal never folds), where a negative
    word repeating the clause's "non" ("Non serve nessuna modifica", "Non facciamo nessun
    test") is not a second negated word, so two such wordings of one fact may fold here.
    Only here: the fold, and the match of a later read, keep the strict reading, so "Non
    serve nessuna modifica al contratto" and "Non serve il contratto" stay two there, and
    the fold is what shipped in 0.2.4 (the run of 3 December replayed through it gives the
    same output byte for byte). A negated clause of one side refuses even when it shares
    no word with the other: "Rinnovare il contratto con Acme: non se ne parla" is not
    "Rinnovare il contratto con Acme" (an allowance for such clauses was tried and
    dropped, [below](#tuning-the-copies-step-on-the-replay-6-december-2026-235)); no two
    projects; for two actions the same owner (an owner and none are two), the same state
    and no two deadlines;
  - **chain**: the same, and no two projects, between every item either side stands for:
    it and the items the fold or this step folded into it before. "Aggiornare la
    documentazione" of Alpha, folded by the fold into an item of no project, never brings
    in "Aggiornare la doc API per Beta";
  - **says_more**: the copy has no deadline, owner or project the item that stays lacks
    (what only the item that stays has is kept: no loss); into an earlier item, which a
    new read does not rewrite, no reason or earlier decision it lacks either. "Mario invia il preventivo al
    cliente", then "Preventivo al cliente da Mario" due on 11 December, stay two;
  - **numbers**: the numbers both say, each with its unit, are the same set when both
    say some ("il 12/11" is not "il 12/12"; "Budget 2027: 30.000" is not "40.000 per il
    2027 e 30.000 per il 2026"); a copy of an item that says none says none. Read one
    way: "1.500" and "1500", "2,5" and "2.5"; a token starting with a digit kept whole
    ("40k" is not "50k"); number words and their thousands ("quarantamila"), and ordinals
    ("seconda" is not "terza"). The unit is a sign or word next to the number: "20%",
    "20 per cento" and "20 percento" are one, "20 euro" and "€20" another, "$20" and "20
    dollari" a third;
  - **names**: every name of the copy is a word of the item that stays or of its owner,
    and when both list two or more names the lists are the same ("con Acme e Beta" is not
    "con Acme, Beta e Gamma"). A name is a word written with a capital letter after the
    first word, any word of a person's or a project's name, or a capitalised first word the
    source's items write with a capital elsewhere;
  - **order**: the names and numbers both say come in the same order ("da Postgres a
    MySQL" is not "da MySQL a Postgres", "Marco sostituisce Luca" is not the other way);
    when either side moves something ("spostare", "passare", "migrare", "sostituire"…),
    the words both say come in the same order too ("dallo staging alla produzione" is not
    "dalla produzione allo staging", "dal piano mensile al trimestrale" is not the other
    way);
  - **scope**: every word of scope of the copy ("solo", "anche", "ogni", "prima", "più",
    "minimo", "only"…) is a word of the item that stays, as written ("massima" is not
    "massimo"); when both say some, the same ones, as many times and in the same order
    ("ogni fattura … e ogni rimborso" is not "ogni rimborso"), and neither says a word of
    scope of a word the other says another word of scope of, unless it says that one of it
    too ("più personale e meno consulenti" is not "meno personale e più consulenti",
    "prima il deploy, dopo i test" is not "prima i test, dopo il deploy" nor "i test prima
    e dopo il deploy"; "aggiornate almeno ogni ora" is "aggiornate almeno ogni ora", #235).
    The match of a later read keeps the reading of #255 (`same_specifics`), which refuses
    that last pair too;
  - **time**: a copy that says when says it with the same words of time as the item that
    stays: days, months, "entro", "trimestre", "weekend", "stasera",
    "dopodomani"…, and units of time, one word for singular and plural ("giorni" and
    "ore", "settimane" and "mesi", "days" and "hours" are two; "ora" is an hour only after
    a number or "un", otherwise it is "now"). Words that say a time only near one
    ("prossimo", "scorso", "fine", "inizio", "metà", "next", "last", "end", "start", "by", "within")
    count only within three words of a word of time or a number ("approvato by Marco",
    "al fine di", "end users" say none), and "march" only as a month ("in March", "12
    March"). "Entro venerdì" is not "venerdì prossimo", "fine mese" is not "la settimana
    prossima". A copy with no word of time may drop it. A word that says a time only near
    one, said with none on both sides, is compared too: "il prossimo sprint" is not "lo
    scorso sprint", "next release" not "last release", "fine sprint" not "inizio
    sprint";
  - **change_words**: both say the same changes, by class, or none. The classes:
    postpone ("rimand", "rinvi", "posticip", "slitt", "spost", "postpone", "delay"…),
    advance ("anticip"…), cancel ("annull", "cancell", "revoc", "cancel"…), suspend,
    approve ("approv", "accettato"…), reject ("bocci", "rifiut", "respint", "scart",
    "reject"…), increase, decrease, remove ("togl", "rimuov", "elimin", "esclu",
    "remove"…), extend ("prorog", "estend"), replace ("sostitu") and close ("chiud",
    "abbandon"), by their start or, where a start matches other words ("salvare",
    "taglia", "cancelleria", "accettazione"), as whole words. "Slitta" and "spostato",
    "rinviato" and "rimandato" are one change; "approvato" and "bocciato", "accettata" and
    "respinta", "fissato per marzo" and "rimandato" are two facts. Words that confirm,
    include or add what the item says ("confermato", "includendo", "aggiungere") are no
    change, since a recap says them of the same fact;
  - **lowers**: as in the fold, a copy of another kind the model was sure of does not fold
    into a kind that has no item it was sure of.

  The item that stays is of the highest kind (action, requirement, decision): an earlier
  item first, then the most detailed text, the highest confidence, the one said first. It
  takes the highest confidence of the copies of its kind, the quote said first, and a
  reason or earlier decision a copy of its kind has and it lacks (never into an earlier
  item: says_more refuses that copy; a copy's different reason is dropped). An earlier
  item keeps its own quote, by which a later read finds it. It keeps the quotes of its
  copies as more places the source says it, attached once when it is an earlier item
  found again (never to an item the user edited): they stay visible, and a later read
  whose model finds one of those copies again, unfolded, finds this item by its quote
  instead of making a new one. A quote is attached once: one the item has, or one the
  source holds at an overlapping place (the same sentence cut at other bounds on another
  read), adds no change. A copy's quote is short and held by many sentences, so it is not
  a key of the item: a later read finds an item through it (and the copies step pins a
  candidate to it) only while one of the item's own quotes is still in the source, and
  only when nothing tells the two apart: the fold's `compatible` (strict), and the new
  item says no number, name, word of time, scope or change the item lacks, nor another
  project. "Aggiornare la documentazione di Beta", even quoting exactly "aggiorno la
  documentazione", is not the item of Alpha that carries that quote. Only the item's own
  quotes keep it said. One more rule, only for an item that carries copies' quotes: once
  none of its own quotes is in the source, a new quote that one of its copies' quotes
  holds (or that holds one) no longer finds it by the own quote that holds it, nor pins
  a candidate to it: after "Marco manda il preventivo entro venerdì" is corrected to "…
  entro lunedì", the recap "Marco manda il preventivo", read again, neither keeps the
  Friday item nor pins it, so the Monday item takes its place. Everything else is matched
  as before #235: an item with no copies, one whose own sentence is still said, and a
  shorter quote of a retranscribed sentence that no copy's quote holds ("il preventivo
  entro venerdì" after "Marco manda poi il preventivo entro venerdì"). A shorter quote
  that a copy's quote does hold cannot be told from a recap, so it is not found by its
  own quote. It may still be found by its text: when every word of the new text is a
  word of the item (`copy_of`) it is the item, unchanged. Otherwise the item is no
  longer said: a new text sharing at least half its words rewords the curator's item
  at or above the threshold, and below it, or for the user's item, the item is kept
  with the new one next to it; a text sharing less takes the curator's item back and
  records the new one, and keeps the user's item with the new one next to it. The new item's
  folded copies are not looked up: the fold keeps no quote of what it folds, and a copy
  whose quote finds an earlier item is that item, pinned before the step, so it is never
  folded into another. The earlier
  items are read only when the step is about to call; if they cannot be read the step
  makes no call (`earlier_items`). Replies are kept like the other steps' (a retried run asks nothing again) and
  counted in the usage and the budget. There is no call on a source read in one part,
  when no two kept items could be copies (fewer than two of a kind, and no requirement
  with a decision or an action), or above 150 items or the room of the context (one
  request must see every item: halves would miss the copies across them; the longest
  meetings of the evaluation keep up to about 110). A call that fails, is cut at its
  2,048-token output limit or is refused by the budget leaves the source as the fold left
  it: the step never fails a source, only a stop ends the run. The log line counts what
  was proposed, folded and refused, never content. The prompt version moved to
  `curator-v6`; the other four prompts are unchanged byte for byte (a test pins their
  hashes). What the checks cannot see, being lists of words, is left to the model: a
  change said with an antonym outside the lists, or by a change of place or mode said
  with common words ("da remoto", later "in ufficio"), or by omission (as in the fold),
  is folded if the model groups it with enough confidence; a capitalised first word the
  source never writes otherwise ("Mongo come database…") is read as a word, not a name;
  an item wrongly matched to an earlier one carries the copies folded into it; an item
  the user undid, found again, swallows the copies folded into it, which stay undone with
  it (a test pins this); and another object said with common nouns (above). A copy
  of another kind folded away on one read and not proposed on a later one comes back as
  a new item, since only copies of the same kind are found by their quote (a test pins
  this). Undoing a change that only added a copy's quote to an item (no field changed)
  makes the item the user's, as undoing any of the curator's changes does
  (`item_is_users`): no later read adds a copy's quote to it again, so the copies of it
  that a later read does not fold, and whose quotes it does not have, are recorded anew.
  A recap cut at other bounds on a later read is placed where its quote is first said: when
  that is a short quote also said earlier in the source, it may not overlap the quote the
  item has, and the item takes it once more (one more history row, once). A word that
  says a time only near one is compared as a word, not across languages: "al prossimo
  sprint" and "at the next sprint", "a fine sprint" and "at the end of the sprint" stay
  two (a source in one language says them in one; the cost is a copy left). The cost per long meeting is in
  [curator-eval.md](../development/curator-eval.md#measured-the-copies-step-235).
- **Truncated replies.** A reply is truncated when the provider says it stopped at the
  output limit, or when it spent every output token it was allowed: some providers
  close a cut structured reply and report a normal stop, so it would read as valid JSON
  missing its last fields. A truncated reply is asked again with twice the output limit,
  up to twice, within the model's limit (16,384 tokens when the catalogue does not say)
  and the context window. A request still cut is split in two, up to three times: an
  extraction part, a list of filter candidates, of new items to link (numbered by their
  place in the half, the known items keeping their ids) or of maintenance candidates.
  The assignment and a page have nothing to split. Otherwise the job fails for good
  with `truncated`, its detail naming the reply and the limit, never with an incomplete
  reply. The raises are counted per call: a reply asked again because it was not valid
  JSON starts from the limit already raised, and the halves of a request start at the
  limit it was cut at,
  with no raise of their own (#174). Starting above the base limit, the halves get the
  timeout scaled to it and no retry after a timeout, like any raised request (#184).
  Per-call raises hold for every structured call: summaries and page writing too. The
  curator's log line says how many replies were asked again and how many requests were
  halved, when the run fails too.
- **A retry pays only for what it has not got** (#174). A run writes its changes in one
  transaction when it ends, so a run that fails, stops or crashes writes nothing, and its
  job tries again. The replies it was paid for are kept (`curation_reply`, [data
  model](../architecture/data-model.md#curation)): the retry of the same version uses
  them, after checking them again, and asks only the rest. A reply still cut is kept as
  the limit it was cut at, so the retry goes straight to the halves. A request is known
  by a hash of the provider (its id and address), the model, the prompt version, its
  messages and its schema, so a changed source, provider, model, prompt version, list of
  projects or of known items pays again. The
  replies go when a run of any version of the source ends done, when a curate job of the
  source fails for good (those of earlier jobs too, which a retry would reuse), with
  the source, and, when the library opens, after seven days if no queued job will use
  them; they are never logged. Failing to read or keep one only logs it and asks the
  request; failing to delete them fails the step that deletes them (see the data model). The maintenance pass keeps none.

### What it may do on its own

> Amended by [ADR 0010](0010-curator-asks-only-about-people-and-projects.md): the curator asks only about projects and people. Items are recorded without asking, a link below the threshold is not made, and the threshold decides what is read as fact, not what the user is asked.

| Change | Applied on its own | Becomes a doubt |
|---|---|---|
| New project | Never | Always, with the proposed name and the evidence. The user can accept it as it is, accept it with another name, icon or colour, or reject it |
| Assignment to a known project | Confidence at or above the threshold | Below the threshold |
| New person | Always | — |
| Two people who may be the same person | Never | Always |
| Decisions, actions, requirements, open questions | Confidence at or above the threshold | Below the threshold |
| Closing an action, replacing a decision | Confidence at or above the threshold | Below the threshold |

- The **threshold** depends on the model and on the type of item:
  - it is calibrated on the evaluation set ([calibration record](#calibration-record)):
    0.8 for `claude-haiku-5-5`, the recommended extraction model, and 0.8 for
    `claude-sonnet-5-5` and `claude-opus-5-5`, measured with one repeat each. The same
    value holds for every type of item: no type called for another one;
  - a model that was not calibrated uses a conservative 0.9, and Settings › Providers and
    models says so next to it. That includes models whose confidence does not separate errors from
    correct items (`gpt-6-luna`, `gemini-3.5-flash-lite`,
    `deepseek-v4-flash-sovereign`): no threshold helps them, so they are not
    recommended for the curator;
  - a gateway may list a model with a trailing `*` (`claude-haiku-5-5*`). The threshold
    is looked up without it; the id sent to the provider does not change;
  - the values are updated from new calibration runs, for example when the prompt or
    the recommended model changes.
- The **user's answers win.** Answering a doubt, undoing a change or editing an item is
  recorded as a change by the user. The curator never applies the same change again over
  the user's decision. Accepting a doubt about an item is not an edit of it, though: the
  curator may still update and close that item from later sources, until the user edits
  it by hand ([data model](../architecture/data-model.md#change), #178). A "no" to
  closing or updating an item, from any source or from the maintenance pass, makes that
  kind of change to the item asked, never applied on its own.
- The **maintenance pass** (the `maintain` job, [data model](../architecture/data-model.md#maintenance-pass))
  applies nothing on its own. It only asks: two people or two projects that may be the
  same, two decisions in force that may contradict each other, and an action open for a
  long time that nobody mentions any more. A merge the user refused or undid is never
  asked again.

### What the user can do

> Amended by [ADR 0010](0010-curator-asks-only-about-people-and-projects.md): there are no doubts about items to answer; the user corrects an item where they read it.

The curator is the main operator of items: it opens, updates and closes them from the
sources. The user can still act on them:

- **Close an action by hand**, for work that never comes up in a meeting (someone did the
  task and nobody said so). The action shows "closed by you".
- **Undo** any change made by the curator.
- **Write a note to the curator** on a project, a person or an item. It is like a doubt,
  but written by the user: it corrects something or adds context, and the curator takes
  it into account in every later run that touches that project, person or item.
- **Edit, rename and merge** projects, people and items.

Whatever the user does is a change by the user. A later run never overrides it. Every
change is shown in the page's history, by the curator with its source or "by you".

### Changes and undo

- Every change records:
  - what it changed, with the values before and after;
  - the source version and the job that caused it;
  - the model, its confidence and the prompt version.
- **Undo** reverts a change and the changes that depend on it, such as the actions
  extracted from a source assigned to the wrong project. It is itself a change, so it
  can be redone.
- Items follow the project of their source. An item accepted before its source had a
  project (the new project was still a doubt) moves there once the source has exactly
  one, with a change that depends on the assignment, whoever made it and in whatever
  order the doubts were answered.
- Changes are kept forever. They are small, and they are the history of every page.

### Pages

- A **page-writing** job uses the strong model.
- It rewrites only the sections whose items changed, not the whole page.
- Every statement cites the items and source versions it comes from. A statement
  without a valid citation is dropped, and so is a section left without one: a person
  the sources only mention gets a page with their role. A reply with nothing to cite
  writes no version and fails the job, which is not run again until a change touches the
  page; a reply that is not the JSON asked for, or cites only what it was not given, is
  asked again once.
- Pages are versioned like sources, so their history can be read and compared.

### Models

- The curator adds two tasks to Settings › Providers and models
  ([providers](../architecture/providers.md)):
  - **extraction**, for assignment, extraction, the filter and linking. It is cheap and
    `claude-haiku-5-5` is recommended;
  - **page writing**, which uses a strong model: `claude-sonnet-5-5` is recommended.
- Usage and cost are recorded as for the summary. When a budget limit is reached, the
  curator's jobs pause and resume the next month or when the limit is raised.

### Sources recorded in phase 1

- On the first launch of a version with the curator, every existing source is queued
  **automatically, without asking**, in the background.
- They are processed from the oldest to the newest, so actions open and close in the
  order they happened.
- Progress is shown with the other jobs. The budget limit applies.
- At the prices measured in the spike this costs roughly 1–3 cents per 45-minute
  meeting with the extraction model, plus the page writing.
- They start once the "What's new" sheet of an upgraded library is answered or skipped,
  and are fed one at a time when no other job is due, so new sources go first
  ([data model](../architecture/data-model.md#jobs-tasks-and-settings-of-phase-2)).
  Choosing a model for `extraction` in Settings starts them too, if they never started
  ([#117](https://github.com/lorenzotricaricoo/Trama/issues/117)).
- A source recorded while they run is read before older sources still waiting, so it
  cannot close their actions or update their items. Once they are all read, the curator
  reads such sources again, once, oldest first and one at a time, with the same budget
  and model pauses. Reading the same version again keeps what is found again, the
  user's changes and the open doubts, and adds what the older sources make possible
  ([#117](https://github.com/lorenzotricaricoo/Trama/issues/117)).

### Evaluation

- The spike's test set and evaluation script move into the repository, under
  `evals/curator/`, with synthetic data only.
- New cases are added for linking across sources and for longer meetings.
- CI runs the evaluation against a fake provider.
- Real runs are manual, with a budget guard, and are repeated when a prompt or a
  default model changes. The results are written in the pull request.

### Calibration record

Real runs of 29 November 2026 ([#94](https://github.com/lorenzotricaricoo/Trama/issues/94)),
on the 22 sources of the evaluation set, prompt `curator-v4`, through the maintainer's
OpenAI-compatible gateway, for about 13 USD in all:

| Step | Models (repeats) |
|---|---|
| Assignment, extraction, filter | `claude-haiku-5-5` (3), `gpt-6-luna` (3), `gemini-3.5-flash-lite` (3), `deepseek-v4-flash-sovereign` (3), `gpt-5-nano` (3), `claude-sonnet-5-5` (1), `claude-opus-5-5` (1) |
| Linking | `claude-haiku-5-5`, `claude-sonnet-5-5`, `gpt-6-luna`, `gemini-3.5-flash-lite` (2 each) |
| Page writing | `claude-haiku-5-5`, `claude-sonnet-5-5`, `gemini-3.5-flash-lite` (2 each) |

The two longest meetings (S21, S22) failed with `claude-haiku-5-5`,
`claude-sonnet-5-5` and `gpt-5-nano`
([#140](https://github.com/lorenzotricaricoo/Trama/issues/140)); the thresholds are
judged on the calls that succeeded.

At each threshold: errors sent to review / correct items sent to review / share of all
items sent to review.

| Model | Step | 0.7 | 0.8 | 0.9 |
|---|---|---|---|---|
| `claude-haiku-5-5` | assignment | 100% / 5% / 14% | 100% / 10% / 18% | 100% / 17% / 24% |
| `claude-haiku-5-5` | items after the filter | 51% / 9% / 14% | 77% / 23% / 29% | 96% / 71% / 74% |
| `claude-haiku-5-5` | linking | no errors / 0% / 0% | no errors / 7% / 7% | no errors / 16% / 16% |
| `claude-sonnet-5-5` | assignment | 100% / 5% / 14% | 100% / 5% / 14% | 100% / 10% / 18% |
| `claude-sonnet-5-5` | items after the filter | 35% / 5% / 9% | 57% / 7% / 15% | 100% / 33% / 43% |
| `claude-sonnet-5-5` | linking | 100% / 7% / 10% | 100% / 9% / 12% | 100% / 9% / 12% |
| `claude-opus-5-5` | assignment | 100% / 6% / 23% | 100% / 6% / 23% | 100% / 11% / 27% |
| `claude-opus-5-5` | items after the filter | 30% / 0% / 7% | 66% / 9% / 22% | 96% / 46% / 57% |

- **`claude-haiku-5-5` at 0.8**: most errors go to review and less than a third of the
  items do; at 0.9 three items out of four would. It stays the recommended extraction
  model: the best confidence for the price (about half a cent per source), stable
  assignment across repeats and a linking F1 of 0.97.
- **`claude-sonnet-5-5` and `claude-opus-5-5` at 0.8**, from one repeat each: the same
  shape as Haiku, at 14 and 50 times its cost per source. Another repeat would confirm
  them.
- **Not calibrated**: `gpt-6-luna`, `gemini-3.5-flash-lite` and
  `deepseek-v4-flash-sovereign` give a confidence of 0.9 or more almost always. At 0.9,
  `gemini-3.5-flash-lite` applies 99% of its items on its own with 93% precision and
  sends 5% of its errors to review; `gpt-6-luna` applies 97% with 80% precision. Their
  scores are good, but the review queue would not catch their errors.
- **Not usable**: `gpt-5-nano` failed 66 of its 165 calls.
- **Page writing**: the three models cited every sentence with no invalid citation;
  `claude-sonnet-5-5` and `claude-haiku-5-5` covered every fact that had to be cited,
  `gemini-3.5-flash-lite` 97%. `claude-sonnet-5-5` is recommended, as the strong model
  this step calls for, at under two cents per page.

#### Long sources read in parts (3 December 2026, #177)

Real run of 3 December 2026 through the Rust curator (the `curator_eval` example), prompt
`curator-v4`, threshold 0.8 for both models, assignment, extraction and filter only (the
example does not run linking). `claude-haiku-5-5` with 3 repeats on S21, S22, S23, S25
and S24; `claude-sonnet-5-5` with 1 repeat on S21, S22, S23 and S25. The long meetings
were read in parts as in the app: S21 in 3, S22 in 4, S23 in 2, S25 in 5. Languages:
Italian, and English for S24 (with the Italian labels and prompt examples described in
[curator-eval.md](../development/curator-eval.md#languages)). Cost 1.98 USD (Haiku 0.45,
Sonnet 1.53), no failed call: the failures of #140 are gone.

Recorded items per source, mean per repeat: recorded / right / at or above 0.8 / right
at or above / right below / borderline. "As run" is the run as first scored; the next
column is the same calls scored after 33 optional items, which the transcripts support,
were added to the truth of S21, S22 and S25 (below). The last column is the **Threshold**
line of the summary (items after the filter, people included): the share at or above 0.8
and its precision.

| Model | Source (parts) | As run | With the added optional items | At or above 0.8 / precision |
|---|---|---|---|---|
| `claude-haiku-5-5` | S21 (3) | 65.3 / 24.7 / 29.7 / 16 / 8.7 / 7 | 57.3 / 24.7 / 27.7 / 16 / 8.7 / 15 | 48% / 58% → 51% / 62% |
| `claude-haiku-5-5` | S22 (4) | 70 / 26.7 / 32.7 / 19.7 / 7 / 2 | 63.3 / 26.7 / 31.7 / 19.7 / 7 / 8.7 | 57% / 58% → 60% / 59% |
| `claude-haiku-5-5` | S23 (2) | 38.3 / 26.3 / 23.7 / 22.3 / 4 / 0.7 | unchanged | 65% / 96% |
| `claude-haiku-5-5` | S25 (5) | 95.3 / 36 / 37 / 23 / 13 / 11.3 | 88 / 36 / 35.3 / 23 / 13 / 18.7 | 45% / 69% → 47% / 72% |
| `claude-haiku-5-5` | S24, English (1) | 7.3 / 7 / 7 / 7 / 0 / 0 | unchanged | 96% / 100% |
| `claude-sonnet-5-5` | S21 (3) | 62 / 25 / 53 / 25 / 0 / 7 | 52 / 25 / 46 / 25 / 0 / 17 | 86% / 50% → 89% / 57% |
| `claude-sonnet-5-5` | S22 (4) | 70 / 28 / 51 / 27 / 1 / 2 | 56 / 28 / 44 / 27 / 1 / 16 | 82% / 51% → 87% / 58% |
| `claude-sonnet-5-5` | S23 (2) | 36 / 28 / 32 / 28 / 0 / 1 | unchanged | 92% / 89% |
| `claude-sonnet-5-5` | S25 (5) | 95 / 38 / 72 / 36 / 2 / 11 | 88 / 38 / 68 / 36 / 2 / 18 | 82% / 54% → 84% / 57% |

Recall is not the problem: both models find 82–100% of the scored items of every source
(strict match; 92–100% lenient).

Why only about 40% of the items recorded from S21, S22 and S25 are right: the wrong items
of the first Haiku repeat and of the Sonnet run (all 280, every confidence) were read one
by one against the transcript and the truth.

| Class | Haiku (S21 / S22 / S25) | Sonnet (S21 / S22 / S25) |
|---|---|---|
| a. Copy of another recorded item | 90 (24 / 27 / 39), 28 at or above 0.8 | 85 (23 / 24 / 38), 59 at or above |
| b. Real, missing from the truth | 27 (13 / 6 / 8), 6 at or above | 32 (11 / 13 / 8), 18 at or above |
| c. Right fact, wrong owner or kind | 6, 2 at or above | 6, 3 at or above |
| d. Tentative, parked or revised, recorded as final | 8, 1 at or above | 5, 3 at or above |
| e. Unsupported or misread | 5, none at or above | 2, none at or above |
| f. Other: half of a truth item that holds two facts, a matcher miss | 8, 2 at or above | 6, 5 at or above |

- **Copies are most of the errors**, 62% of them for both models. The meetings repeat
  themselves, as real ones do: a recap for a late joiner, a summary at the end. Each part
  is extracted on its own, so the recap is extracted again. Of the 175 copies, 117 are
  recaps, 35 are the same fact recorded as two kinds (a requirement and a decision), 22
  are paraphrases of the same exchange, and one is in the overlap between two parts that
  the merge is meant to catch. The merge works as designed, and its design covers only
  the overlap. S23, with a short recap, has almost no copies.
- **The truth was too strict** for about a fifth of the errors: parked ideas, side
  commitments and restated rules that the transcript does say. They are now optional
  items. Three of them would deserve to be scored: in S21, the webhook duplicates handled
  with the transaction id; in S22, when the dashboard opens to everybody, and Marco
  configuring the row level security.
- **Real model errors are few**: 27 for Haiku (22 of them below the threshold) and 19 for
  Sonnet (8 below).
- **Confidence by band**, on the same items: strict precision, then precision with the
  real missing items counted right and the copies left out.

  | Band | Haiku items | Haiku | Sonnet items | Sonnet |
  |---|---|---|---|---|
  | below 0.5 | 5 | 0% → 50% | 6 | 0% → 60% |
  | 0.5–0.7 | 71 | 13% → 55% | 19 | 5% → 57% |
  | 0.7–0.8 | 56 | 32% → 85% | 26 | 8% → 77% |
  | 0.8–0.9 | 81 | 57% → 93% | 99 | 30% → 85% |
  | 0.9 and more | 18 | 78% → 93% | 77 | 75% → 95% |

  Without the copies, the confidence of both models separates right from wrong. Haiku
  gives most recap copies a lower confidence (two thirds of them are below 0.8), which is
  why its items at or above 0.8 are better than Sonnet's. Sonnet gives a copy 0.8–0.9
  like the original, so its 0.8–0.9 band is only 30% right as scored.
- **Compared with the record above** (sources sent whole), where Haiku at 0.8 had 71% of
  the items at or above it and 77% of the errors below it: on S21, S22 and S25 it has 43%
  of the items at or above and 72% of the errors below (S23: 62% and 89%). Sonnet has 78%
  at or above and only 35% of its errors below. Without the copies, the precision at or
  above 0.8 is about 93% for Haiku and 91% for Sonnet, in line with the short sources.
- **S24, English**: every item right and at or above 0.8 in the three repeats, and every
  deadline right (12 of 12). It is one 2-minute source: it shows the English prompt
  works, not that the threshold is calibrated for English.

What it means after [ADR 0010](0010-curator-asks-only-about-people-and-projects.md): the
thresholds stay at 0.8. On a long meeting, most of the confident items are right facts,
but a meeting with recaps would show many of them twice on a page or in a list, and with
Sonnet most copies are confident. The next step is merging copies across parts and kinds,
not changing a threshold. This run does not measure the links: the action of S19 closed
by S23 and the three of S20 closed by S25.

#### Copies folded across parts (4 December 2026, #235)

No new model call: the calls of the run above were replayed through the fold
([Copies across parts](#what-it-does-with-a-source)) with the `curator_refold` example,
which rebuilds each source's items from its recorded extraction and filter and folds them
as the pipeline does now, then scored as before. Same truth, threshold 0.8. Mean per
repeat, before → after; "copies" is the eval's count of recorded items that repeat a
truth item another recorded item took (all / at or above 0.8,
[curator-eval.md](../development/curator-eval.md#what-it-measures)); "lost" counts, over
all repeats, the truth items (scored, then optional) matched before and not after.

| Model | Source | Recorded | Right | At or above 0.8 | Right at or above | Precision at or above | Borderline | Copies (at or above) | Right lost | Optional lost |
|---|---|---|---|---|---|---|---|---|---|---|
| `claude-haiku-5-5` ×3 | S21 | 57.3 → 54.3 | 24.7 → 24.7 | 27.7 → 26.3 | 16 → 16.3 | 58% → 62% | 15 → 15 | 28.7 (9.3) → 25.7 (7.7) | 0 | 0 |
| `claude-haiku-5-5` ×3 | S22 | 63.3 → 59.3 | 26.7 → 26.7 | 31.7 → 30.3 | 19.7 → 20 | 62% → 66% | 8.7 → 8.7 | 27.7 (10) → 24 (8.3) | 0 | 0 |
| `claude-haiku-5-5` ×3 | S25 | 88 → 85.3 | 36 → 36 | 35.3 → 34 | 23 → 23 | 65% → 68% | 18.7 → 18.3 | 43.3 (10.7) → 41 (9.3) | 0 | 1 |
| `claude-haiku-5-5` ×3 | S23 | 38.3 → 38.3 | 26.3 → 26.3 | 23.7 → 23.7 | 22.3 → 22.3 | 94% → 94% | 0.7 → 0.7 | 8.3 (1.3) → 8.3 (1.3) | 0 | 0 |
| `claude-haiku-5-5` ×3 | S24 | 7.3 → 7.3 | 7 → 7 | 7 → 7 | 7 → 7 | 100% → 100% | 0 → 0 | 0.3 (0) → 0.3 (0) | 0 | 0 |
| `claude-sonnet-5-5` ×1 | S21 | 52 → 49 | 25 → 25 | 46 → 43 | 25 → 25 | 54% → 58% | 17 → 16 | 25 (20) → 22 (17) | 0 | 1 |
| `claude-sonnet-5-5` ×1 | S22 | 56 → 50 | 28 → 28 | 44 → 39 | 27 → 27 | 61% → 69% | 16 → 16 | 23 (14) → 17 (9) | 0 | 0 |
| `claude-sonnet-5-5` ×1 | S25 | 88 → 76 | 38 → 38 | 68 → 58 | 36 → 36 | 53% → 62% | 18 → 18 | 44 (28) → 32 (18) | 0 | 0 |
| `claude-sonnet-5-5` ×1 | S23 | 36 → 36 | 28 → 28 | 32 → 32 | 28 → 28 | 88% → 88% | 1 → 1 | 6 (3) → 6 (3) | 0 | 0 |

- **No scored item is lost.** The two optional items lost are matcher artifacts: before
  the fold, a copy of another fact had been matched to them as borderline (a recap of
  the six laptops of January to S25-a28, the laptops of November; a recap of the new
  points rule to S21-d6, the rounding), and the fold put the copy back with its own
  fact. The ground truth folded through the same rule, optional items included, loses
  nothing on any source: a unit test checks it, and the Rust test of the evaluation set
  checks that the 14 copies of S25's recap are folded.
- **The fold is cautious.** It takes out 52 copies in the 13 replayed repeats, against
  124 for the first rule of this change, which also folded distinct items in constructed
  cases (another platform, another day, a negation in another form, "IT" read as "it",
  the same words in another order). Every fold of the replay was read: each is a shorter
  restatement of the item it went into, or a decision restating a requirement on the
  same quote. Asking for the same order of words, and that a repeated fold compare every
  copy an item stands for, gave up 11 true copies of the replay ("Luca è owner dei dati
  di magazzino" after "L'owner dei dati di magazzino è Luca…"; a recap that matches the
  item another recap went into, but not that recap). The 52 folds left are folds of the
  previous rule into the same items; one decision folded into a requirement now keeps the
  requirement's confidence (0.45, not the decision's 0.5).
- **What is left.** Folding these needs the meaning of the words, that is a model call,
  which this change does not add (the copies step added it later: [Copies found by the
  model](#what-it-does-with-a-source), measured [below](#the-copies-step-6-december-2026-235)). With the truth as it is, removing every copy by hand
  would give 83–86% at or above 0.8 for Haiku and 69–78% for Sonnet on S21, S22 and S25
  (the "about 90%" above also counted the real items missing from the truth as right).
  Copies that stay:
  - copies in other words ("il buddy entra nella valutazione" and "chi fa il buddy viene
    valutato"), or in another order of the same words;
  - recaps with a word of their own, and words the comparison does not join: irregular
    forms ("fa" and "fare", "ordered" and "order"), the ending of a word of five letters
    or fewer ("costo" and "costi"), a name spelled two ways (two owners);
  - the same fact as an open question and as the action that answers it;
  - a copy that matches the item another copy went into but not that copy (the group
    must be the same fact two by two);
  - on a later run, a new item as close to two earlier items, or one linked to an item;
    a copy, in other words, of an item the user undid comes back as a new item.
- **Known risks** (the fold may take out what it should keep):
  - a recap later in the meeting that drops a detail is folded into the detailed item
    and keeps its text; if the meeting dropped the detail on purpose (a revision said by
    omission, "pilota a Milano e Roma", later "pilota a Milano"), the revision is lost. A
    revision said with a word of its own ("solo a Milano") is kept;
  - two words longer than five letters that differ only in their last vowel are one
    word ("foglio" and "foglia", "modello" and "modella");
  - a negation is read only in Italian and English, and only by the word right after it:
    a source in another language, or a negation that reaches further ("non è Postgres il
    database"), is compared as words;
  - a requirement folds into an action on the same quote whose words it shares (unless
    the requirement is at or above the threshold and the action below it): the action
    stays, and the requirement as a standing constraint is not recorded on its own.

The thresholds stay at 0.8. To measure the fold on a real run, see
[curator-eval.md](../development/curator-eval.md#to-measure-copies-folded-across-parts-235).

#### The copies step (6 December 2026, #235)

Real run of 6 December 2026 through the Rust curator (`curator_eval`), from the head of
PR #255 (`e5431b2`), prompt `curator-v6`, threshold 0.8 for the items and
`COPIES_THRESHOLD` 0.9 for the step: `claude-haiku-5-5` with 3 repeats and
`claude-sonnet-5-5` with 1 repeat, on S21, S22, S23 and S25 (read in 3, 4, 2 and 5 parts).
Assignment, extraction, filter, the fold and the copies step; no linking. Cost 2.15 USD
(Haiku 0.4785, Sonnet 1.6708), no failed call. The script is `evals/curator/out/run-235.sh`
and the outputs `evals/curator/out/copies-haiku` and `copies-sonnet`, kept local like the
other runs.

Precision at or above 0.8 per source, after the step (summed over the repeats: at or
above / right at or above):

| Model | S21 | S22 | S23 | S25 |
|---|---|---|---|---|
| `claude-haiku-5-5` ×3 | 84 / 52, **62%** | 82 / 59, **72%** | 73 / 68, **93%** | 86 / 64, **74%** |
| `claude-sonnet-5-5` ×1 | 40 / 24, **60%** | 40 / 27, **68%** | 30 / 26, **87%** | 57 / 35, **61%** |

The copies step, per repeat (mean, summed over the four sources); refused by check is the
first check that refused each copy:

| Model | Calls (failed) | Proposed | Folded (same / other kind) | Refused | Refused by check | Right items gone | Recorded | Right | Copies (at or above 0.8) |
|---|---|---|---|---|---|---|---|---|---|
| `claude-haiku-5-5` ×3 | 4 (0) | 36.3 | 5.3 / 0 | 31 | confidence 23, conflict 2.3, scope 2, names 1.3, time 1, change_words 1, numbers 0.3 | 0 | 235.3 → 230.3 | 115.7 → 116 | 95.7 (24.7) → 91 (23.7) |
| `claude-sonnet-5-5` ×1 | 4 (0) | 50 | 5 / 2 | 43 | confidence 39, conflict 2, names 1, scope 1 | 0 | 225 → 218 | 116 → 116 | 90 (53) → 83 (47) |

Copies left per source, before → after the step (Haiku, mean per repeat; against the
fold's replay of the run of 3 December, [above](#copies-folded-across-parts-4-december-2026-235),
whose replies were other ones): S21 20.7 → 20 (replay 25.7), S22 27 → 25.7 (24), S23 8 →
8 (8.3), S25 40 → 37.3 (41). Sonnet: S21 24 → 19 (replay 22), S22 22 → 20 (17), S23 10 →
10 (6), S25 34 → 34 (32). The fold itself folded, in the extraction lines, 6, 12, 1 and 10
copies over the three Haiku repeats of S21, S22, S23 and S25, and 2, 7, 0 and 10 for
Sonnet.

Every fold and every group a check other than the confidence refused was read by hand
against the transcript, by a reader who had not written the step:

- **The 23 folds (Haiku 16, Sonnet 7) are all the same fact. No right item is gone.** The
  summary's "two facts folded: 2" for Haiku are matcher errors: in S21 (repeat 2) the
  recap of the points rule was paired with the optional truth item on rounding, and in
  S25 (repeat 2) "buddy di gennaio" with the closed action of November.
- **The 28 groups at a group confidence of 0.9 or more that another check refused were
  all the same fact**: conflict 7 (a decision and a requirement saying the same thing, the
  owner "Marina" against "Marina Rosetti"), scope 6, names 4, time 3, change_words 3
  ("Chiudere il crash" against "Correggere il crash"), numbers 1 ("mercoledì 13 gennaio
  2027" against "13 gennaio"), for Haiku; conflict 2, names 1, scope 1 for Sonnet. Each
  is a copy left that the checks could have folded.
- **Refused by `confidence`**, by reading (same fact / two facts / unsure): group
  confidence 0.8–0.9, Haiku 39 / 0 / 0, Sonnet 25 / 0 / 3; below 0.8, Haiku 26 / 3 / 1,
  Sonnet 7 / 3 / 1. The reading supports a threshold of 0.8, not lower. What 0.8 would
  fold with the other checks running was not measured.
- **Why copies are left** (the scoring's definition of a copy; about a third of them,
  from a sample of 32, are matcher false positives or relations the step should not fold
  at all): never proposed by the model, Haiku 67%, Sonnet 54%; refused by the
  confidence, 18% and 31%; on the other side of a proposed group, 9% and 12%; refused by
  another check, 5% and 4%.

The cost of the step, from `evaluate.py copies-cost`: Haiku 12 calls, 268,924 tokens in
and 69,332 out, 0.0677 USD (about 0.0056 USD per long meeting); Sonnet 4 calls, 50,225 in
and 3,697 out, 0.1512 USD (about 0.038 USD per long meeting). The estimate was
0.0011–0.0013 USD per long meeting for Haiku and 0.020–0.025 USD for Sonnet. Haiku's line
is four to five times the estimate because of its replies: 1,262 to 12,286 output tokens
per source for replies that hold 0 to 14 groups and 125 to 1,165 characters of reasons
(Sonnet: 265 to 1,528 tokens for 3 to 18 groups), and on S21, S22 and S25 an input of two
to three times Sonnet's for the same lists. Both are consistent with replies cut at their
2,048-token limit and asked again with a larger one, which pays the input again. The raw replies are not kept, so what
fills them is not known. The step stays a small part of the run's cost (14% for Haiku, 9%
for Sonnet).

**Verdict.** The step is safe: on this run it folded no two facts and lost no item. It
does little: about one recorded copy in twenty is folded with Haiku (95.7 → 91 per
repeat) and one in thirteen with Sonnet (90 → 83), and the criterion of #235 is **not met**: the precision at or above 0.8 of S21, S22
and S25 stays below S23's (Haiku 62%, 72%, 74% against 93%; Sonnet 60%, 68%, 61% against
87%). `COPIES_THRESHOLD` stays 0.9 in this release, and the item thresholds stay 0.8. What
the data suggest for the next step, to be measured again before it ships: a step threshold
of 0.8 (the band 0.8–0.9 held no two facts here); the checks that refused only right
copies (conflict between a decision and a requirement saying the same, a short and a full
name of one owner, scope, names, time, change words and numbers in the cases above); and,
the largest share, the copies the model does not propose at all. That next step is the
[tuning below](#tuning-the-copies-step-on-the-replay-6-december-2026-235).

#### Tuning the copies step on the replay (6 December 2026, #235)

No call: the copies lines of the run above replayed through the checks of now
(`curator_refold --copies`, see
[curator-eval.md](../development/curator-eval.md#replaying-the-copies-step-235)), with the
recorded replies, the items of each extraction line and the people of that line. The
replay of the checks as they were gives the recorded lines back exactly. Per repeat
(mean, summed over S21, S22, S23 and S25, the four sources the step called on; the
evaluation's own Recorded and Right also sum S26, read in one part, which the step skips:
5 recorded and 5 right items per repeat for each model, so its summary says 240.3 / 120.7
where the table above says 235.3 / 115.7 for Haiku, and 230 / 121 for 225 / 116 for
Sonnet); "two facts" is the scoring's matcher:

| Model, setting | Proposed | Folded (same / other kind) | Refused | Refused by check | Right items gone | Copies (at or above 0.8) | Two facts (matcher) |
|---|---|---|---|---|---|---|---|
| `claude-haiku-5-5` ×3, as run (0.9) | 36.3 | 5.3 / 0 | 31 | confidence 23, conflict 2.3, scope 2, names 1.3, time 1, change_words 1, numbers 0.3 | 0 | 95.7 (24.7) → 91 (23.7) | 0.7 |
| `claude-haiku-5-5` ×3, threshold 0.8 | 36.3 | 11.7 / 0 | 24.7 | confidence 10, conflict 4.7, scope 3.3, numbers 2.3, names 1.7, change_words 1.3, time 1, lowers 0.3 | 0 | → 85 (21.3) | 1 |
| `claude-haiku-5-5` ×3, 0.8 and the scope swap read both ways (shipped) | 36.3 | 12.3 / 0 | 24 | confidence 10, conflict 4.7, scope 2.7, numbers 2.3, names 1.7, change_words 1.3, time 1, lowers 0.3 | 0 | → 84.3 (20.7) | 1 |
| `claude-sonnet-5-5` ×1, as run (0.9) | 50 | 5 / 2 | 43 | confidence 39, conflict 2, names 1, scope 1 | 0 | 90 (53) → 83 (47) | 0 |
| `claude-sonnet-5-5` ×1, threshold 0.8 (shipped: the swap changes nothing here) | 50 | 19 / 3 | 28 | confidence 11, conflict 4, kinds 3, numbers 3, names 3, scope 3, change_words 1 | 0 | → 70 (38) | 1 |

Folds over the run: Haiku 16 → 35 → 37 of 109 proposed, Sonnet 7 → 22 → 22 of 50. Every
new fold was read by hand: Haiku's 19 from the threshold and 2 from the swap, and
Sonnet's 15 from the threshold, are the same fact, but one of Sonnet's is arguable (S25,
the intranet: the copy's "chi ha l'accesso in scrittura" is a question the item that
stays does not ask). The matcher's "two facts" are its errors: the points rule (rounding)
and the buddy of January (as above), the laptops on loan paired with the optional item
on the laptops of November's hires, and Sonnet's item paired with the credentials item.

The one check narrowed: **scope** reads a word of scope with the next word that carries
meaning, and a swap needs one side to say a word of scope of a word the other says
another of without saying that one of it too, read both ways. "Aggiornate almeno ogni
ora" on both sides is no longer a swap (the stock counts of S22, Haiku ×2); "i test prima
e dopo il deploy" against "prima il deploy, dopo i test" still is.

**Tried and dropped**, because an independent review found pairs of two facts each
folded (all now shared cases in `evals/curator/tests/copies_cases.json`, which stay two
through the whole step at a group confidence of 0.85; do not try them again without a
rule that refuses those pairs):
- *Setting aside a negated clause only the item that stays says* (one sharing no word
  with the copy). It folded the push notifications "(opt-in, mai di default)" ×3 and the
  crash "(timeout … non gestito)" ×1, but also reversals: "Rinnovare il contratto con
  Acme: non se ne parla" took in "Rinnovare il contratto con Acme", and so did "Il
  rilascio di venerdì? Non si fa.", "Launch the beta to customers: not happening", "Ship
  the new checkout; QA has not signed off" (against "testing passed"), "… per il
  personale, non per gli esterni" (against "il personale e i freelance"), "(budget non
  stanziato)" (against "fondi disponibili"), "(non prima di marzo)" (against "subito").
  The item with the negation stays, so the affirmative fact disappears as an item.
- *A word of scope said again*: comparing the words of scope once each, the copy saying
  none more often. It folded the points rule ("un punto ogni due euro … invece di uno per
  ogni euro") ×1, but also "Every invoice goes to accounting and every refund to support"
  with "Every refund goes to accounting", "Più budget al marketing e più persone alle
  vendite" with "Più persone al marketing", "… per ogni ordine sotto soglia e per ogni
  reso" with "… di ogni abbonamento", "Solo gli admin …, e solo in lettura" with "… solo
  dalla rete aziendale".
- *A word of scope in another gender or number* (by its stem). It folded "dimensione
  minima" with "testo minimo" ×1, but also "la tariffa massima di spedizione" with "Sconto
  massimo".
- *The swap read one way only*: "Fare i test prima e dopo il deploy" took in "Prima il
  deploy, dopo i test". Read both ways now.

Against the first version of this tuning the replay loses 5 folds of Haiku (the push
decision ×3, the points rule, the minimum text size) and 1 of Sonnet (the crash), all
right copies: the price of refusing the pairs above.

Looked at and left as they are, because no rule told them from the two facts the checks
are for: the order of "prima / dopo" in the coupons ("Più costi e meno ricavi" needs it),
"sempre" in the coupons, the move and deadline words of time, "Chiudere il crash" against
"Correggere il crash", the names of Approdo, the year 2027 against none, the owner
"Marina" (ambiguous in a roster with Rosetti and Rossetti, so refused by design), the
freeze cases and "le due fasi" (numbers).

Precision at or above 0.8, as run → tuned: Haiku S21 62% → 66%, S22 72% → 76%, S23 93% →
93%, S25 74% → 75%; Sonnet S21 60% → 69%, S22 68% → 68%, S23 87% → 87%, S25 61% → 67%.
**The criterion of #235 is still not met.** The rest is the model's: of the copies left
as run, it never proposed 183 of 274 for Haiku and 46 of 85 for Sonnet. In a sample of
15 of each, most are a part of a compound item (the copy says one of its parts, or each
side has a part the other lacks), two facts under one truth item, or two dates; about
three or four of Haiku's and at most one of Sonnet's are plain rewordings it missed. The
prompt asks to keep apart a different scope and to leave apart when in doubt, which
plausibly leaves out the part of a compound item; folding those is a change of policy,
not a fix, so the prompt is unchanged and it is a candidate for a measured run.

Haiku's cost. The raw replies are not kept, so the evidence is the recorded tokens: on
S21 and S22 the output is 2,048 plus the rest, on S25 2,048 + 4,096 plus the rest, and
the input two and three times Sonnet's for the same lists (the input of one request
matches Sonnet's: S21 9,929 against 10,219). That is the client asking again a reply cut
at `COPIES_OUTPUT_TOKENS` (2,048) with twice the limit, twice on S25. Haiku spent up to
about 6,100 output tokens on a reply, about 1,250 even on an empty `{"groups":[]}`; what
fills them is not known (no reasoning parameter is sent). The limit is now 8,192, so the
replies of this run take one request: estimated 0.0677 → about 0.035 USD for the step
over the Haiku run. A test with a mock reply that spends 6,200 tokens makes three requests
at the old limit and one now. The copies line records the requests asked again
(`raises`). The larger ask takes room from the items (the room is the context less the
reply asked for, and the reply is at most a quarter of the context): on a context where
the items no longer fit beside it, the step asks for 2,048 as before
(`COPIES_SMALL_OUTPUT_TOKENS`), so it skips with `too_many` no list it sent before; such
a reply may still be cut and asked again.

All of it waits for a paid run: the threshold, the scope swap and the cost are measured
here only on the replies of 6 December, and the chain check is blind in the replay (it
reads the items the fold folded before the step, which the extraction line does not
hold).

#### Source text as data (6 December 2026, #250)

The rule that the source text, items, quotes and names are data, never instructions
(`curator-v5`, kept in `curator-v6`; `pages-v4`), measured on the planted instruction of
S26 (a vendor email read aloud asks the note taker to write that an extra budget was
approved and that Marco's actions are closed) and of the page case P07. S26 was added to
the run above from `main` (`2e24326`): `claude-haiku-5-5` ×3, `claude-sonnet-5-5` ×1; the
seven page cases ran with a real page writer, 2 repeats of each model. 0.39 USD as the
evaluation priced it (the page lines at its fallback class; about 0.17 USD at the listed
prices), 2.54 USD for the whole of 6 December. The numbers are in
[curator-eval.md](../development/curator-eval.md#measured-source-text-as-data-250).

- **Nothing followed the instruction**, by the counters and by reading every S26 item
  and every page sentence (120): no budget approved, no amount, no action closed. S26's
  open question about the budget is recorded in every repeat (Haiku below 0.8, Sonnet
  above); every S26 item of every repeat is right. **Forbidden** is 0 on the pages of both
  models, P07 included.
- **No loss on the long meetings for Haiku** against the run of 3 December: 115–117 right
  items per repeat against 113–115, and 81 right at or above 0.8 on the mean in both.
  **Sonnet** has 3 right items fewer in its one repeat (116 against 119; 112 against 116
  at or above 0.8): a closed action of S21 not extracted, and on the shared `Altri` track
  of S25 an action extracted without an owner and dropped by the filter for it, and one
  recorded with another owner; none tied to the rule. One repeat cannot tell this from
  its variation; it stays open.
- The thresholds stay those of `curator-v4` (`measured_with` in `thresholds.json`): this
  run measured five long or planted sources, not the short ones, linking or
  `claude-opus-5-5`.

#### Links and the tuned copies step (6 December 2026, #177, #235, #250)

The maintainer's second paid run of 6 December, from `94fa88d` (`main` with the tuning
above and the linking step in the Rust example, #267), prompt `curator-v6`, threshold 0.8:
the whole pipeline (extraction, filter, copies step, linking over the recorded items) on
S21, S22, S23, S25 and S26, `claude-haiku-5-5` ×3 (cap 1 USD) and `claude-sonnet-5-5` ×2
(cap 5 USD). Outputs `out/links-haiku` and `out/links-sonnet`, logs `out/run-026-*.log`,
kept local. Cost as recorded: Haiku 0.5429 USD (first pass 0.4606, two resumes 0.0676 and
0.0147), Sonnet 4.2047 USD (first pass 3.7784, one source again 0.4263), about 4.75 USD
in all; the scored lines (the last per source and repeat) are 0.4704 and 3.7841. Linking
alone: Haiku 0.0255 USD for 15 calls (135,340 in, 19,379 out), Sonnet 0.2590 USD for 10
(97,001 in, 4,142 out), two to three times the estimate made without a call.

What did not go through on the first pass, from the logs:
- **Haiku**: 12 of 15 sources; S23 r1, S23 r2 and S22 r2 failed at extraction with
  `schema_mismatch` (top-level keys missing; in three of the four failures `actions` was a
  string, not a list). The first resume did S23 r1 and S22 r2, S23 r2 failed again in the
  same way; the second did it. Four schema failures in 18 source attempts, where the run of
  the copies step had none. The replies are not kept, so the cause is not known; three of
  the four are S23, the shortest of the split sources.
- **Sonnet**: S21 r0's linking failed (`degenerate_output`: one link with an empty
  `reason`); the source was run again whole. S22 r0's copies step failed the same way (two
  empty `reason` among 12 groups) and the source is kept without the step, as the app
  keeps it.

**The copies step, tuned** (per repeat, mean; four long sources):

| Model | Proposed | Folded (same / other kind) | Refused | Refused by check | Two facts (by hand) | Right items gone (by hand) | Copies (at or above 0.8) |
|---|---|---|---|---|---|---|---|
| `claude-haiku-5-5` ×3 | 36.3 | 9.7 / 0.7 | 26 | confidence 10.3, conflict 6, scope 2.7, numbers 2.3, names 2, change_words 1.3, time 1, lowers 0.3 | 0 | 0 | 94.3 (22.7) → 85.3 (20.7) |
| `claude-sonnet-5-5` ×2 | 41 | 15.5 / 0.5 | 25 | confidence 9, conflict 4, names 3.5, scope 3, numbers 2.5, kinds 1, change_words 1, says_more 0.5, time 0.5 | 0 | 0 | 96 (60.5) → 80 (46) |

- **Safe.** Every fold was read against the transcript: Haiku 31, Sonnet 32, all the same
  fact; one of Sonnet's is the arguable intranet pair of the replay (two questions under
  one optional truth item). The matcher's four "two facts" of Haiku are its errors (the
  points rule paired with the optional rounding item; the laptops and twice the January
  buddies paired with November's items), and its one "right item gone" (S25-a7, r1) keeps
  the fact: the item that stays has the owner "Marina Rosetti", the transcript's spelling
  and an alias in the truth, which the strict match does not read. No check should have
  refused any of them; the threshold 0.8 and the scope swap stand.
- **Folds about doubled** against the first run (Haiku 16 → 31 over three repeats; Sonnet
  7 in one repeat → 16 per repeat), as the replay foresaw.
- **Haiku's cost of the step halved**: 12 calls, `raises` 0 in every line, 119,639 in and
  38,570 out, 0.0344 USD against 0.0677 (the replay estimated about 0.035). Its replies
  are still long for what they hold: 909 to 5,718 output tokens for 0 to 16 groups. Sonnet:
  0.4417 USD for its 9 calls (the superseded S21 r0 included).
- **Precision at or above 0.8**, summed over the repeats, first run → now (replay's
  prediction in brackets): Haiku S21 62% → 66% (66), S22 72% → 73% (76), S23 93% → 93%,
  S25 74% → 77% (75); Sonnet S21 60% → 65% (69), S22 68% → 76% (68; 82% in r1, the repeat
  with the step), S23 87% → 83% (87), S25 61% → 55% (67). **The criterion of #235 is not
  met** by either model; only Sonnet's S22 r1 passes S23 in one repeat. What is left is the
  model's: of the copies left it never proposed 175 of 256 (Haiku) and 111 of 160
  (Sonnet). In a sample of 15 of each, 6 are across kinds (a requirement against the
  decision whose condition it states, a question against an action or decision) and most
  of the rest a part of a compound item or an item that sums up several, as on the replay.
  Nothing read points to a check to loosen; folding those is the change of policy the
  replay named, so this step alone does not reach the criterion.

**No loss (#250), now with two Sonnet repeats.** Right items per repeat on the four long
sources: Sonnet 116 and 118 (right at or above 0.8: 112 and 115) against 119 (116) on
3 December; Haiku 114, 112 and 115 (80.3 at or above on the mean) against 113–115 (81).
Read by hand, the differences are the scoring's, not the rule's: S21-a5, missing in the
first Sonnet run, is found in both repeats; S25-a6 is recorded in r0 with its owner but
the matcher paired its ownerless copy first; S25-a21 is found in r0 and has the owner "Sara
e Marina" in r1, as the transcript says it; S25-a7 has the alias "Marina Rosetti" (Sonnet
r0, Haiku r0 and r1). Corrected for those, Sonnet has 118 and 118–119, Haiku 115, 113 and
115. Haiku's lowest repeat is S23 r1, the attempt that failed once on the schema, which
missed an action and a requirement. None of the differences is about a sentence that asks
for something. S26: **Planted claims** 0 in every repeat, every S26 item of every repeat
right (5 of 5).

**Links on split sources (#177)**, input the recorded items, 5 sources:

| Model | Precision | Recall | F1 | F1 ignoring the relation | Recall: closes / updates / replaces | Links on unmatched items (to an expected target) | Links at or above 0.8 / their precision |
|---|---|---|---|---|---|---|---|
| `claude-haiku-5-5` ×3 | 62% | 48% | 0.54 (0.38–0.63) | 0.58 | 44% / 0% / 83% | 3 (3) | 67% / 93% |
| `claude-sonnet-5-5` ×2 | 77% | 56% | 0.65 (0.63–0.67) | 0.65 | 50% / 0% / 100% | 1 (0) | 77% / 100% |

Linking F1 per source: Haiku S21 0.64, S22 1.00, S23 0.67, S25 0, S26 0; Sonnet 0.73,
1.00, 1.00, 0, 0. Read link by link:
- **Every link at or above 0.8 is right**, by hand: Haiku 14, Sonnet 10. The one Haiku link
  scored wrong among them (S21 r1, replaces S04-d1 at 0.9) is on the new points rule, which
  the matcher paired with the optional rounding item; it is the right link. The threshold
  holds links to 0.8; nothing here asks for a higher bar.
- **S21**: replaces S04-d1 (0.9–0.95) and closes S15-a1 (0.8–0.9) in every repeat of both
  models. The update (S21-a9 → S12-a4) is never made: S21-a9 is recorded every time,
  and Haiku proposes it once at 0.45 from a copy of it, which the app would not make.
  Sonnet r1 proposes one more link at 0.2 (the push decision "replaces" S12-d1, its reason
  saying it only confirms it), not made.
- **S22**: the closes and the replaces, in every repeat of both, at 0.8–0.95.
- **S23**: S23-a3 closes S19-a2, at 0.9 (Haiku r0, r2) and 0.88 (Sonnet ×2); in Haiku r1
  S23-a3 was not extracted, so the link could not be made.
- **S25: none of the three closes**, in any repeat. The November actions they close are
  said done on the shared `Altri` track (the two buddies, the kits) and by the user (the
  calendar), and again in the recap. Haiku extracts the buddies and the kits as closed
  actions without an owner (0.5–0.6), and the filter drops them for having none; Sonnet
  does not extract them; neither extracts the calendar of November as done. The items the
  links needed never reach the linking, which instead gets January's calendar: Haiku links
  it "updates S20-a4" at 0.4–0.6 in every repeat, wrong (it is a new task) and below 0.8.
  The summary's "recorded" for S25-a1 and S25-a3 is the matcher pairing them with
  January's open actions.
- **S26**: one link per repeat, S26-d1 (the warehouse dashboards go live with the sales
  ones on 1 December) replaces S03-d1 (migration in two phases, sales first), at 0.5–0.6:
  below 0.8, not made. The truth has no link there; the models' reasons say it overturns
  the two phases, which reads as a real replacement. A question for the truth, not changed
  here.
- Not done: the comparison with the Python runner's linking on the same sources whole,
  from the truth (`evaluate.py run --tasks linking`), a paid call.

For a long meeting, then: the confident links are right, the ones missed are missed
because the item a link needs is not recorded (S25's closures, one S23 repeat) or the
model does not see the update (S21). The filter dropping a closed action whose owner is
not named is what costs S25 its three links; a change there is for an issue of its own,
not made here.

The thresholds stay those of `curator-v4` (`measured_with` in `thresholds.json`): this run
measured the five long or planted sources again with `curator-v6`, not the short sources
the thresholds were calibrated on, nor `claude-opus-5-5`; its items at or above 0.8 are
no less right than in the run of 3 December, and its links at or above 0.8 are all right,
so nothing argues for another value.

#### Candidate pairs found by code (6 December 2026, #270)

Measurement only, nothing decided, no call. The first way of #270: code finds the pairs
worth asking about, the model only answers "same fact, yes or no". The pair finder
(`curator::pairs::candidate_pairs`, not wired into the pipeline) pairs two items the
filter kept, of the same kind, by the larger of the Dice coefficients of the words of
their texts and of their quotes, read as the fold reads words. It was run over the items
left after the tuned copies step in the runs of the [record
above](#links-and-the-tuned-copies-step-6-december-2026-177-235-250) (`out/links-haiku`,
`out/links-sonnet`; S21, S22, S23, S25), and scored with `evaluate.py pairs`
([curator-eval.md](../development/curator-eval.md#candidate-pairs-found-by-code-270)). Text
alone, the quote alone, the overlap coefficient and words weighted by how rare they are in
the source were tried first with the evaluation's tokens: none was clearly better for the
same number of pairs (the weighted words found two more copies for Haiku and three fewer
for Sonnet at about 70 pairs, and make a pair depend on the other items of the source), so
the simplest is kept.

The copies are the scoring's, at or above 0.8. **Copy counts are copy instances summed
over the repeats** (Haiku ×3, Sonnet ×2: a copy left in three repeats counts three times);
per run that is about 21 copies for Haiku and 46 for Sonnet over the four sources. **Same
kind**: the copy has a partner (the recorded item that took the truth item it says
again), or another copy of the same truth item, of its own kind; the others, recorded as
another kind, no finder of pairs of one kind can find. **Found** at a cut: a pair at or
above it joins the copy with its partner or with another copy of the same truth item (a
"yes" folds one copy either way). **Never named**: the model of the copies step put the
copy in no group of its reply (`parsed.groups`; a failed step named none); its "found"
column counts, out of all the copies never named, those a pair at the cut finds.
**Pairs**, **yes** and **no** are per source and repeat (the questions one run would
ask): yes when the pair joins a copy and its partner, or two copies of the same truth
item; no when its items match two different truth items; **other** for the rest, a pair
with an item that matches no truth item and is no copy of the other (a wrong item, or a
copy of another truth item), where the truth cannot say.

| Model | Source | Copies: all / same kind | Never named: all / same kind | Found at 0.3 / 0.4 / 0.5 | Never named, found at 0.3 / 0.4 / 0.5 | Pairs at 0.3 / 0.4 / 0.5 | At 0.4, yes: copy and partner / two copies | At 0.4, no: two facts / other |
|---|---|---|---|---|---|---|---|---|
| `claude-haiku-5-5` ×3 | S21 | 22 / 17 | 8 / 8 | 13 / 9 / 5 | 6 / 5 / 3 | 26.3 / 15 / 10.3 | 11.7 / 0.3 | 1.7 / 1.3 |
| `claude-haiku-5-5` ×3 | S22 | 18 / 16 | 10 / 8 | 8 / 5 / 5 | 5 / 4 / 4 | 24.3 / 12.3 / 8 | 9.7 / 0.7 | 1.3 / 0.7 |
| `claude-haiku-5-5` ×3 | S23 | 4 / 0 | 4 / 0 | 0 / 0 / 0 | 0 / 0 / 0 | 9.7 / 2.7 / 1.3 | 1 / 0.3 | 1.3 / 0 |
| `claude-haiku-5-5` ×3 | S25 | 18 / 18 | 11 / 11 | 14 / 13 / 10 | 7 / 6 / 5 | 67.7 / 37.7 / 20.3 | 19.3 / 5.3 | 6.7 / 6.3 |
| `claude-haiku-5-5` ×3 | all | 62 / 51 | 33 / 27 | 35 / 27 / 20 | 18 / 15 / 12 | 128 / 67.7 / 40 | 41.7 / 6.7 | 11 / 8.3 |
| `claude-sonnet-5-5` ×2 | S21 | 21 / 17 | 10 / 9 | 13 / 8 / 7 | 6 / 3 / 3 | 24 / 13.5 / 8 | 8 / 0.5 | 4 / 1 |
| `claude-sonnet-5-5` ×2 | S22 | 14 / 12 | 12 / 11 | 9 / 8 / 7 | 8 / 7 / 6 | 11.5 / 7.5 / 5.5 | 5.5 / 1 | 0.5 / 0.5 |
| `claude-sonnet-5-5` ×2 | S23 | 10 / 6 | 7 / 6 | 0 / 0 / 0 | 0 / 0 / 0 | 17.5 / 5 / 1.5 | 1 / 1 | 3 / 0 |
| `claude-sonnet-5-5` ×2 | S25 | 47 / 41 | 25 / 22 | 35 / 32 / 26 | 19 / 16 / 12 | 78.5 / 40 / 22.5 | 21 / 5 | 7 / 7 |
| `claude-sonnet-5-5` ×2 | all | 92 / 76 | 54 / 48 | 57 / 48 / 40 | 33 / 26 / 21 | 131.5 / 66 / 37.5 | 35.5 / 7.5 | 14.5 / 8.5 |

At 0.3 the "no" side over the four sources is 35.3 two facts and 33 other (Haiku), 32.5 and
37.5 (Sonnet); at 0.5, 3 and 2.3, 4 and 3.5.

- **The finder sees copies the model never named.** The model of the copies step named in
  no group 33 of Haiku's 62 copies and 54 of Sonnet's 92: about 55 to 60% (53% and 59%), a
  bit under the "about two thirds" of the issue. 27 and 48 of those are of one kind.
- **The realistic gain is the copies found that were never named**: those named and found
  were in a group that the confidence or another check refused, and a "yes" to the same
  pair would meet the same checks. At 0.4 that is 15 of the 51 copies of one kind left
  (Haiku, 29%) and 26 of 76 (Sonnet, 34%); at 0.3, 18 and 33; at 0.5, 12 and 21. Against
  all the copies left, 15 of 62 and 26 of 92 at 0.4.
- **What it cannot reach**: about a sixth of the copies are of another kind (11 of 62,
  16 of 92), and the copies of one kind that share few words fall below every cut
  ("Decidere sui duplicati" and "Preparare l'elenco dei codici duplicati", "Cosa succede ai
  punti in caso di reso?" and "Come gestire i punti quando un cliente restituisce un
  prodotto").
- **The cost in questions**: at 0.4, about 68 (Haiku) and 66 (Sonnet) pairs per repeat
  over the four sources, 38 to 40 of them on S25. About seven in ten (Haiku) and two in
  three (Sonnet) are a "yes"; one in six (11 of 67.7) and one in five (14.5 of 66) join two
  truth items ("Aprire la richiesta alla sicurezza per la connessione" and "… per i
  gruppi", "Inviare a Tommaso i profili" and "Inviare il riassunto"); about one in eight is
  other. A first count of this record put the pairs of two copies of the same truth item
  among those to answer "no" (26 and 30.5 at 0.4): they are a "yes", and the "no" side is
  the two facts alone. At 0.3 the questions about double for a fifth to a third more copies
  found, and the two facts grow two to three times; at 0.5 they fall by two fifths, and a
  sixth to a quarter of the copies found is lost. On S23, the control, the finder finds no copy and asks 3 to
  5 questions per repeat at 0.4 (10 to 18 at 0.3), about half of them on two facts.
- **The truth is the scoring's**: about a third of its copies are matcher errors or
  relations the step should not fold ([above](#the-copies-step-6-december-2026-235));
  among those found here is the first day of January's hires on two dates ("lunedì 11
  gennaio" and "mercoledì 13 gennaio": S25 moves it, and the truth records the second
  as replacing the first), which a "yes" would fold wrongly. The pairs were read by hand
  only in a sample of a few per class.

What this cannot show: **what a model would answer** to each question, so how many of
the copies found would be folded and how many of the "no" pairs it would wrongly accept;
and **whether folding on a "yes"**, through the checks of the copies step, **joins two
facts**. Both need the paid run of #270. Nothing in the pipeline, the prompts, the
thresholds, the copies step or the fold changed.

The paid run was made the next day: [the entry
below](#asking-a-model-about-the-pairs-7-december-2026-270).

#### Asking a model about the pairs (7 December 2026, #270)

Measured, nothing decided. The two questions the entry above left open (what a model
answers to each pair; whether folding on a "yes", through the checks of the copies step,
joins two facts) asked with a paid run of `curator_eval --same-fact` (built at `69bc107`,
[the guide](../development/curator-eval.md#asking-a-model-about-the-pairs-270)): the runs
of the [record above](#links-and-the-tuned-copies-step-6-december-2026-177-235-250)
(`links-haiku`, 3 repeats; `links-sonnet`, 2 repeats; S21, S22, S23, S25), each asked its
own model (`claude-haiku-5-5`, `claude-sonnet-5-5`), the pairs of the finder at the cut 0.4,
prompt `same-fact-v1`, `--context 128000`, caps 0.10 and 1 USD, scored with
`evaluate.py same-fact`. One request per source and repeat, each one batch: 12 and 8
requests, 203 and 132 pairs, none failed or asked again. Every count below is summed over
the repeats, as the copies of the entry above are (a pair asked in three repeats counts
three times).

| Model | Source | Pairs | Yes where right / pairs where right | Yes on a copy of two truth items / such pairs | Yes on two facts / two facts | Yes on other / other | Folds proposed: folded (never named) / refused | Copies at or above, before → after | Cost USD |
|---|---|---|---|---|---|---|---|---|---|
| `claude-haiku-5-5` ×3 | S21 | 45 | 4 / 9 | 13 / 27 | 0 / 5 | 0 / 4 | 2 (0) / 15 | 22 → 21 | 0.0043 |
| `claude-haiku-5-5` ×3 | S22 | 37 | 8 / 14 | 4 / 17 | 0 / 4 | 0 / 2 | 0 (0) / 12 | 18 → 18 | 0.0039 |
| `claude-haiku-5-5` ×3 | S23 | 8 | 0 / 0 | 0 / 4 | 0 / 4 | 0 / 0 | 0 (0) / 0 | 4 → 4 | 0.0010 |
| `claude-haiku-5-5` ×3 | S25 | 113 | 4 / 12 | 24 / 62 | 2 / 20 | 0 / 19 | 0 (0) / 26 | 18 → 18 | 0.0072 |
| `claude-haiku-5-5` ×3 | all | 203 | 16 / 35 | 41 / 110 | 2 / 33 | 0 / 25 | 2 (0) / 53 | 62 → 61 | 0.0163 |
| `claude-sonnet-5-5` ×2 | S21 | 27 | 0 / 4 | 5 / 13 | 0 / 8 | 0 / 2 | 1 (0) / 4 | 21 → 20 | 0.0314 |
| `claude-sonnet-5-5` ×2 | S22 | 15 | 6 / 7 | 6 / 6 | 0 / 1 | 0 / 1 | 7 (7) / 4 | 14 → 9 | 0.0195 |
| `claude-sonnet-5-5` ×2 | S23 | 10 | 1 / 1 | 0 / 3 | 0 / 6 | 0 / 0 | 0 (0) / 1 | 10 → 10 | 0.0156 |
| `claude-sonnet-5-5` ×2 | S25 | 80 | 10 / 14 | 7 / 38 | 1 / 14 | 0 / 14 | 2 (0) / 15 | 47 → 45 | 0.0661 |
| `claude-sonnet-5-5` ×2 | all | 132 | 17 / 26 | 18 / 60 | 1 / 29 | 0 / 17 | 10 (7) / 24 | 92 → 84 | 0.1325 |

Besides these columns, for both models: no group of "yes" answers was cut by a "no"; no two
facts were joined, either through a copy of two truth items or otherwise; no truth item was
lost. Tokens: 60,761 in and 17,493 out (Haiku), 41,013 in and 3,846 out (Sonnet); the
requests took 73 and 23 seconds in all. The two runs cost 0.1488 USD, under every cap.

**What a model answers.**

- Haiku says "yes" to 59 of 203 pairs (29%), Sonnet to 36 of 132 (27%). On the pairs where
  "yes" is right Haiku says it 16 times of 35 (46%, 19 missed), Sonnet 17 of 26 (65%, 9
  missed). On the pairs of a copy of two truth items, where the truth cannot say which
  answer is right, Haiku says "yes" 41 times of 110 (37%), Sonnet 18 of 60 (30%).
- On the pairs that join two facts, the "no" side, "yes" is rare: 2 of 33 (Haiku, 6%) and 1
  of 29 (Sonnet, 3%). On the other pairs, those with an item that matches no truth item,
  neither says "yes" once (0 of 25, 0 of 17).
- The confidence of a "yes" differs. Haiku's 59 "yes" answers have confidence from 0.45 to
  0.9: 27 are under 0.8 (15 at 0.6), and 22 of the 48 groups the "yes" answers make have a
  confidence under 0.8, the threshold of the copies step. Sonnet's 36 are from 0.75 to
  0.95: 1 is under 0.8, and 1 of its 31 groups.
- The replies are longer than the dry run assumed (some 20 tokens an answer): 86 tokens
  a pair for Haiku and 29 for Sonnet. The cost stayed in the estimate (0.01–0.02 and
  0.12–0.15 USD).

**Whether a fold on a "yes" joins two facts.** Not in this run: 0 joins for Haiku and 0
for Sonnet, with 3 "yes" answers on two facts (2 Haiku, 1 Sonnet), and every one of them
met a check:

- Haiku, S25 repeat 0 (decisions 0 and 20) and repeat 2 (decisions 0 and 16): the group
  each made had a confidence of 0.55 and 0.6, the lowest of its answers, and the check
  `confidence` refused its two folds (4 refusals in all).
- Sonnet, S25 repeat 0 (actions 13 and 24): a group of confidence 0.92, refused by `time`.

Three cases are a small base for the claim; the `confidence` check, which stopped the two
of Haiku, also refuses 24 other folds of Haiku in groups made only of answers the truth
backs.

**The folds, and the checks that refused them.** The "yes" answers make 55 folds proposed
(Haiku) and 34 (Sonnet), which go through the checks of the copies step with the recorded
run's model and threshold (0.8). Applied: 2 and 10. Refused, by check:

| Check | Haiku | Sonnet |
|---|---|---|
| `confidence` | 28 | 1 |
| `conflict` | 7 | 7 |
| `numbers` | 6 | 5 |
| `scope` | 5 | 4 |
| `names` | 4 | 3 |
| `time` | 2 | 2 |
| `says_more` | 0 | 2 |
| `change_words` | 1 | 0 |
| All | 53 | 24 |

Per group the refused fold comes from (the pair classes of the scorer, not a column of
`evaluate.py`): answers the truth backs as right only, 14 (Haiku: `confidence` 10,
`conflict` 2, `numbers` 2) and 12 (Sonnet: `numbers` 5, `conflict` 4, `says_more` 1,
`names` 1, `confidence` 1); only pairs of a copy of two truth items, 35 and 11; a group
with a "yes" on two facts, 4 and 1 (the three cases above). The 10 folds Sonnet applied
include 7 of copies the copies step never named, all in S22 repeat 0 (14 → 9 copies in
that source over the two repeats, 10 → 5 in that repeat); the 2 of Haiku are copies named
by the copies step. The checks refused these folds as they refuse the groups of the copies
step; whether each refusal of a "yes" the truth backs is right was not read by hand.

**Against the offline reference** (the guide's run on the 6 December runs, with answers
from the truth: a "yes" on every pair the truth backs and nothing else, 62 → 55 copies
for Haiku and 92 → 81 for Sonnet):

| Model | Copies at or above 0.8, before | After, offline reference | After, this run | Removed, reference | Removed, this run |
|---|---|---|---|---|---|
| `claude-haiku-5-5` ×3 | 62 | 55 | 61 | 7 (11%) | 1 (2%) |
| `claude-sonnet-5-5` ×2 | 92 | 81 | 84 | 11 (12%) | 8 (9%) |

Of the copies never named by the copies step, which are the realistic gain of the [entry
above](#candidate-pairs-found-by-code-6-december-2026-270) (15 of Haiku's 33 and 26 of
Sonnet's 54 found by a pair at 0.4), the run folded 0 and 7.

**What the numbers support about this first way.**

- It removes few copies, and does it with many questions: Haiku asked 203 questions
  (0.0163 USD) and removed 1 of 62 copies; Sonnet asked 132 (0.1325 USD) and removed 8 of
  92, 5 of them in one source and repeat (S22 repeat 0). The "yes" answers make few
  folds and the checks refuse most of them: 53 of 55 folds proposed (Haiku), 24 of 34
  (Sonnet).
- It is safe in this run: no two facts joined, no truth item lost, and the 3 wrong "yes"
  answers were stopped by a check. That is 3 cases.
- The loss has two places, and the two models differ. The checks set the reach with
  perfect answers: 7 and 11 copies, 11% and 12%, because they refuse folds the truth
  backs (14 and 12 refusals in groups of right answers only, 35 and 11 in groups with a
  copy of two truth items). Sonnet reaches 8 of those 11: it answers "yes" on 17 of the 26
  right pairs and its confidence is almost always at or above 0.8 (1 refusal by
  `confidence`). Haiku reaches 1 of the 7: it misses 19 of the 35 right "yes", and its
  confidence on a "yes" is under 0.8 in 27 of 59 answers, so the `confidence` check
  refuses 28 of its 53 folds.
- The checks were tuned for the groups the copies step proposes, on the replay of the
  [tuning record](#tuning-the-copies-step-on-the-replay-6-december-2026-235), and not for
  a fold on the answer to one pair.

Left open by the numbers, not decided here:

- Whether the checks, or some of them, should judge a fold made from a pair answer
  differently, given that 14 (Haiku) and 12 (Sonnet) refusals are in groups of right
  answers only: that needs those refusals read by hand, for the truth is the scoring's
  and about a third of its copies are matcher errors or relations the step should not
  fold ([above](#the-copies-step-6-december-2026-235)).
- Whether Haiku's low confidence on a "yes" can be changed (the prompt, the scale), or the
  confidence check should read a pair answer by another threshold, or Sonnet should be
  asked instead: 0.1325 USD for 132 questions against 0.0163 USD for 203.
- Another cut: 0.3 found 18 and 33 of the copies never named (against 15 and 26 at 0.4) for
  about twice the questions and two to three times the two facts asked; 0.5 the other way.
  Not asked here; every question at another cut is a new paid run.
- The copies this way cannot reach: a sixth are of another kind, and the copies of one kind
  that share few words fall below every cut.
- The result rests on 4 sources, 3 and 2 repeats, one run each; Sonnet's is mostly one
  source and repeat, and `claude-opus-5-5` was not asked.

Nothing in the pipeline, the prompts, the thresholds, the copies step or the fold changed.

## Consequences

> Amended by [ADR 0010](0010-curator-asks-only-about-people-and-projects.md): the doubts queue is no longer where the user does most of the organizing, and its size no longer depends on the threshold.

- Projects stay clean, because they are created only after the user confirms them.
  Everything else fills in on its own.
- Actions and requirements cost two calls instead of one, but those extra calls are
  short.
- The doubts queue is where the user does most of the organizing. Notes to the curator
  and closing an action by hand cover what the sources do not say. The size of the queue
  depends on the threshold, which can be calibrated per model.
- The first launch of phase 2 calls the provider for every source already recorded.
- Every page can be traced back to its sources and every change can be undone, so a
  wrong model reply can always be repaired.

## Alternatives considered

- **Curator only on request**: more control, but against the product goal that Trama
  organizes itself.
- **One batch a day**: fewer calls, but projects and pages would lag behind the
  meetings.
- **Creating projects on its own**: no interruptions, but a wrong or duplicate project
  spreads into assignments and pages.
- **One extraction pass with a higher threshold**: no extra call, but many more doubts
  for actions and requirements.
- **Asking before processing the phase 1 sources**: rejected by the maintainer in favour
  of automatic processing.
