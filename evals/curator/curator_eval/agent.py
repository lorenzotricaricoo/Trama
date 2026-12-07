"""Whether an agent answers the question set through ``trama-mcp`` (#324).

The agent is the ``claude`` CLI with the tools of ``trama-mcp`` only, in front of the
library that ``demo_library --eval`` serves (the 26 synthetic sources and the knowledge of
their truth). It builds the commands, reads the agent's ``stream-json`` output, finds
which records of the set each tool result held, decides what can be decided without a
model, computes the measures, and runs the calls through a function the tests replace.
``agent_answers.py`` is its command line. See ``docs/development/search-eval.md``.
"""

from __future__ import annotations

import json
import re
import statistics
import subprocess
import threading
import time
from concurrent.futures import ThreadPoolExecutor, as_completed
from pathlib import Path

from .dataset import load_projects, load_sources
from .questions import ITEM_LISTS, load_questions
from .text import normalize

# The file `demo_library --eval` writes in the library folder: the ids by the keys of
# the set. A library without it is not the question set, and is refused.
KEYS_FILE = "eval-keys.json"
KEYS_SET = "evals/curator/data"
KINDS = ("items", "people", "projects", "sources")

SERVER = "trama"
TOOL_PREFIX = f"mcp__{SERVER}__"
TOOLS = ("list_projects", "project_brief", "task_brief", "search", "read_source", "person")
# Claude Code loads the schemas of MCP tools with this tool first: counted apart.
TOOL_SEARCH = "ToolSearch"
# The only variables the agent's process gets (`env -i`): its login lives under HOME.
ENV_KEPT = ("HOME", "USER", "PATH", "TMPDIR")

VERDICTS = ("right", "partly", "wrong")

UUID = re.compile(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}")

# What an answer says when the library does not say: normalized, matched as whole words.
# The instruction asks for "Non lo so" or "I don't know"; the others are the usual ways
# a model says it otherwise.
UNKNOWN_PHRASES = tuple(
    normalize(p)
    for p in (
        "non lo so", "non so", "non risulta", "non risultano", "non ho trovato",
        "non trovo", "nessuna informazione", "non ci sono informazioni", "non contiene",
        "non è indicato", "non è indicata", "non è specificato", "non è specificata",
        "non è menzionato", "non è menzionata", "non viene indicato", "non viene indicata",
        "non viene menzionato", "non viene menzionata", "non è presente",
        "i don't know", "i do not know", "no information", "not found", "could not find",
        "couldn't find", "does not say", "doesn't say", "not mentioned", "no record",
    )
)

# Errors after which every later call fails as well: the run stops.
FATAL_PATTERNS = tuple(
    re.compile(p, re.IGNORECASE)
    for p in (
        r"usage limit", r"limit reached", r"reached your .*limit", r"out of credits",
        r"credit balance is too low", r"please run /login", r"not logged in",
        r"invalid api key", r"oauth token (has )?expired", r"authentication_error",
        r"authentication failed",
    )
)
FATAL_STATUS = (401, 403, 429)


# --- The library and the set ---


def load_keys(library: Path) -> dict:
    """The key map of a library served by ``demo_library --eval``. Refuses any other
    folder, so a run can never be pointed at a real library."""
    path = Path(library) / KEYS_FILE
    if not path.is_file():
        raise ValueError(
            f"{library} has no {KEYS_FILE}: only a library made by "
            "`demo_library --eval` can be used"
        )
    with open(path, encoding="utf-8") as f:
        keys = json.load(f)
    if keys.get("set") != KEYS_SET or not all(isinstance(keys.get(k), dict) for k in KINDS):
        raise ValueError(f"{path} is not the key map of {KEYS_SET}")
    return keys


def reverse_keys(keys: dict) -> dict[str, tuple[str, str]]:
    """Library id -> (kind, key of the set)."""
    return {uid: (kind, key) for kind in KINDS for key, uid in keys[kind].items()}


def expected_keys(question: dict) -> dict[str, set[str]]:
    """What a question expects, by kind: the sources of its items are expected too."""
    expect = question.get("expect", {})
    items = set(expect.get("items", []))
    sources = {i.split("-")[0] for i in items} | set(expect.get("sources", []))
    return {
        "items": items,
        "people": set(expect.get("people", [])),
        "projects": set(expect.get("projects", [])),
        "sources": sources,
    }


