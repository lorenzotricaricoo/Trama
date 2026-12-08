"""Answers (#432): checking a reply as the app does, the scoring, the mock, and a real run
against a local fake OpenAI-compatible server on 127.0.0.1. No external network, and no
cargo: the cases are written here by hand, in the shape the Rust writer gives them."""

import json
import sys
import tempfile
import threading
import unittest
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))

from curator_eval import answers  # noqa: E402
from curator_eval.provider import ChatClient, Pricing  # noqa: E402

SCHEMA_FILE = ROOT.parents[1] / "crates" / "core" / "src" / "answer" / "schema.json"


def quiet(*a, **k):
    pass


def cases():
    schema = json.loads(SCHEMA_FILE.read_text(encoding="utf-8"))
    msgs = [{"role": "system", "content": "rules"}, {"role": "user", "content": "{}"}]
    return {
        "prompt_version": "answer-v1",
        "max_tokens": 1024,
        "schema": schema,
        "cases": [
            {"id": "Q01", "kind": "fact", "question": "When is the launch?", "messages": msgs,
             "labels": {"i1": {"source": "S01", "item": "S01-d1"}, "p1": {"source": "S01", "item": None},
                        "p2": {"source": "S02", "item": None}},
             "expect": {"items": ["S01-d1"], "sources": ["S01"]}},
            {"id": "Q02", "kind": "unanswerable", "question": "What is the moon made of?",
             "messages": msgs, "labels": {"p1": {"source": "S02", "item": None}},
             "expect": {"items": [], "sources": []}},
        ],
    }


def case(cid):
    return next(c for c in cases()["cases"] if c["id"] == cid)


class CheckTests(unittest.TestCase):
    def test_a_label_not_given_is_invalid_and_a_sentence_without_one_is_left_out(self):
        reply = {"answered": True, "sentences": [
            {"text": "In May.", "citations": ["p1", "p1", "p9"]},
            {"text": "It will rain.", "citations": ["x"]},
            {"text": "  ", "citations": ["p1"]},
        ]}
        parsed = answers.check_reply(reply, case("Q01"))
        self.assertTrue(parsed["answered"])
        self.assertEqual(parsed["sentences"], [{"text": "In May.", "citations": ["p1"]}])
        self.assertEqual((parsed["left_out"], parsed["invalid_citations"]), (1, 2))

    def test_not_answered_keeps_nothing(self):
        reply = {"answered": False, "sentences": [{"text": "Maybe May.", "citations": ["p1"]}]}
        parsed = answers.check_reply(reply, case("Q01"))
        self.assertFalse(parsed["answered"])
        self.assertEqual(parsed["left_out"], 1)

    def test_another_shape_is_not_a_reply(self):
        self.assertIsNone(answers.check_reply({"answer": "May"}, case("Q01")))
        self.assertIsNone(answers.check_reply({"answered": True, "sentences": [{"text": 1}]}, case("Q01")))

    def test_the_cases_are_checked(self):
        self.assertEqual(answers.validate(cases()), [])
        bad = cases()
        bad["cases"][0]["labels"]["z1"] = {"source": None}
        problems = answers.validate(bad)
        self.assertTrue(any("z1" in p for p in problems), problems)


class ScoreTests(unittest.TestCase):
    def call(self, cid, reply, model="m"):
        return {"model": model, "case_id": cid, "task": answers.TASK, "ok": True,
                "parsed": answers.check_reply(reply, case(cid)), "tokens_in": 100, "tokens_out": 10,
                "latency_s": 2.0, "cost_usd": 0.001}

    def test_supported_precision_and_declined(self):
        calls = [
            self.call("Q01", {"answered": True, "sentences": [
                {"text": "In May.", "citations": ["i1", "p2"]}]}),
            self.call("Q02", {"answered": True, "sentences": [
                {"text": "Cheese.", "citations": ["p1"]}]}),
        ]
        s = answers.score_run(calls, cases())["m"]
        self.assertEqual(s["supported"], 1.0)
        self.assertEqual(s["citation_precision"], 0.5)  # i1 is S01, p2 is S02
        self.assertEqual(s["declined"], 0.0)
        self.assertEqual(s["invalid_citations"], 0)
        self.assertEqual(s["tokens_in"], 100)

    def test_a_failed_call_answers_nothing(self):
        calls = [{"model": "m", "case_id": "Q01", "task": answers.TASK, "ok": False, "error": "HTTP 500"},
                 {"model": "m", "case_id": "Q02", "task": answers.TASK, "ok": False, "error": "HTTP 500"}]
        s = answers.score_run(calls, cases())["m"]
        self.assertEqual((s["errors"], s["supported"], s["declined"]), (2, 0.0, 1.0))
        self.assertIsNone(s["citation_precision"])
        self.assertIn("| m | 2 | 2 |", answers.markdown_summary({"m": s}, "answer-v1"))


class MockTests(unittest.TestCase):
    def test_the_mocks_rank_as_they_should(self):
        with tempfile.TemporaryDirectory() as d:
            out = Path(d)
            answers.run_mock(cases(), ["mock-good", "mock-noisy", "mock-bad"], 2, out)
            scores = answers.score_run(answers.load_calls(out), cases())
        self.assertEqual(scores["mock-good"]["supported"], 1.0)
        self.assertEqual(scores["mock-good"]["declined"], 1.0)
        self.assertEqual(scores["mock-good"]["invalid_citations"], 0)
        self.assertGreater(scores["mock-noisy"]["invalid_citations"], 0)
        self.assertEqual(scores["mock-bad"]["supported"], 0.0)


class FakeProvider(BaseHTTPRequestHandler):
    replies = []
    seen = []

    def log_message(self, *a):
        pass

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        FakeProvider.seen.append(body)
        content = json.dumps(FakeProvider.replies.pop(0))
        data = json.dumps({"choices": [{"message": {"content": content}, "finish_reason": "stop"}],
                           "usage": {"prompt_tokens": 500, "completion_tokens": 40}}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


class RealRunTests(unittest.TestCase):
    def test_a_run_asks_with_the_schema_and_scores_the_replies(self):
        FakeProvider.replies = [
            {"answered": True, "sentences": [{"text": "In May.", "citations": ["i1"]}]},
            {"answered": False, "sentences": []},
        ]
        FakeProvider.seen = []
        server = HTTPServer(("127.0.0.1", 0), FakeProvider)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            client = ChatClient(f"http://127.0.0.1:{server.server_port}/v1", None, timeout=10)
            with tempfile.TemporaryDirectory() as d:
                out = Path(d)
                res = answers.run_real(client, cases(), Pricing(ROOT / "prices.json"), ["m"], 1, out,
                                       max_cost_usd=1.0, log=quiet)
                calls = answers.load_calls(out)
        finally:
            server.shutdown()
            server.server_close()
        self.assertEqual((res["ok"], res["errors"]), (2, 0))
        first = FakeProvider.seen[0]
        self.assertEqual(first["response_format"]["json_schema"]["name"], "answer")
        self.assertEqual(first["max_tokens"], 1024)
        self.assertNotIn("temperature", first)
        s = answers.score_run(calls, cases())["m"]
        self.assertEqual((s["supported"], s["declined"], s["citation_precision"]), (1.0, 1.0, 1.0))


if __name__ == "__main__":
    unittest.main()
