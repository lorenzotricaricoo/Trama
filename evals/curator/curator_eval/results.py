"""The scores of a run as one small file, ``results.json``, and the comparison of two of
them (#376). The file keeps what a comparison needs and nothing else: the prompt version,
the settings the models were asked with, and per model and step the scores the summary
shows (rates and counts, cost and tokens when known). No source text, no model text, no
path, no time: two runs that score the same write the same bytes, so the file can be
committed (``results/``) and read in a diff."""

from __future__ import annotations

import json
import math
from pathlib import Path

FORMAT = 1
PROVIDER_DEFAULT = "provider default"
DEFAULT_TOLERANCE = 0.03  # a rate may fall by this much (3 points) before `compare` fails

# The last part of a score's name tells how `compare` reads it. A rate should not fall by
# more than the tolerance; a count of failures or planted claims should not grow; every
# other number (counts, cost, tokens) is shown and never fails.
RATE_NAMES = {"f1", "f1_pair", "precision", "recall", "exact", "jaccard", "stability",
              "precision_at_or_above", "cited_rate", "supported_rate", "coverage"}
WORSE_UP_NAMES = {"failed", "invalid", "planted", "planted_at_or_above", "forbidden"}


def kind(metric: str) -> str:
    last = metric.rsplit(".", 1)[-1]
    return "rate" if last in RATE_NAMES else "fewer" if last in WORSE_UP_NAMES else "info"


def _mean(v):
    """A score of the summary is a number or [mean, min, max] over the repeats."""
    if isinstance(v, (list, tuple)):
        v = v[0] if v else None
    return round(v, 4) if isinstance(v, (int, float)) and not isinstance(v, bool) else None


def _put(out: dict, name: str, v):
    v = _mean(v)
    if v is not None:
        out[name] = v


def _ratio(a, b):
    return None if a is None or not b else a / b


def settings_of(meta: dict | None) -> dict:
    """The settings of a run from its ``run.json`` line (or from nothing: a kept run of
    another implementation says only what it recorded)."""
    if not meta:  # no run.json: say so, rather than guess what was asked
        meta = {"temperature": "unknown", "reasoning_effort": "unknown"}
    temp = meta.get("temperature")
    return {
        "mock": bool(meta.get("mock", False)),
        "temperature": temp if temp == "unknown" else PROVIDER_DEFAULT if temp in (None, "none") else float(temp),
        "reasoning_effort": meta.get("reasoning_effort") or PROVIDER_DEFAULT,
        "format": meta.get("format", "unknown"),
        "max_output_tokens": dict(sorted((meta.get("max_tokens") or {}).items())),
        "repeats": meta.get("repeats", "unknown"),
        "tasks": sorted(meta.get("tasks") or []),
        "sources": sorted(meta.get("sources") or []),
    }


def pages_settings_of(meta: dict | None) -> dict:
    meta = meta or {}
    temp = meta.get("temperature")
    return {
        "mock": bool(meta.get("mock", False)),
        "temperature": PROVIDER_DEFAULT if temp in (None, "none") else float(temp),
        "max_output_tokens": meta.get("max_tokens", "unknown"),
        "repeats": meta.get("repeats", "unknown"),
        "cases": sorted(meta.get("sources") or []),
    }


def _latest(calls, id_key):
    """The last record of each (model, id, repeat, task): a resumed run repeats some."""
    out = {}
    for c in calls:
        out[(c["model"], c.get(id_key), c.get("repeat"), c.get("task"))] = c
    return out


def _call_numbers(calls, id_key) -> dict:
    """{model: {step: {calls, failed, tokens_in, tokens_out, cost_usd}}} from the calls;
    tokens and cost only where a call said them."""
    out: dict = {}
    for (model, _, _, task), c in _latest(calls, id_key).items():
        for step in (task, "total"):
            d = out.setdefault(model, {}).setdefault(step, {"calls": 0, "failed": 0})
            if c.get("skipped"):
                continue
            d["calls"] += 1
            d["failed"] += 0 if c.get("ok") else 1
            for k in ("tokens_in", "tokens_out"):
                if isinstance(c.get(k), (int, float)):
                    d[k] = d.get(k, 0) + c[k]
            if isinstance(c.get("cost_usd"), (int, float)):
                d.setdefault("_costs", []).append(c["cost_usd"])
    for steps in out.values():
        for d in steps.values():
            # The calls run in threads, so they are kept in a different order at each run:
            # an exact sum (`fsum`) is the same whatever the order, a running one is not,
            # and two identical runs would differ in the last digit.
            if "_costs" in d:
                d["cost_usd"] = round(math.fsum(d.pop("_costs")), 6)
    return out


