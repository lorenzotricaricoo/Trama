"""Runs the curator steps for every (model, source, repeat) and records each call to
``calls.jsonl`` in the output directory. Resumable: calls already recorded as
successful are skipped when the same output directory is reused.

Order: assignment, extraction and linking first (independent of each other), then the
filter over each successful extraction that has candidate actions or requirements.
Linking runs from the ground truth (see dataset.linking_case), only for sources that
have a linking case."""

from __future__ import annotations

import json
import re
import sys
import threading
import time
from concurrent.futures import ThreadPoolExecutor, as_completed
from pathlib import Path

from .dataset import FILTER_TYPES
from .prompts import (FORMATS, RECORDED_TASKS, TASKS, PromptKit, coerce, degenerate, language_of,
                      parse_json_content)
from .provider import Budget, BudgetExceeded, Pricing, ProviderError
from .text import approx_tokens

MAX_ADAPT = 5
# The output limit the app asks for in each step (#376), so that a reply is cut here when
# the app's would be. From crates/core/src/curator: ASSIGNMENT_OUTPUT_TOKENS,
# EXTRACTION_OUTPUT_TOKENS and FILTER_OUTPUT_TOKENS (mod.rs), LINKING_OUTPUT_TOKENS
# (linking.rs). A test (test_results.AppDefaultsTest) keeps this equal to the Rust numbers.
# Pages ask for PAGE_OUTPUT_TOKENS (pages.DEFAULT_MAX_TOKENS). The app sends no
# temperature, so neither does this runner unless `--temperature` says so.
DEFAULT_MAX_TOKENS = {"assignment": 1024, "extraction": 8192, "filter": 4096, "linking": 2048}


class ModelState:
    """What a model/endpoint accepts, learned from 400 errors and reused."""

    def __init__(self, fmt: str, token_param: str, temperature, reasoning_effort):
        self.fmt = fmt
        self.token_param = token_param
        self.temperature = temperature
        self.reasoning_effort = reasoning_effort
        self.lock = threading.Lock()

    def adapt(self, body: str) -> str | None:
        """Change one setting based on a 400 body; return what changed or None."""
        b = body.lower()
        with self.lock:
            if ("response_format" in b or "json_schema" in b or "structured" in b or "schema" in b) \
                    and self.fmt != "none":
                self.fmt = FORMATS[FORMATS.index(self.fmt) + 1]
                return f"format->{self.fmt}"
            if "max_tokens" in b and self.token_param == "max_tokens":
                self.token_param = "max_completion_tokens"
                return "token_param->max_completion_tokens"
            if "max_completion_tokens" in b and self.token_param == "max_completion_tokens":
                self.token_param = "max_tokens"
                return "token_param->max_tokens"
            if "temperature" in b and self.temperature is not None:
                self.temperature = None
                return "temperature->omitted"
            if "reasoning" in b and self.reasoning_effort is not None:
                self.reasoning_effort = None
                return "reasoning_effort->omitted"
        return None


def _key(rec: dict) -> tuple:
    return (rec["model"], rec["source_id"], rec["repeat"], rec["task"])


def load_calls(out_dir: Path) -> list[dict]:
    p = out_dir / "calls.jsonl"
    if not p.exists():
        return []
    with open(p, encoding="utf-8") as f:
        return [json.loads(line) for line in f if line.strip()]