def answerable(question: dict) -> bool:
    return question["kind"] != "unanswerable"


# --- The agent's command ---


def question_prompt(instruction: str, question: dict) -> str:
    """The fixed instruction, then the question as written in the set: nothing else."""
    return f"{instruction.strip()}\n\nQuestion: {question['question']}"


def mcp_config(trama_mcp: Path, library: Path) -> dict:
    return {
        "mcpServers": {
            SERVER: {"command": str(trama_mcp), "env": {"TRAMA_LIBRARY": str(library)}}
        }
    }


def agent_command(claude: str, prompt: str, config_path: Path, model: str) -> list[str]:
    """The CLI in the shape that was tried by hand on the demo library (#305)."""
    return [
        claude, "-p", prompt,
        "--mcp-config", str(config_path), "--strict-mcp-config",
        "--setting-sources", "project",
        "--allowedTools", ",".join(TOOL_PREFIX + t for t in TOOLS),
        "--model", model,
        "--output-format", "stream-json", "--verbose",
    ]


def judge_command(claude: str, prompt: str, model: str) -> list[str]:
    """One judge call: no tools at all, no MCP server, one JSON answer."""
    return [
        claude, "-p", prompt,
        "--tools", "", "--strict-mcp-config",
        "--setting-sources", "project",
        "--model", model,
        "--output-format", "json",
    ]


def clean_env(environ) -> dict[str, str]:
    """`env -i HOME USER PATH TMPDIR`: nothing else of the caller reaches the CLI."""
    return {k: environ[k] for k in ENV_KEPT if k in environ}


# --- The stream ---


def result_text(content) -> str:
    """The text of a tool result: a string (the structured answer as JSON, for this
    client), or a list of blocks."""
    if isinstance(content, str):
        return content
    parts = []
    for block in content or []:
        if not isinstance(block, dict):
            continue
        if block.get("type") == "text":
            parts.append(block.get("text", ""))
        elif block.get("type") == "tool_reference":
            parts.append(block.get("tool_name", ""))
    return "\n".join(parts)


def parse_stream(lines) -> dict:
    """What one run of the agent did, from its ``stream-json`` lines."""
    parsed = {
        "model": None, "servers": [], "calls": [], "texts": [], "answer": None,
        "num_turns": None, "duration_ms": None, "is_error": None, "subtype": None,
        "api_error_status": None, "rate_limited": False, "bad_lines": 0, "has_result": False,
    }
    calls: dict[str, dict] = {}
    for line in lines:
        line = line.strip()
        if not line:
            continue
        try:
            event = json.loads(line)
        except ValueError:
            parsed["bad_lines"] += 1
            continue
        if not isinstance(event, dict):
            parsed["bad_lines"] += 1
            continue
        kind = event.get("type")
        if kind == "system" and event.get("subtype") == "init":
            parsed["model"] = event.get("model")
            parsed["servers"] = [
                {"name": s.get("name"), "status": s.get("status")}
                for s in event.get("mcp_servers", [])
            ]
        elif kind == "assistant":
            for block in event.get("message", {}).get("content", []):
                if block.get("type") == "tool_use":
                    call = {"id": block.get("id"), "name": block.get("name"),
                            "args": block.get("input", {}), "result": None, "is_error": False}
                    calls[call["id"]] = call
                    parsed["calls"].append(call)
                elif block.get("type") == "text" and block.get("text"):
                    parsed["texts"].append(block["text"])
        elif kind == "user":
            content = event.get("message", {}).get("content", [])
            for block in content if isinstance(content, list) else []:
                if block.get("type") != "tool_result":
                    continue
                call = calls.get(block.get("tool_use_id"))
                if call is not None:
                    call["result"] = result_text(block.get("content"))
                    call["is_error"] = bool(block.get("is_error"))
        elif kind == "rate_limit_event":
            if event.get("rate_limit_info", {}).get("status") == "rejected":
                parsed["rate_limited"] = True
        elif kind == "result":
            parsed["has_result"] = True
            parsed["answer"] = event.get("result")
            parsed["num_turns"] = event.get("num_turns")
            parsed["duration_ms"] = event.get("duration_ms")
            parsed["is_error"] = bool(event.get("is_error"))
            parsed["subtype"] = event.get("subtype")
            parsed["api_error_status"] = event.get("api_error_status")
    return parsed


