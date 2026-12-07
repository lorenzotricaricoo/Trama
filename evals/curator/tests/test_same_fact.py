"""#270: the scoring of a model's "same fact, yes or no" answers on the candidate pairs and
of their folds (``curator_eval/same_fact.py``). The answers come from a fake that answers
from the truth. No model, no network."""

import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))

from curator_eval import pairs, same_fact  # noqa: E402

ACTION = {"text": "Preparare la stima dell'effort per il pilota", "owner": "Marco Bellini",
          "status": "open", "evidence": "riesci a preparare una stima"}
RECAP = {"text": "Preparare la stima per il pilota", "owner": "Marco Bellini", "status": "open",
         "evidence": "la stima la prepara Marco"}
WISH = {"text": "Prima o poi rifare il sito", "owner": None, "status": "open", "evidence": "prima o poi"}
CHAIRS = {"text": "Comprare le sedie nuove", "owner": None, "status": "open", "evidence": "le sedie"}
TH = {"default": 0.8}


def source():
    """Two truth actions: the estimate and the website."""
    truth = {"id": "X1", "projects": ["faro"], "entities": {
        "people": [{"name": "Marco Bellini", "aliases": [], "evidence": "Marco"}], "decisions": [],
        "actions": [dict(ACTION, id="X1-a1", keywords=["stima"]),
                    {"id": "X1-a2", "text": "Rifare il sito", "keywords": ["sito"], "owner": None,
                     "status": "open", "evidence": "prima o poi"}],
        "requirements": [], "open_questions": []}}
    return {"id": "X1", "type": "meeting", "date": "2026-10-01", "text": "", "truth": truth}


def line(task, repeat=0, **rest):
    return {"model": "m", "source_id": "X1", "repeat": repeat, "task": task, "ok": True, **rest}


def calls(repeat=0):
    """The recorded run: the estimate, a recap of it at 0.85 (a copy), the wish (the
    website, another truth item) and the chairs (no truth item); the copies step grouped
    nothing."""
    return [
        line("extraction", repeat, parsed={
            "people": [], "decisions": [], "requirements": [], "open_questions": [],
            "actions": [dict(ACTION, confidence=0.9), dict(RECAP, confidence=0.85), dict(WISH, confidence=0.9),
                        dict(CHAIRS, confidence=0.9)]}),
        line("copies", repeat, labels={"i1": ["actions", 0], "i2": ["actions", 1]}, applied=[], refused=[],
             parsed={"groups": []}),
    ]


QUESTIONS = [{"id": "p1", "a": ["actions", 0], "b": ["actions", 1], "text": 0.6, "quote": 0.2},
             {"id": "p2", "a": ["actions", 0], "b": ["actions", 2], "text": 0.4, "quote": 0.0},
             {"id": "p3", "a": ["actions", 0], "b": ["actions", 3], "text": 0.4, "quote": 0.0}]


def truth_answers(recorded, wrong_yes=()):
    """What a fake that answers from the truth says to each question, and "yes" to the
    ids of ``wrong_yes``."""
    latest = {c["task"]: c for c in recorded}
    copies, matched = pairs.source_copies(latest, "X1", source()["truth"], 0.8)
    right, _ = pairs.truth_sets(copies, matched)
    return {"answers": [{"pair": q["id"], "confidence": 0.9,
                         "same_fact": q["id"] in wrong_yes or pairs._pair(q["a"], q["b"]) in right}
                        for q in QUESTIONS]}


def answer_line(parsed, repeat=0, ok=True, cost=0.001):
    out = {"model": "asked", "run_model": "m", "source_id": "X1", "repeat": repeat, "task": "same_fact",
           "cut": 0.4, "batch": 0, "batches": 1, "pairs": QUESTIONS, "ok": ok,
           "tokens_in": 1000, "tokens_out": 100, "cost_usd": cost}
    if ok:
        out["parsed"] = parsed
    else:
        out["error"] = "degenerate_output: same-fact reply: $.answers: no answer for p3"
    return out


def fold_line(applied=(), refused=(), repeat=0):
    return {"model": "asked", "run_model": "m", "source_id": "X1", "repeat": repeat, "task": "same_fact_fold",
            "applied": list(applied), "refused": list(refused)}


def fold(copy, into, guard=None):
    out = {"copy": ["actions", copy], "into": ["actions", into], "confidence": 0.9, "group_confidence": 0.9}
    if guard:
        out["guard"] = guard
    return out


def score(answer_lines, fold_lines, recorded=None):
    return same_fact.score_same_fact(recorded or calls(), answer_lines, fold_lines, [source()], TH)["asked"]["X1"]


