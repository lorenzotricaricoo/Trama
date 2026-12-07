"""Scoring of the candidate pairs found by code (#270, groundwork; ADR 0009).

``curator_refold --pairs`` runs the Rust pair finder (``crates/core/src/curator/pairs.rs``)
over a recorded run and writes, next to a copy of its ``calls.jsonl``, one ``pairs`` line
per source and repeat the copies step called on: the pairs of items left after the step,
each as ``a`` and ``b`` (``[type, index]`` in the extraction line) with its ``text`` and
``quote`` similarity. Nothing asks a model: this measures what the finder would put in
front of one.

For each source and repeat, the items are rebuilt as ``scoring.score_run`` rebuilds them
(the extraction, the filter's verdicts, without the copies the copies step folded away) and
matched to the truth. A **copy** is the scoring's (``scoring.count_copies``): a recorded
item that matches no truth item of its type and whose text matches a truth item another
recorded item took; that other item is its **partner**. Two copies that share a partner
say the same truth item again: they are copies of each other too. A pair proposed at a cut
(its similarity, the larger of ``text`` and ``quote``, at or above the cut) **finds** a copy
when it joins it with one of its partners, or with another copy of the same truth item (a
"yes" folds one copy either way). Counted per model and source, summed over the repeats
(copy instances: a copy left in three repeats counts three times):

- ``copies``: the copies at or above the model's threshold, the ones that lower the
  precision of what pages state as fact;
- ``same_kind``: those with a partner, or another copy of the same truth item, of their own
  kind: the only ones a finder of pairs of one kind can find;
- ``found``: those a pair at the cut finds;
- ``unnamed``: the copies the copies step's model put in no group (its reply's
  ``parsed.groups``, read through the line's ``labels``; a failed step named none);
  ``unnamed_same_kind`` those of them in ``same_kind``, and ``found_unnamed`` those of them
  a pair at the cut finds;

and, as a mean per repeat (the questions one source would ask):

- ``pairs``: the pairs at the cut;
- ``partner_pairs``: those that join a copy (at any confidence) and its partner, and
  ``copy_copy``: those that join two copies of the same truth item; for both, "yes" is the
  right answer;
- ``two_facts``: those whose items match two different truth items, where "no" is;
- ``other``: the rest, pairs with an item that matches no truth item and is no copy of the
  other's (a wrong item, or a copy of another truth item), where the truth cannot say.

What it cannot show: what a model would answer, and whether folding on a "yes" (through
the checks of the copies step) would join two facts; ``same_fact.py`` scores that, from
the answers of ``curator_eval --same-fact``.
"""

from __future__ import annotations

from collections import defaultdict

from .dataset import roster
from .matching import TEXT_THRESHOLD, _confidence, match_type, text_score
from .scoring import ITEM_TYPES, after_copies, apply_filter, kept_indices, model_threshold

FILTERED = ("actions", "requirements")
COUNTS = ("copies", "same_kind", "found", "unnamed", "unnamed_same_kind", "found_unnamed")
MEANS = ("pairs", "partner_pairs", "copy_copy", "two_facts", "other")


def _ref(ref) -> tuple:
    return (ref[0], int(ref[1]))


def _pair(a, b) -> tuple:
    a, b = _ref(a), _ref(b)
    return (a, b) if a <= b else (b, a)


def source_copies(calls: dict, sid: str, truth: dict, t: float):
    """The copies left after the copies step on one source and repeat, and the truth item
    each recorded item matched. ``calls`` maps a task to its last line. Returns ``(copies,
    matched)``: each copy as ``(ref, partners, at_or_above)`` with refs ``(type, index in
    the extraction)``, and ``matched`` from ref to ``(type, truth index)``; ``None`` when
    the extraction failed."""
    ce = calls.get("extraction")
    if ce is None or not ce.get("ok"):
        return None
    cf = calls.get("filter")
    fparsed = cf.get("parsed") if cf and cf.get("ok") else None
    cc = calls.get("copies") or {}
    applied = cc.get("applied") or [] if cc.get("ok") else []
    preds = {typ: (ce.get("parsed") or {}).get(typ, []) for typ in ITEM_TYPES}
    kept = {typ: apply_filter(preds[typ], fparsed, typ)[0] if typ in FILTERED else list(preds[typ])
            for typ in ITEM_TYPES}
    indices = kept_indices(kept, preds, applied)
    if applied:
        kept = after_copies(kept, preds, applied)
    names = roster(truth)
    results = {typ: match_type(typ, kept[typ], truth["entities"][typ], names) for typ in ITEM_TYPES}
    taken, matched = {}, {}
    for typ, res in results.items():
        for i, j in [(i, j) for i, j, _, _ in res.pairs] + list(res.optional_pairs):
            taken[(typ, j)] = (typ, indices[typ][i])
            matched[(typ, indices[typ][i])] = (typ, j)
    copies = []
    for typ, res in results.items():
        for i in res.unmatched_pred:
            p = kept[typ][i]
            partners = {taken[(other, j)]
                        for other in ITEM_TYPES
                        for j, item in enumerate(truth["entities"][other])
                        if (other, j) in taken and text_score(p, item) >= TEXT_THRESHOLD}
            if partners:
                c = _confidence(p)
                copies.append(((typ, indices[typ][i]), partners, c is not None and c >= t))
    return copies, matched