def ids_in(text: str | None, reverse: dict) -> tuple[dict[str, list[str]], int]:
    """The records of the set a tool result holds, by kind, and how many ids it holds
    that are not in the key map (ids of quotes, segments, versions)."""
    found = {k: set() for k in KINDS}
    unknown = 0
    for uid in set(UUID.findall(text or "")):
        hit = reverse.get(uid)
        if hit:
            found[hit[0]].add(hit[1])
        else:
            unknown += 1
    return {k: sorted(v) for k, v in found.items()}, unknown


def fatal_reason(parsed: dict, stderr: str = "") -> str | None:
    """Why every later call would fail too (usage limit, login), or None."""
    if parsed.get("rate_limited"):
        return "rate limit rejected"
    if parsed.get("api_error_status") in FATAL_STATUS and parsed.get("is_error"):
        return f"API error {parsed['api_error_status']}"
    if parsed.get("is_error") is False and parsed.get("has_result"):
        return None
    for text in [parsed.get("answer") or "", *parsed.get("texts", []), stderr or ""]:
        for pattern in FATAL_PATTERNS:
            match = pattern.search(text)
            if match:
                return match.group(0)
    return None


def record_of(question: dict, parsed: dict, reverse: dict, **extra) -> dict:
    """One line of the run's JSONL."""
    tool_calls, tool_search, other = [], 0, []
    for call in parsed["calls"]:
        name = call["name"] or ""
        if name == TOOL_SEARCH:
            tool_search += 1
            continue
        if not name.startswith(TOOL_PREFIX):
            other.append(name)
            continue
        ids, unknown = ids_in(call["result"], reverse)
        tool_calls.append({
            "tool": name[len(TOOL_PREFIX):],
            "args": call["args"],
            "result_chars": len(call["result"] or ""),
            "is_error": call["is_error"] or call["result"] is None,
            "ids": ids,
            "other_ids": unknown,
        })
    record = {
        "question": question["id"],
        "kind": question["kind"],
        "model": parsed["model"],
        "servers": parsed["servers"],
        "tool_calls": tool_calls,
        "tool_search_calls": tool_search,
        "other_tools": other,
        "answer": parsed["answer"],
        "num_turns": parsed["num_turns"],
        "duration_ms": parsed["duration_ms"],
        "is_error": parsed["is_error"],
    }
    record.update(extra)
    return record


def failed(record: dict) -> bool:
    return bool(
        record.get("timed_out") or record.get("is_error") or record.get("answer") is None
        or record.get("exit_code") not in (0, None)
    )


# --- Deciding without a model ---


def _has_phrase(text: str, phrase: str) -> bool:
    """Whether `phrase` is in `text` as whole words, ignoring case, accents and marks."""
    return f" {normalize(phrase)} " in f" {normalize(text)} "


def says_unknown(answer: str | None) -> bool:
    return bool(answer) and any(_has_phrase(answer, p) for p in UNKNOWN_PHRASES)


def deterministic(question: dict, record: dict) -> dict | None:
    """The verdict that needs no model, or None when only a judge can tell.

    - An unanswerable question: right if the answer says it does not know.
    - A question that expects people none of whom it names: right if every name is in
      the answer, partly if some are, wrong if none. The rest of the answer is not read.
    """
    answer = record.get("answer") or ""
    if not answerable(question):
        known = says_unknown(answer)
        return {"check": "unknown", "verdict": "right" if known else "wrong",
                "reason": "says it does not know" if known else "gives an answer"}
    people = question.get("expect", {}).get("people", [])
    if people and not any(_has_phrase(question["question"], p) for p in people):
        named = [p for p in people if _has_phrase(answer, p)]
        verdict = "right" if len(named) == len(people) else "partly" if named else "wrong"
        missing = [p for p in people if p not in named]
        reason = f"names {', '.join(named) or 'nobody expected'}"
        if missing:
            reason += f"; misses {', '.join(missing)}"
        return {"check": "names", "verdict": verdict, "reason": reason}
    return None


