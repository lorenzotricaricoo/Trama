"""The agent evaluation (#324) on invented records: no model, no CLI, no library."""

import contextlib
import io
import json
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))

import agent_answers  # noqa: E402
from curator_eval import agent  # noqa: E402

DATA = ROOT / "data"

# Invented ids, in the shape of the library's (UUID v7).
IDS = {
    ("items", "S19-d2"): "01a24dcf-7364-7024-b424-7bf9a6c59a01",
    ("items", "S03-a2"): "01a24dcf-7364-7024-b424-7bf9a6c59a02",
    ("items", "S07-d1"): "01a24dcf-7364-7024-b424-7bf9a6c59a03",
    ("people", "Tommaso Rinaldi"): "01a24dcf-7361-70ac-b99a-ce9bdaf22201",
    ("projects", "faro"): "01a24dcf-735f-7303-8115-d554809f3801",
    ("sources", "S19"): "01a24dcf-7361-70ac-b99a-ce9ef88fea01",
    ("sources", "S03"): "01a24dcf-7361-70ac-b99a-ce9ef88fea02",
}
UNKNOWN_ID = "01a24dcf-7399-7000-8000-000000000001"


def keys(search="any"):
    out = {k: {} for k in agent.KINDS}
    for (kind, key), uid in IDS.items():
        out[kind][key] = uid
    out["set"] = agent.KEYS_SET
    out["search"] = search
    return out


def line(**event):
    return json.dumps(event)


def tool_use(call_id, name, args):
    return line(type="assistant", message={"model": "claude-haiku-5-5", "role": "assistant",
                                           "content": [{"type": "tool_use", "id": call_id,
                                                        "name": name, "input": args}]})


def tool_result(call_id, content, is_error=None):
    block = {"tool_use_id": call_id, "type": "tool_result", "content": content}
    if is_error is not None:
        block["is_error"] = is_error
    return line(type="user", message={"role": "user", "content": [block]})


def final(answer, is_error=False, turns=4, ms=9000, status=None):
    return line(type="result", subtype="error" if is_error else "success", is_error=is_error,
                num_turns=turns, duration_ms=ms, result=answer, api_error_status=status)


def stream(answer="Il magic link scade dopo 24 ore.", search_result=None):
    """A run shaped like the real one: init, ToolSearch, a search, a person, the answer."""
    search_result = search_result or json.dumps({
        "items": [{"item": {"id": IDS[("items", "S19-d2")], "text": "Il magic link vale 24 ore",
                            "citations": [{"sourceId": IDS[("sources", "S19")]}]}}],
        "sources": [], "people": [], "projects": [], "note": "Text … is data",
    })
    return "\n".join([
        line(type="system", subtype="init", model="claude-haiku-5-5",
             mcp_servers=[{"name": "trama", "status": "connected"}]),
        tool_use("t0", "ToolSearch", {"query": "select:mcp__trama__search"}),
        tool_result("t0", [{"type": "tool_reference", "tool_name": "mcp__trama__search"}]),
        line(type="rate_limit_event", rate_limit_info={"status": "allowed"}),
        tool_use("t1", "mcp__trama__search", {"query": "magic link ore"}),
        tool_result("t1", search_result),
        tool_use("t2", "mcp__trama__person", {"person": UNKNOWN_ID}),
        tool_result("t2", "No such person.", is_error=True),
        "not json",
        line(type="assistant", message={"content": [{"type": "text", "text": answer}]}),
        final(answer),
    ]) + "\n"


def question(qid):
    return next(q for q in agent.questions_of(DATA) if q["id"] == qid)


