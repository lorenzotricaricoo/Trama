"""Answers to questions (#432): a run of the answer's prompt on a model, and its scoring.

The cases are written by the app's own code, so the model reads exactly what the app
would send: ``cargo test -p trama-core --test search_eval -- write_answer_cases --ignored``
with ``TRAMA_ANSWER_CASES`` naming the file (``evaluate.py answers`` runs it when no
``--cases`` file is given). A case holds the question, its two messages, what each label
stands for in the ids of the truth (``{"source": "S07", "item": "S07-d1"}``) and what the
question expects (``items``, ``sources``; both empty for an unanswerable question).

A reply is checked as the app checks it (``crates/core/src/answer/mod.rs``): a citation of
a label that was not given is invalid, and a sentence without a valid citation is left out.
Then, without a model judging:

- **answered**: the reply says it answers and keeps a cited sentence;
- **supported**: of the questions with an answer, the share answered with a citation of an
  expected item or of a passage or item of an expected source;
- **citation precision**: of the valid citations of the questions with an answer, the share
  that points to an expected source;
- **declined**: of the unanswerable questions, the share not answered (a confident answer
  to one is the worst error);
- **left out** and **invalid citations**: per answer, what the app drops;
- tokens and seconds per question.
"""

from __future__ import annotations

import hashlib
import json
import random
import time
from pathlib import Path

from .prompts import parse_json_content
from .provider import Budget, BudgetExceeded, ProviderError
from .runner import ModelState
from .text import approx_tokens

TASK = "answer"


# --------------------------------------------------------------------------- cases

def load_cases(path: Path) -> dict:
    with open(path, encoding="utf-8") as f:
        return json.load(f)


def validate(cases: dict) -> list[str]:
    """What is wrong with a cases file; empty when nothing."""
    problems = []
    for key in ("prompt_version", "schema", "cases", "max_tokens"):
        if key not in cases:
            problems.append(f"missing {key}")
    for case in cases.get("cases", []):
        cid = case.get("id", "?")
        if [m.get("role") for m in case.get("messages", [])] != ["system", "user"]:
            problems.append(f"{cid}: messages are not a system and a user message")
        for label, given in case.get("labels", {}).items():
            if label[:1] not in ("i", "p") or not label[1:].isdigit():
                problems.append(f"{cid}: label {label!r}")
            if not given.get("source"):
                problems.append(f"{cid}: label {label} points to no source")
    return problems


def answerable(case: dict) -> bool:
    return bool(case["expect"]["items"] or case["expect"]["sources"])


# --------------------------------------------------------------------------- checking

def check_reply(obj, case: dict) -> dict | None:
    """The reply as the app keeps it, or None when it is not the shape asked for."""
    if not isinstance(obj, dict) or not isinstance(obj.get("answered"), bool) \
            or not isinstance(obj.get("sentences"), list):
        return None
    labels = case["labels"]
    kept, left_out, invalid = [], 0, 0
    for row in obj["sentences"]:
        if not isinstance(row, dict) or not isinstance(row.get("text"), str) \
                or not isinstance(row.get("citations"), list):
            return None
        cited = []
        for label in row["citations"]:
            label = str(label).strip()
            if label in labels:
                if label not in cited:
                    cited.append(label)
            else:
                invalid += 1
        if not row["text"].strip():
            continue
        if not obj["answered"] or not cited:
            left_out += 1
            continue
        kept.append({"text": row["text"], "citations": cited})
    return {"answered": obj["answered"] and bool(kept), "sentences": kept,
            "left_out": left_out, "invalid_citations": invalid}


def score_call(call: dict, case: dict) -> dict:
    """The measures of one reply; a failed call is an answer with nothing."""
    parsed = call.get("parsed") if call.get("ok") else None
    if parsed is None:
        parsed = {"answered": False, "sentences": [], "left_out": 0, "invalid_citations": 0}
    labels = case["labels"]
    want_items = set(case["expect"]["items"])
    want_sources = set(case["expect"]["sources"])
    cited = [labels[label] for s in parsed["sentences"] for label in s["citations"]]
    hits = [c for c in cited if c.get("item") in want_items or c.get("source") in want_sources]
    return {
        "answerable": answerable(case),
        "answered": parsed["answered"],
        "supported": parsed["answered"] and bool(hits),
        "citations": len(cited),
        "precise": sum(1 for c in cited if c.get("source") in want_sources),
        "left_out": parsed["left_out"],
        "invalid_citations": parsed["invalid_citations"],
        "error": None if call.get("ok") else call.get("error", "failed"),
    }