def model_named(copies_line: dict) -> set:
    """The items the copies step's model put in a group, as ``(type, index in the
    extraction)``: its reply's groups read through the line's labels."""
    labels = copies_line.get("labels") or {}
    groups = ((copies_line.get("parsed") or {}).get("groups") or []) if copies_line.get("ok") else []
    return {_ref(labels[label]) for g in groups for label in g.get("labels") or [] if label in labels}


def truth_sets(copies: list, matched: dict) -> tuple[set, object]:
    """What the truth says of a pair of one source and repeat (``source_copies``): the set
    of pairs where "yes" is right (a copy and a partner, two copies of the same truth item),
    and a function that tells whether a pair is of two different truth items."""
    partners_of = {c: partners for c, partners, _ in copies}
    right = ({_pair(c, p) for c, partners in partners_of.items() for p in partners}
             | {_pair(a, b) for a in partners_of for b in partners_of if a != b and partners_of[a] & partners_of[b]})

    def two_facts(pair: tuple) -> bool:
        a, b = pair
        return pair not in right and a in matched and b in matched and matched[a] != matched[b]

    return right, two_facts


def score_pairs(calls: list[dict], pair_lines: list[dict], sources: list[dict], cuts: list[float],
                thresholds: dict | None = None) -> dict:
    """Per model, cut and source: the counts of the module docstring. ``calls`` are the
    recorded lines (the last of each step wins), ``pair_lines`` the ``pairs`` lines."""
    by_src = {s["id"]: s for s in sources}
    latest = {}
    for c in calls:
        latest.setdefault((c["model"], c["source_id"], c["repeat"]), {})[c["task"]] = c
    out = {}
    for line in pair_lines:
        model, sid, rep = line["model"], line["source_id"], line["repeat"]
        if sid not in by_src:
            continue
        t, _ = model_threshold(model, thresholds)
        found = source_copies(latest.get((model, sid, rep), {}), sid, by_src[sid]["truth"], t)
        if found is None:
            continue
        copies, matched = found
        named = model_named(latest.get((model, sid, rep), {}).get("copies") or {})
        _, two_facts_of = truth_sets(copies, matched)
        partners_of = {c: partners for c, partners, _ in copies}
        partner_pairs = {_pair(c, p) for c, partners in partners_of.items() for p in partners}
        copy_copy = {_pair(a, b) for a in partners_of for b in partners_of
                     if a != b and partners_of[a] & partners_of[b]}
        # What a copy can be paired with to be folded: a partner or a copy of its truth item.
        reach = {c: {p for p in partners if p[0] == c[0]}
                 | {b for b in partners_of if b != c and b[0] == c[0] and partners_of[b] & partners}
                 for c, partners in partners_of.items()}
        scored = [(_pair(p["a"], p["b"]), max(p["text"], p["quote"])) for p in line["pairs"]]
        for cut in cuts:
            row = out.setdefault(model, {}).setdefault(cut, {}).setdefault(
                sid, dict.fromkeys(COUNTS + MEANS + ("repeats",), 0))
            proposed = {k for k, s in scored if s >= cut}
            row["repeats"] += 1
            for c, _, above in copies:
                if not above:
                    continue
                hit = any(_pair(c, o) in proposed for o in reach[c])
                row["copies"] += 1
                row["same_kind"] += bool(reach[c])
                row["found"] += hit
                row["unnamed"] += c not in named
                row["unnamed_same_kind"] += bool(reach[c]) and c not in named
                row["found_unnamed"] += hit and c not in named
            row["pairs"] += len(proposed)
            row["partner_pairs"] += len(proposed & partner_pairs)
            row["copy_copy"] += len(proposed & copy_copy)
            no = proposed - partner_pairs - copy_copy
            two = {k for k in no if two_facts_of(k)}
            row["two_facts"] += len(two)
            row["other"] += len(no - two)
    for per_cut in out.values():
        for per_source in per_cut.values():
            for row in per_source.values():
                for k in MEANS:
                    row[k] = row[k] / row["repeats"]
    return out


def markdown(scores: dict) -> str:
    """The table of the counts (see the module docstring): the copies at or above the
    threshold, summed over the repeats, and the pairs per source and repeat."""
    lines = ["| Model | Cut | Source | Copies at or above: found / same kind / all "
             "| Never named: all / same kind / found | Pairs per source "
             "| Yes: copy and partner / two copies | No: two facts | Other |",
             "|---|---|---|---|---|---|---|---|---|"]

    def row(model, cut, sid, r):
        return (f"| {model} | {cut:g} | {sid} | {r['found']:g} / {r['same_kind']:g} / {r['copies']:g} | "
                f"{r['unnamed']:g} / {r['unnamed_same_kind']:g} / {r['found_unnamed']:g} | "
                f"{r['pairs']:.1f} | {r['partner_pairs']:.1f} / {r['copy_copy']:.1f} | "
                f"{r['two_facts']:.1f} | {r['other']:.1f} |")

    for model in sorted(scores):
        for cut in sorted(scores[model]):
            rows = scores[model][cut]
            total = defaultdict(float)
            for sid in sorted(rows):
                for k in COUNTS + MEANS:
                    total[k] += rows[sid][k]
                lines.append(row(model, cut, sid, rows[sid]))
            lines.append(row(model, cut, "all", total))
    return "\n".join(lines)
