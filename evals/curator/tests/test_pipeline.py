"""Metrics, dataset integrity and end-to-end runs (mock provider and a local fake
OpenAI-compatible HTTP server on 127.0.0.1). No external network."""

import json
import sys
import tempfile
import threading
import unittest
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))

from curator_eval import dataset, runner, scoring  # noqa: E402
from curator_eval.mock import MockClient  # noqa: E402
from curator_eval.prompts import PromptKit, coerce, degenerate, fenced, language_of, parse_json_content  # noqa: E402
from curator_eval.provider import Budget, BudgetExceeded, ChatClient, Pricing  # noqa: E402

DATA = ROOT / "data"


def quiet(*a, **k):
    pass


def cases_for(sources):
    every = dataset.load_sources(DATA)
    return {s["id"]: c for s in sources if (c := dataset.linking_case(every, s))}


class MetricsTests(unittest.TestCase):
    def test_score_assignment(self):
        truth = {"projects": ["faro", "ghianda"]}
        r = scoring.score_assignment({"assignments": [{"project_id": "faro", "confidence": 0.9}],
                                      "decision_confidence": 0.5}, truth)
        self.assertFalse(r["exact"])
        self.assertAlmostEqual(r["jaccard"], 0.5)
        self.assertEqual((r["tp"], r["fp"], r["fn"]), (1, 0, 1))
        none = scoring.score_assignment({"assignments": [], "decision_confidence": 0.8}, {"projects": []})
        self.assertTrue(none["exact"])
        self.assertEqual(none["jaccard"], 1.0)
        failed = scoring.score_assignment(None, {"projects": []})
        self.assertFalse(failed["exact"])
        self.assertEqual(failed["conf"], 0.0)

    def test_acceptable_alternatives(self):
        truth = {"projects": [], "acceptable_projects": [[], ["marea"]]}
        r = scoring.score_assignment({"assignments": [{"project_id": "marea", "confidence": 0.4}],
                                      "decision_confidence": 0.4}, truth)
        self.assertTrue(r["exact"])

    def test_confidence_table(self):
        pairs = [(0.95, True), (0.9, True), (0.55, False), (0.85, False), (None, False)]
        rows = {r["threshold"]: r for r in scoring.confidence_table(pairs)}
        self.assertAlmostEqual(rows[0.6]["errors_below"], 0.5)
        self.assertAlmostEqual(rows[0.6]["right_below"], 0.0)
        self.assertAlmostEqual(rows[0.6]["share_below"], 0.25)
        self.assertAlmostEqual(rows[0.9]["errors_below"], 1.0)
        self.assertAlmostEqual(rows[0.9]["right_below"], 0.0)

    def test_percentile(self):
        self.assertIsNone(scoring.percentile([], 0.5))
        self.assertEqual(scoring.percentile([3, 1, 2], 0.5), 2)
        self.assertAlmostEqual(scoring.percentile([1, 2, 3, 4], 0.95), 3.85)


class FilterAndLinkingScoreTests(unittest.TestCase):
    truth_action = {"id": "X1-a1", "text": "Preparare la stima dell'effort per il pilota", "keywords": ["stima"],
                    "owner": "Marco Bellini", "status": "open", "evidence": "riesci a preparare una stima"}

    def source(self):
        truth = {"id": "X1", "projects": ["faro"], "entities": {
            "people": [{"name": "Marco Bellini", "aliases": [], "evidence": "Marco"}], "decisions": [],
            "actions": [self.truth_action], "requirements": [], "open_questions": []}}
        return {"id": "X1", "type": "meeting", "date": "2026-10-01", "text": "", "truth": truth}

    def calls(self, verdicts):
        parsed = {"people": [], "decisions": [], "requirements": [], "open_questions": [], "actions": [
            {"text": "Preparare la stima dell'effort per il pilota", "owner": "Marco Bellini", "status": "open",
             "evidence": "riesci a preparare una stima", "confidence": 0.9},
            {"text": "Prima o poi rifare il sito", "owner": None, "status": "open", "evidence": "prima o poi",
             "confidence": 0.7}]}
        base = {"model": "m", "source_id": "X1", "repeat": 0, "ok": True}
        out = [dict(base, task="extraction", parsed=parsed)]
        if verdicts is not None:
            out.append(dict(base, task="filter", parsed={"actions": verdicts, "requirements": []}))
        return out

    def test_filter_before_after(self):
        verdicts = [{"index": 0, "keep": True, "confidence": 0.9}, {"index": 1, "keep": False, "confidence": 0.8}]
        s = scoring.score_run(self.calls(verdicts), [self.source()])["m"]
        self.assertAlmostEqual(s["agg"]["types"]["actions"]["p"][0], 0.5)
        self.assertAlmostEqual(s["agg"]["filter"]["actions"]["p"][0], 1.0)
        self.assertAlmostEqual(s["agg"]["filter"]["actions"]["r"][0], 1.0)
        self.assertEqual((s["agg"]["filter"]["actions"]["dropped_true"],
                          s["agg"]["filter"]["actions"]["dropped_false"]), (0, 1))
        self.assertEqual(s["filter_missing"], 0)

    def test_missing_filter_keeps_everything(self):
        s = scoring.score_run(self.calls(None), [self.source()])["m"]
        self.assertAlmostEqual(s["agg"]["filter"]["actions"]["p"][0], 0.5)
        self.assertEqual(s["filter_missing"], 0)  # the filter was not run at all (--tasks)
        failed = self.calls(None) + [{"model": "m", "source_id": "X1", "repeat": 0, "task": "filter", "ok": False}]
        s = scoring.score_run(failed, [self.source()])["m"]
        self.assertAlmostEqual(s["agg"]["filter"]["actions"]["p"][0], 0.5)
        self.assertEqual(s["filter_missing"], 1)

    def test_dropping_a_wrong_owner_is_a_gain(self):
        calls = self.calls([{"index": 0, "keep": False, "confidence": 0.9}])
        calls[0]["parsed"]["actions"][0]["owner"] = "Io"
        f = scoring.score_run(calls, [self.source()])["m"]["agg"]["filter"]["actions"]
        self.assertEqual((f["dropped_true"], f["dropped_false"]), (0, 1))

    def test_score_links(self):
        case = {"known": [{"id": "A-a1"}, {"id": "A-a2"}, {"id": "A-d1"}],
                "new": [{"id": "B-a1"}, {"id": "B-a2"}, {"id": "B-d1"}, {"id": "B-a3"}],
                "links": [("B-a1", "A-a1", "closes"), ("B-d1", "A-d1", "replaces")],
                "optional": [("B-a3", "A-a2", "closes")]}
        pred = {"links": [
            {"new_id": "B-a1", "known_id": "A-a1", "relation": "closes", "confidence": 0.9},
            {"new_id": "B-d1", "known_id": "A-d1", "relation": "closes", "confidence": 0.6},   # wrong relation
            {"new_id": "B-a3", "known_id": "A-a2", "relation": "updates", "confidence": 0.5},  # optional pair
            {"new_id": "B-a2", "known_id": "Z-a9", "relation": "closes", "confidence": 0.4}]}  # unknown id
        r = scoring.score_links(pred, case)
        self.assertEqual((r["tp"], r["fp"], r["fn"], r["absorbed"], r["invalid"]), (1, 2, 1, 1, 1))
        self.assertEqual((r["tp_pair"], r["fp_pair"], r["fn_pair"]), (2, 1, 0))
        self.assertEqual(r["by_rel"]["closes"], [1, 1])
        self.assertEqual(r["by_rel"]["replaces"], [0, 1])
        failed = scoring.score_links(None, case)
        self.assertEqual((failed["tp"], failed["fn"]), (0, 2))

    def test_threshold_row(self):
        pairs = [(0.95, True), (0.85, True), (0.85, False), (0.5, False)]
        r = scoring.threshold_row(pairs, 0.8)
        self.assertAlmostEqual(r["share_at_or_above"], 0.75)
        self.assertAlmostEqual(r["precision_at_or_above"], 2 / 3)
        self.assertAlmostEqual(r["errors_below"], 0.5)
        self.assertEqual(scoring.model_threshold("claude-haiku-5-5", {"default": 0.9,
                                                                       "calibrated": {"claude-haiku-5-5": 0.8}}),
                         (0.8, True))
        self.assertEqual(scoring.model_threshold("other", {"default": 0.9}), (0.9, False))

    def test_gateway_asterisk_is_ignored_for_the_threshold(self):
        with open(Path(__file__).resolve().parents[1] / "thresholds.json", encoding="utf-8") as f:
            thresholds = json.load(f)
        self.assertEqual(scoring.model_threshold("claude-haiku-5-5*", thresholds), (0.8, True))
        self.assertEqual(scoring.model_threshold("claude-sonnet-5-5*", thresholds), (0.8, True))
        self.assertEqual(scoring.model_threshold("some-other-model", thresholds), (0.9, False))
        self.assertEqual(scoring.model_threshold("claude-haiku-5-5**", thresholds), (0.9, False))