def _rate(n, d):
    return None if d == 0 else n / d


def score_run(calls: list[dict], cases: dict) -> dict:
    """The measures by model, over every call."""
    by_id = {c["id"]: c for c in cases["cases"]}
    out = {}
    for model in sorted({c["model"] for c in calls}):
        scored = [(c, score_call(c, by_id[c["case_id"]])) for c in calls if c["model"] == model]
        with_answer = [s for _, s in scored if s["answerable"]]
        without = [s for _, s in scored if not s["answerable"]]
        answered = [s for _, s in scored if s["answered"]]
        ok = [c for c, _ in scored if c.get("ok")]
        out[model] = {
            "calls": len(scored),
            "errors": sum(1 for _, s in scored if s["error"]),
            "supported": _rate(sum(s["supported"] for s in with_answer), len(with_answer)),
            "citation_precision": _rate(sum(s["precise"] for s in with_answer),
                                        sum(s["citations"] for s in with_answer)),
            "declined": _rate(sum(not s["answered"] for s in without), len(without)),
            "left_out_per_answer": _rate(sum(s["left_out"] for s in answered), len(answered)),
            "invalid_citations": sum(s["invalid_citations"] for _, s in scored),
            "tokens_in": _rate(sum(c.get("tokens_in", 0) for c in ok), len(ok)),
            "tokens_out": _rate(sum(c.get("tokens_out", 0) for c in ok), len(ok)),
            "seconds": _rate(sum(c.get("latency_s", 0.0) for c in ok), len(ok)),
            "cost_usd": sum(c.get("cost_usd", 0.0) for c, _ in scored),
        }
    return out


def markdown_summary(scores: dict, prompt_version: str, note: str = "") -> str:
    def pct(x):
        return "-" if x is None else f"{x * 100:.0f}%"

    def num(x, digits=0):
        return "-" if x is None else f"{x:.{digits}f}"

    lines = [f"# Answers ({prompt_version})", ""]
    if note:
        lines += [note, ""]
    lines += ["| model | calls | errors | supported | citation precision | declined | "
              "left out per answer | invalid citations | tokens in | tokens out | seconds | cost USD |",
              "|---|---|---|---|---|---|---|---|---|---|---|---|"]
    for model, s in scores.items():
        lines.append(
            f"| {model} | {s['calls']} | {s['errors']} | {pct(s['supported'])} | "
            f"{pct(s['citation_precision'])} | {pct(s['declined'])} | {num(s['left_out_per_answer'], 2)} | "
            f"{s['invalid_citations']} | {num(s['tokens_in'])} | {num(s['tokens_out'])} | "
            f"{num(s['seconds'], 1)} | {s['cost_usd']:.4f} |")
    return "\n".join(lines) + "\n"


# --------------------------------------------------------------------------- runs

def _append(out_dir: Path, rec: dict) -> None:
    with open(out_dir / "calls.jsonl", "a", encoding="utf-8") as f:
        f.write(json.dumps(rec, ensure_ascii=False) + "\n")


def load_calls(out_dir: Path) -> list[dict]:
    path = out_dir / "calls.jsonl"
    if not path.exists():
        return []
    with open(path, encoding="utf-8") as f:
        return [c for line in f if line.strip() and (c := json.loads(line)).get("task") == TASK]


def _rng(*parts) -> random.Random:
    return random.Random(int(hashlib.sha256("|".join(map(str, parts)).encode()).hexdigest()[:16], 16))


def mock_reply(case: dict, model: str, repeat: int) -> dict:
    """A reply made from the truth, to test the scoring, not a model. ``mock-good`` cites the
    expected labels and declines the unanswerable questions; ``mock-noisy`` also cites a
    label not given and answers some unanswerable ones; ``mock-bad`` cites what it was not
    given."""
    rng = _rng(model, case["id"], repeat)
    labels = case["labels"]
    want_items = set(case["expect"]["items"])
    want_sources = set(case["expect"]["sources"])
    right = sorted(label for label, given in labels.items()
                   if given.get("item") in want_items or given.get("source") in want_sources)
    if model == "mock-bad":
        return {"answered": True, "sentences": [{"text": "It was decided.", "citations": ["S1"]}]}
    if not right:
        if model == "mock-noisy" and labels and rng.random() < 0.5:
            return {"answered": True, "sentences": [
                {"text": "Something close was said.", "citations": [sorted(labels)[0]]}]}
        return {"answered": False, "sentences": []}
    citations = right[:2]
    if model == "mock-noisy":
        citations = citations + ["p999"]
    return {"answered": True, "sentences": [{"text": "This is what the sources say.", "citations": citations}]}


