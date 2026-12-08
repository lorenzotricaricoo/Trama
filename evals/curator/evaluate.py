#!/usr/bin/env python3
"""Curator evaluation (ADR 0009): command line. Standard library only.

    python3 -I evaluate.py validate
    python3 -I evaluate.py estimate --models claude-haiku-5-5 --plan claude-haiku-5-5:3
    python3 -I evaluate.py run --mock --models mock-good,mock-noisy,mock-bad --repeats 2
    python3 -I evaluate.py catalog                     # needs CURATOR_BASE_URL + CURATOR_KEYCHAIN_SERVICE
    python3 -I evaluate.py run --models m1,m2 --repeats 3 --max-cost-usd 5
    python3 -I evaluate.py score out/<run-dir>
    python3 -I evaluate.py pages --mock --models mock-good,mock-noisy,mock-bad --repeats 2
    python3 -I evaluate.py pages --models m1 --max-cost-usd 1
    python3 -I evaluate.py pages-score out/<pages-run-dir>
    python3 -I evaluate.py copies-cost out/<run-dir>
    python3 -I evaluate.py answers --models m1 --max-cost-usd 1   # writes the cases with cargo first
    python3 -I evaluate.py answers --mock --models mock-good,mock-noisy,mock-bad --cases <file>
    python3 -I evaluate.py answers-score out/<answers-run-dir>
    python3 -I evaluate.py compare results/mock.json out/<run-dir>/results.json [--tolerance 0.03]

A run, a pages run and a scoring write `results.json` beside their other outputs; `compare`
puts two of them side by side and exits 1 when a score gets worse (README.md).

Provider settings come from flags or environment variables, so no endpoint needs to be
written in a committed file: CURATOR_BASE_URL, CURATOR_KEYCHAIN_SERVICE, CURATOR_MODELS.
See docs/development/curator-eval.md.
"""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent
sys.path.insert(0, str(ROOT))  # `python3 -I` does not add the script directory

from curator_eval import answers, dataset, estimate, pages, questions, results, runner, scoring  # noqa: E402
from curator_eval.mock import MockClient  # noqa: E402
from curator_eval.prompts import TASKS, PromptKit  # noqa: E402
from curator_eval.provider import ChatClient, Pricing, read_keychain_secret  # noqa: E402

DATA = ROOT / "data"
THRESHOLDS = ROOT / "thresholds.json"


def _csv(s):
    return [x.strip() for x in s.split(",") if x.strip()] if s else []


def add_provider_args(p):
    p.add_argument("--mock", action="store_true", help="use the mock provider (no network)")
    p.add_argument("--base-url", default=os.environ.get("CURATOR_BASE_URL"),
                   help="OpenAI-compatible base URL, e.g. https://host/v1 (env CURATOR_BASE_URL)")
    p.add_argument("--keychain-service", default=os.environ.get("CURATOR_KEYCHAIN_SERVICE"),
                   help="macOS Keychain service holding the API key (env CURATOR_KEYCHAIN_SERVICE)")
    p.add_argument("--no-auth", action="store_true", help="send no Authorization header (local servers)")
    p.add_argument("--timeout", type=float, default=180.0)


def make_client(args, sources, projects):
    if args.mock:
        return MockClient(sources, [p["id"] for p in projects])
    if not args.base_url:
        raise SystemExit("--base-url (or CURATOR_BASE_URL) is required unless --mock")
    key = None
    if not args.no_auth:
        if not args.keychain_service:
            raise SystemExit("--keychain-service (or CURATOR_KEYCHAIN_SERVICE) is required (or --no-auth)")
        key = read_keychain_secret(args.keychain_service)
    return ChatClient(args.base_url, key, timeout=args.timeout)


def print_catalog(client):
    models = client.list_models()
    for m in sorted(models, key=lambda x: str(x.get("id"))):
        extra = {k: v for k, v in m.items() if k in ("context_length", "context_window", "max_tokens",
                                                     "max_output_tokens", "pricing", "owned_by")}
        print(m.get("id"), json.dumps(extra, ensure_ascii=False) if extra else "")
    print(f"{len(models)} models")