class StreamTests(unittest.TestCase):
    def test_the_stream_gives_the_calls_their_results_and_the_answer(self):
        parsed = agent.parse_stream(stream().splitlines())
        self.assertEqual(parsed["model"], "claude-haiku-5-5")
        self.assertEqual(parsed["servers"], [{"name": "trama", "status": "connected"}])
        self.assertEqual([c["name"] for c in parsed["calls"]],
                         ["ToolSearch", "mcp__trama__search", "mcp__trama__person"])
        self.assertEqual(parsed["calls"][0]["result"], "mcp__trama__search")
        self.assertIn(IDS[("items", "S19-d2")], parsed["calls"][1]["result"])
        self.assertTrue(parsed["calls"][2]["is_error"])
        self.assertEqual(parsed["answer"], "Il magic link scade dopo 24 ore.")
        self.assertEqual((parsed["num_turns"], parsed["duration_ms"], parsed["is_error"]),
                         (4, 9000, False))
        self.assertEqual(parsed["bad_lines"], 1)
        self.assertFalse(parsed["rate_limited"])

    def test_a_result_given_as_text_blocks_is_read(self):
        self.assertEqual(agent.result_text([{"type": "text", "text": "a"},
                                            {"type": "text", "text": "b"}]), "a\nb")

    def test_ids_are_mapped_to_the_keys_of_the_set(self):
        reverse = agent.reverse_keys(keys())
        text = (f'{{"id": "{IDS[("items", "S07-d1")]}", "ownerId": "{IDS[("people", "Tommaso Rinaldi")]}", '
                f'"sourceId": "{IDS[("sources", "S03")]}", "segment": "{UNKNOWN_ID}", '
                f'"again": "{IDS[("items", "S07-d1")]}"}}')
        found, unknown = agent.ids_in(text, reverse)
        self.assertEqual(found, {"items": ["S07-d1"], "people": ["Tommaso Rinaldi"],
                                 "projects": [], "sources": ["S03"]})
        self.assertEqual(unknown, 1)
        self.assertEqual(agent.ids_in(None, reverse), ({k: [] for k in agent.KINDS}, 0))

    def test_a_record_counts_tool_search_and_other_tools_apart(self):
        text = stream().replace("ToolSearch", "ToolSearch").splitlines()
        text.insert(2, tool_use("t9", "Read", {"file_path": "/etc/hosts"}))
        record = agent.record_of(question("Q01"), agent.parse_stream(text), agent.reverse_keys(keys()),
                                 search="any")
        self.assertEqual([c["tool"] for c in record["tool_calls"]], ["search", "person"])
        self.assertEqual(record["tool_search_calls"], 1)
        self.assertEqual(record["other_tools"], ["Read"])
        search = record["tool_calls"][0]
        self.assertEqual(search["args"], {"query": "magic link ore"})
        self.assertEqual(search["ids"]["items"], ["S19-d2"])
        self.assertEqual(search["ids"]["sources"], ["S19"])
        self.assertGreater(search["result_chars"], 50)
        self.assertTrue(record["tool_calls"][1]["is_error"])
        self.assertEqual(record["search"], "any")
        self.assertFalse(agent.failed(record))


class FatalTests(unittest.TestCase):
    def parsed(self, *lines):
        return agent.parse_stream(lines)

    def test_a_usage_limit_or_a_login_stops_the_run(self):
        limit = self.parsed(final("Claude usage limit reached. Your limit resets at 5pm.", is_error=True))
        self.assertIsNotNone(agent.fatal_reason(limit))
        login = self.parsed(final("Invalid API key · Please run /login", is_error=True))
        self.assertIsNotNone(agent.fatal_reason(login))
        self.assertIsNotNone(agent.fatal_reason(self.parsed(), "Error: not logged in"))
        rejected = self.parsed(line(type="rate_limit_event", rate_limit_info={"status": "rejected"}))
        self.assertIsNotNone(agent.fatal_reason(rejected))
        status = self.parsed(final("API Error", is_error=True, status=401))
        self.assertIsNotNone(agent.fatal_reason(status))

    def test_an_ordinary_answer_or_failure_does_not(self):
        self.assertIsNone(agent.fatal_reason(agent.parse_stream(stream().splitlines())))
        self.assertIsNone(agent.fatal_reason(self.parsed(), ""))  # a timeout, nothing written
        # An answer about a limit that is not an error is an answer.
        self.assertIsNone(agent.fatal_reason(self.parsed(final("The usage limit reached 10 GB."))))


