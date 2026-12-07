#!/usr/bin/env python3
"""Whether an agent answers the question set through trama-mcp (#324). Standard library only.

    python3 -I agent_answers.py run --library <folder> --out out/agent/haiku-any.jsonl --dry-run
    python3 -I agent_answers.py run --library <folder> --out out/agent/haiku-any.jsonl --limit 3
    python3 -I agent_answers.py judge out/agent/haiku-any.jsonl --dry-run
    python3 -I agent_answers.py report out/agent/haiku-every.jsonl out/agent/haiku-any.jsonl

`run` and `judge` call the `claude` CLI, with its own login: each question is one agent
run, each answer that cannot be checked without a model one judge call. `--dry-run`
prints the commands and calls nothing. `report` calls nothing. The library is the one
`cargo run -p trama-mcp --example demo_library -- --eval --search every|any <folder>`
serves; any other folder is refused. See docs/development/search-eval.md.
"""

from __future__ import annotations

import argparse
import json
import os
import shlex
import shutil
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent
sys.path.insert(0, str(ROOT))  # `python3 -I` does not add the script directory

from curator_eval import agent  # noqa: E402

DATA = ROOT / "data"
PROMPTS = ROOT / "agent_prompts"
REPO = ROOT.parents[1]
TRAMA_MCP = REPO / "target" / "debug" / "trama-mcp"


def verdicts_path(run: Path) -> Path:
    return run.with_suffix(".verdicts.jsonl")


def shell_line(command: list[str], cwd: str) -> str:
    """The command as one would type it: `cd … && env -i HOME="$HOME" … claude …`."""
    assigns = " ".join(f'{k}="${k}"' for k in agent.ENV_KEPT)
    return f"cd {shlex.quote(cwd)} && env -i {assigns} {shlex.join(command)} < /dev/null"


def cmd_run(args) -> int:
    library = Path(args.library).resolve()
    try:
        keys = agent.load_keys(library)
    except ValueError as err:
        print(f"refused: {err}", file=sys.stderr)
        return 2
    out = Path(args.out)
    questions = agent.questions_of(DATA)
    if args.questions:
        wanted = set(args.questions.split(","))
        questions = [q for q in questions if q["id"] in wanted]
    done = agent.read_jsonl(out)
    others = {(r.get("model_requested"), r.get("search")) for r in done} - {(args.model, keys.get("search"))}
    if others:
        print(f"refused: {out} holds another model or search form {sorted(others, key=str)}; "
              "use another file", file=sys.stderr)
        return 2
    todo = agent.pending(questions, done, args.limit)
    instruction = (PROMPTS / "question.txt").read_text(encoding="utf-8")
    print(f"library {library}, search {keys.get('search')}, model {args.model}: "
          f"{len(todo)} questions to ask ({len(questions) - len(todo)} of the chosen ones "
          f"skipped), at most {len(todo) * agent.MAX_ATTEMPTS} agent runs", file=sys.stderr)
    trama_mcp = Path(args.trama_mcp).resolve()
    if args.dry_run:
        config = "<work>/mcp.json"
        print(f"# {config}: {json.dumps(agent.mcp_config(trama_mcp, library))}")
        for q in todo:
            command = agent.agent_command(args.claude, agent.question_prompt(instruction, q),
                                          Path(config), args.model)
            print(shell_line(command, f"<work>/{q['id']}-1"))
        return 0
    if not trama_mcp.is_file():
        print(f"refused: {trama_mcp} is missing: cargo build -p trama-mcp", file=sys.stderr)
        return 2
    if not (library / "api.json").is_file():
        print(f"refused: nothing serves {library} (no api.json): start demo_library --eval",
              file=sys.stderr)
        return 2
    if shutil.which(args.claude) is None:
        print(f"refused: {args.claude} is not on PATH", file=sys.stderr)
        return 2
    work = Path(tempfile.mkdtemp(prefix="trama-agent-eval-"))
    try:
        summary = agent.run_agent(
            todo, library=library, keys=keys, out=out, work=work, trama_mcp=trama_mcp,
            claude=args.claude, model=args.model, parallel=args.parallel,
            timeout=args.timeout, instruction=instruction, environ=os.environ,
            log=lambda m: print(m, file=sys.stderr),
        )
    finally:
        shutil.rmtree(work, ignore_errors=True)
    print(json.dumps(summary), file=sys.stderr)
    if summary["stopped"]:
        print(f"stopped: {summary['stopped']}. Run the same command again later: the "
              "questions recorded are skipped.", file=sys.stderr)
        return 1
    return 0