def cmd_validate(args):
    problems = dataset.validate(DATA)
    page_cases = pages.load_cases(DATA)
    problems += pages.validate(page_cases)
    print(f"page cases: {len(page_cases)}")
    problems += questions.validate(DATA)
    print(f"search questions: {len(questions.load_questions(DATA))}")
    st = dataset.stats(DATA)
    print(json.dumps(st, indent=2, ensure_ascii=False))
    if problems:
        print("\n".join(problems))
        raise SystemExit(f"{len(problems)} problem(s)")
    print("dataset OK")


def cmd_catalog(args):
    sources = dataset.load_sources(DATA)
    projects = dataset.load_projects(DATA)
    print_catalog(make_client(args, sources, projects))


def linking_cases(sources):
    """Linking cases of the given sources, built against the whole test set."""
    every = dataset.load_sources(DATA)
    return {s["id"]: c for s in sources if (c := dataset.linking_case(every, s))}


def load_thresholds():
    with open(THRESHOLDS, encoding="utf-8") as f:
        return json.load(f)


def parse_temperature(value):
    """None (or 'none') asks without a temperature, as the app does: the provider's own
    default applies."""
    return None if value in (None, "none") else float(value)


def read_meta(out_dir):
    """The last line of run.json (a resumed run appends one), or None."""
    path = Path(out_dir) / "run.json"
    lines = path.read_text(encoding="utf-8").splitlines() if path.exists() else []
    return json.loads(lines[-1]) if lines and lines[-1].strip() else None


def write_summary(out_dir, calls, sources, note="", meta=None):
    thresholds = load_thresholds()
    scores = scoring.score_run(calls, sources, linking_cases(sources), thresholds)
    doc = results.run_results(scores, calls, thresholds["prompt"], results.settings_of(meta))
    results.write(out_dir / "results.json", doc)
    md = scoring.markdown_summary(scores, note=note)
    (out_dir / "summary.md").write_text(md, encoding="utf-8")
    with open(out_dir / "scores.json", "w", encoding="utf-8") as f:
        json.dump(scores, f, indent=1, ensure_ascii=False, default=str)
    return md


def cmd_run(args):
    projects = dataset.load_projects(DATA)
    sources = dataset.load_sources(DATA, _csv(args.sources) or None)
    client = make_client(args, sources, projects)
    models = _csv(args.models or os.environ.get("CURATOR_MODELS", ""))
    if not models:
        raise SystemExit("--models is required")
    tasks = _csv(args.tasks) or list(TASKS)
    unknown = set(tasks) - set(TASKS)
    if unknown:
        raise SystemExit(f"unknown tasks: {sorted(unknown)} (choose from {', '.join(TASKS)})")
    if "filter" in tasks and "extraction" not in tasks:
        raise SystemExit("the filter needs the extraction: add 'extraction' to --tasks")
    if not args.mock and args.max_cost_usd is None:
        raise SystemExit("--max-cost-usd is required for real runs")
    pricing = Pricing(Path(args.prices))
    for m in models:
        pin, pout, src = pricing.price(m)
        print(f"price {m}: in {pin} / out {pout} USD per 1M tokens ({src})")
    kit = PromptKit(ROOT, projects)
    out_dir = Path(args.out) if args.out else ROOT / "out" / time.strftime("run-%Y%m%d-%H%M%S")
    out_dir.mkdir(parents=True, exist_ok=True)
    meta = {"started": time.strftime("%Y-%m-%dT%H:%M:%S"), "models": models, "repeats": args.repeats,
            "sources": [s["id"] for s in sources], "mock": args.mock,
            "provider": "mock" if args.mock else "openai-compatible (endpoint not recorded)",
            "tasks": tasks, "format": args.format, "temperature": parse_temperature(args.temperature),
            "reasoning_effort": args.reasoning_effort, "max_tokens": max_tokens(args),
            "max_cost_usd": args.max_cost_usd}
    with open(out_dir / "run.json", "a", encoding="utf-8") as f:
        f.write(json.dumps(meta) + "\n")
    print(f"output: {out_dir}")
    temp = meta["temperature"]
    res = runner.run(client, sources, projects, kit, pricing, models, args.repeats, out_dir,
                     tasks=tasks, linking_cases=linking_cases(sources),
                     max_cost_usd=args.max_cost_usd, fmt=args.format, max_tokens=max_tokens(args),
                     temperature=temp, reasoning_effort=args.reasoning_effort,
                     concurrency=args.concurrency, is_mock=args.mock)
    print(json.dumps(res, indent=1))
    calls = runner.load_calls(out_dir)
    note = ("**MOCK RUN** — answers generated from the ground truth with controlled noise; "
            "these numbers test the pipeline, they say nothing about real models.") if args.mock else ""
    print(write_summary(out_dir, calls, sources, note, meta))


