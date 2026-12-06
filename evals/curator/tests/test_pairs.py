"""#270: the scoring of the candidate pairs the Rust pair finder writes
(``curator_eval/pairs.py``). No model, no network."""

import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))

from curator_eval import pairs  # noqa: E402

ACTION = {"text": "Preparare la stima dell'effort per il pilota", "owner": "Marco Bellini",
          "status": "open", "evidence": "riesci a preparare una stima"}
RECAP = {"text": "Preparare la stima per il pilota", "owner": "Marco Bellini", "status": "open",
         "evidence": "la stima la prepara Marco"}
WISH = {"text": "Prima o poi rifare il sito", "owner": None, "status": "open", "evidence": "prima o poi"}
AS_REQUIREMENT = {"text": "Preparare la stima dell'effort per il pilota",
                  "evidence": "riesci a preparare una stima"}


def source():
    truth = {"id": "X1", "projects": ["faro"], "entities": {
        "people": [{"name": "Marco Bellini", "aliases": [], "evidence": "Marco"}], "decisions": [],
        "actions": [dict(ACTION, id="X1-a1", keywords=["stima"])], "requirements": [], "open_questions": []}}
    return {"id": "X1", "type": "meeting", "date": "2026-10-01", "text": "", "truth": truth}


def line(task, **rest):
    return {"model": "m", "source_id": "X1", "repeat": 0, "task": task, "ok": True, **rest}


def calls(groups=(("i1", "i2"),), applied=()):
    """The right action; a recap of it at 0.85 (a copy); the wish, which the model grouped
    with the action and a check refused; a recap at 0.7 (a copy below the threshold); and
    the action recorded again as a requirement (a copy of another kind). The labels: i1 the
    action, i2 the wish, i3 the recap."""
    extraction = line("extraction", parsed={
        "people": [], "decisions": [], "open_questions": [],
        "actions": [dict(ACTION, confidence=0.9), dict(RECAP, confidence=0.85), dict(WISH, confidence=0.9),
                    dict(RECAP, text="La stima per il pilota", confidence=0.7)],
        "requirements": [dict(AS_REQUIREMENT, confidence=0.95)]})
    copies = line("copies", labels={"i1": ["actions", 0], "i2": ["actions", 2], "i3": ["actions", 1]},
                  applied=list(applied),
                  refused=[{"copy": ["actions", 2], "into": ["actions", 0], "guard": "conflict",
                            "group_confidence": 0.9}],
                  parsed={"groups": [{"labels": list(g), "confidence": 0.9, "reason": "x"} for g in groups]})
    return [extraction, copies]


def pair(a, b, text, quote=0.0):
    return {"a": ["actions", a], "b": ["actions", b], "text": text, "quote": quote}


PAIRS = [line("pairs", min_similarity=0.2, candidates=5,
              pairs=[pair(0, 1, 0.1, 0.5), pair(0, 2, 0.45), pair(0, 3, 0.35)])]
TH = {"default": 0.8}


def score(calls_, pairs_=None, src=None, cuts=(0.4,)):
    return pairs.score_pairs(calls_, pairs_ or PAIRS, [src or source()], list(cuts), TH)["m"]


class PairsTests(unittest.TestCase):
    def test_a_copy_is_found_by_a_pair_with_its_partner(self):
        s = score(calls(), cuts=(0.3, 0.4, 0.6))
        # Copies at or above: the recap (of the action's kind) and the requirement; the
        # model grouped neither.
        base = {"copies": 2, "same_kind": 1, "unnamed": 2, "unnamed_same_kind": 1, "repeats": 1,
                "copy_copy": 0.0, "two_facts": 0.0}
        # 0.4: the recap and the wish are paired with the action; the recap is a copy (the
        # similarity is the larger of text and quote), the wish matches nothing.
        self.assertEqual(s[0.4]["X1"], dict(base, found=1, found_unnamed=1, pairs=2.0, partner_pairs=1.0,
                                            other=1.0))
        # 0.3: the recap below the threshold is a pair to say yes to, not a copy counted.
        self.assertEqual(s[0.3]["X1"], dict(base, found=1, found_unnamed=1, pairs=3.0, partner_pairs=2.0,
                                            other=1.0))
        self.assertEqual(s[0.6]["X1"], dict(base, found=0, found_unnamed=0, pairs=0.0, partner_pairs=0.0,
                                            other=0.0))

    def test_three_copies_of_one_truth_item_are_found_through_one_another(self):
        """Two copies of the same truth item are copies of each other: "yes" is right and
        folding the pair removes a copy, so a copy reached only through another copy is
        found."""
        recaps = [dict(RECAP, confidence=0.85), dict(RECAP, text="La stima per il pilota", confidence=0.9),
                  dict(RECAP, text="Stima del pilota da preparare", confidence=0.85)]
        extraction = line("extraction", parsed={
            "people": [], "decisions": [], "open_questions": [], "requirements": [],
            "actions": [dict(ACTION, confidence=0.9)] + recaps})
        lines = [line("pairs", min_similarity=0.2, candidates=4, pairs=[pair(1, 2, 0.5), pair(2, 3, 0.5)])]
        r = score([extraction], lines)[0.4]["X1"]
        self.assertEqual((r["copies"], r["same_kind"], r["found"]), (3, 3, 3))
        self.assertEqual((r["partner_pairs"], r["copy_copy"], r["two_facts"], r["other"]), (0.0, 2.0, 0.0, 0.0))
        # No copy step ran: the model named none.
        self.assertEqual((r["unnamed"], r["found_unnamed"]), (3, 3))

    def test_named_is_read_from_the_model_s_groups(self):
        """A copy in a group is named, whatever became of it: refused, or the item another
        copy was folded into."""
        r = score(calls(groups=[("i1", "i2", "i3")]))[0.4]["X1"]
        self.assertEqual((r["found"], r["unnamed"], r["unnamed_same_kind"], r["found_unnamed"]), (1, 1, 0, 0))
        # A failed step named nothing.
        failed = calls(groups=[("i1", "i3")])
        failed[1]["ok"] = False
        self.assertEqual(score(failed)[0.4]["X1"]["unnamed"], 2)

    def test_a_copy_folded_by_the_step_is_gone(self):
        folded = calls(applied=[{"copy": ["actions", 1], "into": ["actions", 0], "confidence": 0.9,
                                 "group_confidence": 0.9}])
        r = score(folded)[0.4]["X1"]
        self.assertEqual((r["copies"], r["found"]), (1, 0))

    def test_two_facts_are_pairs_of_items_of_two_truth_items(self):
        src = source()
        src["truth"]["entities"]["actions"].append(
            {"id": "X1-a2", "text": "Rifare il sito", "keywords": ["sito"], "owner": None, "status": "open",
             "evidence": "prima o poi"})
        r = score(calls(), src=src)[0.4]["X1"]
        self.assertEqual((r["two_facts"], r["other"]), (1.0, 0.0))

    def test_the_table(self):
        md = pairs.markdown({"m": score(calls())})
        self.assertIn("| m | 0.4 | X1 | 1 / 1 / 2 | 2 / 1 / 1 | 2.0 | 1.0 / 0.0 | 0.0 | 1.0 |", md)
        self.assertIn("| m | 0.4 | all | 1 / 1 / 2 | 2 / 1 / 1 | 2.0 | 1.0 / 0.0 | 0.0 | 1.0 |", md)


if __name__ == "__main__":
    unittest.main()