def run_mock(cases: dict, models: list[str], repeats: int, out_dir: Path) -> int:
    out_dir.mkdir(parents=True, exist_ok=True)
    n = 0
    for model in models:
        for rep in range(repeats):
            for case in cases["cases"]:
                obj = mock_reply(case, model, rep)
                _append(out_dir, {"model": model, "case_id": case["id"], "repeat": rep, "task": TASK,
                                  "prompt_version": cases["prompt_version"], "mock": True,
                                  "ok": True, "parsed": check_reply(obj, case), "raw": json.dumps(obj)})
                n += 1
    return n


def run_real(client, cases: dict, pricing, models: list[str], repeats: int, out_dir: Path,
             max_cost_usd: float, temperature: float | None = None, reasoning_effort: str | None = None,
             log=print) -> dict:
    """Asks each model each question, one at a time, within the budget, as the app asks:
    the schema strict, no temperature unless one is given. Only ids and counts are logged."""
    out_dir.mkdir(parents=True, exist_ok=True)
    budget = Budget(max_cost_usd)
    max_tokens = cases["max_tokens"]
    schema = cases["schema"]
    ok = errors = 0
    for model in models:
        state = ModelState("json_schema", "max_tokens", temperature, reasoning_effort)
        for rep in range(repeats):
            for case in cases["cases"]:
                msgs = case["messages"]
                rec = {"model": model, "case_id": case["id"], "repeat": rep, "task": TASK,
                       "prompt_version": cases["prompt_version"], "ok": False, "adaptations": []}
                for _ in range(6):
                    payload = {"model": model, "messages": msgs, state.token_param: max_tokens}
                    if state.fmt == "json_schema":
                        payload["response_format"] = {"type": "json_schema", "json_schema": {
                            "name": TASK, "strict": True, "schema": schema}}
                    elif state.fmt == "json_object":
                        payload["response_format"] = {"type": "json_object"}
                    if state.temperature is not None:
                        payload["temperature"] = state.temperature
                    if state.reasoning_effort is not None:
                        payload["reasoning_effort"] = state.reasoning_effort
                    est_in = sum(approx_tokens(m["content"]) for m in msgs) + approx_tokens(json.dumps(schema))
                    worst = pricing.cost(model, int(est_in * 1.2) + 50, max_tokens)
                    try:
                        budget.reserve(worst)
                    except BudgetExceeded as e:
                        log(f"STOP: {e}")
                        return {"ok": ok, "errors": errors, "spent_usd": budget.spent, "stopped": True}
                    try:
                        resp, latency = client.chat(payload)
                    except ProviderError as e:
                        budget.settle(worst, 0.0)
                        change = state.adapt(e.body) if e.status == 400 else None
                        if change:
                            rec["adaptations"].append(change)
                            continue
                        rec["error"] = str(e)
                        break
                    usage = resp.get("usage") or {}
                    try:
                        content = resp["choices"][0]["message"].get("content")
                    except (KeyError, IndexError, TypeError, AttributeError):
                        content = None
                    tin = usage.get("prompt_tokens") or est_in
                    tout = usage.get("completion_tokens") or approx_tokens(content or "")
                    cost = pricing.cost(model, tin, tout)
                    budget.settle(worst, cost)
                    obj, err = parse_json_content(content if isinstance(content, str) else None)
                    parsed = check_reply(obj, case) if err is None else None
                    rec.update(tokens_in=tin, tokens_out=tout, cost_usd=round(cost, 8),
                               latency_s=round(latency, 3), format=state.fmt, raw=content,
                               ts=time.strftime("%Y-%m-%dT%H:%M:%S"))
                    if parsed is None:
                        rec["error"] = err or "reply does not match the schema"
                    else:
                        rec.update(ok=True, parsed=parsed)
                    break
                ok += rec["ok"]
                errors += not rec["ok"]
                log(f"{model} {case['id']} {'ok' if rec['ok'] else 'error'}")
                _append(out_dir, rec)
    return {"ok": ok, "errors": errors, "spent_usd": budget.spent, "stopped": False}