def max_tokens(args):
    return {t: getattr(args, f"max_tokens_{t}") for t in TASKS}


def cmd_score(args):
    out_dir = Path(args.run_dir)
    sources = dataset.load_sources(DATA)
    projects = dataset.load_projects(DATA)
    calls = runner.load_calls(out_dir)
    if not calls:
        raise SystemExit(f"no calls.jsonl in {out_dir}")
    calls, problems = runner.check_calls(calls, {s["id"] for s in sources}, {p["id"] for p in projects})
    if problems:
        print("\n".join(problems[:50]))
        raise SystemExit(f"{len(problems)} problem(s) in {out_dir / 'calls.jsonl'}")
    mock = any(c.get("mock") for c in calls)
    note = "**MOCK RUN** — pipeline test only." if mock else ""
    print(write_summary(out_dir, calls, sources, note, read_meta(out_dir)))


def cmd_cases(args):
    """Everything another implementation needs to run the curator on the test set, as
    one JSON file: the projects, the sources in processing order and, per source, the
    linking case (known items, new items; the expected links are left out)."""
    projects = dataset.load_projects(DATA)
    sources = dataset.ordered(dataset.load_sources(DATA))
    cases = linking_cases(sources)
    doc = {
        "projects": projects,
        "sources": [{"id": s["id"], "type": s["type"], "date": s["date"],
                     "file": str(Path("data") / s["truth"]["file"]), "text": s["text"],
                     "language": s["truth"].get("language", "it")} for s in sources],
        "linking": {sid: {"known": c["known"], "new": c["new"]} for sid, c in cases.items() if c["new"]},
    }
    text = json.dumps(doc, ensure_ascii=False, indent=1)
    if args.out:
        out = Path(args.out)
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_text(text + "\n", encoding="utf-8")
        print(f"{len(doc['sources'])} sources, {len(doc['linking'])} linking cases -> {args.out}")
    else:
        print(text)


def copies_cost(calls):
    """The calls, input and output tokens and cost of the `copies` lines of a run (the
    copies step of the Rust curator, #235), per model and in all. A line with `skipped`
    made no call (one part, too few or too many items, a budget refusal): it is counted
    in `skipped` only. A line without a field counts it as 0; `missing` counts the calls
    without `cost_usd`."""
    rows = {}
    for c in calls:
        if c.get("task") != "copies":
            continue
        for key in (c.get("model", "?"), "all"):
            r = rows.setdefault(key, {"calls": 0, "failed": 0, "skipped": 0, "tokens_in": 0,
                                      "tokens_out": 0, "cost_usd": 0.0, "missing": 0,
                                      "sources": set()})
            if c.get("skipped"):
                r["skipped"] += 1
                continue
            r["calls"] += 1
            r["failed"] += 0 if c.get("ok") else 1
            r["tokens_in"] += c.get("tokens_in") or 0
            r["tokens_out"] += c.get("tokens_out") or 0
            r["cost_usd"] += c.get("cost_usd") or 0.0
            r["missing"] += 0 if "cost_usd" in c else 1
            r["sources"].add(c.get("source_id"))
    for r in rows.values():
        r["sources"] = len(r["sources"])
    return rows


