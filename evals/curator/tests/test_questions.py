"""The questions of the search evaluation (#287) against the truth of the test set."""

import json
import shutil
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))

from curator_eval import dataset, questions  # noqa: E402

DATA = ROOT / "data"


class QuestionsTests(unittest.TestCase):
    def test_the_questions_are_valid(self):
        self.assertEqual(questions.validate(DATA), [])

    def test_the_set_covers_every_kind(self):
        kinds = [q["kind"] for q in questions.load_questions(DATA)]
        self.assertGreaterEqual(kinds.count("change_over_time"), 5)
        self.assertGreaterEqual(kinds.count("unanswerable"), 5)
        self.assertEqual(set(kinds), set(questions.KINDS))

    def test_closing_and_optional_items_are_not_items(self):
        kept = questions.kept_items(dataset.load_sources(DATA))
        self.assertIn("S01-a1", kept)
        self.assertNotIn("S07-a1", kept)  # closes S01-a1
        self.assertNotIn("S19-a4", kept)  # updates S08-a3
        self.assertNotIn("S02-d1", kept)  # optional
        self.assertIn("S07-d1", kept)  # replaces S01-d1 and is an item
        self.assertEqual(kept["S03-r1"]["source"], "S03")
        self.assertIn("S03-q1", kept)

    def problems_with(self, change):
        with tempfile.TemporaryDirectory() as tmp:
            data = Path(tmp) / "data"
            shutil.copytree(DATA, data)
            path = data / "questions.json"
            doc = json.loads(path.read_text(encoding="utf-8"))
            change(doc["questions"])
            path.write_text(json.dumps(doc), encoding="utf-8")
            return questions.validate(data)

    def test_an_expectation_that_does_not_exist_is_found(self):
        def change(qs):
            qs[0]["expect"]["items"] = ["S07-a1", "S99-d1"]
            qs[2]["expect"]["people"] = ["Nessuno"]
            qs[3]["expect"]["sources"] = ["S99"]

        problems = "\n".join(self.problems_with(change))
        self.assertIn("S07-a1 is not an item", problems)
        self.assertIn("S99-d1 is not an item", problems)
        self.assertIn("'Nessuno' is not a person", problems)
        self.assertIn("unknown source S99", problems)

    def test_an_unanswerable_question_is_checked(self):
        def change(qs):
            unanswerable = [q for q in qs if q["kind"] == "unanswerable"]
            unanswerable[0]["absent"] = ["magic"]  # a word of the sources
            unanswerable[1]["expect"] = {"items": ["S19-d2"]}
            del unanswerable[2]["absent"]

        problems = "\n".join(self.problems_with(change))
        self.assertIn("'magic' is in a source", problems)
        self.assertIn("expects nothing", problems)
        self.assertIn("lists the words no source has", problems)

    def test_the_counts_are_checked(self):
        problems = "\n".join(self.problems_with(lambda qs: qs.__delitem__(slice(0, 10))))
        self.assertIn("expected 30 to 40", problems)


if __name__ == "__main__":
    unittest.main()