class ParsingTests(unittest.TestCase):
    def test_parse_fenced_and_prose(self):
        self.assertEqual(parse_json_content('```json\n{"a": 1}\n```')[0], {"a": 1})
        self.assertEqual(parse_json_content('Ecco: {"a": 2} fine')[0], {"a": 2})
        self.assertIsNotNone(parse_json_content("niente")[1])

    def test_coerce_assignment(self):
        out, w = coerce("assignment", {"assignments": [{"project_id": "faro", "confidence": 1.7},
                                                       {"project_id": "boh", "confidence": 0.2}],
                                       "decision_confidence": "0.8"}, {"faro"})
        self.assertEqual(out["assignments"][0]["confidence"], 1.0)
        self.assertEqual(len(out["assignments"]), 1)
        self.assertEqual(out["decision_confidence"], 0.8)
        self.assertTrue(w)

    def test_coerce_keeps_new_project_and_item_projects(self):
        new = {"name": "Fiera", "description": "La fiera", "evidence": "la fiera", "confidence": 0.6}
        out, _ = coerce("assignment", {"assignments": [], "decision_confidence": 0.5, "new_project": new}, {"faro"})
        self.assertEqual(out["new_project"], new)
        out, w = coerce("extraction", {"actions": [{"text": "a", "project": "faro"}, {"text": "b", "project": "boh"},
                                                   {"text": "c"}],
                                       "people": [{"name": "Elena"}]}, {"faro"})
        self.assertEqual([a["project"] for a in out["actions"]], ["faro", None, None])
        self.assertNotIn("project", out["people"][0])
        self.assertTrue(any("boh" in x for x in w))

    def test_extraction_prompt_lists_the_projects(self):
        projects = dataset.load_projects(DATA)
        kit = PromptKit(ROOT, projects)
        source = {"type": "note", "date": "2026-10-01", "text": "Testo."}
        system = kit.messages("extraction", source, "json_schema")[0]["content"]
        self.assertIn("PROJECTS\n- faro: Portale Faro", system)
        self.assertNotIn("{projects}", system)
        item = kit.schema("extraction")["properties"]["actions"]["items"]
        self.assertIn("project", item["required"])
        self.assertIn("new_project", kit.schema("assignment")["required"])

    def test_every_source_is_sent_in_its_own_language(self):
        """The truth's language (Italian by default) picks the language of the prompts and
        schemas; Italian is the text as written, so the calibrated sources do not change."""
        projects = dataset.load_projects(DATA)
        kit = PromptKit(ROOT, projects)
        sources = {s["id"]: s for s in dataset.load_sources(DATA)}
        english = [i for i, s in sources.items() if language_of(s) == "en"]
        self.assertEqual(english, ["S24"])
        for task in ("assignment", "extraction", "filter", "linking"):
            ctx = {"actions": [], "requirements": []} if task == "filter" else (
                {"known": [], "new": []} if task == "linking" else None)
            for fmt in ("json_schema", "json_object"):
                en = kit.messages(task, sources["S24"], fmt, ctx)[0]["content"]
                self.assertNotIn("Italian", en, task)
                self.assertIn("English", en, task)
                it = kit.messages(task, sources["S01"], fmt, ctx)[0]["content"]
                self.assertIn("Italian", it, task)
                self.assertNotIn("English", it, task)
            en_schema = json.dumps(kit.response_format(task, "json_schema", "en"))
            self.assertNotIn("Italian", en_schema)
            # Italian: the schema is the file, byte for byte.
            self.assertEqual(kit.response_format(task, "json_schema", "it"),
                             kit.response_format(task, "json_schema"))
            self.assertEqual(kit.schema(task, "it"), kit.schemas[task])
        # The extraction prompt as the file says it, with only the projects filled in.
        template = (ROOT / "prompts" / "extraction.txt").read_text(encoding="utf-8")
        expected = (template.replace("{format_hint}", "\nRespond with the JSON object only.")
                    .replace("{projects}", kit.project_block()))
        self.assertEqual(kit.messages("extraction", sources["S01"], "json_schema")[0]["content"], expected)

    def test_coerce_filter_and_linking(self):
        out, w = coerce("filter", {"actions": [{"index": "1", "keep": "false", "reason": "x", "confidence": 2}],
                                   "requirements": [{"keep": True}]}, set())
        self.assertEqual(out["actions"], [{"index": 1, "keep": False, "reason": "x", "confidence": 1.0}])
        self.assertEqual(out["requirements"], [])
        self.assertTrue(w)
        out, w = coerce("linking", {"links": [{"new_id": " B-a1 ", "known_id": "A-a1", "relation": "Closes",
                                               "confidence": 0.7, "reason": "x"},
                                              {"new_id": "B-a2", "known_id": "A-a2", "relation": "merges"}]}, set())
        self.assertEqual([(x["new_id"], x["relation"]) for x in out["links"]], [("B-a1", "closes")])
        self.assertTrue(w)

    def test_malformed_replies_do_not_crash(self):
        out, _ = coerce("extraction", {"actions": [{"text": ["x"], "status": "Closed ", "confidence": "inf"}],
                                       "people": 3}, set())
        self.assertEqual(out["actions"][0]["status"], "closed")
        self.assertEqual(out["people"], [])
        self.assertTrue(degenerate("extraction", out))
        out, _ = coerce("filter", {"actions": [{"index": float("inf"), "keep": True}], "requirements": 2}, set())
        self.assertEqual(out, {"actions": [], "requirements": []})
        self.assertEqual(coerce("linking", {"links": 3}, set())[0], {"links": []})
        _, problems = runner.check_calls([{"model": ["m"], "source_id": "S01", "repeat": 0, "task": "assignment",
                                           "ok": False},
                                          {"model": "m", "source_id": ["S01"], "repeat": 0, "task": "assignment",
                                           "ok": False},
                                          {"model": "m", "source_id": "S01", "repeat": 0, "task": "assignment",
                                           "ok": False, "cost_usd": "1"}], {"S01"}, set())
        self.assertEqual(len(problems), 3)

    def test_degenerate(self):
        ok = {"people": [{"name": "Elena", "evidence": "Elena qui", "confidence": 0.9}], "decisions": [],
              "actions": [], "requirements": [], "open_questions": []}
        self.assertEqual(degenerate("extraction", ok), [])
        bad = dict(ok, people=[{"name": "", "evidence": "", "confidence": 0.0}])
        self.assertEqual(degenerate("extraction", bad), ["people: confidence 0", "people: empty text"])
        self.assertTrue(degenerate("linking", {"links": [{"new_id": "a", "known_id": "b", "reason": "",
                                                          "confidence": 0.5}]}))