def cmd_copies_cost(args):
    out_dir = Path(args.run_dir)
    rows = copies_cost(runner.load_calls(out_dir))
    if not rows:
        raise SystemExit(f"no copies lines in {out_dir / 'calls.jsonl'}")
    print("| Model | Calls | Failed | Skipped (no call) | Sources called | Input tokens | Output tokens "
          "| Cost USD | Without cost |")
    print("|---|---|---|---|---|---|---|---|---|")
    for name in sorted(rows, key=lambda k: (k == "all", k)):
        r = rows[name]
        print(f"| {name} | {r['calls']} | {r['failed']} | {r['skipped']} | {r['sources']} | {r['tokens_in']} | "
              f"{r['tokens_out']} | {r['cost_usd']:.4f} | {r['missing']} |")


def cmd_estimate(args):
    projects = dataset.load_projects(DATA)
    sources = dataset.load_sources(DATA)
    kit = PromptKit(ROOT, projects)
    pricing = Pricing(Path(args.prices))
    prof = estimate.token_profile(kit, sources, linking_cases(sources))
    print(f"Sources: {prof['sources']}  (source text ≈ {prof['source_text']} tokens, approx tokenizer)")
    for t in TASKS:
        print(f"{t.capitalize()}: {prof[t]['calls']} calls, input ≈ {prof[t]['in']} tokens, "
              f"output ≈ {prof[t]['out']} tokens")
    tin = sum(prof[t]["in"] for t in TASKS)
    tout = sum(prof[t]["out"] for t in TASKS)
    print(f"One full run (all sources, all steps): input ≈ {tin}, output ≈ {tout}\n")
    print("| Price class / model | USD per 1M in / out | 1 run | 1 run, reasoning ×3 output | runs within budget |")
    print("|---|---|---|---|---|")
    rows = [(f"class: {k}", v["input"], v["output"]) for k, v in pricing.classes.items()]
    for m in _csv(args.models):
        pin, pout, _ = pricing.price(m)
        rows.append((m, pin, pout))
    for name, pin, pout in rows:
        c1 = estimate.run_cost(prof, pin, pout)
        c3 = estimate.run_cost(prof, pin, pout, 3.0)
        n = "∞" if c1 == 0 else f"{args.budget / c1:.0f}"
        print(f"| {name} | {pin} / {pout} | ${c1:.4f} | ${c3:.4f} | {n} |")
    if args.plan:
        total = total3 = 0.0
        print("\nPlan:")
        for item in _csv(args.plan):
            name, reps = item.rsplit(":", 1)
            if name in pricing.classes:
                pin, pout = pricing.classes[name]["input"], pricing.classes[name]["output"]
            else:
                pin, pout, _ = pricing.price(name)
            c = estimate.run_cost(prof, pin, pout) * int(reps)
            c3 = estimate.run_cost(prof, pin, pout, 3.0) * int(reps)
            total += c
            total3 += c3
            print(f"  {name} × {reps} repeats: ${c:.3f} (reasoning ×3: ${c3:.3f})")
        print(f"  TOTAL ${total:.3f} (reasoning ×3: ${total3:.3f}) of a {args.budget} USD budget")


def write_pages_summary(out_dir, calls, cases, note="", min_cited=None, meta=None):
    scores = pages.score_run(calls, cases)
    doc = results.pages_results(scores, calls, pages.PROMPT_VERSION, results.pages_settings_of(meta))
    results.write(out_dir / "results.json", doc)
    md = pages.markdown_summary(scores, note=note)
    (out_dir / "summary.md").write_text(md, encoding="utf-8")
    with open(out_dir / "scores.json", "w", encoding="utf-8") as f:
        json.dump(scores, f, indent=1, ensure_ascii=False)
    print(md)
    if min_cited is not None:
        low = {m: s["cited_rate"] for m, s in scores.items()
               if s["cited_rate"] is None or s["cited_rate"] < min_cited}
        if low:
            raise SystemExit(f"cited rate below {min_cited}: {low}")