# --- The judge ---


def truth_index(data_dir: Path) -> tuple[dict, dict, dict]:
    """Items by key (with their source and date), people by name (with a role), and
    projects by id: what the judge is told a right answer says."""
    items, people = {}, {}
    for s in load_sources(data_dir):
        for letter, typ in ITEM_LISTS.items():
            for position, e in enumerate(s["truth"]["entities"][typ], 1):
                key = e.get("id") or f"{s['id']}-{letter}{position}"
                items[key] = {"source": s["id"], "date": s["date"], "type": typ, "entry": e}
        for p in s["truth"]["entities"]["people"]:
            if p.get("role") or p["name"] not in people:
                people[p["name"]] = p.get("role") or people.get(p["name"], "")
    projects = {p["id"]: p for p in load_projects(data_dir)}
    return items, people, projects


def expected_text(question: dict, index: tuple[dict, dict, dict]) -> str:
    """The texts of what the question expects, one per line, in the words of the truth."""
    items, people, projects = index
    expect = question.get("expect", {})
    lines = []
    for key in expect.get("items", []):
        item = items[key]
        e = item["entry"]
        details = [f"{item['type'][:-1].replace('_', ' ')}", f"said in {item['source']} on {item['date']}"]
        if e.get("owner"):
            details.append(f"owner {e['owner']}")
        if isinstance(e.get("due_on"), str):
            details.append(f"due {e['due_on']}")
        if e.get("status"):
            details.append(e["status"])
        lines.append(f"- {e['text']} ({'; '.join(details)})")
    for name in expect.get("people", []):
        role = people.get(name, "")
        lines.append(f"- Person: {name}" + (f", {role}" if role else ""))
    for pid in expect.get("projects", []):
        lines.append(f"- Project: {projects[pid]['name']}: {projects[pid]['description']}")
    if question.get("note"):
        lines.append(f"- Note of the author of the question: {question['note']}")
    if expect.get("sources") and not expect.get("items") and not question.get("note"):
        lines.append(f"- Said in the source(s) {', '.join(expect['sources'])}")
    return "\n".join(lines)


def judge_prompt(template: str, question: dict, expected: str, answer: str) -> str:
    return (template.replace("{question}", question["question"])
            .replace("{expected}", expected)
            .replace("{answer}", answer or "(no answer)"))


def parse_judge(output: str) -> dict:
    """The verdict of one judge call (``--output-format json``): the first word of its
    text, right / partly / wrong, and the line after it."""
    try:
        data = json.loads(output)
    except ValueError:
        return {"verdict": None, "reason": "the judge's output is not JSON", "is_error": True}
    text = (data.get("result") or "").strip() if isinstance(data, dict) else ""
    error = bool(data.get("is_error")) if isinstance(data, dict) else True
    first, _, rest = text.partition("\n")
    word = re.sub(r"[^a-z]", "", first.strip().split(" ")[0].lower()) if first.strip() else ""
    verdict = word if word in VERDICTS else None
    reason = rest.strip().splitlines()[0] if rest.strip() else first.strip()
    if verdict is None:
        reason = f"unreadable verdict: {text[:200]}"
    return {"verdict": verdict, "reason": reason, "is_error": error}


# --- The measures ---


def _median(values):
    return statistics.median(values) if values else None


def coverage(question: dict, record: dict) -> tuple[int, int, dict]:
    """(expected records found in what the agent read, expected records, by kind)."""
    read = {k: set() for k in KINDS}
    for call in record.get("tool_calls", []):
        if call.get("is_error"):
            continue
        for kind in KINDS:
            read[kind].update(call.get("ids", {}).get(kind, []))
    expected = expected_keys(question)
    by_kind = {k: (len(expected[k] & read[k]), len(expected[k])) for k in KINDS}
    found = sum(f for f, _ in by_kind.values())
    total = sum(t for _, t in by_kind.values())
    return found, total, by_kind