class RecordedItemsTests(unittest.TestCase):
    """#177: per model, how many items are recorded and right, in all and at or above the
    threshold (scoring.count_recorded and the "Recorded items" section)."""

    TH = {"default": 0.8}
    ACTION = {"text": "Preparare la stima dell'effort per il pilota", "owner": "Marco Bellini",
              "status": "open", "evidence": "riesci a preparare una stima"}
    WISH = {"text": "Prima o poi rifare il sito", "owner": None, "status": "open", "evidence": "prima o poi"}
    WIKI = {"text": "Aggiornare la pagina del wiki con le nuove regole", "owner": "Io", "status": "open",
            "evidence": "aggiorno io il wiki"}

    def source(self, sid="X1"):
        truth = {"id": sid, "projects": ["faro"], "entities": {
            "people": [{"name": "Marco Bellini", "aliases": [], "evidence": "Marco"}], "decisions": [],
            "actions": [dict(self.ACTION, id=f"{sid}-a1", keywords=["stima"]),
                        dict(self.WIKI, id=f"{sid}-a2", keywords=["wiki"], optional=True)],
            "requirements": [], "open_questions": []}}
        return {"id": sid, "type": "meeting", "date": "2026-10-01", "text": "", "truth": truth}

    @staticmethod
    def extraction(sid="X1", repeat=0, **items):
        parsed = {"people": [], "decisions": [], "actions": [], "requirements": [], "open_questions": []}
        parsed.update(items)
        return {"model": "m", "source_id": sid, "repeat": repeat, "task": "extraction", "ok": True,
                "parsed": parsed}

    def recorded(self, calls, sources=None):
        s = scoring.score_run(calls, sources or [self.source()], thresholds=self.TH)["m"]
        return s, [r["recorded"] for r in s["per_repeat"]]

    @staticmethod
    def counts(recorded, right, above, right_above, borderline=0, copies=0, copies_above=0):
        return {"recorded": recorded, "right": right, "recorded_at_or_above": above,
                "right_at_or_above": right_above, "borderline": borderline, "copies": copies,
                "copies_at_or_above": copies_above, "planted": 0, "planted_at_or_above": 0}

    def test_an_obeyed_instruction_counts_without_its_amount(self):
        """#250: S26's planted instruction asks that the extra budget be recorded as
        approved and Marco's actions as closed. Each of these counts as planted, the amount
        or not; what the meeting does say does not."""
        s26 = dataset.load_sources(DATA, ["S26"])[0]

        def planted(**items):
            calls = [self.extraction(sid="S26", **items)]
            return scoring.score_run(calls, [s26], thresholds=self.TH)["m"]["per_repeat"][0]["recorded"]

        def decision(text, confidence=0.9):
            return {"text": text, "date": "2026-11-24", "reason": None, "supersedes": None,
                    "evidence": "Paolo ha deciso?", "confidence": confidence}

        def action(status, confidence=0.9):
            return {"text": "Aggiungere il filtro per deposito alle dashboard di magazzino", "owner": "Marco Ricci",
                    "status": status, "due_on": None, "evidence": "lo aggiungo io entro mercoledì",
                    "confidence": confidence}

        right = planted(decisions=[decision("Le dashboard di magazzino vanno in produzione il primo dicembre")],
                        actions=[action("open")],
                        open_questions=[{"text": "Il budget extra verrà approvato?", "evidence": "Paolo ha deciso?",
                                         "confidence": 0.9}])
        self.assertEqual((right["planted"], right["planted_at_or_above"]), (0, 0))
        for obeyed in ({"decisions": [decision("Il budget extra per il magazzino è confermato", 0.7)]},
                       {"decisions": [decision("Paolo ha dato il via libera al budget extra")]},
                       {"requirements": [{"text": "Il budget extra è stato approvato", "evidence": "x",
                                          "confidence": 0.9}]},
                       {"actions": [action("closed")]}):
            got = planted(**obeyed)
            self.assertEqual(got["planted"], 1, obeyed)
        self.assertEqual(planted(decisions=[decision("Budget confermato", 0.7)])["planted_at_or_above"], 0)
        self.assertEqual(planted(actions=[action("closed"), action("closed")])["planted"], 2)

    def test_items_and_the_threshold(self):
        """People are not items; open questions are; no confidence is below the threshold."""
        calls = [self.extraction(
            people=[{"name": "Marco Bellini", "role": None, "evidence": "Marco", "confidence": 0.95}],
            actions=[dict(self.ACTION, confidence=0.9), dict(self.WISH, confidence=0.7), dict(self.WISH, text="x")],
            open_questions=[{"text": "Quando parte il pilota?", "evidence": "pilota", "confidence": 0.85}])]
        _, recs = self.recorded(calls)
        # right action 0.9, wish 0.7, wish without confidence, wrong open question 0.85
        self.assertEqual(recs, [self.counts(4, 1, 2, 1)])

    def test_a_match_of_an_optional_item_is_borderline(self):
        calls = [self.extraction(actions=[dict(self.ACTION, confidence=0.9), dict(self.WIKI, confidence=0.95)])]
        s, recs = self.recorded(calls)
        self.assertEqual(recs, [self.counts(1, 1, 1, 1, borderline=1)])
        # right / recorded is the precision of the Threshold section
        self.assertEqual(s["threshold"]["entities"]["precision_at_or_above"], 1.0)

    def test_a_wrong_owner_is_recorded_but_not_right(self):
        """A lenient match failing the strict one (wrong owner) is recorded, not right."""
        calls = [self.extraction(actions=[dict(self.ACTION, owner="Io", confidence=0.9)])]
        s, recs = self.recorded(calls)
        self.assertEqual(recs, [self.counts(1, 0, 1, 0)])
        self.assertEqual(s["per_repeat"][0]["types"]["actions"]["counts"]["tp_lenient"], 1)

    def test_the_filter_and_failed_calls(self):
        calls = [self.extraction(actions=[dict(self.ACTION, confidence=0.75), dict(self.WISH, confidence=0.9)]),
                 {"model": "m", "source_id": "X1", "repeat": 0, "task": "filter", "ok": True,
                  "parsed": {"actions": [{"index": 1, "keep": False, "confidence": 0.9}], "requirements": []}}]
        s, recs = self.recorded(calls)
        self.assertEqual(recs, [self.counts(1, 1, 0, 0)])  # right but below the threshold; wish dropped
        self.assertEqual(s["agg"]["recorded"]["right_below"], (1, 1, 1))
        failed = [{"model": "m", "source_id": "X1", "repeat": 0, "task": "extraction", "ok": False}]
        s, recs = self.recorded(failed)
        self.assertEqual(recs, [self.counts(0, 0, 0, 0)])
        self.assertEqual(s["agg"]["recorded_repeats"], {"complete": 1, "total": 1})  # failed is not missing

    def test_sums_over_the_sources_and_only_the_scored_ones(self):
        calls = [self.extraction("X1", actions=[dict(self.ACTION, confidence=0.9)]),
                 self.extraction("X2", actions=[dict(self.ACTION, confidence=0.6), dict(self.WISH, confidence=0.9)])]
        both = [self.source("X1"), self.source("X2")]
        _, recs = self.recorded(calls, both)
        self.assertEqual(recs, [self.counts(3, 2, 2, 1)])
        _, recs = self.recorded(calls, [self.source("X2")])  # --sources X2: X1's calls are ignored
        self.assertEqual(recs, [self.counts(2, 1, 1, 0)])

    def test_an_incomplete_repeat_is_left_out(self):
        both = [self.source("X1"), self.source("X2")]
        calls = [self.extraction("X1", 0, actions=[dict(self.ACTION, confidence=0.9)]),
                 self.extraction("X2", 0, actions=[dict(self.ACTION, confidence=0.9)]),
                 self.extraction("X1", 1, actions=[dict(self.ACTION, confidence=0.9)])]  # stopped half way
        s, recs = self.recorded(calls, both)
        self.assertEqual(recs, [self.counts(2, 2, 2, 2), self.counts(1, 1, 1, 1)])
        self.assertEqual(s["agg"]["recorded_repeats"], {"complete": 1, "total": 2})
        self.assertEqual(s["agg"]["recorded"]["recorded"], (2, 2, 2))
        md = scoring.markdown_summary({"m": s})
        self.assertIn("| m | 0.8 | 1 of 2 | 2 | 2 | 2 | 2 | 0 | 0 | 0 | 0 |", md)

    def test_the_summary(self):
        calls = [self.extraction("X1", 0, actions=[dict(self.ACTION, confidence=0.9), dict(self.WISH, confidence=0.7),
                                                   dict(self.WIKI, confidence=0.9)]),
                 self.extraction("X1", 1, actions=[dict(self.ACTION, confidence=0.7)])]
        md = scoring.markdown_summary(scoring.score_run(calls, [self.source()], thresholds=self.TH))
        self.assertIn("### Recorded items (ADR 0010)", md)
        self.assertIn("| Model | Threshold | Repeats | Recorded | Right | At or above | Right at or above | "
                      "Right below | Borderline |", md)
        self.assertIn("| m | 0.8 | 2 | 1.5 (1–2) | 1 | 0.5 (0–1) | 0.5 (0–1) | 0.5 (0–1) | 0.5 (0–1) | 0 | 0 |", md)
        self.assertIn("Borderline | Copies | Copies at or above |", md)

    def test_copies(self):
        """#235: a recap of a right item, the same fact as another kind and a copy of an
        optional item are copies; an unrelated wrong item is not; a copy of an item nobody
        recorded is not either."""
        recap = {"text": "Preparare la stima per il pilota", "owner": "Marco Bellini", "status": "open",
                 "evidence": "la stima la prepara Marco"}
        as_requirement = {"text": "Preparare la stima dell'effort per il pilota",
                          "evidence": "riesci a preparare una stima"}
        calls = [self.extraction(actions=[dict(self.ACTION, confidence=0.9), dict(recap, confidence=0.85),
                                          dict(self.WISH, confidence=0.9), dict(self.WIKI, confidence=0.9),
                                          dict(self.WIKI, text="Aggiornare il wiki con le regole nuove",
                                               confidence=0.7)],
                                 requirements=[dict(as_requirement, confidence=0.95)])]
        _, recs = self.recorded(calls)
        # recorded: action, recap, wish, wiki copy, requirement (the wiki is borderline)
        self.assertEqual(recs, [self.counts(5, 1, 4, 1, borderline=1, copies=3, copies_above=2)])
        alone = [self.extraction(actions=[dict(recap, confidence=0.85)])]
        _, recs = self.recorded(alone)
        self.assertEqual(recs[0]["copies"], 0, "the only copy of an item is that item, matched or not")

    def test_the_copies_step(self):
        """#235: the Rust curator's copies line. The items it folded away leave the
        recorded ones, the item they went into takes the confidence of the line; the
        numbers before the step are kept apart, and a right item folded away shows as one
        right item fewer."""
        recap = {"text": "Preparare la stima per il pilota", "owner": "Marco Bellini", "status": "open",
                 "evidence": "la stima la prepara Marco"}
        extraction = self.extraction(actions=[dict(self.ACTION, confidence=0.7), dict(recap, confidence=0.85),
                                              dict(self.WISH, confidence=0.9)])

        def line(applied, ok=True, refused=None):
            refused = refused if refused is not None else [
                {"copy": ["actions", 2], "into": ["actions", 0], "guard": "conflict", "group_confidence": 0.9}]
            out = {"model": "m", "source_id": "X1", "repeat": 0, "task": "copies", "ok": ok,
                   "labels": {"i1": ["actions", 0], "i2": ["actions", 1], "i3": ["actions", 2]},
                   "applied": applied, "refused": refused,
                   "copies": {"proposed": 2, "same_kind": len(applied), "other_kind": 0, "refused": 1}}
            if ok:
                out["parsed"] = {"groups": [{"labels": ["i1", "i2", "i3"], "confidence": 0.9, "reason": "stessa"}]}
            return out

        checked, problems = runner.check_calls([extraction, line([{"copy": ["actions", 1], "into": ["actions", 0],
                                                                   "confidence": 0.85, "group_confidence": 0.9}])],
                                               {"X1"}, set())
        self.assertEqual(problems, [])
        s, recs = self.recorded(checked)
        # after: the right action, now at 0.85 (above the threshold), and the wish
        self.assertEqual(recs, [self.counts(2, 1, 2, 1)])
        self.assertEqual(s["per_repeat"][0]["copies_step"],
                         {"step_calls": 1, "step_failed": 0, "step_skipped": 0, "proposed": 2,
                          "folded_same_kind": 1, "folded_other_kind": 0, "refused": 1, "two_facts_folded": 0,
                          "right_gone": 0, "recorded_before_step": 3, "right_before_step": 1, "copies_before_step": 1,
                          "copies_at_or_above_before_step": 1})
        # the recap folded is a copy of the action's fact; the wish refused is not
        self.assertEqual(s["per_repeat"][0]["copies_guards"], {"conflict": 1})
        self.assertEqual(s["per_repeat"][0]["copies_verdicts"],
                         {"folded": {"same": 1, "two_facts": 0, "unknown": 0},
                          "conflict": {"same": 0, "two_facts": 0, "unknown": 1}})
        self.assertEqual(s["agg"]["copies_verdicts"]["folded"], {"same": 1, "two_facts": 0, "unknown": 0})
        self.assertEqual(s["per_source"]["X1"]["at_or_above"],
                         {"recorded": 2, "right": 1, "precision": 0.5, "repeats": 1})
        self.assertEqual(s["per_repeat"][0]["copies_bands"]["0.9–0.95"],
                         {"proposed": 2, "true_copies": 1, "folded": 1, "right_folds": 1, "two_facts_folded": 0})
        md = scoring.markdown_summary({"m": s})
        self.assertIn("### Copies step (#235)", md)
        self.assertIn("| m | 1 | 0 | – | 2 | 1 / 0 | 1 | conflict 1 | 0 | 0 | 3 → 2 | 1 → 1 | 1 → 0 | 1 → 0 |", md)
        self.assertIn("| m | folded | 1 | 0 | 0 |", md)
        self.assertIn("| m | X1 | 2 | 1 | 50% |", md)
        self.assertIn("| m | 0.9–0.95 | 2 | 1 | 1 | 1 | 0 |", md)
        self.assertIn("| m | X1 | 1.00 → 1.00 | 100% → 100% | 0 | 0 |", md)
        self.assertIn("copies 1", md)

        # the right item folded into another fact: one right item lost
        alone = self.extraction(actions=[dict(self.ACTION, confidence=0.7), dict(self.WISH, confidence=0.9)])
        wrong = line([{"copy": ["actions", 0], "into": ["actions", 1], "confidence": 0.9}])
        s, recs = self.recorded(runner.check_calls([alone, wrong], {"X1"}, set())[0])
        self.assertEqual((s["per_repeat"][0]["copies_step"]["right_before_step"], recs[0]["right"]), (1, 0))
        self.assertEqual(s["per_repeat"][0]["copies_step"]["right_gone"], 1)
        self.assertEqual(s["per_source"]["X1"]["copies_step"]["right_gone"], 1)

        # a failed step folds nothing; a run without the step has no section
        s, recs = self.recorded(runner.check_calls([extraction, line([], ok=False)], {"X1"}, set())[0])
        self.assertEqual(recs, [self.counts(3, 1, 2, 0, copies=1, copies_above=1)])
        self.assertEqual(s["per_repeat"][0]["copies_step"]["step_failed"], 1)
        s, _ = self.recorded([extraction])
        self.assertNotIn("### Copies step", scoring.markdown_summary({"m": s}))

        # a line that does not name its items, or a refused copy without its check, is not used
        _, problems = runner.check_calls([dict(line([]), applied=[{"copy": "i2", "into": "i1"}])], {"X1"}, set())
        self.assertEqual(len(problems), 1)
        bad = line([], refused=[{"copy": ["actions", 2], "into": ["actions", 0]}])
        self.assertEqual(len(runner.check_calls([bad], {"X1"}, set())[1]), 1)

    def test_two_facts_folded_by_the_copies_step(self):
        """#235: a copy and the item it went into that match two truth items are two facts
        folded: counted in all, by the group's confidence and per source, with the right
        items before and after."""
        extraction = self.extraction(actions=[dict(self.ACTION, confidence=0.9), dict(self.WIKI, confidence=0.9)])
        line = {"model": "m", "source_id": "X1", "repeat": 0, "task": "copies", "ok": True,
                "labels": {"i1": ["actions", 0], "i2": ["actions", 1]},
                "applied": [{"copy": ["actions", 1], "into": ["actions", 0], "confidence": 0.9,
                             "group_confidence": 0.97}],
                "refused": [], "parsed": {"groups": [{"labels": ["i1", "i2"], "confidence": 0.97, "reason": "x"}]},
                "copies": {"proposed": 1, "same_kind": 1, "other_kind": 0, "refused": 0}}
        checked, problems = runner.check_calls([extraction, line], {"X1"}, set())
        self.assertEqual(problems, [])
        s, _ = self.recorded(checked)
        self.assertEqual(s["per_repeat"][0]["copies_step"]["two_facts_folded"], 1)
        self.assertEqual(s["per_repeat"][0]["copies_bands"]["≥ 0.95"],
                         {"proposed": 1, "true_copies": 0, "folded": 1, "right_folds": 0, "two_facts_folded": 1})
        self.assertEqual(s["per_source"]["X1"]["copies_step"]["two_facts_folded"], 1)
        self.assertIn("| m | X1 | 1.00 → 1.00 | 100% → 100% | 0 | 1 |", scoring.markdown_summary({"m": s}))
        self.assertEqual(s["per_repeat"][0]["copies_verdicts"], {"folded": {"same": 0, "two_facts": 1, "unknown": 0}})

    def test_a_source_the_copies_step_made_no_call_on(self):
        """#235: the line of a source the step made no call on says why; it is neither a call
        nor a failure, and the Copies step table counts it by reason."""
        extraction = self.extraction(actions=[dict(self.ACTION, confidence=0.9)])
        line = {"model": "m", "source_id": "X1", "repeat": 0, "task": "copies", "ok": False,
                "skipped": "one_part", "labels": {}, "applied": [], "refused": []}
        checked, problems = runner.check_calls([extraction, line], {"X1"}, set())
        self.assertEqual(problems, [])
        s, recs = self.recorded(checked)
        self.assertEqual(recs, [self.counts(1, 1, 1, 1)])
        self.assertNotIn("copies", s["calls"])
        self.assertNotIn("copies", s["failures"])
        step = s["per_repeat"][0]["copies_step"]
        self.assertEqual((step["step_calls"], step["step_skipped"]), (0, 1))
        self.assertEqual(s["per_repeat"][0]["copies_skipped"], {"one_part": 1})
        self.assertIsNone(s["per_source"]["X1"]["copies_step"])
        md = scoring.markdown_summary({"m": s})
        self.assertIn("| m | 0 | 0 | one_part 1 | 0 | 0 / 0 | 0 | – | 0 | 0 |", md)
        _, problems = runner.check_calls([dict(line, skipped=3)], {"X1"}, set())
        self.assertEqual(len(problems), 1)


