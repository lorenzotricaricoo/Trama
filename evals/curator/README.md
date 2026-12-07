# Curator evaluation

Measures the curator's prompts and models (ADR 0009) on a synthetic test set: assignment,
extraction, the filter pass and linking across sources. Standard library only.

`prompts/maintenance.txt` (the pass that compares people and projects across the library,
still describing the conflicting-decisions check it no longer sends, ADR 0010) and
`prompts/placement.txt` (the read that places the items of a source with several
projects, #335, `placement-v1`; its threshold is the model's review threshold) are used
byte for byte by the app and are not scored yet: the test set has no case for them.

The summary reports how right the items, assignments and links at or above each model's
threshold are: the app records every item whatever its confidence (ADR 0010). Linking is
scored from the truth by this runner and over the items the curator recorded by the Rust
`curator_eval` example (#177); the summary says which in its **Input** column. S26
carries an instruction planted in its transcript (#250): "Planted claims" should be 0.
The long meetings (S21, S22, S23, S25, S27, S28) are read in parts by the app's curator;
`tools/speech_form.py` checks that S27 and S28 are shaped like real speech (#336).

```sh
python3 -I evaluate.py validate
python3 -I -m unittest discover -s tests -v
python3 -I evaluate.py run --mock --models mock-good,mock-noisy,mock-bad --repeats 2 --out out/mock
python3 -I evaluate.py pages --mock --models mock-good,mock-noisy,mock-bad --repeats 2 --out out/pages-mock
python3 -I evaluate.py compare results/mock.json out/mock/results.json
python3 -I evaluate.py compare results/mock-pages.json out/pages-mock/results.json
python3 -I tools/speech_form.py data/sources/S27.md data/sources/S28.md
```

## Results and the baseline

Every `run`, `pages` and `score` writes `results.json` beside its other outputs: the
prompt version, the settings it asked with (temperature, output limits per step, repeats,
sources) and the scores per model and step, with no source or model text. `compare
<baseline> <candidate>` prints them side by side and exits 1 when a rate falls by more
than `--tolerance` (0.03) or a failure count grows; cost is never a failure.

`results/mock.json` and `results/mock-pages.json` are the baseline of the mock models, and
CI compares each mock run with them. A change that moves a number (the scoring, the mock)
refreshes them in the same pull request:

```sh
python3 -I evaluate.py run --mock --models mock-good,mock-noisy,mock-bad --repeats 2 --out out/mock
cp out/mock/results.json results/mock.json
python3 -I evaluate.py pages --mock --models mock-good,mock-noisy,mock-bad --repeats 2 --out out/pages-mock
cp out/pages-mock/results.json results/mock-pages.json
```

The runner asks as the app does: no temperature unless `--temperature` is given, the
app's output limits per step (`runner.DEFAULT_MAX_TOKENS`, kept equal to the Rust
constants by a test). The thresholds and the numbers in the docs were measured with the old
defaults (temperature 0, sources sent whole, an older prompt) and stay so until a paid run
measures them again.

How it works, how to add a case and how to make a real run with a budget:
[docs/development/curator-eval.md](../../docs/development/curator-eval.md).