def cmd_pages(args):
    cases = pages.load_cases(DATA, _csv(args.cases) or None)
    models = _csv(args.models or os.environ.get("CURATOR_MODELS", ""))
    if not models:
        raise SystemExit("--models is required")
    out_dir = Path(args.out) if args.out else ROOT / "out" / time.strftime("pages-%Y%m%d-%H%M%S")
    print(f"output: {out_dir}")
    out_dir.mkdir(parents=True, exist_ok=True)
    meta = {"models": models, "repeats": args.repeats, "sources": [c["id"] for c in cases],
            "mock": args.mock, "temperature": parse_temperature(args.temperature),
            "max_tokens": args.max_tokens}
    with open(out_dir / "run.json", "a", encoding="utf-8") as f:
        f.write(json.dumps(meta) + "\n")
    if args.mock:
        n = pages.run_mock(cases, models, args.repeats, out_dir)
        print(f"{n} pages written by the mock")
        note = ("**MOCK RUN** — pages generated from the ground truth with controlled noise; "
                "these numbers test the scoring, they say nothing about real models.")
    else:
        if args.max_cost_usd is None:
            raise SystemExit("--max-cost-usd is required for real runs")
        client = make_client(args, [], [])
        res = pages.run_real(client, cases, ROOT, Pricing(Path(args.prices)), models, args.repeats,
                             out_dir, args.max_cost_usd, args.max_tokens,
                             parse_temperature(args.temperature))
        print(json.dumps(res, indent=1))
        note = ""
    write_pages_summary(out_dir, pages.load_calls(out_dir), cases, note, args.min_cited_rate, meta)


def cmd_pages_score(args):
    out_dir = Path(args.run_dir)
    calls = pages.load_calls(out_dir)
    if not calls:
        raise SystemExit(f"no page_writing calls in {out_dir / 'calls.jsonl'}")
    cases = pages.load_cases(DATA)
    unknown = sorted({c.get("case_id") for c in calls} - {c["id"] for c in cases})
    if unknown:
        raise SystemExit(f"unknown page cases in {out_dir}: {unknown}")
    note = "**MOCK RUN** — pipeline test only." if any(c.get("mock") for c in calls) else ""
    write_pages_summary(out_dir, calls, cases, note, args.min_cited_rate, read_meta(out_dir))


def write_answer_cases(path: Path) -> None:
    """Writes the answer cases with the app's own code (crates/core/tests/search_eval.rs)."""
    repo = ROOT.parents[1]
    env = dict(os.environ, TRAMA_ANSWER_CASES=str(path.resolve()))
    cmd = ["cargo", "test", "-p", "trama-core", "--locked", "--test", "search_eval", "--",
           "write_answer_cases", "--ignored"]
    print("writing the cases: " + " ".join(cmd))
    if subprocess.run(cmd, cwd=repo, env=env).returncode != 0 or not path.exists():
        raise SystemExit("the cases could not be written; run the command above to see why")


def write_answers_summary(out_dir: Path, calls: list, cases: dict, note: str) -> None:
    scores = answers.score_run(calls, cases)
    md = answers.markdown_summary(scores, cases["prompt_version"], note)
    (out_dir / "summary.md").write_text(md, encoding="utf-8")
    with open(out_dir / "scores.json", "w", encoding="utf-8") as f:
        json.dump(scores, f, indent=1)
    # Model names and numbers only: safe on a console that is not UTF-8 (#434).
    print(md.encode("ascii", "replace").decode("ascii"))