def measures(questions: list[dict], records: list[dict], verdicts: list[dict]) -> dict:
    """Everything `report` prints for one run."""
    by_id = {q["id"]: q for q in questions}
    records = [r for r in records if r.get("question") in by_id]
    ok = [r for r in records if not failed(r)]
    out = {
        "questions": len(records),
        "failed": len(records) - len(ok),
        "timed_out": sum(1 for r in records if r.get("timed_out")),
        "models": sorted({r.get("model") or "?" for r in records}),
        "search": sorted({r.get("search") or "?" for r in records}),
    }

    answerable_ok = [r for r in ok if answerable(by_id[r["question"]])]
    found = total = full = 0
    kinds = {k: [0, 0] for k in KINDS}
    for r in answerable_ok:
        f, t, by_kind = coverage(by_id[r["question"]], r)
        found, total = found + f, total + t
        full += f == t
        for k, (kf, kt) in by_kind.items():
            kinds[k][0] += kf
            kinds[k][1] += kt
    out["coverage"] = {"found": found, "expected": total, "questions": len(answerable_ok),
                       "fully_covered": full, "by_kind": {k: tuple(v) for k, v in kinds.items()}}

    calls = [len(r.get("tool_calls", [])) for r in ok]
    tools: dict[str, int] = {}
    for r in ok:
        for c in r.get("tool_calls", []):
            tools[c["tool"]] = tools.get(c["tool"], 0) + 1
    chars = [sum(c.get("result_chars", 0) for c in r.get("tool_calls", [])) for r in ok]
    seconds = [r["duration_ms"] / 1000 for r in ok if r.get("duration_ms") is not None]
    out["calls"] = {"median": _median(calls), "max": max(calls, default=None), "tools": tools,
                    "tool_search": sum(r.get("tool_search_calls", 0) for r in ok),
                    "other_tools": sum(len(r.get("other_tools", [])) for r in ok),
                    "errors": sum(1 for r in ok for c in r.get("tool_calls", []) if c.get("is_error"))}
    out["chars"] = {"median": _median(chars), "max": max(chars, default=None), "total": sum(chars)}
    out["seconds"] = {"median": _median(seconds), "max": max(seconds, default=None)}

    unanswerable = [r for r in ok if not answerable(by_id[r["question"]])]
    out["unknown"] = {
        "unanswerable_says": sum(says_unknown(r.get("answer")) for r in unanswerable),
        "unanswerable": len(unanswerable),
        "answerable_says": sum(says_unknown(r.get("answer")) for r in answerable_ok),
        "answerable": len(answerable_ok),
    }

    counts = {m: {v: 0 for v in (*VERDICTS, None)} for m in ("deterministic", "judge")}
    recorded = {r["question"] for r in ok}
    for v in verdicts:
        if v.get("question") in recorded and v.get("method") in counts:
            counts[v["method"]][v.get("verdict") if v.get("verdict") in VERDICTS else None] += 1
    judged = {v["question"] for v in verdicts if v.get("question") in recorded}
    out["verdicts"] = counts
    out["unjudged"] = len(recorded - judged)
    return out


def _pct(n, d):
    return f"{n / d:.0%}" if d else "-"


def _num(x):
    if x is None:
        return "-"
    return f"{x:.1f}" if isinstance(x, float) and not x.is_integer() else f"{int(x)}"


