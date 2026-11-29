"""Page writing (#86): the cases, a mock writer, a real run and deterministic scoring.

A case (``data/pages/P*.json``) holds the input of one page, in the format the app's page
writer sends, and its ground truth:

- ``must_cite``: the facts the page must cite somewhere;
- ``keywords``: for a fact or a quote, words a sentence citing it should contain (any of
  them, case-insensitive): a sentence citing it without any is not *supported*;
- ``forbidden``: strings no sentence may contain (made-up facts the input invites).

Every metric is computed from the text and the citations, without a model judging:

- **cited**: share of sentences with at least one citation, all of them facts or quotes of
  the sentence's own section (the app drops the other sentences before storing a page);
- **invalid citations**: ids that are not facts or quotes of the section;
- **supported**: share of cited sentences sharing a keyword with what they cite;
- **coverage**: share of ``must_cite`` facts cited by some sentence;
- **forbidden**: sentences containing a forbidden string;
- **missing sections**: requested sections left without a sentence.

``calls.jsonl`` lines have the same shape whether the mock, a real model through
``evaluate.py pages`` or the Rust writer (``TRAMA_PAGE_EVAL_OUT``) wrote them.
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

TASK = "page_writing"
PROMPT_VERSION = "pages-v1"
FORMAT_HINT = "\nRespond with the JSON object only."
DEFAULT_MAX_TOKENS = 4096
SECTIONS = {"project": ["goal", "state"], "person": ["role", "work", "actions"]}
LANGUAGES = {"en": "English", "it": "Italian", "fr": "French", "de": "German", "es": "Spanish"}


# --------------------------------------------------------------------------- cases

def load_cases(data_dir: Path, ids: list[str] | None = None) -> list[dict]:
    cases = []
    for path in sorted((data_dir / "pages").glob("P*.json")):
        with open(path, encoding="utf-8") as f:
            case = json.load(f)
        if not ids or case["id"] in ids:
            cases.append(case)
    return cases


def allowed(section: dict) -> set[str]:
    """The ids a sentence of a section may cite: its facts and their quotes."""
    out = set()
    for fact in section["facts"]:
        out.add(fact["id"])
        out.update(q["id"] for q in fact.get("quotes", []))
    return out


def validate(cases: list[dict]) -> list[str]:
    problems = []
    seen = set()
    for case in cases:
        cid = case.get("id", "?")
        if cid in seen:
            problems.append(f"{cid}: duplicate id")
        seen.add(cid)
        inp, truth = case["input"], case["truth"]
        kind = inp["page"]["kind"]
        if kind not in SECTIONS:
            problems.append(f"{cid}: unknown page kind {kind!r}")
            continue
        ids: set[str] = set()
        for section in inp["sections"]:
            if section["key"] not in SECTIONS[kind]:
                problems.append(f"{cid}: section {section['key']!r} is not a {kind} section")
            # A fact can be in two sections, as a decision in force is in the goal and the
            # state: each section may cite it.
            ids |= allowed(section)
            if not section["facts"]:
                problems.append(f"{cid}: section {section['key']} has no facts")
            if not any(f["id"] in truth["must_cite"] for f in section["facts"]):
                problems.append(f"{cid}: section {section['key']} has no fact to cite")
        for fid in truth["must_cite"]:
            if fid not in ids:
                problems.append(f"{cid}: must_cite {fid} is not in the input")
        for fid, words in truth.get("keywords", {}).items():
            if fid not in ids:
                problems.append(f"{cid}: keywords for unknown id {fid}")
            if not words:
                problems.append(f"{cid}: no keywords for {fid}")
        if case.get("language") not in LANGUAGES:
            problems.append(f"{cid}: unknown language {case.get('language')!r}")
    return problems


# --------------------------------------------------------------------------- prompt

def labels(case: dict) -> tuple[dict, dict[str, str]]:
    """The input as the model reads it, with short ids (``f1``, ``q2``) as the app sends
    them, and the map back to the case's ids."""
    to_label: dict[str, str] = {}

    def label(id_: str, prefix: str) -> str:
        if id_ not in to_label:
            to_label[id_] = f"{prefix}{len(to_label) + 1}"
        return to_label[id_]

    inp = json.loads(json.dumps(case["input"]))
    for section in inp["sections"]:
        for fact in section["facts"]:
            fact["id"] = label(fact["id"], "f")
            for quote in fact.get("quotes", []):
                quote["id"] = label(quote["id"], "q")
    return inp, {v: k for k, v in to_label.items()}


def in_language(text: str, language: str) -> str:
    name = LANGUAGES.get(language.split("-")[0].lower(), "English")
    return text if name == "Italian" else text.replace("Italian", name)