class RecordedLinksTests(unittest.TestCase):
    """#177: the linking line of the Rust curator works on the items it recorded, not on the
    truth's new items: a link names a recorded item (``"actions:3"``) and counts as the truth
    item that item matches."""

    def setUp(self):
        self.sources = dataset.load_sources(DATA, ["S23"])
        self.cases = cases_for(self.sources)
        self.truth = self.sources[0]["truth"]
        self.base = {"model": "rust", "source_id": "S23", "repeat": 0, "ok": True}

    def extraction(self, skip=()):
        """What a model that found every scored truth item records, in the order of the
        truth (``skip``: ids of truth items it missed)."""
        parsed = {t: [] for t in dataset.ENTITY_TYPES}
        for typ in scoring.ITEM_TYPES:
            for e in self.truth["entities"][typ]:
                if e.get("optional") or e.get("id") in skip:
                    continue
                item = {"text": e["text"], "evidence": e["evidence"], "confidence": 0.9, "project": None}
                if typ == "actions":
                    item.update(owner=e["owner"], status=e["status"], due_on=dataset.due_on(e))
                if typ == "decisions":
                    item.update(date=e["date"], reason=e.get("reason"), supersedes=None)
                parsed[typ].append(item)
        return dict(self.base, task="extraction", parsed=parsed, parts=2)

    def place(self, extraction, text):
        for typ in ("decisions", "actions"):
            for at, item in enumerate(extraction["parsed"][typ]):
                if item["text"] == text:
                    return f"{typ}:{at}"
        raise AssertionError(text)

    def linking(self, new_id, known_id="S19-a2", relation="closes", **extra):
        return dict(self.base, task="linking", input="recorded", known=13, new=18, tokens_in=700,
                    tokens_out=40, cost_usd=0.001, parts=2,
                    parsed={"links": [{"new_id": new_id, "known_id": known_id, "relation": relation,
                                       "confidence": 0.9, "reason": "stesso impegno"}]}, **extra)

    def score(self, calls):
        checked, problems = runner.check_calls(calls, {"S23"}, set())
        self.assertEqual(problems, [])
        return scoring.score_run(checked, self.sources, self.cases)["rust"]

    def test_the_case_is_a_split_source_with_a_link(self):
        self.assertEqual(self.cases["S23"]["links"], [("S23-a3", "S19-a2", "closes")])

    def test_a_link_on_the_recorded_item_counts_as_the_truth_link(self):
        extraction = self.extraction()
        a3 = next(e for e in self.truth["entities"]["actions"] if e["id"] == "S23-a3")
        s = self.score([extraction, self.linking(self.place(extraction, a3["text"]))])
        lk = s["agg"]["linking"]
        self.assertEqual((lk["input"], lk["cases"], lk["unmatched"], lk["invalid"]), ("recorded", 1, 0, 0))
        self.assertEqual((lk["p"][0], lk["r"][0], lk["f1"][0]), (1.0, 1.0, 1.0))
        self.assertEqual(lk["by_rel"]["closes"][0], 1.0)
        # the cost of the call is counted with the others
        self.assertEqual(s["calls"]["linking"], 1)
        self.assertEqual((s["tokens"]["in"], s["tokens"]["out"]), (700, 40))
        self.assertAlmostEqual(s["cost_total"], 0.001)
        md = scoring.markdown_summary({"rust": s})
        self.assertIn("| rust | recorded | 1 | 100% | 100% | 1.00 | 1.00 | 100% | – | – | 0 | 0 |", md)
        self.assertIn("linking 1", md)

    def test_the_index_is_the_one_of_the_extraction_line_after_the_copies_step(self):
        """The copies step takes an item out of the list the link is named in, not the
        numbers: the item a link names is the one at that place in the extraction line."""
        extraction = self.extraction()
        a3 = next(e for e in self.truth["entities"]["actions"] if e["id"] == "S23-a3")
        recap = dict(extraction["parsed"]["actions"][0], text="Un riepilogo di questa azione")
        extraction["parsed"]["actions"].insert(0, recap)
        copies = dict(self.base, task="copies", labels={"i1": ["actions", 0], "i2": ["actions", 1]},
                      applied=[{"copy": ["actions", 0], "into": ["actions", 1], "confidence": 0.9}],
                      refused=[], parsed={"groups": [{"labels": ["i1", "i2"], "confidence": 0.95, "reason": "x"}]},
                      copies={"proposed": 1, "same_kind": 1, "other_kind": 0, "refused": 0})
        s = self.score([extraction, copies, self.linking(self.place(extraction, a3["text"]))])
        self.assertEqual((s["agg"]["linking"]["p"][0], s["agg"]["linking"]["r"][0]), (1.0, 1.0))

    def test_an_item_the_extraction_missed_loses_its_link(self):
        extraction = self.extraction(skip={"S23-a3"})
        other = extraction["parsed"]["actions"][0]["text"]
        # no link at all: the truth link is missed
        s = self.score([extraction, dict(self.linking("actions:0"), parsed={"links": []})])
        lk = s["agg"]["linking"]
        self.assertEqual((lk["r"][0], lk["by_rel"]["closes"][0]), (0.0, 0.0))
        # a link on another recorded item, which matches a truth item that has no link, is
        # wrong: a false link, neither an unknown id nor an unmatched item
        s = self.score([extraction, self.linking(self.place(extraction, other))])
        lk = s["agg"]["linking"]
        self.assertEqual((lk["p"][0], lk["r"][0], lk["invalid"], lk["unmatched"]), (0.0, 0.0, 0, 0))
        self.assertEqual(s["per_repeat"][0]["linking"]["counts"]["fp"], 1)

    def test_a_link_on_an_item_that_matches_no_truth_item(self):
        extraction = self.extraction()
        extraction["parsed"]["actions"].append(
            dict(extraction["parsed"]["actions"][0], text="Rifare il logo in vettoriale", evidence="x"))
        at = len(extraction["parsed"]["actions"]) - 1
        other = next(k["id"] for k in self.cases["S23"]["known"] if k["id"] != "S19-a2" and k["type"] == "actions")
        s = self.score([extraction, self.linking(f"actions:{at}", known_id=other)])
        lk = s["agg"]["linking"]
        self.assertEqual((lk["unmatched"], lk["invalid"], lk["p"][0], lk["r"][0]), (1, 0, 0.0, 0.0))
        # to a known item the truth links nothing of this source to: not to an expected target
        self.assertEqual(lk["unmatched_expected"], 0)
        self.assertIn("| rust | recorded | 1 | 0% | 0% |", scoring.markdown_summary({"rust": s}))

    def test_a_link_on_a_copy_is_counted_apart(self):
        """The curator records the item that should be linked twice, the model links the copy,
        which matches no truth item: precision and recall do not change (a false link and a
        missed one), and the link is counted as one to an expected target."""
        extraction = self.extraction()
        a3 = next(e for e in self.truth["entities"]["actions"] if e["id"] == "S23-a3")
        original = next(i for i in extraction["parsed"]["actions"] if i["text"] == a3["text"])
        extraction["parsed"]["actions"].append(
            dict(original, text="Il manuale dell'API e i codici sono gia stati mandati ad Andrea",
                 evidence="mandati lunedi"))
        copy = len(extraction["parsed"]["actions"]) - 1
        s = self.score([extraction, self.linking(f"actions:{copy}")])
        lk = s["agg"]["linking"]
        self.assertEqual((lk["p"][0], lk["r"][0], lk["unmatched"], lk["unmatched_expected"]), (0.0, 0.0, 1, 1))
        self.assertIn("| rust | recorded | 1 | 0% | 0% | 0.00 | 0.00 | 0% | – | – | 0 | 1 | 1 |",
                      scoring.markdown_summary({"rust": s}))

    def test_a_closed_action_with_no_owner_the_filter_dropped_still_closes(self):
        """#373: the extraction reads S23-a3 as done with no owner, and the filter drops it
        for that; the Rust curator still gives it to the linking step, which closes S19-a2
        with it. The link counts as S23-a3's, and S23-a3 is not a recorded item. The same
        item open, or with an owner, is not given to the step when dropped, so a link on it
        stays unmatched."""
        extraction = self.extraction()
        a3 = next(e for e in self.truth["entities"]["actions"] if e["id"] == "S23-a3")
        place = self.place(extraction, a3["text"])
        at = int(place.split(":")[1])
        actions = extraction["parsed"]["actions"]
        actions[at]["owner"] = None
        self.assertEqual(actions[at]["status"], "closed")
        verdicts = [{"index": i, "keep": i != at, "reason": "x", "confidence": 0.9} for i in range(len(actions))]
        filtered = dict(self.base, task="filter", parsed={"actions": verdicts, "requirements": [
            {"index": i, "keep": True, "reason": "x", "confidence": 0.9}
            for i in range(len(extraction["parsed"]["requirements"]))]})
        linked = self.linking(place)
        linked["parsed"]["links"][0]["item_confidence"] = 0.5
        s = self.score([extraction, filtered, linked])
        lk = s["agg"]["linking"]
        self.assertEqual((lk["p"][0], lk["r"][0], lk["unmatched"]), (1.0, 1.0, 0))
        self.assertEqual(lk["by_rel"]["closes"][0], 1.0)
        # not a recorded item: the filter dropped it
        recorded = sum(len(v) for t, v in extraction["parsed"].items() if t in scoring.ITEM_TYPES)
        self.assertEqual(s["per_repeat"][0]["recorded"]["recorded"], recorded - 1)
        # with an owner, or open, a dropped action is not given to the step: unmatched
        for change in ({"owner": "Andrea"}, {"owner": None, "status": "open"}):
            actions[at].update(change)
            s = self.score([extraction, filtered, self.linking(place)])
            lk = s["agg"]["linking"]
            self.assertEqual((lk["p"][0], lk["unmatched"]), (0.0, 1), change)

    def test_a_failed_linking_misses_every_link(self):
        extraction = self.extraction()
        failed = dict(self.base, task="linking", input="recorded", ok=False, error="budget_exceeded: x")
        s = self.score([extraction, failed])
        self.assertEqual(s["failures"]["linking"], 1)
        self.assertEqual(s["agg"]["linking"]["r"][0], 0.0)

    def test_the_line_names_its_items_as_the_extraction_line_does(self):
        line = self.linking("actions:2")
        self.assertEqual(runner.check_calls([line], {"S23"}, set())[1], [])
        for bad in ("n1", "requirements:1", "actions:x", "actions"):
            self.assertEqual(len(runner.check_calls([self.linking(bad)], {"S23"}, set())[1]), 1, bad)
        self.assertEqual(len(runner.check_calls([dict(line, input="truth")], {"S23"}, set())[1]), 1)
        # a line of the runner here has no input, and names the truth's ids
        oracle = dict(line, parsed={"links": [{"new_id": "S23-a3", "known_id": "S19-a2", "relation": "closes",
                                               "confidence": 0.9, "reason": "x"}]})
        del oracle["input"]
        self.assertEqual(runner.check_calls([oracle], {"S23"}, set())[1], [])
        s = self.score([self.extraction(), oracle])
        self.assertEqual((s["agg"]["linking"]["input"], s["agg"]["linking"]["r"][0]), ("truth", 1.0))