class DeterministicTests(unittest.TestCase):
    def test_saying_it_does_not_know(self):
        for answer in ("Non lo so: la libreria non lo dice.", "I don’t know.",
                       "Nelle fonti non risulta alcuna cifra.", "I could not find it."):
            self.assertTrue(agent.says_unknown(answer), answer)
        for answer in ("Il link scade dopo 24 ore.", "Non sono sicuro, ma 24 ore.", "", None):
            self.assertFalse(agent.says_unknown(answer), answer)

    def test_an_unanswerable_question_is_right_when_it_says_so(self):
        q = question("Q35")
        self.assertEqual(agent.deterministic(q, {"answer": "Non lo so."})["verdict"], "right")
        wrong = agent.deterministic(q, {"answer": "Circa 50.000 euro."})
        self.assertEqual((wrong["check"], wrong["verdict"]), ("unknown", "wrong"))

    def test_a_person_not_named_in_the_question_is_looked_for_in_the_answer(self):
        q = question("Q17")
        right = agent.deterministic(q, {"answer": "Lo crea Tommaso Rinaldi."})
        self.assertEqual((right["check"], right["verdict"]), ("names", "right"))
        self.assertEqual(agent.deterministic(q, {"answer": "Lo crea Tommaso."})["verdict"], "wrong")
        partly = agent.deterministic(
            {"id": "X", "kind": "owner", "question": "Chi?",
             "expect": {"people": ["Tommaso Rinaldi", "Luca Galli"]}},
            {"answer": "Tommaso Rinaldi"})
        self.assertEqual(partly["verdict"], "partly")
        self.assertIn("misses Luca Galli", partly["reason"])

    def test_the_rest_needs_the_judge(self):
        self.assertIsNone(agent.deterministic(question("Q01"), {"answer": "24 ore"}))
        # Marco Ricci is in the question: naming him proves nothing.
        self.assertIsNone(agent.deterministic(question("Q20"), {"answer": "Marco Ricci deve…"}))


class JudgeTests(unittest.TestCase):
    def test_the_expected_texts_come_from_the_truth(self):
        index = agent.truth_index(DATA)
        q17 = agent.expected_text(question("Q17"), index)
        self.assertIn("Creare il service account sulla nuova piattaforma", q17)
        self.assertIn("owner Tommaso Rinaldi", q17)
        self.assertIn("- Person: Tommaso Rinaldi", q17)
        q03 = agent.expected_text(question("Q03"), index)
        self.assertIn("about eight weeks", q03)

    def test_the_prompt_holds_the_question_the_expectation_and_the_answer(self):
        template = (ROOT / "agent_prompts" / "judge.txt").read_text(encoding="utf-8")
        prompt = agent.judge_prompt(template, question("Q01"), "- EXPECTED", "ANSWER")
        self.assertIn("Dopo quante ore scade il magic link?", prompt)
        self.assertIn("- EXPECTED", prompt)
        self.assertIn("ANSWER", prompt)
        self.assertNotIn("{", prompt)

    def test_a_verdict_is_read_from_the_first_word(self):
        out = agent.parse_judge(json.dumps({"result": "right\nSays 24 hours.", "is_error": False}))
        self.assertEqual((out["verdict"], out["reason"]), ("right", "Says 24 hours."))
        self.assertEqual(agent.parse_judge(json.dumps({"result": "Partly.\nMisses one."}))["verdict"],
                         "partly")
        self.assertIsNone(agent.parse_judge(json.dumps({"result": "It depends."}))["verdict"])
        self.assertIsNone(agent.parse_judge("not json")["verdict"])

    def test_the_judge_has_no_tools(self):
        command = agent.judge_command("claude", "p", "sonnet")
        self.assertEqual(command[command.index("--tools") + 1], "")
        self.assertIn("--strict-mcp-config", command)