def cmd_answers(args):
    models = _csv(args.models or os.environ.get("CURATOR_MODELS", ""))
    if not models:
        raise SystemExit("--models is required")
    out_dir = Path(args.out) if args.out else ROOT / "out" / time.strftime("answers-%Y%m%d-%H%M%S")
    out_dir.mkdir(parents=True, exist_ok=True)
    print(f"output: {out_dir}")
    cases_path = Path(args.cases) if args.cases else out_dir / "cases.json"
    if not args.cases:
        write_answer_cases(cases_path)
    cases = answers.load_cases(cases_path)
    problems = answers.validate(cases)
    if problems:
        raise SystemExit("bad cases: " + "; ".join(problems[:10]))
    if args.questions:
        wanted = set(_csv(args.questions))
        cases["cases"] = [c for c in cases["cases"] if c["id"] in wanted]
    meta = {"models": models, "repeats": args.repeats, "mock": args.mock, "cases": str(cases_path),
            "prompt_version": cases["prompt_version"], "questions": [c["id"] for c in cases["cases"]]}
    with open(out_dir / "run.json", "a", encoding="utf-8") as f:
        f.write(json.dumps(meta) + "\n")
    if args.mock:
        n = answers.run_mock(cases, models, args.repeats, out_dir)
        print(f"{n} answers made by the mock")
        note = ("**MOCK RUN**: answers made from the ground truth; these numbers test the "
                "scoring, they say nothing about real models.")
    else:
        if args.max_cost_usd is None:
            raise SystemExit("--max-cost-usd is required for real runs")
        client = make_client(args, [], [])
        res = answers.run_real(client, cases, Pricing(Path(args.prices)), models, args.repeats,
                               out_dir, args.max_cost_usd, parse_temperature(args.temperature),
                               args.reasoning_effort)
        print(json.dumps(res))
        note = ""
    write_answers_summary(out_dir, answers.load_calls(out_dir), cases, note)


def cmd_answers_score(args):
    out_dir = Path(args.run_dir)
    calls = answers.load_calls(out_dir)
    if not calls:
        raise SystemExit(f"no answer calls in {out_dir / 'calls.jsonl'}")
    cases = answers.load_cases(Path(args.cases) if args.cases else out_dir / "cases.json")
    note = "**MOCK RUN**: pipeline test only." if any(c.get("mock") for c in calls) else ""
    write_answers_summary(out_dir, calls, cases, note)