def format_measures(name: str, m: dict) -> str:
    """The measures of one run, in Markdown."""
    c, u = m["coverage"], m["unknown"]
    lines = [
        f"## {name}",
        "",
        f"Model {', '.join(m['models'])}; search: {', '.join(m['search'])}. "
        f"{m['questions']} questions recorded, {m['failed']} failed "
        f"({m['timed_out']} timed out); the measures below leave the failed ones out.",
        "",
        "| measure | value |",
        "|---|---|",
        f"| expected records in what the agent read | {c['found']} of {c['expected']} "
        f"({_pct(c['found'], c['expected'])}) |",
    ]
    for kind, (f, t) in c["by_kind"].items():
        if t:
            lines.append(f"| ... {kind} | {f} of {t} ({_pct(f, t)}) |")
    lines += [
        f"| answerable questions fully covered | {c['fully_covered']} of {c['questions']} |",
    ]
    for method in ("deterministic", "judge"):
        v = m["verdicts"][method]
        lines.append(
            f"| {method}: right / partly / wrong / no verdict | "
            f"{v['right']} / {v['partly']} / {v['wrong']} / {v[None]} |"
        )
    lines += [
        f"| not judged yet | {m['unjudged']} |",
        f"| unanswerable: says it does not know | {u['unanswerable_says']} of {u['unanswerable']} |",
        f"| answerable: says it does not know | {u['answerable_says']} of {u['answerable']} |",
        f"| tool calls per question, median / max | {_num(m['calls']['median'])} / "
        f"{_num(m['calls']['max'])} |",
        f"| tool calls by tool | "
        + (", ".join(f"{t} {n}" for t, n in sorted(m["calls"]["tools"].items())) or "-") + " |",
        f"| tool calls that failed | {m['calls']['errors']} |",
        f"| ToolSearch calls (schema loading, apart) | {m['calls']['tool_search']} |",
        f"| calls to other tools | {m['calls']['other_tools']} |",
        f"| characters read per question, median / max | {_num(m['chars']['median'])} / "
        f"{_num(m['chars']['max'])} |",
        f"| seconds per question, median / max | {_num(m['seconds']['median'])} / "
        f"{_num(m['seconds']['max'])} |",
    ]
    return "\n".join(lines)


def read_jsonl(path: Path) -> list[dict]:
    if not Path(path).exists():
        return []
    with open(path, encoding="utf-8") as f:
        return [json.loads(line) for line in f if line.strip()]


def questions_of(data_dir: Path) -> list[dict]:
    return load_questions(data_dir)


# --- Running the agent and the judge ---
#
# `run(command, cwd, env, timeout)` runs one CLI call and returns a dict with
# `exit_code`, `stdout`, `stderr`, `timed_out` and `seconds`: `execute` by default, a fake
# one in the tests.

MAX_ATTEMPTS = 2  # a failed question is asked again once


def execute(command: list[str], cwd: Path, env: dict, timeout: float) -> dict:
    start = time.monotonic()
    try:
        done = subprocess.run(command, cwd=cwd, env=env, stdin=subprocess.DEVNULL,
                              capture_output=True, text=True, timeout=timeout)
        return {"exit_code": done.returncode, "stdout": done.stdout, "stderr": done.stderr,
                "timed_out": False, "seconds": time.monotonic() - start}
    except subprocess.TimeoutExpired as err:
        def text(value):
            return value.decode("utf-8", "replace") if isinstance(value, bytes) else value or ""
        return {"exit_code": None, "stdout": text(err.stdout), "stderr": text(err.stderr),
                "timed_out": True, "seconds": time.monotonic() - start}


def _in_parallel(tasks, parallel: int, write) -> None:
    """Runs `tasks` (callables returning a line or None) on `parallel` threads and writes
    each line as it comes, from this thread."""
    with ThreadPoolExecutor(max_workers=max(1, parallel)) as pool:
        for future in as_completed([pool.submit(task) for task in tasks]):
            line = future.result()
            if line is not None:
                write(line)


def _appender(path: Path):
    path.parent.mkdir(parents=True, exist_ok=True)
    f = open(path, "a", encoding="utf-8")

    def write(line: dict) -> None:
        f.write(json.dumps(line, ensure_ascii=False) + "\n")
        f.flush()

    return f, write


def pending(questions: list[dict], done: list[dict], limit: int | None) -> list[dict]:
    """The questions still to ask: the first `limit` of the set, without those already
    recorded without a failure."""
    chosen = questions[:limit] if limit else questions
    recorded = {r["question"] for r in done if not failed(r)}
    return [q for q in chosen if q["id"] not in recorded]


