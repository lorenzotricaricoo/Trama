"""Scoring of a model's "same fact, yes or no" answers on the candidate pairs (#270,
evaluation only; ADR 0009).

``curator_eval --same-fact`` asks a model, for every source and repeat of a recorded run
the copies step called on, whether each pair the code's pair finder proposes at a cut
states the same fact, and writes to its folder: ``calls.jsonl`` (a copy of the recorded
run), ``answers.jsonl`` (one ``same_fact`` line per request: its ``pairs``, each with an
``id`` and its items ``a`` and ``b`` as ``[type, index]`` in the extraction line, the
model's ``parsed.answers``, ``ok``, tokens and cost) and ``folds.jsonl`` (one
``same_fact_fold`` line per source and repeat whose requests were all answered: what the
checks of the copies step did with the "yes" answers, ``applied`` and ``refused`` as the
copies line writes them).

The truth of each pair is read as in ``pairs.py``: "yes" is right on a copy and its
partner or two copies of the same truth item, "no" is right on two items that match two
different truth items, and on the other pairs the truth cannot say. One case is set apart:
a copy whose text matches **more than one** truth item (it has partners of two truth
items). "Yes" on it and each partner is right by the reading above, yet the two answers
put both partners, two facts, in one group: an artefact of the truth, not a model error.
Its pairs are counted as ``ambiguous``, and a join or a refusal that comes only from
answers the truth backs (right or ambiguous) is counted apart from one a "yes" the truth
does not back makes. Per model asked, source and repeat (and summed over the repeats):

- ``pairs``, ``unanswered`` (in a request that failed): the questions;
- ``right_pairs``, ``yes_right``, ``missed`` (no where yes is right);
- ``ambiguous``, ``yes_ambiguous``: pairs of a copy of two truth items with a partner or
  another copy;
- ``two_facts``, ``yes_two_facts`` (a wrong yes);
- ``other``, ``yes_other``;

after the checks of the copies step (the fold line; only its last batching counts):

- ``folded``: the copies folded away; ``copies_folded``, those that fold a copy with its
  partner or another copy of the same truth item, and ``unnamed_folded``, those of them
  whose copy the copies step's model put in no group;
- ``two_facts_joined``: sets of items folded together (the items joined by the folds) whose
  members state two or more truth items, a member's truth item being the one it matched or,
  for a copy of one truth item, that one; every member counts, so two copies of two facts
  folded into an item that matches nothing are a join. ``joined_through_ambiguous``: those
  whose group has only answers the truth backs (a copy of two truth items joined them);
- ``refused``, ``stopped``: refused folds that would have joined two truth items, in a group
  with a "yes" the truth does not back; ``stopped_ambiguous``: the same in a group with only
  backed answers;
- ``conflicting``: groups not folded because a "no" answer joins two of their items;
- ``copies_before`` and ``copies_after``: the copies at or above the model's threshold
  left after the copies step, and after the folds too (the items rematched to the truth);
  ``truth_lost``: truth items an item matched before the folds and none after;

and ``calls``, ``failed``, ``tokens_in``, ``tokens_out``, ``cost_usd`` over every request
line (a request asked again pays again).
"""

from __future__ import annotations

from collections import defaultdict

from .pairs import _pair, _ref, model_named, source_copies, truth_sets
from .scoring import model_threshold

QUESTION_KEYS = ("pairs", "unanswered", "right_pairs", "yes_right", "missed", "ambiguous", "yes_ambiguous",
                 "two_facts", "yes_two_facts", "other", "yes_other")
FOLD_KEYS = ("folded", "copies_folded", "unnamed_folded", "two_facts_joined", "joined_through_ambiguous",
             "refused", "stopped", "stopped_ambiguous", "conflicting", "copies_before", "copies_after",
             "truth_lost")
COST_KEYS = ("calls", "failed", "tokens_in", "tokens_out", "cost_usd")
KEYS = QUESTION_KEYS + FOLD_KEYS + COST_KEYS
BACKED = ("right", "ambiguous")


def _latest_requests(lines: list[dict]) -> dict:
    """The last line of each request, by (model, run model, source, repeat), then batch.
    Only the requests of the version and batching of the last line of a source and repeat
    count (``curator_eval`` refuses to mix two in a folder)."""
    by_key = defaultdict(list)
    for line in lines:
        by_key[(line["model"], line["run_model"], line["source_id"], line["repeat"])].append(line)
    out = {}
    for key, group in by_key.items():
        last = (group[-1].get("version"), group[-1].get("batches", 1))
        for line in group:
            if (line.get("version"), line.get("batches", 1)) == last:
                out.setdefault(key, {})[line.get("batch", 0)] = line
    return out