class SameFactTests(unittest.TestCase):
    def test_answers_from_the_truth_fold_the_copy_and_nothing_else(self):
        recorded = calls()
        parsed = truth_answers(recorded)
        self.assertEqual([a["same_fact"] for a in parsed["answers"]], [True, False, False])
        r = score([answer_line(parsed)], [fold_line(applied=[fold(1, 0)])])[0]
        self.assertEqual({k: r[k] for k in same_fact.QUESTION_KEYS},
                         {"pairs": 3, "unanswered": 0, "right_pairs": 1, "yes_right": 1, "missed": 0,
                          "two_facts": 1, "yes_two_facts": 0, "other": 1, "yes_other": 0})
        self.assertEqual({k: r[k] for k in same_fact.FOLD_KEYS},
                         {"folded": 1, "copies_folded": 1, "unnamed_folded": 1, "two_facts_joined": 0, "refused": 0,
                          "stopped": 0, "copies_before": 1, "copies_after": 0, "truth_lost": 0})
        self.assertEqual((r["calls"], r["failed"], r["tokens_in"], r["tokens_out"]), (1, 0, 1000, 100))

    def test_a_no_on_a_copy_is_missed(self):
        parsed = truth_answers(calls())
        parsed["answers"][0]["same_fact"] = False
        r = score([answer_line(parsed)], [fold_line()])[0]
        self.assertEqual((r["yes_right"], r["missed"], r["folded"]), (0, 1, 0))
        self.assertEqual((r["copies_before"], r["copies_after"]), (1, 1))

    def test_a_wrong_yes_stopped_by_a_check_or_joining_two_facts(self):
        parsed = truth_answers(calls(), wrong_yes=("p2",))
        stopped = score([answer_line(parsed)], [fold_line(applied=[fold(1, 0)], refused=[fold(2, 0, "names")])])[0]
        self.assertEqual((stopped["yes_two_facts"], stopped["refused"], stopped["stopped"]), (1, 1, 1))
        self.assertEqual((stopped["two_facts_joined"], stopped["truth_lost"]), (0, 0))
        # Folded: the website is gone with the wish.
        joined = score([answer_line(parsed)], [fold_line(applied=[fold(1, 0), fold(2, 0)])])[0]
        self.assertEqual((joined["folded"], joined["copies_folded"], joined["two_facts_joined"]), (2, 1, 1))
        self.assertEqual(joined["truth_lost"], 1)

    def test_a_yes_on_another_pair_is_counted_apart(self):
        parsed = truth_answers(calls(), wrong_yes=("p3",))
        r = score([answer_line(parsed)], [fold_line(applied=[fold(1, 0), fold(3, 0)])])[0]
        self.assertEqual((r["yes_other"], r["folded"], r["copies_folded"], r["two_facts_joined"]), (1, 2, 1, 0))

    def test_a_failed_request_leaves_its_pairs_unanswered_and_its_retry_counts(self):
        failed = answer_line(None, ok=False)
        r = score([failed], [])[0]
        self.assertEqual((r["pairs"], r["unanswered"], r["calls"], r["failed"], r["folded"]), (3, 3, 1, 1, 0))
        self.assertEqual(r["copies_before"], 0)  # no fold line: the folds are not scored
        # Asked again on the same folder: the last line counts, both are paid.
        retried = answer_line(truth_answers(calls()), cost=0.002)
        r = score([failed, retried], [fold_line(applied=[fold(1, 0)])])[0]
        self.assertEqual((r["pairs"], r["unanswered"], r["yes_right"], r["calls"], r["failed"]), (3, 0, 1, 2, 1))
        self.assertAlmostEqual(r["cost_usd"], 0.003)

    def test_repeats_are_kept_apart_and_summed_in_the_table(self):
        recorded = calls(0) + calls(1)
        lines = [answer_line(truth_answers(calls(0)), repeat=0), answer_line(truth_answers(calls(1)), repeat=1)]
        folds = [fold_line(applied=[fold(1, 0)], repeat=0), fold_line(repeat=1)]
        scores = same_fact.score_same_fact(recorded, lines, folds, [source()], TH)
        self.assertEqual((scores["asked"]["X1"][0]["folded"], scores["asked"]["X1"][1]["folded"]), (1, 0))
        md = same_fact.markdown(scores)
        self.assertIn("| asked · X1 | 6 | 0 | 2 / 2 | 0 | 0 / 2 | 0 / 2 | 1 (1) / 1 | 0 | 0 (0) | 2 → 1 | 0 "
                      "| 2 (0) | 2000 / 200 | 0.0020 |", md)
        self.assertIn("| asked · X1 · 1 | 3 | 0 | 1 / 1 | 0 | 0 / 1 | 0 / 1 | 0 (0) / 0 | 0 | 0 (0) | 1 → 1 | 0 ", md)
        self.assertIn("| asked · all |", md)


if __name__ == "__main__":
    unittest.main()