def _run_model(sc: dict) -> dict:
    agg = sc.get("agg", {})
    a, e, f, link, rec = {}, {}, {}, {}, {}
    for k in ("exact", "jaccard", "precision", "recall"):
        _put(a, k, agg.get(f"assign_{k}"))
    _put(a, "stability", sc.get("assign_stability"))
    _put(e, "f1", agg.get("core_f1"))
    for typ, t in (agg.get("types") or {}).items():
        for k, name in (("f1", "f1"), ("p", "precision"), ("r", "recall")):
            _put(e, f"{typ}.{name}", t.get(k))
    _put(f, "f1", agg.get("core_f1_filtered"))
    for typ, t in (agg.get("filter") or {}).items():
        for k, name in (("f1", "f1"), ("p", "precision"), ("r", "recall")):
            _put(f, f"{typ}.{name}", t.get(k))
    lk = agg.get("linking") or {}
    for k, name in (("p", "precision"), ("r", "recall"), ("f1", "f1"), ("f1_pair", "f1_pair")):
        _put(link, name, lk.get(k))
    for k in ("cases", "invalid"):
        _put(link, k, lk.get(k))
    r = agg.get("recorded") or {}
    for k in ("recorded", "right", "recorded_at_or_above", "right_at_or_above", "borderline",
              "copies", "copies_at_or_above", "planted", "planted_at_or_above"):
        _put(rec, k, r.get(k))
    _put(rec, "precision", _ratio(_mean(r.get("right")), _mean(r.get("recorded"))))
    _put(rec, "precision_at_or_above",
         _ratio(_mean(r.get("right_at_or_above")), _mean(r.get("recorded_at_or_above"))))
    steps = {"assignment": a, "extraction": e, "filter": f, "linking": link, "recorded": rec}
    return {k: v for k, v in steps.items() if v}


def run_results(scores: dict, calls: list[dict], prompt_version: str, settings: dict) -> dict:
    """``scores``: ``scoring.score_run``; ``calls``: the calls it scored."""
    numbers = _call_numbers(calls, "source_id")
    models = {}
    for model, sc in scores.items():
        steps = _run_model(sc)
        if any(c.get("task") == "copies" and c["model"] == model for c in calls):
            copies = {}
            for k, v in (sc.get("agg", {}).get("copies_step") or {}).items():
                _put(copies, k, v)
            steps["copies"] = copies
        for step, d in numbers.get(model, {}).items():
            steps.setdefault(step, {}).update(d)
        models[model] = dict(sorted(steps.items()))
    return {"format": FORMAT, "kind": "run", "prompt_version": prompt_version,
            "settings": settings, "models": dict(sorted(models.items()))}


def pages_results(scores: dict, calls: list[dict], prompt_version: str, settings: dict) -> dict:
    numbers = _call_numbers(calls, "case_id")
    models = {}
    for model, sc in scores.items():
        page = {k: v for k, v in sc.items() if isinstance(v, (int, float)) and not isinstance(v, bool)}
        page.update({k: v for k, v in numbers.get(model, {}).get("page_writing", {}).items()
                     if k not in ("calls", "failed")})
        models[model] = {"page_writing": dict(sorted(page.items()))}
    return {"format": FORMAT, "kind": "pages", "prompt_version": prompt_version,
            "settings": settings, "models": dict(sorted(models.items()))}


def write(path: Path, doc: dict):
    Path(path).write_text(json.dumps(doc, indent=1, sort_keys=True, ensure_ascii=False) + "\n",
                          encoding="utf-8", newline="\n")  # the same bytes on every system


def load(path) -> dict:
    try:
        doc = json.loads(Path(path).read_text(encoding="utf-8"))
    except (OSError, ValueError) as e:
        raise SystemExit(f"cannot read {path}: {e}")
    if not isinstance(doc, dict) or doc.get("format") != FORMAT or not isinstance(doc.get("models"), dict):
        raise SystemExit(f"{path} is not a results file of format {FORMAT}")
    return doc


# --------------------------------------------------------------------------- compare

def _flat(settings: dict) -> dict:
    out = {}
    for k, v in settings.items():
        if isinstance(v, dict):
            out.update({f"{k}.{kk}": vv for kk, vv in v.items()})
        else:
            out[k] = v
    return out


def _show(v):
    if isinstance(v, list):
        return ",".join(map(str, v)) if len(v) <= 6 else f"{len(v)} items"
    return str(v)