def pair_classes(copies: list, matched: dict):
    """What the truth says of a pair (``"right"``, ``"ambiguous"``, ``"two_facts"`` or
    ``"other"``, see the module docstring) and of an item (``truth_of``: the truth item it
    matched, or the one a copy of one truth item says again; ``None`` otherwise)."""
    right, two_facts_of = truth_sets(copies, matched)
    partners_of = {c: partners for c, partners, _ in copies}
    ambiguous = {c for c, partners in partners_of.items() if len(partners) > 1}

    def truth_of(ref):
        if ref in matched:
            return matched[ref]
        partners = partners_of.get(ref)
        if partners and len(partners) == 1:
            return matched.get(next(iter(partners)))
        return None

    def classify(key) -> str:
        if key in right:
            return "ambiguous" if set(key) & ambiguous else "right"
        return "two_facts" if two_facts_of(key) else "other"

    return classify, truth_of, right


def score_fold(row: dict, fold: dict, copies: list, matched: dict, pair_of_id: dict, named: set) -> None:
    """Adds the counts of one fold line (``folded`` to ``conflicting``) to ``row``.
    ``pair_of_id`` maps each pair id of the source and repeat to its items."""
    classify, truth_of, right = pair_classes(copies, matched)
    partners_of = {c: partners for c, partners, _ in copies}
    groups = [({_ref(i) for i in g.get("items") or []}, g.get("pairs") or []) for g in fold.get("groups") or []]

    def backed(ref) -> bool:
        """Whether the group of ``ref`` has only answers the truth backs."""
        for items, ids in groups:
            if ref in items:
                return all(classify(pair_of_id[i]) in BACKED for i in ids if i in pair_of_id)
        return False

    parent = {}

    def root(r):
        while parent.setdefault(r, r) != r:
            r = parent[r]
        return r

    for a in fold.get("applied") or []:
        c, s = _ref(a["copy"]), _ref(a["into"])
        row["folded"] += 1
        if _pair(c, s) in right:
            row["copies_folded"] += 1
            copy = c if c in partners_of else s
            row["unnamed_folded"] += copy not in named
        parent[root(c)] = root(s)
    joined = defaultdict(set)
    for r in list(parent):
        joined[root(r)].add(r)
    for members in joined.values():
        truths = {truth_of(m) for m in members} - {None}
        if len(truths) > 1:
            through = backed(next(iter(members)))
            row["joined_through_ambiguous"] += through
            row["two_facts_joined"] += not through
    for r in fold.get("refused") or []:
        c, s = _ref(r["copy"]), _ref(r["into"])
        row["refused"] += 1
        tc, ts = truth_of(c), truth_of(s)
        if tc is not None and ts is not None and tc != ts:
            through = backed(c)
            row["stopped_ambiguous"] += through
            row["stopped"] += not through
    row["conflicting"] += len(fold.get("conflicting") or [])