def check_calls(calls: list[dict], source_ids: set[str], project_ids: set[str]) -> tuple[list[dict], list[str]]:
    """Check recorded calls, from this runner or from another implementation of the
    curator (see docs/development/curator-eval.md), and bring every ``parsed`` reply to
    the shape the scoring expects. Returns (calls, problems)."""
    out, problems = [], []
    for n, c in enumerate(calls, 1):
        where = f"line {n}"
        if not isinstance(c, dict):
            problems.append(f"{where}: not a JSON object")
            continue
        missing = [k for k in ("model", "source_id", "repeat", "task", "ok") if k not in c]
        if missing:
            problems.append(f"{where}: missing {', '.join(missing)}")
            continue
        if c["task"] not in RECORDED_TASKS:
            problems.append(f"{where}: unknown task {c['task']!r}")
            continue
        if not isinstance(c["model"], str) or not c["model"] or not isinstance(c["source_id"], str):
            problems.append(f"{where}: 'model' and 'source_id' must be strings")
            continue
        if c["source_id"] not in source_ids:
            problems.append(f"{where}: unknown source {c['source_id']!r}")
            continue
        if not isinstance(c["repeat"], int) or isinstance(c["repeat"], bool) or not isinstance(c["ok"], bool):
            problems.append(f"{where}: 'repeat' must be an integer and 'ok' a boolean")
            continue
        bad = [k for k in ("cost_usd", "latency_s", "tokens_in", "tokens_out", "reasoning_tokens")
               if c.get(k) is not None and (isinstance(c[k], bool) or not isinstance(c[k], (int, float)))]
        if c.get("format") is not None and not isinstance(c["format"], str):
            bad.append("format")
        if bad:
            problems.append(f"{where}: wrong type for {', '.join(bad)}")
            continue
        if c["task"] == "copies" and not _copies_line_ok(c):
            problems.append(f"{where}: a copies line needs 'labels' ({{label: [type, index]}}), "
                            "'applied' ([{copy, into, confidence}]), 'refused' ([{copy, into, guard}]) "
                            "when it has them, and 'skipped' as a string when it has one")
            continue
        if c["task"] == "linking" and not _linking_line_ok(c):
            problems.append(f"{where}: a linking line over recorded items has 'input': \"recorded\" and, when "
                            "ok, links whose 'new_id' is '<type>:<index>' in the extraction line "
                            "(decisions or actions)")
            continue
        c = dict(c)
        if c["ok"]:
            if not isinstance(c.get("parsed"), dict):
                problems.append(f"{where}: 'ok' is true but 'parsed' is not an object")
                continue
            c["parsed"], warnings = coerce(c["task"], c["parsed"], project_ids)
            c.setdefault("warnings", warnings)
            c.setdefault("degenerate", degenerate(c["task"], c["parsed"]))
        out.append(c)
    return out, problems


def _ref_ok(x) -> bool:
    return (isinstance(x, list) and len(x) == 2 and isinstance(x[0], str)
            and isinstance(x[1], int) and not isinstance(x[1], bool) and x[1] >= 0)


def _copies_line_ok(c: dict) -> bool:
    """The copies step's line of the Rust curator (``curator::eval::copies_line``): the item
    of each label, the copies folded away and those a check refused (with the check's
    name), named ``[type, index]`` in the extraction line as the filter names them. A line
    of a source the step made no call on has no labels and says why (``skipped``)."""
    labels, applied, refused = c.get("labels"), c.get("applied"), c.get("refused", [])
    if not isinstance(labels, dict) or not all(_ref_ok(v) for v in labels.values()):
        return False
    if c.get("skipped") is not None and not isinstance(c["skipped"], str):
        return False
    pairs_ok = lambda xs: isinstance(xs, list) and all(  # noqa: E731
        isinstance(a, dict) and _ref_ok(a.get("copy")) and _ref_ok(a.get("into")) for a in xs)
    return (pairs_ok(applied) and pairs_ok(refused)
            and all(isinstance(r.get("guard"), str) for r in refused))


def _linking_line_ok(c: dict) -> bool:
    """The linking step's line of the Rust curator (``curator::eval::linking_line``), which
    works on the items it recorded: ``input`` is ``recorded`` and each link names its new
    item as ``<type>:<index>`` in the extraction line's list of that type, the way the copies
    line does. A line of the runner here (the truth's new items) has no ``input``."""
    if "input" not in c:
        return True
    if c["input"] != "recorded":
        return False
    links = c["parsed"].get("links") if c["ok"] and isinstance(c.get("parsed"), dict) else []
    return isinstance(links, list) and all(
        isinstance(v, dict) and isinstance(v.get("new_id"), str)
        and re.fullmatch(r"(decisions|actions):\d+", v["new_id"]) for v in links)