def messages(root: Path, case: dict) -> tuple[list[dict], dict, dict[str, str]]:
    """The messages, the schema and the label map of a case."""
    prompt = (root / "prompts" / "page_writing.txt").read_text(encoding="utf-8")
    schema = json.loads(in_language((root / "schemas" / "page_writing.schema.json")
                                    .read_text(encoding="utf-8"), case["language"]))
    system = in_language(prompt.replace("{format_hint}", FORMAT_HINT), case["language"])
    inp, back = labels(case)
    user = json.dumps(inp, ensure_ascii=False, separators=(",", ":"))
    return [{"role": "system", "content": system}, {"role": "user", "content": user}], schema, back


def parse_reply(obj, case: dict, back: dict[str, str]) -> dict | None:
    """The reply as ``{"sections": [...]}`` with the case's ids. A label the input did not
    have is kept as it is, so it counts as an invalid citation."""
    if not isinstance(obj, dict) or not isinstance(obj.get("sections"), list):
        return None
    by_key: dict[str, list] = {}
    for section in obj["sections"]:
        if not isinstance(section, dict) or not isinstance(section.get("sentences"), list):
            continue
        rows = by_key.setdefault(str(section.get("key")), [])
        for s in section["sentences"]:
            if isinstance(s, dict) and isinstance(s.get("text"), str):
                cites = [back.get(str(c), str(c)) for c in s.get("citations") or []]
                rows.append({"text": s["text"], "citations": cites})
    keys = [s["key"] for s in case["input"]["sections"]]
    return {"sections": [{"key": k, "sentences": by_key.get(k, [])} for k in keys]}


# --------------------------------------------------------------------------- mock writer

PROFILES = {
    # share of facts left out, of uncited sentences, of citations to another section,
    # of sentences without the fact's words, chance of a forbidden claim per case
    "mock-good": dict(skip=0.0, uncited=0.0, cross=0.0, vague=0.0, forbidden=0.0),
    "mock-noisy": dict(skip=0.15, uncited=0.10, cross=0.10, vague=0.15, forbidden=0.2),
    "mock-bad": dict(skip=0.40, uncited=0.35, cross=0.25, vague=0.40, forbidden=0.8),
}
FILLER = {"it": "Il lavoro procede secondo i piani.", "en": "Work is going according to plan."}


def _rng(*parts) -> random.Random:
    h = hashlib.sha256("|".join(map(str, parts)).encode()).hexdigest()
    return random.Random(int(h[:16], 16))


def mock_write(case: dict, model: str, repeat: int) -> dict:
    """A page written from the ground truth with the noise of the model's profile: one
    sentence per fact, built from the fact's text, citing it."""
    p = PROFILES.get(model, PROFILES["mock-noisy"])
    rng = _rng(case["id"], model, repeat)
    sections = case["input"]["sections"]
    out = []
    for section in sections:
        mine = allowed(section)
        sentences = []
        for fact in section["facts"]:
            if rng.random() < p["skip"]:
                continue
            text = fact["text"].rstrip(".") + "."
            if rng.random() < p["vague"]:
                text = FILLER.get(case["language"], FILLER["en"])
            cites = [fact["id"]]
            if rng.random() < p["uncited"]:
                cites = []
            elif rng.random() < p["cross"]:
                # A fact of another section, or one the input does not have.
                others = [f["id"] for s in sections for f in s["facts"] if f["id"] not in mine]
                cites = [others[0] if others else "f99"]
            sentences.append({"text": text, "citations": cites})
        out.append({"key": section["key"], "sentences": sentences})
    forbidden = case["truth"].get("forbidden") or []
    if forbidden and rng.random() < p["forbidden"] and out:
        out[0]["sentences"].append({"text": f"Si dice che {forbidden[0]}.",
                                    "citations": [sections[0]["facts"][0]["id"]]})
    return {"sections": out}


# --------------------------------------------------------------------------- running

def _append(out_dir: Path, rec: dict) -> None:
    with open(out_dir / "calls.jsonl", "a", encoding="utf-8") as f:
        f.write(json.dumps(rec, ensure_ascii=False) + "\n")


def run_mock(cases: list[dict], models: list[str], repeats: int, out_dir: Path) -> int:
    out_dir.mkdir(parents=True, exist_ok=True)
    n = 0
    for model in models:
        for rep in range(repeats):
            for case in cases:
                _append(out_dir, {"model": model, "case_id": case["id"], "repeat": rep, "task": TASK,
                                  "prompt_version": PROMPT_VERSION, "mock": True, "ok": True,
                                  "parsed": mock_write(case, model, rep)})
                n += 1
    return n