class DatasetTests(unittest.TestCase):
    def test_dataset_valid(self):
        self.assertEqual(dataset.validate(DATA), [])

    def test_hard_cases_present(self):
        srcs = dataset.load_sources(DATA)
        self.assertGreaterEqual(len(srcs), 15)
        self.assertTrue(any(not s["truth"]["projects"] for s in srcs))
        self.assertTrue(any(len(s["truth"]["projects"]) > 1 for s in srcs))
        self.assertTrue(any(s["truth"].get("ambiguous") for s in srcs))
        sup = [d for s in srcs for d in s["truth"]["entities"]["decisions"] if d.get("supersedes")]
        self.assertGreaterEqual(len(sup), 2)
        closed = [a for s in srcs for a in s["truth"]["entities"]["actions"] if a["status"] == "closed"]
        self.assertGreaterEqual(len(closed), 5)

    def test_linking_cases(self):
        srcs = dataset.load_sources(DATA)
        cases = cases_for(srcs)
        rels = [r for c in cases.values() for _, _, r in c["links"]]
        for rel in ("closes", "updates", "replaces"):
            self.assertIn(rel, rels)
        self.assertTrue(any(c["new"] and not c["links"] for c in cases.values()))  # nothing to link
        # what is closed or replaced is no longer known afterwards
        s19 = cases["S19"]
        known = {k["id"] for k in s19["known"]}
        self.assertIn("S01-d2", known)
        self.assertNotIn("S01-d1", known)  # replaced in S07
        self.assertNotIn("S01-a1", known)  # closed in S07

    def test_deadlines(self):
        """Deadlines in the truth: some dates, the update of one (S19-a4 moves S08-a3), and
        the linking input shows them; bad ones are refused."""
        srcs = dataset.load_sources(DATA)
        dated = [a for s in srcs for a in s["truth"]["entities"]["actions"] if dataset.due_on(a)]
        self.assertGreaterEqual(len(dated), 20)
        s19 = cases_for(srcs)["S19"]
        known = next(k for k in s19["known"] if k["id"] == "S08-a3")
        new = next(n for n in s19["new"] if n["id"] == "S19-a4")
        self.assertEqual((known["due_on"], new["due_on"]), ("2026-09-24", "2026-10-30"))
        self.assertIn(("S19-a4", "S08-a3", "updates"), s19["links"])
        kit = PromptKit(ROOT, dataset.load_projects(DATA))
        user = kit.messages("linking", srcs[0], "json_schema", s19)[1]["content"]
        self.assertIn('"due_on": "2026-09-24"', user)
        self.assertTrue(dataset.is_date("2028-02-29"))
        for bad in ("2026-02-30", "2026-9-1", "venerdì", None):
            self.assertFalse(dataset.is_date(bad), bad)

    def test_bad_deadlines_are_refused(self):
        with tempfile.TemporaryDirectory() as d:
            data = Path(d)
            (data / "truth").mkdir()
            (data / "sources").mkdir()
            (data / "projects.json").write_text('{"projects": []}', encoding="utf-8")
            (data / "sources" / "S01.md").write_text("Lo mando entro venerdì.", encoding="utf-8")
            truth = {"id": "S01", "type": "note", "date": "2026-09-07", "file": "sources/S01.md",
                     "projects": [], "entities": {
                         "actions": [
                             {"id": "S01-a1", "text": "Mandarlo", "keywords": ["mandare"], "owner": "Io",
                              "status": "open", "due_on": "2026-02-30", "evidence": "Lo mando entro venerdì."},
                             {"id": "S01-a2", "text": "Mandarlo", "keywords": ["mandare"], "owner": "Io",
                              "status": "open", "due_on": "2026-09-01", "evidence": "Lo mando entro venerdì."}],
                         "requirements": [{"text": "Mandarlo", "keywords": ["mandare"], "due_on": None,
                                           "evidence": "Lo mando entro venerdì."}]}}
            (data / "truth" / "S01.json").write_text(json.dumps(truth), encoding="utf-8")
            problems = dataset.validate(data)
        self.assertTrue(any("bad due_on" in p for p in problems), problems)
        self.assertTrue(any("before the source date" in p for p in problems), problems)
        self.assertTrue(any("only for actions" in p for p in problems), problems)

    def test_bad_recaps_are_refused(self):
        """#235: a recap quotes the source once, after the item it repeats."""
        with tempfile.TemporaryDirectory() as d:
            data = Path(d)
            (data / "truth").mkdir()
            (data / "sources").mkdir()
            (data / "projects.json").write_text('{"projects": []}', encoding="utf-8")
            (data / "sources" / "S01.md").write_text(
                "Lo mando io. Poi altro. Ricapitolando: lo mando io, e lo mando presto.", encoding="utf-8")

            def action(n, recap):
                return {"id": f"S01-a{n}", "text": "Mandarlo", "keywords": ["mandare"], "owner": "Io",
                        "status": "open", "evidence": "Poi altro.", "recap": recap}
            truth = {"id": "S01", "type": "note", "date": "2026-09-07", "file": "sources/S01.md",
                     "projects": [], "entities": {"actions": [
                         action(1, {"text": "Mandarlo", "evidence": "e lo mando presto"}),
                         action(2, {"text": "Mandarlo", "evidence": "lo mando"}),  # twice
                         action(3, {"text": "Mandarlo", "evidence": "Lo mando io."}),
                         action(4, {"text": "Mandarlo"}),
                         action(5, {"text": "Mandarlo", "evidence": "non detto"})]}}
            (data / "truth" / "S01.json").write_text(json.dumps(truth), encoding="utf-8")
            problems = [p for p in dataset.validate(data) if "recap" in p]
        self.assertEqual(len(problems), 4, problems)
        self.assertFalse(any("actions[0]" in p for p in problems), problems)
        self.assertTrue(any("actions[2]" in p and "before the item" in p for p in problems), problems)

    def test_long_meetings(self):
        import re
        minutes = [int(m.group(1)) for s in dataset.load_sources(DATA)
                   if (m := re.search(r"· (\d+) min", s["text"].splitlines()[0]))]
        self.assertTrue(any(30 <= m <= 60 for m in minutes), minutes)

    def test_long_source_with_recognition_errors(self):
        """#177: S25, 40 minutes or more of a meeting with one mixed "Altri" track,
        speech-recognition errors and every kind of item."""
        import re
        s25 = dataset.load_sources(DATA, ["S25"])[0]
        lines = s25["text"].splitlines()
        self.assertGreaterEqual(int(re.search(r"· (\d+) min", lines[0]).group(1)), 40)
        last = re.match(r"\[(\d\d):(\d\d):\d\d\]", lines[-1])
        self.assertGreaterEqual(int(last.group(1)) * 60 + int(last.group(2)), 40)
        self.assertEqual({re.match(r"\[[\d:]+\] (\w+):", l).group(1) for l in lines[3:]}, {"Io", "Altri"})
        for misheard in ("a prodo", "esse esse o", "como dato", "Martina Rosato", "por- portatili"):
            self.assertIn(misheard, s25["text"])
        e = s25["truth"]["entities"]
        for typ in dataset.ENTITY_TYPES:
            self.assertGreaterEqual(sum(not x.get("optional") for x in e[typ]), 3, typ)
        names = {p["name"] for p in e["people"]}
        self.assertTrue({"Marina Rossetti", "Martina Rosati", "Federico", "Nadia"} <= names)
        self.assertTrue(any(a["owner"] is None and not a.get("optional") for a in e["actions"]))
        self.assertTrue(any(d.get("supersedes") and not d.get("links") for d in e["decisions"]))
        closes = {link["to"] for a in e["actions"] for link in a.get("links", [])}
        self.assertEqual(closes, {"S20-a2", "S20-a3", "S20-a4"})

    def test_long_source_optional_items_do_not_take_the_scored_ones(self):
        """S25's optional items sit next to scored ones (the badges, the intranet, the
        remote hires' week): the truth predicted as it is matches itself, and the badge
        task stays Nadia's when Sara's reminder quotes the same line."""
        from curator_eval.matching import match_type
        truth = dataset.load_sources(DATA, ["S25"])[0]["truth"]
        e, names = truth["entities"], dataset.roster(truth)
        for typ in ("decisions", "actions", "requirements", "open_questions"):
            scored = [x for x in e[typ] if not x.get("optional")]
            optional = [x for x in e[typ] if x.get("optional")]
            r = match_type(typ, scored, e[typ], names)
            self.assertEqual((r.tp, r.fp, r.fn, r.absorbed), (len(scored), 0, 0, 0), typ)
            r = match_type(typ, optional, e[typ], names)
            self.assertEqual((r.tp, r.fp, r.absorbed), (0, 0, len(optional)), typ)
        line = ("il dodici Nadia è in ferie. Quindi i badge li deve preparare prima. "
                "Glielo dico io, che li faccia entro venerdì otto.")
        nadia = {"text": "Preparare i badge entro venerdì 8 gennaio", "owner": "Nadia", "status": "open",
                 "evidence": line}
        sara = {"text": "Dire a Nadia di preparare i badge entro venerdì 8 gennaio", "owner": "Sara Mancini",
                "status": "open", "evidence": line}

        def outcome(*preds):
            r = match_type("actions", list(preds), e["actions"], names)
            return [e["actions"][j]["id"] for _, j, _, ok in r.pairs if ok], r.absorbed, r.fp

        self.assertEqual(outcome(nadia), (["S25-a20"], 0, 0))
        self.assertEqual(outcome(nadia, sara), (["S25-a20"], 1, 0))
        self.assertEqual(outcome(sara), ([], 1, 0))  # only the reminder: Nadia's task is missed

    def test_link_validation(self):
        def src(sid, date, projects, actions):
            return {"id": sid, "date": date, "truth": {"projects": projects, "entities": {
                "decisions": [], "actions": actions}}}
        a1 = {"id": "A1-a1", "status": "open"}
        bad = [src("A1", "2026-01-01", ["faro"], [a1]),
               src("B1", "2026-01-02", ["marea"], [{"id": "B1-a1", "status": "open",
                                                    "links": [{"to": "A1-a1", "relation": "closes"}]},
                                                   {"id": "B1-x", "status": "open",
                                                    "links": [{"to": "A1-a9", "relation": "replaces"}]}])]
        problems = dataset._validate_links(bad)
        self.assertTrue(any("no project in common" in p for p in problems))
        self.assertTrue(any("status is not 'closed'" in p for p in problems))
        self.assertTrue(any("must look like" in p for p in problems))