def cmd_judge(args) -> int:
    run = Path(args.run)
    records = agent.read_jsonl(run)
    if not records:
        print(f"refused: {run} holds no record", file=sys.stderr)
        return 2
    out = Path(args.out) if args.out else verdicts_path(run)
    questions = agent.questions_of(DATA)
    template = (PROMPTS / "judge.txt").read_text(encoding="utf-8")
    index = agent.truth_index(DATA)
    verdicts = agent.read_jsonl(out)
    if args.dry_run:
        by_id = {q["id"]: q for q in questions}
        judged = {v["question"] for v in verdicts}
        calls = 0
        for r in records:
            q = by_id.get(r["question"])
            if q is None or agent.failed(r) or q["id"] in judged:
                continue
            decided = agent.deterministic(q, r)
            if decided:
                print(f"# {q['id']}: {decided['check']}: {decided['verdict']} ({decided['reason']})")
                continue
            calls += 1
            prompt = agent.judge_prompt(template, q, agent.expected_text(q, index), r.get("answer"))
            print(shell_line(agent.judge_command(args.claude, prompt, args.model),
                             f"<work>/judge-{q['id']}-1"))
        print(f"{calls} judge calls (at most {calls * agent.MAX_ATTEMPTS})", file=sys.stderr)
        return 0
    if shutil.which(args.claude) is None:
        print(f"refused: {args.claude} is not on PATH", file=sys.stderr)
        return 2
    work = Path(tempfile.mkdtemp(prefix="trama-agent-judge-"))
    try:
        summary = agent.judge_records(
            questions, records, verdicts, out=out, work=work, claude=args.claude,
            model=args.model, parallel=args.parallel, timeout=args.timeout,
            template=template, index=index, environ=os.environ,
            log=lambda m: print(m, file=sys.stderr),
        )
    finally:
        shutil.rmtree(work, ignore_errors=True)
    print(json.dumps(summary), file=sys.stderr)
    return 1 if summary["stopped"] else 0


def cmd_report(args) -> int:
    questions = agent.questions_of(DATA)
    blocks = []
    # A glob of the run folder also matches the verdicts: they are read with their run.
    for name in [n for n in args.runs if not n.endswith(".verdicts.jsonl")]:
        run = Path(name)
        records = agent.read_jsonl(run)
        verdicts = agent.read_jsonl(verdicts_path(run))
        blocks.append(agent.format_measures(run.stem, agent.measures(questions, records, verdicts)))
    print("\n\n".join(blocks))
    return 0


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)

    p = sub.add_parser("run", help="ask each question to the agent through trama-mcp")
    p.add_argument("--library", required=True, help="the folder demo_library --eval serves")
    p.add_argument("--out", required=True, help="the JSONL of the run (appended; recorded questions are skipped)")
    p.add_argument("--model", default="haiku", help="the agent's model (default haiku)")
    p.add_argument("--parallel", type=int, default=4, help="questions at once (default 4)")
    p.add_argument("--timeout", type=float, default=180, help="seconds per question (default 180)")
    p.add_argument("--limit", type=int, help="only the first N questions of the set (a pilot)")
    p.add_argument("--questions", help="only these question ids, comma-separated")
    p.add_argument("--trama-mcp", default=str(TRAMA_MCP), help=f"default {TRAMA_MCP}")
    p.add_argument("--claude", default="claude", help="the CLI (default claude)")
    p.add_argument("--dry-run", action="store_true", help="print the commands, call nothing")
    p.set_defaults(func=cmd_run)

    p = sub.add_parser("judge", help="verdicts: without a model when possible, else one judge call")
    p.add_argument("run", help="the JSONL of a run")
    p.add_argument("--out", help="the verdicts (default <run>.verdicts.jsonl)")
    p.add_argument("--model", default="sonnet", help="the judge's model (default sonnet)")
    p.add_argument("--parallel", type=int, default=4)
    p.add_argument("--timeout", type=float, default=120)
    p.add_argument("--claude", default="claude")
    p.add_argument("--dry-run", action="store_true", help="print the commands, call nothing")
    p.set_defaults(func=cmd_judge)

    p = sub.add_parser("report", help="print the measures of runs (no model)")
    p.add_argument("runs", nargs="+", help="JSONL files of runs; verdicts are read next to each")
    p.set_defaults(func=cmd_report)

    args = parser.parse_args(argv)
    return args.func(args)


if __name__ == "__main__":
    sys.exit(main())