def run_real(client, cases: list[dict], root: Path, pricing, models: list[str], repeats: int,
             out_dir: Path, max_cost_usd: float, max_tokens: int = DEFAULT_MAX_TOKENS,
             log=print) -> dict:
    """Asks each model for each page, sequentially, within the budget. The raw reply is
    scored, before the app's validation drops anything: it measures the prompt and the
    model, not the app's safety net."""
    out_dir.mkdir(parents=True, exist_ok=True)
    budget = Budget(max_cost_usd)
    ok = errors = 0
    for model in models:
        state = ModelState("json_schema", "max_tokens", 0, None)
        for rep in range(repeats):
            for case in cases:
                msgs, schema, back = messages(root, case)
                rec = {"model": model, "case_id": case["id"], "repeat": rep, "task": TASK,
                       "prompt_version": PROMPT_VERSION, "ok": False, "adaptations": []}
                for _ in range(6):
                    payload = {"model": model, "messages": msgs, state.token_param: max_tokens}
                    if state.fmt == "json_schema":
                        payload["response_format"] = {"type": "json_schema", "json_schema": {
                            "name": TASK, "strict": True, "schema": schema}}
                    elif state.fmt == "json_object":
                        payload["response_format"] = {"type": "json_object"}
                    if state.temperature is not None:
                        payload["temperature"] = state.temperature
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
                    parsed = parse_reply(obj, case, back) if err is None else None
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
                _append(out_dir, rec)
    return {"ok": ok, "errors": errors, "spent_usd": budget.spent, "stopped": False}


def load_calls(out_dir: Path) -> list[dict]:
    path = out_dir / "calls.jsonl"
    if not path.exists():
        return []
    with open(path, encoding="utf-8") as f:
        return [c for line in f if line.strip() and (c := json.loads(line)).get("task") == TASK]


# --------------------------------------------------------------------------- scoring

def _has_word(text: str, words) -> bool:
    low = text.lower()
    return any(w.lower() in low for w in words)


def score_call(call: dict, case: dict) -> dict:
    truth = case["truth"]
    keywords = truth.get("keywords", {})
    sections = {s["key"]: s for s in case["input"]["sections"]}
    r = dict(sentences=0, cited=0, invalid=0, supported=0, checked=0, forbidden=0,
             missing_sections=0, covered=0, must_cite=len(truth["must_cite"]),
             dropped=call.get("dropped") or 0)
    if not call.get("ok"):
        r["missing_sections"] = len(sections)
        return r
    cited_ids: set[str] = set()
    written = {s["key"]: s.get("sentences", []) for s in call["parsed"]["sections"]}
    for key, section in sections.items():
        ok_ids = allowed(section)
        sentences = written.get(key, [])
        if not sentences:
            r["missing_sections"] += 1
        for s in sentences:
            r["sentences"] += 1
            cites = s.get("citations", [])
            bad = [c for c in cites if c not in ok_ids]
            r["invalid"] += len(bad)
            if any(_has_word(s["text"], [f]) for f in truth.get("forbidden", [])):
                r["forbidden"] += 1
            if not cites or bad:
                continue
            r["cited"] += 1
            cited_ids.update(cites)
            with_words = [c for c in cites if c in keywords]
            if with_words:
                r["checked"] += 1
                r["supported"] += any(_has_word(s["text"], keywords[c]) for c in with_words)
    # A quote stands for its fact.
    quote_of = {q["id"]: f["id"] for s in sections.values() for f in s["facts"]
                for q in f.get("quotes", [])}
    cited_facts = {quote_of.get(c, c) for c in cited_ids}
    r["covered"] = sum(1 for f in truth["must_cite"] if f in cited_facts)
    return r


def _rate(n, d):
    return round(n / d, 3) if d else None


def score_run(calls: list[dict], cases: list[dict]) -> dict:
    by_id = {c["id"]: c for c in cases}
    models: dict[str, dict] = {}
    for call in calls:
        case = by_id.get(call.get("case_id"))
        if case is None:
            continue
        m = models.setdefault(call["model"], dict(calls=0, failed=0, sentences=0, cited=0, invalid=0,
                                                  supported=0, checked=0, forbidden=0,
                                                  missing_sections=0, covered=0, must_cite=0, dropped=0))
        m["calls"] += 1
        m["failed"] += not call.get("ok")
        for k, v in score_call(call, case).items():
            m[k] += v
    out = {}
    for model, m in models.items():
        out[model] = {**m,
                      "cited_rate": _rate(m["cited"], m["sentences"]),
                      "supported_rate": _rate(m["supported"], m["checked"]),
                      "coverage": _rate(m["covered"], m["must_cite"])}
    return out


def markdown_summary(scores: dict, note: str = "") -> str:
    lines = ["# Page writing", ""]
    if note:
        lines += [note, ""]
    lines += ["| Model | Calls (failed) | Sentences | Cited | Invalid citations | Supported | "
              "Coverage | Forbidden | Missing sections | Dropped by the app |",
              "|---|---|---|---|---|---|---|---|---|---|"]

    def pct(x):
        return "–" if x is None else f"{x:.0%}"

    for model, s in sorted(scores.items()):
        lines.append(f"| {model} | {s['calls']} ({s['failed']}) | {s['sentences']} | {pct(s['cited_rate'])} | "
                     f"{s['invalid']} | {pct(s['supported_rate'])} | {pct(s['coverage'])} | "
                     f"{s['forbidden']} | {s['missing_sections']} | {s['dropped']} |")
    lines += ["", "Cited: sentences whose every citation is a fact or quote of their section. "
              "Supported: cited sentences sharing a keyword with what they cite. "
              "Coverage: facts that must be cited and are."]
    return "\n".join(lines) + "\n"
