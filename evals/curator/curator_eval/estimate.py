"""Token and cost estimate of one full run (all sources, every step), no API calls.

Input tokens  = system + user messages (json_schema format) + the JSON schema itself
                (providers inject the schema into the context), via ``approx_tokens``.
Output tokens = the ideal answer built from the ground truth (each item with a 15-word
                evidence quote, a confidence, and for assignment a 20-word reason),
                times OUTPUT_SLACK (models write longer texts and extra items).
Filter        = one call per source with actions or requirements; the candidates are
                the truth items times OUTPUT_SLACK.
Linking       = one call per source with a linking case.
Reasoning     = optional multiplier on output for reasoning models (hidden tokens are
                billed as output).
"""

from __future__ import annotations

import json

from .dataset import FILTER_TYPES
from .prompts import TASKS, PromptKit, language_of
from .text import approx_tokens

OUTPUT_SLACK = 1.5
EVIDENCE_WORDS = 15
REASON = "La fonte parla del cliente e dei temi del progetto, con riferimenti espliciti alle persone coinvolte."


def expected_output(task: str, truth: dict) -> str:
    if task == "assignment":
        return json.dumps({"assignments": [{"project_id": p, "confidence": 0.93, "reason": REASON}
                                           for p in truth["projects"]],
                           "decision_confidence": 0.9}, ensure_ascii=False)
    out = {}
    for typ, items in truth["entities"].items():
        res = []
        for e in items:
            ev = " ".join(e.get("evidence", "").split()[:EVIDENCE_WORDS])
            if typ == "people":
                d = {"name": e["name"], "role": e.get("role")}
            else:
                d = {"text": e["text"]}
                if typ == "decisions":
                    d.update(date=e.get("date"), reason=e.get("reason"), supersedes=e.get("supersedes"))
                if typ == "actions":
                    d.update(owner=e.get("owner"), status=e["status"])
            d.update(evidence=ev, confidence=0.87)
            res.append(d)
        out[typ] = res
    return json.dumps(out, ensure_ascii=False)


def token_profile(kit: PromptKit, sources: list[dict], linking_cases: dict | None = None) -> dict:
    linking_cases = linking_cases or {}
    prof = {t: {"in": 0, "out": 0, "calls": 0} for t in TASKS}
    prof.update(sources=len(sources), source_text=0, per_source=[])
    for s in sources:
        row = {"id": s["id"], "text": approx_tokens(s["text"])}
        prof["source_text"] += row["text"]
        for task in TASKS:
            context, out = None, None
            if task == "filter":
                context = {t: s["truth"]["entities"][t] for t in FILTER_TYPES}
                n = sum(len(v) for v in context.values())
                if not n:
                    continue
                out = json.dumps({t: [{"index": i, "keep": True, "reason": REASON, "confidence": 0.9}
                                      for i in range(len(v))] for t, v in context.items()})
            elif task == "linking":
                context = linking_cases.get(s["id"])
                if not context or not context["new"]:
                    continue
                out = json.dumps({"links": [{"new_id": a, "known_id": b, "relation": r, "confidence": 0.9,
                                             "reason": REASON} for a, b, r in context["links"]]})
            else:
                out = expected_output(task, s["truth"])
            msgs = kit.messages(task, s, "json_schema", context)
            tin = sum(approx_tokens(m["content"]) for m in msgs) + approx_tokens(json.dumps(kit.schema(task, language_of(s))))
            tout = int(approx_tokens(out) * OUTPUT_SLACK)
            if task == "filter":
                tin = int(tin * 1.2)  # candidates are more than the truth items
            prof[task]["in"] += tin
            prof[task]["out"] += tout
            prof[task]["calls"] += 1
            row[task] = (tin, tout)
        prof["per_source"].append(row)
    return prof


def run_cost(prof: dict, price_in: float, price_out: float, reasoning_mult: float = 1.0) -> float:
    tin = sum(prof[t]["in"] for t in TASKS)
    tout = sum(prof[t]["out"] for t in TASKS) * reasoning_mult
    return (tin * price_in + tout * price_out) / 1e6
