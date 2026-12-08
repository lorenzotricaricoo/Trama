"""The results file of a run, `evaluate.py compare` and the runner's defaults (#376)."""

import contextlib
import copy
import io
import json
import re
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))

import evaluate  # noqa: E402
from curator_eval import pages, results, runner  # noqa: E402

CORE = ROOT.parents[1] / "crates" / "core" / "src" / "curator"


def quietly(argv):
    out = io.StringIO()
    with contextlib.redirect_stdout(out):
        evaluate.main(argv)
    return out.getvalue()


def mock_run(out_dir, *extra):
    quietly(["run", "--mock", "--models", "mock-good,mock-bad", "--repeats", "2",
             "--sources", "S01,S02,S07,S26", "--out", str(out_dir), *extra])
    return (Path(out_dir) / "results.json").read_text(encoding="utf-8")


def compare(base, cand, *extra):
    """(exit code, printed text) of `evaluate.py compare` on two results documents."""
    with tempfile.TemporaryDirectory() as tmp:
        for name, doc in (("base.json", base), ("cand.json", cand)):
            (Path(tmp) / name).write_text(json.dumps(doc), encoding="utf-8")
        out = io.StringIO()
        code = 0
        with contextlib.redirect_stdout(out):
            try:
                evaluate.main(["compare", str(Path(tmp) / "base.json"), str(Path(tmp) / "cand.json"), *extra])
            except SystemExit as e:
                code = e.code
        return code, out.getvalue()


class ResultsFileTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory()
        cls.text = mock_run(Path(cls.tmp.name) / "a")
        cls.doc = json.loads(cls.text)

    @classmethod
    def tearDownClass(cls):
        cls.tmp.cleanup()

    def test_shape(self):
        d = self.doc
        self.assertEqual((d["format"], d["kind"]), (results.FORMAT, "run"))
        self.assertEqual(d["prompt_version"], evaluate.load_thresholds()["prompt"])
        self.assertEqual(sorted(d["models"]), ["mock-bad", "mock-good"])
        s = d["settings"]
        self.assertEqual(s["temperature"], "provider default")
        self.assertEqual(s["max_output_tokens"], runner.DEFAULT_MAX_TOKENS)
        self.assertEqual((s["repeats"], s["mock"], s["sources"]), (2, True, ["S01", "S02", "S07", "S26"]))
        good = d["models"]["mock-good"]
        self.assertEqual(sorted(good), ["assignment", "extraction", "filter", "linking", "recorded", "total"])
        self.assertGreater(good["assignment"]["exact"], 0.5)
        self.assertEqual(good["total"]["failed"], 0)
        self.assertIn("cost_usd", good["total"])

    def test_nothing_that_identifies_a_machine_or_a_moment(self):
        self.assertNotIn("\\", self.text)
        self.assertNotIn(":/", self.text)
        self.assertIsNone(re.search(r"20\d\d-\d\d-\d\d", self.text))
        self.assertNotIn("raw", self.doc)

    def test_two_identical_runs_write_the_same_bytes(self):
        with tempfile.TemporaryDirectory() as tmp:
            self.assertEqual(mock_run(Path(tmp) / "b"), self.text)

    def test_line_ends_are_the_same_on_every_system(self):
        with tempfile.TemporaryDirectory() as tmp:
            mock_run(Path(tmp) / "c")
            self.assertNotIn(b"\r", (Path(tmp) / "c" / "results.json").read_bytes())

    def test_the_file_is_sorted(self):
        self.assertEqual(self.text, json.dumps(self.doc, indent=1, sort_keys=True, ensure_ascii=False) + "\n")

    def test_a_temperature_asked_for_is_recorded(self):
        with tempfile.TemporaryDirectory() as tmp:
            doc = json.loads(mock_run(Path(tmp) / "t", "--temperature", "0"))
        self.assertEqual(doc["settings"]["temperature"], 0.0)

    def test_scoring_a_kept_run_writes_it_again(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "k"
            first = mock_run(out)
            (out / "results.json").unlink()
            quietly(["score", str(out)])
            self.assertEqual((out / "results.json").read_text(encoding="utf-8"), first)

    def test_a_kept_run_without_run_json_says_what_it_does_not_know(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "k"
            mock_run(out)
            (out / "run.json").unlink()
            quietly(["score", str(out)])
            s = json.loads((out / "results.json").read_text(encoding="utf-8"))["settings"]
        self.assertEqual((s["temperature"], s["repeats"], s["sources"]), ("unknown", "unknown", []))

    def test_pages_write_results_too(self):
        with tempfile.TemporaryDirectory() as tmp:
            quietly(["pages", "--mock", "--models", "mock-good,mock-bad", "--repeats", "2", "--out", tmp])
            first = (Path(tmp) / "results.json").read_text(encoding="utf-8")
            quietly(["pages", "--mock", "--models", "mock-good,mock-bad", "--repeats", "2",
                     "--out", str(Path(tmp) / "again")])
            self.assertEqual((Path(tmp) / "again" / "results.json").read_text(encoding="utf-8"), first)
        doc = json.loads(first)
        self.assertEqual((doc["kind"], doc["prompt_version"]), ("pages", pages.PROMPT_VERSION))
        self.assertEqual(doc["settings"]["max_output_tokens"], pages.DEFAULT_MAX_TOKENS)
        self.assertEqual(doc["models"]["mock-good"]["page_writing"]["cited_rate"], 1.0)


class CompareTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        with tempfile.TemporaryDirectory() as tmp:
            cls.base = json.loads(mock_run(Path(tmp) / "a"))

    def candidate(self, change=None):
        doc = copy.deepcopy(self.base)
        if change:
            change(doc)
        return doc

    def test_equal(self):
        code, text = compare(self.base, self.candidate())
        self.assertEqual(code, 0)
        self.assertIn("0 differ", text)
        self.assertNotIn("different", text)

    def test_better_is_shown_and_passes(self):
        def better(d):
            d["models"]["mock-bad"]["assignment"]["exact"] += 0.2
        code, text = compare(self.base, self.candidate(better))
        self.assertEqual(code, 0)
        self.assertIn("| mock-bad | assignment | exact |", text)
        self.assertIn("BETTER", text)

    def test_a_fall_within_the_tolerance_passes_and_past_it_fails(self):
        def fall(d):
            d["models"]["mock-good"]["assignment"]["exact"] -= 0.02
        self.assertEqual(compare(self.base, self.candidate(fall))[0], 0)
        code, text = compare(self.base, self.candidate(fall), "--tolerance", "0.01")
        self.assertEqual(code, 1)
        self.assertIn("WORSE mock-good/assignment/exact", text)

        def fall_more(d):
            d["models"]["mock-good"]["extraction"]["f1"] -= 0.1
        code, text = compare(self.base, self.candidate(fall_more))
        self.assertEqual(code, 1)
        self.assertIn("WORSE", text)

    def test_more_failures_or_planted_claims_fail_whatever_the_tolerance(self):
        def failed(d):
            d["models"]["mock-good"]["extraction"]["failed"] += 1
        self.assertEqual(compare(self.base, self.candidate(failed), "--tolerance", "0.9")[0], 1)

        def planted(d):
            d["models"]["mock-good"]["recorded"]["planted"] += 1
        self.assertEqual(compare(self.base, self.candidate(planted), "--tolerance", "0.9")[0], 1)

    def test_cost_is_reported_and_never_fails(self):
        def dearer(d):
            d["models"]["mock-good"]["total"]["cost_usd"] *= 10
            d["models"]["mock-good"]["total"]["tokens_in"] *= 10
        code, text = compare(self.base, self.candidate(dearer))
        self.assertEqual(code, 0)
        self.assertIn("cost_usd", text)

    def test_other_settings_or_prompt_are_said_and_still_compared(self):
        def other(d):
            d["prompt_version"] = "curator-v7"
            d["settings"]["temperature"] = 0.0
            d["settings"]["max_output_tokens"]["extraction"] = 4000
            d["settings"]["sources"] = ["S01", "S02", "S99"]
            d["models"]["mock-bad"]["assignment"]["exact"] -= 0.5
        code, text = compare(self.base, self.candidate(other))
        self.assertEqual(code, 1)
        self.assertIn("different prompt versions: ", text)
        self.assertIn("temperature: provider default -> 0.0", text)
        self.assertIn("max_output_tokens.extraction: 8192 -> 4000", text)
        self.assertIn("only in the baseline [S07,S26], only in the candidate [S99]", text)
        self.assertIn("across settings", text)

    def test_a_missing_model_step_or_score_fails_and_a_new_one_does_not(self):
        def no_model(d):
            del d["models"]["mock-bad"]
        code, text = compare(self.base, self.candidate(no_model))
        self.assertEqual(code, 1)
        self.assertIn("WORSE mock-bad: missing from the candidate", text)

        def no_step(d):
            del d["models"]["mock-good"]["linking"]
        code, text = compare(self.base, self.candidate(no_step))
        self.assertEqual(code, 1)
        self.assertIn("mock-good/linking: missing", text)

        def no_score(d):
            del d["models"]["mock-good"]["assignment"]["recall"]
        self.assertEqual(compare(self.base, self.candidate(no_score))[0], 1)
        self.assertEqual(compare(self.candidate(no_score), self.base)[0], 0)  # only in the candidate: new

        self.assertEqual(compare(self.candidate(no_model), self.base)[0], 0)

    def test_different_kinds_and_unreadable_files_stop(self):
        def pages_kind(d):
            d["kind"] = "pages"
        code, _ = compare(self.base, self.candidate(pages_kind))
        self.assertIn("cannot compare", str(code))
        code, _ = compare(self.base, {"format": 99, "models": {}})
        self.assertIn("not a results file", str(code))


class AppDefaultsTest(unittest.TestCase):
    """The runner asks as the app does (#376): the output limits are the Rust constants
    (read by name from the source, not parsed) and no temperature goes out."""

    RUST = {"assignment": ("mod.rs", "ASSIGNMENT_OUTPUT_TOKENS"),
            "extraction": ("mod.rs", "EXTRACTION_OUTPUT_TOKENS"),
            "filter": ("mod.rs", "FILTER_OUTPUT_TOKENS"),
            "linking": ("linking.rs", "LINKING_OUTPUT_TOKENS")}

    def number(self, path, name):
        text = (CORE / path).read_text(encoding="utf-8")
        m = re.search(rf"pub const {name}: u32 = ([\d_]+);", text)
        self.assertIsNotNone(m, f"{name} not found in {path}")
        return int(m.group(1).replace("_", ""))

    def test_the_limits_are_the_apps(self):
        for step, (path, name) in self.RUST.items():
            self.assertEqual(runner.DEFAULT_MAX_TOKENS[step], self.number(path, name), step)
        self.assertEqual(set(runner.DEFAULT_MAX_TOKENS), set(self.RUST))
        self.assertEqual(pages.DEFAULT_MAX_TOKENS, self.number("pages/mod.rs", "PAGE_OUTPUT_TOKENS"))

    def test_no_temperature_unless_asked(self):
        self.assertIsNone(evaluate.parse_temperature(None))
        self.assertIsNone(evaluate.parse_temperature("none"))
        self.assertEqual(evaluate.parse_temperature("0.2"), 0.2)
        seen = []

        class Spy:
            def chat(self, payload, meta=None):
                seen.append(payload)
                raise runner.ProviderError("stop", 500)

        sources = [s for s in evaluate.dataset.load_sources(evaluate.DATA, ["S01"])]
        projects = evaluate.dataset.load_projects(evaluate.DATA)
        with tempfile.TemporaryDirectory() as tmp:
            runner.run(Spy(), sources, projects, evaluate.PromptKit(ROOT, projects),
                       runner.Pricing(ROOT / "prices.json"), ["m"], 1, Path(tmp), tasks=["assignment"],
                       log=lambda *a: None)
        self.assertTrue(seen)
        self.assertNotIn("temperature", seen[0])
        self.assertEqual(seen[0]["max_tokens"], 1024)


if __name__ == "__main__":
    unittest.main()