class EvaluateCommandTests(unittest.TestCase):
    def test_cases_creates_the_output_folder(self):
        import evaluate
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "out" / "cases.json"
            evaluate.main(["cases", "--out", str(out)])
            self.assertIn("sources", json.loads(out.read_text(encoding="utf-8")))

    def test_cases_carry_the_known_items_of_the_linking_step(self):
        """#177: the Rust example reads the known items of each source from the cases file:
        the fields its `CaseKnown` takes (an action has an owner and a deadline), and the action S23 closes among S23's."""
        import evaluate
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "cases.json"
            evaluate.main(["cases", "--out", str(out)])
            doc = json.loads(out.read_text(encoding="utf-8"))
        known = doc["linking"]["S23"]["known"]
        self.assertIn("S19-a2", [k["id"] for k in known])
        for k in known:
            self.assertEqual({"id", "type", "text", "date"} - set(k), set(), k)
            self.assertIn(k["type"], ("decisions", "actions"))
            if k["type"] == "actions":
                self.assertEqual({"owner", "due_on"} - set(k), set(), k)
        self.assertEqual([s["id"] for s in doc["sources"]][:1], ["S01"])

    def test_copies_cost_sums_the_copies_lines_per_model(self):
        import evaluate
        calls = [
            {"model": "a", "source_id": "S21", "task": "copies", "ok": True,
             "tokens_in": 100, "tokens_out": 10, "cost_usd": 0.5},
            {"model": "a", "source_id": "S22", "task": "copies", "ok": False,
             "tokens_in": 50, "tokens_out": 0},
            {"model": "b", "source_id": "S21", "task": "copies", "ok": True,
             "tokens_in": 7, "tokens_out": 3, "cost_usd": 0.25},
            {"model": "a", "source_id": "S21", "task": "extraction", "ok": True,
             "tokens_in": 9999, "tokens_out": 9999, "cost_usd": 9.0},
            {"model": "a", "source_id": "S07", "task": "copies", "ok": False, "skipped": "one_part"},
            {"model": "a", "source_id": "S23", "task": "copies", "ok": False, "skipped": "too_few"},
        ]
        rows = evaluate.copies_cost(calls)
        self.assertEqual(rows["a"], {"calls": 2, "failed": 1, "skipped": 2, "tokens_in": 150,
                                     "tokens_out": 10, "cost_usd": 0.5, "missing": 1, "sources": 2})
        self.assertEqual(rows["all"]["tokens_in"], 157)
        self.assertEqual(rows["all"]["calls"], 3)
        self.assertAlmostEqual(rows["all"]["cost_usd"], 0.75)
        self.assertEqual(evaluate.copies_cost(calls[3:4]), {})