def score_same_fact(calls: list[dict], answer_lines: list[dict], fold_lines: list[dict], sources: list[dict],
                    thresholds: dict | None = None) -> dict:
    """Per model asked, source and repeat: the counts of the module docstring.
    ``calls`` are the recorded run's lines (the last of each step wins)."""
    by_src = {s["id"]: s for s in sources}
    latest = {}
    for c in calls:
        latest.setdefault((c["model"], c["source_id"], c["repeat"]), {})[c["task"]] = c
    folds = {(f["model"], f["run_model"], f["source_id"], f["repeat"]): f for f in fold_lines}
    out = {}
    for line in answer_lines:
        model, sid, rep = line["model"], line["source_id"], line["repeat"]
        row = out.setdefault(model, {}).setdefault(sid, {}).setdefault(rep, dict.fromkeys(KEYS, 0))
        row["calls"] += 1
        row["failed"] += not line.get("ok")
        for k in ("tokens_in", "tokens_out", "cost_usd"):
            row[k] += line.get(k) or 0
    for (model, run_model, sid, rep), batches in _latest_requests(answer_lines).items():
        if sid not in by_src:
            continue
        run = latest.get((run_model, sid, rep), {})
        t, _ = model_threshold(run_model, thresholds)
        found = source_copies(run, sid, by_src[sid]["truth"], t)
        if found is None:
            continue
        copies, matched = found
        classify, _, _ = pair_classes(copies, matched)
        row = out[model][sid][rep]
        pair_of_id = {}
        for line in batches.values():
            answered = {}
            if line.get("ok"):
                answered = {str(a["pair"]).strip(): a.get("same_fact") is True
                            for a in (line.get("parsed") or {}).get("answers") or []}
            for p in line.get("pairs") or []:
                key = _pair(p["a"], p["b"])
                pair_of_id[p["id"]] = key
                row["pairs"] += 1
                if p["id"] not in answered:
                    row["unanswered"] += 1
                    continue
                yes = answered[p["id"]]
                kind = classify(key)
                if kind == "right":
                    row["right_pairs"] += 1
                    row["yes_right"] += yes
                    row["missed"] += not yes
                elif kind == "ambiguous":
                    row["ambiguous"] += 1
                    row["yes_ambiguous"] += yes
                elif kind == "two_facts":
                    row["two_facts"] += 1
                    row["yes_two_facts"] += yes
                else:
                    row["other"] += 1
                    row["yes_other"] += yes
        fold = folds.get((model, run_model, sid, rep))
        if fold is None:
            continue
        score_fold(row, fold, copies, matched, pair_of_id, model_named(run.get("copies") or {}))
        row["copies_before"] += sum(1 for _, _, above in copies if above)
        after = dict(run)
        cc = dict(run.get("copies") or {})
        applied = list(cc.get("applied") or []) if cc.get("ok") else []
        cc["applied"] = applied + list(fold.get("applied") or [])
        cc["ok"] = True
        after["copies"] = cc
        found_after = source_copies(after, sid, by_src[sid]["truth"], t)
        if found_after is not None:
            copies_after, matched_after = found_after
            row["copies_after"] += sum(1 for _, _, above in copies_after if above)
            row["truth_lost"] += len(set(matched.values()) - set(matched_after.values()))
    return out


def _sum(rows) -> dict:
    total = defaultdict(float)
    for r in rows:
        for k in KEYS:
            total[k] += r[k]
    return total


def _row(label: str, r: dict) -> str:
    return (f"| {label} | {r['pairs']:g} | {r['unanswered']:g} | {r['yes_right']:g} / {r['right_pairs']:g} "
            f"| {r['missed']:g} | {r['yes_ambiguous']:g} / {r['ambiguous']:g} "
            f"| {r['yes_two_facts']:g} / {r['two_facts']:g} | {r['yes_other']:g} / {r['other']:g} "
            f"| {r['copies_folded']:g} ({r['unnamed_folded']:g}) / {r['folded']:g} "
            f"| {r['two_facts_joined']:g} ({r['joined_through_ambiguous']:g}) "
            f"| {r['refused']:g} ({r['stopped']:g} / {r['stopped_ambiguous']:g}) | {r['conflicting']:g} "
            f"| {r['copies_before']:g} → {r['copies_after']:g} "
            f"| {r['truth_lost']:g} | {r['calls']:g} ({r['failed']:g}) | {r['tokens_in']:g} / {r['tokens_out']:g} "
            f"| {r['cost_usd']:.4f} |")


HEADER = ("| {first} | Pairs | Unanswered | Yes right / right pairs | Missed "
          "| Yes on a copy of two truth items / such pairs | Yes on two facts / two facts "
          "| Yes on other / other | Copies folded (never named) / all folded "
          "| Two facts joined (through a copy of two truth items) "
          "| Refused (two facts stopped / through a copy of two truth items) | Groups cut by a no "
          "| Copies at or above, before → after | Truth items lost "
          "| Calls (failed) | Tokens in / out | Cost USD |")
RULE = "|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|"


def markdown(scores: dict) -> str:
    """Two tables: per model and source summed over the repeats (and all sources), then
    per repeat."""
    summed = [HEADER.format(first="Model · source"), RULE]
    repeats = [HEADER.format(first="Model · source · repeat"), RULE]
    for model in sorted(scores):
        every = []
        for sid in sorted(scores[model]):
            rows = scores[model][sid]
            every.extend(rows.values())
            summed.append(_row(f"{model} · {sid}", _sum(rows.values())))
            for rep in sorted(rows, key=str):
                repeats.append(_row(f"{model} · {sid} · {rep}", rows[rep]))
        summed.append(_row(f"{model} · all", _sum(every)))
    return "\n".join(summed) + "\n\n" + "\n".join(repeats)