def filter_candidates(extraction_call: dict) -> dict | None:
    """The actions and requirements of a successful extraction, or None when there is
    nothing for the filter to check."""
    if not extraction_call or not extraction_call.get("ok"):
        return None
    cands = {t: extraction_call["parsed"].get(t, []) for t in FILTER_TYPES}
    return cands if any(cands.values()) else None


def run(client, sources: list[dict], projects: list[dict], kit: PromptKit, pricing: Pricing,
        models: list[str], repeats: int, out_dir: Path, *, tasks=TASKS, linking_cases: dict | None = None,
        max_cost_usd: float | None = None, fmt: str = "json_schema", max_tokens: dict | None = None,
        temperature: float | None = None, reasoning_effort: str | None = None,
        concurrency: int = 4, is_mock: bool = False, log=print) -> dict:
    """``linking_cases``: {source_id: dataset.linking_case(...)}; built from the whole
    test set by the caller, because a case depends on the earlier sources."""
    out_dir.mkdir(parents=True, exist_ok=True)
    max_tokens = {**DEFAULT_MAX_TOKENS, **(max_tokens or {})}
    linking_cases = linking_cases or {}
    previous = load_calls(out_dir)
    done = {_key(r) for r in previous if r.get("ok")}
    extractions = {(r["model"], r["source_id"], r["repeat"]): r for r in previous
                   if r["task"] == "extraction" and r.get("ok")}
    spent_before = sum(r.get("cost_usd") or 0.0 for r in previous)
    budget = Budget(max_cost_usd, spent=spent_before)
    project_ids = {p["id"] for p in projects}
    states = {m: ModelState(fmt, "max_tokens", temperature, reasoning_effort) for m in models}
    write_lock = threading.Lock()
    stop = threading.Event()
    calls_path = out_dir / "calls.jsonl"

    def wanted(task, src):
        if task == "linking":
            case = linking_cases.get(src["id"])
            return bool(case and case["new"])
        return True

    first = [t for t in tasks if t != "filter"]
    jobs = [(m, s, r, t, linking_cases.get(s["id"]) if t == "linking" else None)
            for r in range(repeats) for s in sources for m in models for t in first
            if (m, s["id"], r, t) not in done and wanted(t, s)]
    log(f"{len(jobs)} calls to make before the filter ({len(done)} already done); "
        f"budget spent so far {spent_before:.4f} USD")

    def one(job):
        model, src, rep, task, context = job
        if stop.is_set():
            return None
        st = states[model]
        rec = {"model": model, "source_id": src["id"], "repeat": rep, "task": task, "ok": False,
               "mock": is_mock, "ts": time.strftime("%Y-%m-%dT%H:%M:%S"), "adaptations": [],
               "attempts": 0}
        mt = max_tokens[task]
        resp = None
        latency = 0.0
        while rec["attempts"] < MAX_ADAPT + 2:
            rec["attempts"] += 1
            cur_fmt = st.fmt
            messages = kit.messages(task, src, cur_fmt, context)
            payload = {"model": model, "messages": messages, st.token_param: mt}
            rf = kit.response_format(task, cur_fmt, language_of(src))
            if rf:
                payload["response_format"] = rf
            if st.temperature is not None:
                payload["temperature"] = st.temperature
            if st.reasoning_effort:
                payload["reasoning_effort"] = st.reasoning_effort
            est_in = sum(approx_tokens(m["content"]) for m in messages)
            if rf and rf["type"] == "json_schema":
                est_in += approx_tokens(json.dumps(rf["json_schema"]["schema"]))
            worst = pricing.cost(model, int(est_in * 1.2) + 50, mt)
            try:
                budget.reserve(worst)
            except BudgetExceeded as e:
                stop.set()
                log(f"STOP: {e}")
                if "cost_accum" not in rec:
                    return None
                rec["error"] = "budget cap reached during a retry"  # keep the cost already spent
                break
            try:
                resp, latency = client.chat(payload, meta={"source_id": src["id"], "task": task, "repeat": rep,
                                                           "context": context})
            except ProviderError as e:
                budget.settle(worst, 0.0)
                change = st.adapt(e.body) if e.status == 400 else None
                if change:
                    rec["adaptations"].append(change)
                    continue
                rec.update(error=str(e), error_body=e.body[:500], format=cur_fmt)
                break
            usage = resp.get("usage") if isinstance(resp, dict) and isinstance(resp.get("usage"), dict) else {}
            tin = usage.get("prompt_tokens")
            tout = usage.get("completion_tokens")
            rec["usage_estimated"] = tin is None or tout is None
            content = None
            finish = None
            try:
                ch = resp["choices"][0]
                content = ch["message"].get("content")
                finish = ch.get("finish_reason")
            except (KeyError, IndexError, TypeError, AttributeError):
                pass
            if not isinstance(content, str):
                content = None  # e.g. a list of content parts: treated as an empty reply
            if tin is None:
                tin = est_in
            if tout is None:
                tout = approx_tokens(content or "")
            cost = pricing.cost(model, tin, tout)
            budget.settle(worst, cost)
            details = usage.get("completion_tokens_details") or {}
            rec.update(format=cur_fmt, tokens_in=tin, tokens_out=tout,
                       reasoning_tokens=details.get("reasoning_tokens"),
                       cost_usd=round(cost, 8), latency_s=round(latency, 3), finish_reason=finish,
                       max_tokens=mt, raw=content, est_tokens_in=est_in)
            rec["cost_accum"] = rec.get("cost_accum", 0.0) + cost
            rec["latency_accum"] = rec.get("latency_accum", 0.0) + latency
            if finish == "length" and mt < 16000:
                rec["adaptations"].append(f"truncated at {mt}, retry with {mt * 2}")
                mt *= 2
                continue
            if finish == "length":
                rec["error"] = "truncated (finish_reason=length)"
                break
            obj, err = parse_json_content(content)
            if err:
                rec["error"] = f"parse: {err}"
                break
            parsed, warnings = coerce(task, obj, project_ids)
            rec.update(ok=True, parsed=parsed, warnings=warnings, degenerate=degenerate(task, parsed))
            break
        # total cost/latency of the job include truncated attempts
        if "cost_accum" in rec:
            rec["cost_usd"] = round(rec.pop("cost_accum"), 8)
            rec["latency_s"] = round(rec.pop("latency_accum"), 3)
        with write_lock:
            with open(calls_path, "a", encoding="utf-8") as f:
                f.write(json.dumps(rec, ensure_ascii=False) + "\n")
        return rec

    n_ok = n_err = 0

    def run_jobs(batch):
        nonlocal n_ok, n_err
        with ThreadPoolExecutor(max_workers=max(1, concurrency)) as ex:
            futures = [ex.submit(one, j) for j in batch]
            for i, fut in enumerate(as_completed(futures), 1):
                rec = fut.result()
                if rec is None:
                    continue
                if rec["ok"]:
                    n_ok += 1
                    if rec["task"] == "extraction":
                        extractions[(rec["model"], rec["source_id"], rec["repeat"])] = rec
                else:
                    n_err += 1
                    log(f"  error {rec['model']} {rec['source_id']} r{rec['repeat']} {rec['task']}: "
                        f"{rec.get('error')}")
                if i % 20 == 0 or i == len(futures):
                    log(f"  {i}/{len(futures)} calls, spent {budget.spent:.4f} USD")
                    sys.stdout.flush()

    run_jobs(jobs)
    if "filter" in tasks and not stop.is_set():
        fjobs = []
        for r in range(repeats):
            for s in sources:
                for m in models:
                    cands = filter_candidates(extractions.get((m, s["id"], r)))
                    if cands and (m, s["id"], r, "filter") not in done:
                        fjobs.append((m, s, r, "filter", cands))
        log(f"{len(fjobs)} filter calls to make")
        run_jobs(fjobs)
    return {"ok": n_ok, "errors": n_err, "spent_usd": budget.spent, "stopped": stop.is_set(),
            "formats": {m: s.fmt for m, s in states.items()},
            "token_param": {m: s.token_param for m, s in states.items()}}