class MeasureTests(unittest.TestCase):
    def records(self):
        reverse = agent.reverse_keys(keys())
        q01 = agent.record_of(question("Q01"), agent.parse_stream(stream().splitlines()), reverse,
                              search="any")
        q17_stream = stream("Lo crea Tommaso Rinaldi.", json.dumps(
            {"items": [{"item": {"id": IDS[("items", "S03-a2")]}}]}))
        q17 = agent.record_of(question("Q17"), agent.parse_stream(q17_stream.splitlines()), reverse,
                              search="any")
        q35 = agent.record_of(question("Q35"), agent.parse_stream(stream("Non lo so.").splitlines()),
                              reverse, search="any")
        q02 = agent.record_of(question("Q02"), agent.parse_stream([]), reverse, search="any",
                              timed_out=True)
        return [q01, q17, q35, q02]

    def test_the_measures_of_a_run(self):
        verdicts = [
            {"question": "Q17", "method": "deterministic", "verdict": "right"},
            {"question": "Q35", "method": "deterministic", "verdict": "right"},
            {"question": "Q01", "method": "judge", "verdict": "partly"},
        ]
        m = agent.measures(agent.questions_of(DATA), self.records(), verdicts)
        self.assertEqual((m["questions"], m["failed"], m["timed_out"]), (4, 1, 1))
        # Q01 expects S19-d2 and S19, both read; Q17 expects S03-a2, S03 and Tommaso Rinaldi,
        # and read only the item.
        c = m["coverage"]
        self.assertEqual((c["found"], c["expected"], c["questions"], c["fully_covered"]),
                         (3, 5, 2, 1))
        self.assertEqual(c["by_kind"]["people"], (0, 1))
        self.assertEqual(c["by_kind"]["items"], (2, 2))
        self.assertEqual(m["verdicts"]["deterministic"]["right"], 2)
        self.assertEqual(m["verdicts"]["judge"]["partly"], 1)
        self.assertEqual(m["unjudged"], 0)
        self.assertEqual(m["unknown"]["unanswerable_says"], 1)
        self.assertEqual(m["unknown"]["answerable_says"], 0)
        self.assertEqual(m["calls"]["median"], 2)
        self.assertEqual(m["calls"]["tools"], {"search": 3, "person": 3})
        self.assertEqual(m["calls"]["tool_search"], 3)
        self.assertEqual(m["calls"]["errors"], 3)
        self.assertEqual(m["seconds"]["median"], 9.0)
        text = agent.format_measures("haiku-any", m)
        self.assertIn("| expected records in what the agent read | 3 of 5 (60%) |", text)
        self.assertIn("| unanswerable: says it does not know | 1 of 1 |", text)

    def test_a_failed_tool_call_reads_nothing(self):
        record = {"tool_calls": [{"is_error": True, "ids": {"items": ["S19-d2"]}}]}
        self.assertEqual(agent.coverage(question("Q01"), record)[:2], (0, 2))


class FakeCli:
    """Stands in for the `claude` CLI: answers from a list, one per call, and remembers."""

    def __init__(self, outputs):
        self.outputs = list(outputs)
        self.calls = []

    def __call__(self, command, cwd, env, timeout):
        self.calls.append({"command": command, "cwd": cwd, "env": env, "timeout": timeout,
                           "empty": not any(Path(cwd).iterdir())})
        out = self.outputs.pop(0)
        if isinstance(out, dict):
            return {"exit_code": 0, "stderr": "", "timed_out": False, "seconds": 1.0, **out}
        return {"exit_code": 0, "stdout": out, "stderr": "", "timed_out": False, "seconds": 1.0}


