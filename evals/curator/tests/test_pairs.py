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


def calls():
    """The right action; a recap of it at 0.85 (a copy the model named in no group); the wish,
    which the model named with the action and a check refused; a recap at 0.7 (a copy below
    the threshold); and the action recorded again as a requirement (a copy of another
    kind)."""
    extraction = line("extraction", parsed={
        "people": [], "decisions": [], "open_questions": [],
        "actions": [dict(ACTION, confidence=0.9), dict(RECAP, confidence=0.85), dict(WISH, confidence=0.9),
                    dict(RECAP, text="La stima per il pilota", confidence=0.7)],
        "requirements": [dict(AS_REQUIREMENT, confidence=0.95)]})
    copies = line("copies", labels={"i1": ["actions", 0]}, applied=[],
                  refused=[{"copy": ["actions", 2], "into": ["actions", 0], "guard": "conflict",
                            "group_confidence": 0.9}])
    return [extraction, copies]


def pair(a, b, text, quote=0.0):
    return {"a": ["actions", a], "b": ["actions", b], "text": text, "quote": quote}


PAIRS = [line("pairs", min_similarity=0.2, candidates=5,
              pairs=[pair(0, 1, 0.1, 0.5), pair(0, 2, 0.45), pair(0, 3, 0.35)])]


class PairsTests(unittest.TestCase):
    def score(self, cuts):
        return pairs.score_pairs(calls(), PAIRS, [source()], cuts, {"default": 0.8})["m"]

    def test_a_copy_is_found_by_a_pair_with_its_partner(self):
        s = self.score([0.3, 0.4, 0.6])
        base = {"copies": 2, "same_kind": 1, "repeats": 1, "two_facts": 0.0}
        # 0.4: the recap and the wish are paired with the action; the recap is a copy
        # (the similarity is the larger of text and quote), the wish is not.
        self.assertEqual(s[0.4]["X1"], dict(base, found=1, unnamed=1, pairs=2.0, copy_pairs=1.0,
                                            not_copies=1.0))
        # 0.3: the recap below the threshold is a copy pair, not a copy counted.
        self.assertEqual(s[0.3]["X1"], dict(base, found=1, unnamed=1, pairs=3.0, copy_pairs=2.0,
                                            not_copies=1.0))
        self.assertEqual(s[0.6]["X1"], dict(base, found=0, unnamed=0, pairs=0.0, copy_pairs=0.0,
                                            not_copies=0.0))

    def test_a_copy_the_model_named_is_not_unnamed(self):
        named = calls()
        named[1]["refused"].append({"copy": ["actions", 1], "into": ["actions", 0], "guard": "confidence",
                                    "group_confidence": 0.5})
        s = pairs.score_pairs(named, PAIRS, [source()], [0.4], {"default": 0.8})["m"]
        self.assertEqual((s[0.4]["X1"]["found"], s[0.4]["X1"]["unnamed"]), (1, 0))

    def test_a_copy_folded_by_the_step_is_gone(self):
        folded = calls()
        folded[1]["applied"] = [{"copy": ["actions", 1], "into": ["actions", 0], "confidence": 0.9,
                                 "group_confidence": 0.9}]
        s = pairs.score_pairs(folded, PAIRS, [source()], [0.4], {"default": 0.8})["m"]
        self.assertEqual((s[0.4]["X1"]["copies"], s[0.4]["X1"]["found"]), (1, 0))

    def test_two_facts_are_pairs_of_items_of_two_truth_items(self):
        src = source()
        src["truth"]["entities"]["actions"].append(
            {"id": "X1-a2", "text": "Rifare il sito", "keywords": ["sito"], "owner": None, "status": "open",
             "evidence": "prima o poi"})
        s = pairs.score_pairs(calls(), PAIRS, [src], [0.4], {"default": 0.8})["m"]
        self.assertEqual((s[0.4]["X1"]["not_copies"], s[0.4]["X1"]["two_facts"]), (1.0, 1.0))

    def test_the_table(self):
        md = pairs.markdown({"m": self.score([0.4])})
        self.assertIn("| m | 0.4 | X1 | 1 / 1 / 2 | 1 | 2.0 | 1.0 | 1.0 (0.0) |", md)
        self.assertIn("| m | 0.4 | all | 1 / 1 / 2 | 1 | 2.0 | 1.0 | 1.0 (0.0) |", md)


if __name__ == "__main__":
    unittest.main()