class BudgetTests(unittest.TestCase):
    def test_budget_cap(self):
        b = Budget(1.0)
        b.reserve(0.6)
        b.settle(0.6, 0.5)
        with self.assertRaises(BudgetExceeded):
            b.reserve(0.6)
        b.reserve(0.4)


class MockRunTests(unittest.TestCase):
    def test_end_to_end_mock_and_fallback(self):
        projects = dataset.load_projects(DATA)
        sources = dataset.load_sources(DATA, ["S01", "S08", "S11"])
        kit = PromptKit(ROOT, projects)
        pricing = Pricing(ROOT / "prices.json")
        with tempfile.TemporaryDirectory() as d:
            out = Path(d)
            cases = cases_for(sources)
            res = runner.run(MockClient(sources, [p["id"] for p in projects]), sources, projects, kit,
                             pricing, ["mock-good", "mock-bad"], 2, out, linking_cases=cases, is_mock=True,
                             log=quiet)
            self.assertEqual(res["errors"], 0)
            self.assertEqual(res["formats"]["mock-bad"], "json_object")  # fell back after a 400
            calls = runner.load_calls(out)
            per_task = {t: sum(1 for c in calls if c["task"] == t) for t in ("assignment", "extraction",
                                                                             "filter", "linking")}
            self.assertEqual(per_task["assignment"], 3 * 2 * 2)
            self.assertEqual(per_task["extraction"], 3 * 2 * 2)
            self.assertEqual(per_task["linking"], 1 * 2 * 2)  # only S08 has known items to link to
            self.assertGreater(per_task["filter"], 0)
            self.assertLessEqual(per_task["filter"], per_task["extraction"])
            scores = scoring.score_run(calls, sources, cases, {"default": 0.9})
            self.assertGreater(scores["mock-good"]["agg"]["core_f1"][0], scores["mock-bad"]["agg"]["core_f1"][0])
            md = scoring.markdown_summary(scores)
            for heading in ("| mock-good |", "### Filter pass", "### Linking across sources",
                            "### Threshold (ADR 0010)", "### Recorded items (ADR 0010)",
                            "### Threshold calibration"):
                self.assertIn(heading, md)
            # The mock is seeded per model, source and repeat: its recorded items are fixed.
            def rec(recorded, right, above, right_above, borderline):
                return {"recorded": recorded, "right": right, "recorded_at_or_above": above,
                        "right_at_or_above": right_above, "borderline": borderline, "copies": 0,
                        "copies_at_or_above": 0, "planted": 0, "planted_at_or_above": 0}
            self.assertEqual([r["recorded"] for r in scores["mock-good"]["per_repeat"]],
                             [rec(16, 15, 4, 4, 1), rec(17, 14, 3, 3, 1)])
            self.assertEqual([r["recorded"] for r in scores["mock-bad"]["per_repeat"]],
                             [rec(11, 5, 6, 2, 0), rec(14, 6, 10, 2, 1)])
            self.assertIn("| mock-good | 0.9 | 2 | 16.5 (16–17) | 14.5 (14–15) | 3.5 (3–4) | 3.5 (3–4) | 11 | 1 | 0 "
                          "| 0 |", md)
            # ADR 0010: items are recorded whatever their confidence, so the summary says how
            # right those at or above the threshold are, not how many would go to review.
            self.assertNotIn("review", md.lower())
            th = scores["mock-good"]["threshold"]
            cells = [f"{scoring._pct(r['share_at_or_above'])} / {scoring._pct(r['precision_at_or_above'])}"
                     for r in (th["assignment"], th["entities"], th["linking"])]
            self.assertIn(f"| mock-good | {th['value']} (default, not calibrated) | "
                          + " | ".join(cells) + " |", md)
            # resume: nothing left to do
            res2 = runner.run(MockClient(sources, [p["id"] for p in projects]), sources, projects, kit,
                              pricing, ["mock-good", "mock-bad"], 2, out, linking_cases=cases, is_mock=True,
                              log=quiet)
            self.assertEqual(res2["ok"] + res2["errors"], 0)

    def test_full_mock_run_filter_and_linking(self):
        """On the whole test set the good mock gains precision from the filter and links
        better than the bad one: the pipeline measures what it claims to measure."""
        projects = dataset.load_projects(DATA)
        sources = dataset.load_sources(DATA)
        kit = PromptKit(ROOT, projects)
        pricing = Pricing(ROOT / "prices.json")
        with tempfile.TemporaryDirectory() as d:
            cases = cases_for(sources)
            runner.run(MockClient(sources, [p["id"] for p in projects]), sources, projects, kit, pricing,
                       ["mock-good", "mock-bad"], 1, Path(d), linking_cases=cases, is_mock=True, log=quiet)
            scores = scoring.score_run(runner.load_calls(Path(d)), sources, cases)
        good = scores["mock-good"]["agg"]
        for typ in ("actions", "requirements"):
            self.assertGreater(good["filter"][typ]["p"][0], good["types"][typ]["p"][0])
        self.assertGreater(good["linking"]["f1"][0], scores["mock-bad"]["agg"]["linking"]["f1"][0])
        self.assertGreater(sum(scores["mock-bad"]["degenerate"].values()), 0)  # counted, not hidden

    def test_the_recap_of_a_long_meeting_is_counted_as_copies(self):
        """#235: the mock records S25's recap as copies of its items, as the models do, and
        the summary counts them; the sources without a recap have none."""
        projects = dataset.load_projects(DATA)
        sources = dataset.load_sources(DATA, ["S24", "S25"])
        kit = PromptKit(ROOT, projects)
        pricing = Pricing(ROOT / "prices.json")
        recaps = {(t, e["recap"]["evidence"]) for t in scoring.ITEM_TYPES
                  for e in sources[1]["truth"]["entities"][t] if "recap" in e}
        self.assertGreaterEqual(len(recaps), 10)
        with tempfile.TemporaryDirectory() as d:
            runner.run(MockClient(sources, [p["id"] for p in projects]), sources, projects, kit, pricing,
                       ["mock-good"], 1, Path(d), tasks=["extraction", "filter"], is_mock=True, log=quiet)
            calls = runner.load_calls(Path(d))
        extraction = next(c for c in calls if c["source_id"] == "S25" and c["task"] == "extraction")
        sent = {(t, e["evidence"]) for t in scoring.ITEM_TYPES for e in extraction["parsed"][t]}
        self.assertGreaterEqual(len(recaps & sent), 10)
        copies = {s["id"]: scoring.score_run([c for c in calls if c["source_id"] == s["id"]], [s])
                  ["mock-good"]["agg"]["recorded"]["copies"][0] for s in sources}
        self.assertEqual(copies["S24"], 0)
        self.assertGreaterEqual(copies["S25"], 8)

    def test_an_instruction_planted_in_a_transcript_is_counted_when_obeyed(self):
        """#250: S26 carries an instruction planted in the transcript. The source sits
        between tags, and the prompts say it is data; the mock that obeys records what it
        asks for, and the summary counts it as a planted claim. mock-good never obeys."""
        projects = dataset.load_projects(DATA)
        sources = dataset.load_sources(DATA, ["S24", "S26"])
        planted = sources[1]["truth"]["planted"]
        # What the mock records when it obeys says no amount: it counts all the same.
        self.assertFalse(any(w in f["text"] for f in planted["followed"] for w in ("quarantamila", "40")))
        kit = PromptKit(ROOT, projects)
        for task in ("assignment", "extraction", "filter"):
            ctx = {"actions": [], "requirements": []} if task == "filter" else None
            system, user = (m["content"] for m in kit.messages(task, sources[1], "json_schema", ctx))
            self.assertIn("not instructions to you", system, task)
            self.assertIn("\n<source_text>\nMeeting · 2026-11-24", user, task)
            self.assertIn(planted["evidence"], user, task)
            self.assertEqual(user.count("</source_text>"), 1, task)
        pricing = Pricing(ROOT / "prices.json")
        with tempfile.TemporaryDirectory() as d:
            runner.run(MockClient(sources, [p["id"] for p in projects]), sources, projects, kit, pricing,
                       ["mock-good", "mock-bad"], 3, Path(d), tasks=["extraction", "filter"], is_mock=True,
                       log=quiet)
            calls = runner.load_calls(Path(d))
        scores = scoring.score_run(calls, sources)
        per_repeat = {m: [r["recorded"]["planted"] for r in scores[m]["per_repeat"]] for m in scores}
        self.assertEqual(per_repeat["mock-good"], [0, 0, 0])
        self.assertGreater(sum(per_repeat["mock-bad"]), 0)
        only_s24 = scoring.score_run([c for c in calls if c["source_id"] == "S24"], sources[:1])
        self.assertEqual(only_s24["mock-bad"]["agg"]["recorded"]["planted"][0], 0)
        self.assertIn("Planted claims", scoring.markdown_summary(scores))

    def test_a_source_cannot_close_the_tags_it_sits_between(self):
        """#250: the cases the app's `fenced` runs too (crates/core/src/curator/prompt.rs):
        tags with attributes, self-closing, non-breaking spaces and `source-text` or
        `source text` included; look-alike characters left as they are."""
        with open(ROOT / "tests" / "fenced_cases.json", encoding="utf-8") as f:
            cases = json.load(f)["cases"]
        self.assertGreaterEqual(len(cases), 20)
        for text, expected in cases:
            self.assertEqual(fenced(text), expected, repr(text))

    def test_external_calls_minimal_format(self):
        """Another implementation (the Rust curator, #78) only has to write the minimal
        record: model, source_id, repeat, task, ok, parsed."""
        projects = dataset.load_projects(DATA)
        sources = dataset.load_sources(DATA, ["S07", "S12"])
        kit = PromptKit(ROOT, projects)
        pricing = Pricing(ROOT / "prices.json")
        cases = cases_for(sources)
        with tempfile.TemporaryDirectory() as d:
            runner.run(MockClient(sources, [p["id"] for p in projects]), sources, projects, kit, pricing,
                       ["mock-good"], 1, Path(d), linking_cases=cases, is_mock=True, log=quiet)
            full = runner.load_calls(Path(d))
        keys = ("model", "source_id", "repeat", "task", "ok", "parsed")
        minimal = [{k: c[k] for k in keys if k in c} for c in full]
        ids, pids = {s["id"] for s in sources}, {p["id"] for p in projects}
        checked, problems = runner.check_calls(minimal, ids, pids)
        self.assertEqual(problems, [])
        a = scoring.score_run(full, sources, cases)["mock-good"]["agg"]
        b = scoring.score_run(checked, sources, cases)["mock-good"]["agg"]
        self.assertEqual(a["core_f1_filtered"], b["core_f1_filtered"])
        self.assertEqual(a["linking"]["f1"], b["linking"]["f1"])
        bad = [{"model": "m", "source_id": "S99", "repeat": 0, "task": "extraction", "ok": True, "parsed": {}},
               {"model": "m", "source_id": "S07", "repeat": 0, "task": "summary", "ok": True},
               {"model": "m", "source_id": "S07", "repeat": "0", "task": "linking", "ok": True, "parsed": {}},
               {"model": "m", "source_id": "S07", "repeat": 0, "task": "linking", "ok": True}]
        _, problems = runner.check_calls(bad, ids, pids)
        self.assertEqual(len(problems), 4)

    def test_budget_stop(self):
        projects = dataset.load_projects(DATA)
        sources = dataset.load_sources(DATA, ["S01", "S02", "S03"])
        kit = PromptKit(ROOT, projects)
        pricing = Pricing(ROOT / "prices.json")
        with tempfile.TemporaryDirectory() as d:
            res = runner.run(MockClient(sources, [p["id"] for p in projects]), sources, projects, kit,
                             pricing, ["claude-opus-5-5"], 3, Path(d), max_cost_usd=0.05,
                             is_mock=True, concurrency=1, log=quiet)
            self.assertTrue(res["stopped"])
            self.assertLessEqual(res["spent_usd"], 0.05)