def cmd_compare(args):
    result = results.compare(results.load(args.baseline), results.load(args.candidate), args.tolerance)
    print(results.render(result, args.tolerance, args.all))
    if result["worse"]:
        raise SystemExit(1)


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)

    sub.add_parser("validate", help="check the integrity of the test set").set_defaults(fn=cmd_validate)

    p = sub.add_parser("catalog", help="list the provider's /models")
    add_provider_args(p)
    p.set_defaults(fn=cmd_catalog)

    p = sub.add_parser("run", help="call the models and score them")
    add_provider_args(p)
    p.add_argument("--models", help="comma-separated model ids (env CURATOR_MODELS)")
    p.add_argument("--repeats", type=int, default=1)
    p.add_argument("--max-cost-usd", type=float, default=None, help="hard stop on the running cost estimate")
    p.add_argument("--prices", default=str(ROOT / "prices.json"))
    p.add_argument("--sources", help="subset of source ids, e.g. S01,S07")
    p.add_argument("--out", help="output dir (default out/run-<timestamp>, gitignored); reuse to resume")
    p.add_argument("--format", choices=["json_schema", "json_object", "none"], default="json_schema",
                   help="starting response_format; falls back automatically on HTTP 400")
    p.add_argument("--temperature", default=None,
                   help="a number; by default none is sent, as the app does (the provider's default applies)")
    p.add_argument("--reasoning-effort", default=None, help="passed through if set (e.g. low)")
    p.add_argument("--tasks", help=f"comma-separated subset of {','.join(TASKS)} (default: all)")
    for t in TASKS:
        p.add_argument(f"--max-tokens-{t}", type=int, default=runner.DEFAULT_MAX_TOKENS[t])
    p.add_argument("--concurrency", type=int, default=4)
    p.set_defaults(fn=cmd_run)

    p = sub.add_parser("score", help="score a recorded run (calls.jsonl) without calling anything")
    p.add_argument("run_dir")
    p.set_defaults(fn=cmd_score)

    p = sub.add_parser("pages", help="write the page cases with the models and score them")
    add_provider_args(p)
    p.add_argument("--models", help="comma-separated model ids (env CURATOR_MODELS)")
    p.add_argument("--repeats", type=int, default=1)
    p.add_argument("--cases", help="subset of page case ids, e.g. P01,P05")
    p.add_argument("--max-cost-usd", type=float, default=None, help="hard stop on the running cost estimate")
    p.add_argument("--max-tokens", type=int, default=pages.DEFAULT_MAX_TOKENS)
    p.add_argument("--temperature", default=None,
                   help="a number; by default none is sent, as the app does")
    p.add_argument("--prices", default=str(ROOT / "prices.json"))
    p.add_argument("--out", help="output dir (default out/pages-<timestamp>, gitignored)")
    p.add_argument("--min-cited-rate", type=float, default=None,
                   help="fail when a model's cited rate is below this share")
    p.set_defaults(fn=cmd_pages)

    p = sub.add_parser("pages-score", help="score recorded page_writing calls without calling anything")
    p.add_argument("run_dir")
    p.add_argument("--min-cited-rate", type=float, default=None)
    p.set_defaults(fn=cmd_pages_score)

    p = sub.add_parser("answers", help="ask the answer's questions (#432) and score the replies")
    add_provider_args(p)
    p.add_argument("--models", help="comma-separated model ids (env CURATOR_MODELS)")
    p.add_argument("--repeats", type=int, default=1)
    p.add_argument("--cases", help="a cases file; by default they are written with cargo first")
    p.add_argument("--questions", help="subset of question ids, e.g. Q01,Q07")
    p.add_argument("--max-cost-usd", type=float, default=None, help="hard stop on the running cost estimate")
    p.add_argument("--temperature", default=None, help="a number; by default none is sent, as the app does")
    p.add_argument("--reasoning-effort", default=None, help="passed through if set (e.g. low)")
    p.add_argument("--prices", default=str(ROOT / "prices.json"))
    p.add_argument("--out", help="output dir (default out/answers-<timestamp>, gitignored)")
    p.set_defaults(fn=cmd_answers)

    p = sub.add_parser("answers-score", help="score recorded answer calls without calling anything")
    p.add_argument("run_dir")
    p.add_argument("--cases", help="the cases file (default: cases.json in the run)")
    p.set_defaults(fn=cmd_answers_score)

    p = sub.add_parser("compare", help="two results.json side by side; exit 1 when a score gets worse")
    p.add_argument("baseline")
    p.add_argument("candidate")
    p.add_argument("--tolerance", type=float, default=results.DEFAULT_TOLERANCE,
                   help="how far a rate may fall, as a share (default %(default)s = 3 points)")
    p.add_argument("--all", action="store_true", help="show the scores that did not change too")
    p.set_defaults(fn=cmd_compare)

    p = sub.add_parser("cases", help="dump the inputs of every step as JSON, for another implementation")
    p.add_argument("--out", help="output file (default: stdout)")
    p.set_defaults(fn=cmd_cases)

    p = sub.add_parser("copies-cost", help="tokens and cost of the copies lines of a recorded run")
    p.add_argument("run_dir")
    p.set_defaults(fn=cmd_copies_cost)

    p = sub.add_parser("estimate", help="token and cost estimate, no calls")
    p.add_argument("--prices", default=str(ROOT / "prices.json"))
    p.add_argument("--models", help="also price these model ids from prices.json")
    p.add_argument("--plan", help="e.g. nano:3,mini:3,strong:2 or model-id:3,...")
    p.add_argument("--budget", type=float, default=5.0)
    p.set_defaults(fn=cmd_estimate)

    args = ap.parse_args(argv)
    args.fn(args)


if __name__ == "__main__":
    main()