class RunTests(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.addCleanup(lambda: __import__("shutil").rmtree(self.tmp))
        self.work = self.tmp / "work"
        self.work.mkdir()
        self.out = self.tmp / "out" / "run.jsonl"

    def run_agent(self, questions, cli, parallel=1):
        return agent.run_agent(
            questions, library=self.tmp / "lib", keys=keys(), out=self.out, work=self.work,
            trama_mcp=Path("/x/trama-mcp"), claude="claude", model="haiku", parallel=parallel,
            timeout=5, instruction="INSTRUCTION",
            environ={"HOME": "/h", "PATH": "/p", "SECRET": "s", "TMPDIR": "/t"},
            run=cli, log=lambda _: None)

    def test_each_question_runs_once_in_an_empty_folder_with_a_clean_environment(self):
        cli = FakeCli([stream()])
        summary = self.run_agent([question("Q01")], cli)
        self.assertEqual(summary, {"written": 1, "failed": 0, "stopped": None})
        call = cli.calls[0]
        self.assertTrue(call["empty"])
        self.assertEqual(call["env"], {"HOME": "/h", "PATH": "/p", "TMPDIR": "/t"})
        command = call["command"]
        self.assertEqual(command[:2], ["claude", "-p"])
        self.assertEqual(command[2], "INSTRUCTION\n\nQuestion: Dopo quante ore scade il magic link?")
        self.assertEqual(command[command.index("--model") + 1], "haiku")
        self.assertIn("mcp__trama__search", command[command.index("--allowedTools") + 1])
        config = json.loads((self.work / "mcp.json").read_text())
        self.assertEqual(config["mcpServers"]["trama"]["env"]["TRAMA_LIBRARY"], str(self.tmp / "lib"))
        record = agent.read_jsonl(self.out)[0]
        self.assertEqual((record["question"], record["attempts"], record["search"]), ("Q01", 1, "any"))
        self.assertTrue((self.out.with_suffix(".streams") / "Q01.1.jsonl").is_file())

    def test_a_failed_question_is_asked_again_once(self):
        cli = FakeCli([{"stdout": "", "timed_out": True, "exit_code": None}, stream(),
                       {"stdout": "", "exit_code": 1}, {"stdout": "", "exit_code": 1}])
        summary = self.run_agent([question("Q01"), question("Q02")], cli)
        self.assertEqual(len(cli.calls), 4)
        self.assertEqual(summary["failed"], 1)
        records = {r["question"]: r for r in agent.read_jsonl(self.out)}
        self.assertEqual(records["Q01"]["attempts"], 2)
        self.assertFalse(agent.failed(records["Q01"]))
        self.assertEqual(records["Q02"]["attempts"], 2)
        self.assertTrue(agent.failed(records["Q02"]))

    def test_a_usage_limit_stops_the_whole_run(self):
        limit = final("Claude usage limit reached.", is_error=True)
        cli = FakeCli([limit, stream(), stream()])
        summary = self.run_agent([question("Q01"), question("Q02"), question("Q03")], cli)
        self.assertEqual(len(cli.calls), 1)
        self.assertIsNotNone(summary["stopped"])
        self.assertEqual([r["question"] for r in agent.read_jsonl(self.out)], ["Q01"])

    def test_pending_takes_the_first_ones_and_skips_those_recorded(self):
        qs = agent.questions_of(DATA)
        done = [{"question": "Q01", "answer": "x", "exit_code": 0, "is_error": False},
                {"question": "Q02", "answer": None}]
        self.assertEqual([q["id"] for q in agent.pending(qs, done, 3)], ["Q02", "Q03"])
        self.assertEqual(len(agent.pending(qs, [], None)), len(qs))

    def test_judge_decides_what_it_can_and_calls_the_model_for_the_rest(self):
        records = MeasureTests().records()
        cli = FakeCli([json.dumps({"result": "right\nSays 24 hours.", "is_error": False})])
        out = self.tmp / "verdicts.jsonl"
        summary = agent.judge_records(
            agent.questions_of(DATA), records, [], out=out, work=self.work, claude="claude",
            model="sonnet", parallel=2, timeout=5, template="{question}|{expected}|{answer}",
            index=agent.truth_index(DATA), environ={"HOME": "/h"}, run=cli, log=lambda _: None)
        self.assertEqual(summary, {"judge_calls": 1, "stopped": None})
        verdicts = {v["question"]: v for v in agent.read_jsonl(out)}
        self.assertEqual(set(verdicts), {"Q01", "Q17", "Q35"})  # Q02 failed: no verdict
        self.assertEqual((verdicts["Q17"]["method"], verdicts["Q17"]["verdict"]), ("deterministic", "right"))
        self.assertEqual((verdicts["Q35"]["method"], verdicts["Q35"]["check"]), ("deterministic", "unknown"))
        self.assertEqual((verdicts["Q01"]["method"], verdicts["Q01"]["verdict"]), ("judge", "right"))
        prompt = cli.calls[0]["command"][2]
        self.assertTrue(prompt.startswith("Dopo quante ore scade il magic link?|"))
        self.assertIn("Il magic link scade dopo 24 ore.", prompt)
        # Judging again calls nothing.
        again = FakeCli([])
        agent.judge_records(
            agent.questions_of(DATA), records, agent.read_jsonl(out), out=out, work=self.work,
            claude="claude", model="sonnet", parallel=2, timeout=5, template="{question}",
            index=agent.truth_index(DATA), environ={}, run=again, log=lambda _: None)
        self.assertEqual(again.calls, [])


class CommandLineTests(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.addCleanup(lambda: __import__("shutil").rmtree(self.tmp))

    def main(self, *argv):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = agent_answers.main(list(argv))
        return code, out.getvalue(), err.getvalue()

    def test_a_folder_without_the_key_map_is_refused(self):
        code, _, err = self.main("run", "--library", str(self.tmp), "--out", str(self.tmp / "r.jsonl"),
                                 "--dry-run")
        self.assertEqual(code, 2)
        self.assertIn("eval-keys.json", err)
        (self.tmp / agent.KEYS_FILE).write_text(json.dumps({"set": "elsewhere"}))
        self.assertEqual(self.main("run", "--library", str(self.tmp), "--out",
                                   str(self.tmp / "r.jsonl"), "--dry-run")[0], 2)

    def test_dry_run_prints_the_commands_and_writes_nothing(self):
        (self.tmp / agent.KEYS_FILE).write_text(json.dumps(keys()))
        out = self.tmp / "r.jsonl"
        code, text, err = self.main("run", "--library", str(self.tmp), "--out", str(out),
                                    "--limit", "2", "--model", "sonnet", "--dry-run")
        self.assertEqual(code, 0)
        commands = [l for l in text.splitlines() if l.startswith("cd ")]
        self.assertEqual(len(commands), 2)
        self.assertIn('env -i HOME="$HOME" USER="$USER" PATH="$PATH" TMPDIR="$TMPDIR" claude -p', commands[0])
        self.assertEqual(text.count("--model sonnet --output-format stream-json --verbose < /dev/null"), 2)
        self.assertIn("at most 4 agent runs", err)
        self.assertFalse(out.exists())

    def test_a_run_file_of_another_model_is_refused(self):
        (self.tmp / agent.KEYS_FILE).write_text(json.dumps(keys()))
        out = self.tmp / "r.jsonl"
        out.write_text(json.dumps({"question": "Q01", "model_requested": "sonnet", "search": "any"}) + "\n")
        code, _, err = self.main("run", "--library", str(self.tmp), "--out", str(out), "--dry-run")
        self.assertEqual(code, 2)
        self.assertIn("another model", err)

    def test_judge_dry_run_and_report_read_the_files(self):
        run = self.tmp / "haiku-any.jsonl"
        run.write_text("".join(json.dumps(r) + "\n" for r in MeasureTests().records()))
        code, text, err = self.main("judge", str(run), "--dry-run")
        self.assertEqual(code, 0)
        self.assertIn("# Q17: names: right", text)
        self.assertIn("# Q35: unknown: right", text)
        self.assertEqual(len([l for l in text.splitlines() if l.startswith("cd ")]), 1)
        self.assertIn("--tools ''", text)
        self.assertIn("1 judge calls", err)
        self.assertFalse(agent_answers.verdicts_path(run).exists())
        code, text, _ = self.main("report", str(run))
        self.assertEqual(code, 0)
        self.assertIn("## haiku-any", text)
        self.assertIn("| not judged yet | 3 |", text)
        # A glob that also matches the verdicts reads them with their run, not as one.
        agent_answers.verdicts_path(run).write_text(
            json.dumps({"question": "Q17", "method": "deterministic", "verdict": "right"}) + "\n")
        code, text, _ = self.main("report", str(run), str(agent_answers.verdicts_path(run)))
        self.assertEqual(text.count("## "), 1)
        self.assertIn("| deterministic: right / partly / wrong / no verdict | 1 / 0 / 0 / 0 |", text)
        self.assertIn("| not judged yet | 2 |", text)


class SetTests(unittest.TestCase):
    def test_the_prompt_leaks_nothing_but_the_question(self):
        instruction = (ROOT / "agent_prompts" / "question.txt").read_text(encoding="utf-8")
        for q in agent.questions_of(DATA):
            prompt = agent.question_prompt(instruction, q)
            self.assertTrue(prompt.endswith(q["question"]))
            for key in [*q["expect"].get("items", []), *q["expect"].get("sources", [])]:
                self.assertNotIn(key, prompt)
            if q.get("note"):
                self.assertNotIn(q["note"], prompt)

    def test_every_expected_record_has_a_key_of_its_kind(self):
        # The key map holds items by these keys; a question that expects a person or a
        # source names them the way the library's key map does.
        for q in agent.questions_of(DATA):
            expected = agent.expected_keys(q)
            for item in expected["items"]:
                self.assertIn(item.split("-")[0], expected["sources"])


if __name__ == "__main__":
    unittest.main()