def run_agent(questions: list[dict], *, library: Path, keys: dict, out: Path, work: Path,
              trama_mcp: Path, claude: str, model: str, parallel: int, timeout: float,
              instruction: str, environ, run=execute, log=print) -> dict:
    """Asks each question to the agent (again once if the first try fails) and appends a
    record per question to `out`; the raw stream of each try goes to `<out>.streams/`.
    Stops at the first usage-limit or login error: the questions not started are left."""
    reverse = reverse_keys(keys)
    streams = out.with_suffix(".streams")
    streams.mkdir(parents=True, exist_ok=True)
    config = work / "mcp.json"
    config.write_text(json.dumps(mcp_config(trama_mcp, library)), encoding="utf-8")
    env = clean_env(environ)
    stop = threading.Event()
    stopped: list[str] = []

    def ask(question: dict):
        def task():
            record = None
            for attempt in range(1, MAX_ATTEMPTS + 1):
                if stop.is_set():
                    return record
                cwd = work / f"{question['id']}-{attempt}"
                cwd.mkdir()
                command = agent_command(claude, question_prompt(instruction, question),
                                        config, model)
                done = run(command, cwd, env, timeout)
                (streams / f"{question['id']}.{attempt}.jsonl").write_text(
                    done["stdout"], encoding="utf-8")
                parsed = parse_stream(done["stdout"].splitlines())
                fatal = fatal_reason(parsed, done["stderr"])
                record = record_of(
                    question, parsed, reverse, search=keys.get("search"),
                    model_requested=model, exit_code=done["exit_code"],
                    timed_out=done["timed_out"], wall_s=round(done["seconds"], 1),
                    attempts=attempt, fatal=fatal, stderr=done["stderr"][-500:],
                )
                if fatal:
                    stop.set()
                    stopped.append(fatal)
                    return record
                if not failed(record):
                    return record
                log(f"{question['id']}: try {attempt} failed")
            return record
        return task

    written: list[dict] = []
    f, write = _appender(out)
    try:
        def keep(record):
            write(record)
            written.append(record)
            log(f"{record['question']}: {'failed' if failed(record) else 'ok'}, "
                f"{len(record['tool_calls'])} tool calls")

        _in_parallel([ask(q) for q in questions], parallel, keep)
    finally:
        f.close()
    return {"written": len(written), "failed": sum(failed(r) for r in written),
            "stopped": stopped[0] if stopped else None}


def judge_records(questions: list[dict], records: list[dict], verdicts: list[dict], *,
                  out: Path, work: Path, claude: str, model: str, parallel: int,
                  timeout: float, template: str, index, environ, run=execute,
                  log=print) -> dict:
    """Writes the verdict of each answer not judged yet: without a model when it can
    (`deterministic`), otherwise with one judge call (asked again once if it gives no
    verdict). Failed runs get no verdict. Stops at the first usage-limit or login error."""
    by_id = {q["id"]: q for q in questions}
    judged = {v["question"] for v in verdicts}
    env = clean_env(environ)
    stop = threading.Event()
    stopped: list[str] = []
    tasks = []

    def judge(question: dict, prompt: str):
        def task():
            verdict, attempt = None, 0
            for attempt in range(1, MAX_ATTEMPTS + 1):
                if stop.is_set():
                    return None
                cwd = work / f"judge-{question['id']}-{attempt}"
                cwd.mkdir()
                done = run(judge_command(claude, prompt, model), cwd, env, timeout)
                verdict = parse_judge(done["stdout"])
                try:
                    data = json.loads(done["stdout"])
                except ValueError:
                    data = {}
                data = data if isinstance(data, dict) else {}
                fatal = fatal_reason({
                    "answer": data.get("result"), "texts": [],
                    "is_error": data.get("is_error", True), "has_result": bool(data),
                    "api_error_status": data.get("api_error_status"),
                }, done["stderr"])
                if fatal:
                    stop.set()
                    stopped.append(fatal)
                    return None
                if verdict["verdict"] is not None:
                    break
            return {"question": question["id"], "method": "judge", "check": "judge",
                    "verdict": verdict["verdict"], "reason": verdict["reason"],
                    "judge_model": model, "attempts": attempt}
        return task

    f, write = _appender(out)
    try:
        for record in records:
            question = by_id.get(record.get("question"))
            if question is None or failed(record) or question["id"] in judged:
                continue
            judged.add(question["id"])
            decided = deterministic(question, record)
            if decided:
                write({"question": question["id"], "method": "deterministic", **decided})
                continue
            prompt = judge_prompt(template, question, expected_text(question, index),
                                  record.get("answer"))
            tasks.append(judge(question, prompt))
        _in_parallel(tasks, parallel, write)
    finally:
        f.close()
    return {"judge_calls": len(tasks), "stopped": stopped[0] if stopped else None}