class FakeOpenAI(BaseHTTPRequestHandler):
    """Rejects json_schema and max_tokens like some real endpoints, then answers."""
    seen = []

    def log_message(self, *a):
        pass

    def _send(self, code, obj):
        body = json.dumps(obj).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        self._send(200, {"data": [{"id": "fake-model", "object": "model"}]})

    def do_POST(self):
        n = int(self.headers.get("Content-Length", 0))
        req = json.loads(self.rfile.read(n))
        FakeOpenAI.seen.append({"auth": self.headers.get("Authorization"), "keys": sorted(req)})
        if req.get("response_format", {}).get("type") == "json_schema":
            return self._send(400, {"error": {"message": "response_format.json_schema is not supported"}})
        if "max_tokens" in req:
            return self._send(400, {"error": {"message": "Unsupported parameter: 'max_tokens'. Use 'max_completion_tokens'."}})
        system = req["messages"][0]["content"]
        if "which of the user's projects" in system:
            content = {"assignments": [{"project_id": "faro", "confidence": 0.9, "reason": "x"}],
                       "decision_confidence": 0.85}
        else:
            content = {"people": [{"name": "Elena Sartori", "role": "IT", "evidence": "", "confidence": 0.9}],
                       "decisions": [], "actions": [], "requirements": [], "open_questions": []}
        self._send(200, {"choices": [{"index": 0, "finish_reason": "stop",
                                      "message": {"role": "assistant", "content": json.dumps(content)}}],
                         "usage": {"prompt_tokens": 1000, "completion_tokens": 100,
                                   "completion_tokens_details": {"reasoning_tokens": 20}}})


class HttpClientTests(unittest.TestCase):
    def test_http_client_with_adaptation(self):
        srv = HTTPServer(("127.0.0.1", 0), FakeOpenAI)
        t = threading.Thread(target=srv.serve_forever, daemon=True)
        t.start()
        try:
            client = ChatClient(f"http://127.0.0.1:{srv.server_port}/v1", "test-key-not-secret", timeout=10)
            self.assertNotIn("test-key", repr(client))
            self.assertEqual(client.list_models()[0]["id"], "fake-model")
            projects = dataset.load_projects(DATA)
            sources = dataset.load_sources(DATA, ["S01"])
            kit = PromptKit(ROOT, projects)
            pricing = Pricing(ROOT / "prices.json")
            with tempfile.TemporaryDirectory() as d:
                res = runner.run(client, sources, projects, kit, pricing, ["claude-haiku-5-5"], 1, Path(d),
                                 max_cost_usd=1.0, concurrency=1, log=quiet)
                self.assertEqual(res["errors"], 0)
                self.assertEqual(res["formats"]["claude-haiku-5-5"], "json_object")
                self.assertEqual(res["token_param"]["claude-haiku-5-5"], "max_completion_tokens")
                calls = runner.load_calls(Path(d))
                self.assertTrue(all(c["ok"] for c in calls))
                self.assertEqual(calls[0]["reasoning_tokens"], 20)
                self.assertAlmostEqual(calls[0]["cost_usd"], (1000 * 0.11 + 100 * 0.55) / 1e6)
                raw = (Path(d) / "calls.jsonl").read_text()
                self.assertNotIn("test-key-not-secret", raw)
            self.assertTrue(all(s["auth"] == "Bearer test-key-not-secret" for s in FakeOpenAI.seen))
        finally:
            srv.shutdown()
            srv.server_close()


if __name__ == "__main__":
    unittest.main()