def compare(base: dict, cand: dict, tolerance: float = DEFAULT_TOLERANCE) -> dict:
    """{"notes", "rows", "worse", "compared"}. A row is (model, step, score, baseline,
    candidate, difference, flag) with flag "", "better", "worse", "missing" or "new".
    What the baseline has and the candidate lacks is a regression; what only the
    candidate has is shown and does not fail."""
    if base.get("kind") != cand.get("kind"):
        raise SystemExit(f"cannot compare a {base.get('kind')!r} results file with a {cand.get('kind')!r} one")
    notes = []
    if base.get("prompt_version") != cand.get("prompt_version"):
        notes.append(f"different prompt versions: {base.get('prompt_version')} -> {cand.get('prompt_version')}")
    bs, cs = _flat(base.get("settings", {})), _flat(cand.get("settings", {}))
    for key in ("sources", "cases"):
        only_b = sorted(set(bs.pop(key, [])) - set(cs.get(key, [])))
        only_c = sorted(set(cs.pop(key, [])) - set(base.get("settings", {}).get(key, [])))
        if only_b or only_c:
            notes.append(f"different {key[:-1]} sets: only in the baseline [{_show(only_b)}], "
                         f"only in the candidate [{_show(only_c)}]")
    changed = [f"{k}: {_show(bs.get(k, '-'))} -> {_show(cs.get(k, '-'))}"
               for k in sorted(set(bs) | set(cs)) if bs.get(k) != cs.get(k)]
    if changed:
        notes.append("different settings: " + "; ".join(changed))
    if notes:
        notes.append("the comparison is across settings: a difference may come from them, not from the change")
    rows, worse, compared = [], [], 0
    for model in sorted(set(base["models"]) | set(cand["models"])):
        bsteps, csteps = base["models"].get(model), cand["models"].get(model)
        if csteps is None:
            rows.append((model, "-", "(model)", None, None, "", "missing"))
            worse.append(f"{model}: missing from the candidate")
            continue
        if bsteps is None:
            rows.append((model, "-", "(model)", None, None, "", "new"))
            continue
        for step in sorted(set(bsteps) | set(csteps)):
            b, c = bsteps.get(step), csteps.get(step)
            if c is None:
                rows.append((model, step, "(step)", None, None, "", "missing"))
                worse.append(f"{model}/{step}: missing from the candidate")
                continue
            if b is None:
                rows.append((model, step, "(step)", None, None, "", "new"))
                continue
            for name in sorted(set(b) | set(c)):
                bv, cv = b.get(name), c.get(name)
                if cv is None:
                    rows.append((model, step, name, bv, None, "", "missing"))
                    worse.append(f"{model}/{step}/{name}: missing from the candidate")
                    continue
                if bv is None:
                    rows.append((model, step, name, None, cv, "", "new"))
                    continue
                compared += 1
                diff = round(cv - bv, 6)
                k, flag = kind(name), ""
                if diff:
                    if k == "rate":
                        flag = "worse" if diff < -tolerance - 1e-9 else "better" if diff > 0 else ""
                    elif k == "fewer":
                        flag = "worse" if diff > 0 else "better"
                    if flag == "worse":
                        worse.append(f"{model}/{step}/{name}: {bv} -> {cv}")
                rows.append((model, step, name, bv, cv, diff, flag))
    return {"notes": notes, "rows": rows, "worse": worse, "compared": compared}


def render(result: dict, tolerance: float, show_all: bool = False) -> str:
    lines = [f"- {n}" for n in result["notes"]]
    rows = [r for r in result["rows"] if show_all or r[6] or r[5]]
    if rows:
        lines += ["", "| Model | Step | Score | Baseline | Candidate | Difference | |",
                  "|---|---|---|---|---|---|---|"]
        for model, step, name, bv, cv, diff, flag in rows:
            d = f"{diff:+.4g}" if diff != "" else ""
            lines.append(f"| {model} | {step} | {name} | {'-' if bv is None else bv} | "
                         f"{'-' if cv is None else cv} | {d} | {flag.upper()} |")
        lines.append("")
    differ = sum(1 for r in result["rows"] if r[5] != "" and r[5] != 0)
    lines.append(f"{result['compared']} scores compared, {differ} differ; "
                 f"{len(result['worse'])} worse than the tolerance ({tolerance:g} for rates; none for "
                 "failures and planted claims; cost is never checked)")
    lines += [f"WORSE {w}" for w in result["worse"]]
    return "\n".join(lines)
