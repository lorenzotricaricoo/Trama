# Curator evaluation

Measures the curator's prompts and models (ADR 0009) on a synthetic test set: assignment,
extraction, the filter pass and linking across sources. Standard library only.

`prompts/maintenance.txt` and `schemas/maintenance.schema.json` belong to the curator's
maintenance pass (people and projects that may be the same). The app uses them byte for
byte like the others, but they are not scored yet: the test set is made of single
sources, and the pass compares records across the whole library. The prompt still
describes the conflicting-decisions check, which the pass no longer sends (ADR 0010);
it is left as it is so that the prompt version, and the checks the model already made,
stay valid.

The summary reports how right the items, assignments and links at or above each model's
threshold are: the app records every item whatever its confidence (ADR 0010).

```sh
python3 -I evaluate.py validate
python3 -I -m unittest discover -s tests -v
python3 -I evaluate.py run --mock --models mock-good,mock-noisy,mock-bad --repeats 2 --out out/mock
```

How it works, how to add a case and how to make a real run with a budget:
[docs/development/curator-eval.md](../../docs/development/curator-eval.md).
