# Curator evaluation

Measures the curator's prompts and models (ADR 0009) on a synthetic test set: assignment,
extraction, the filter pass and linking across sources. Standard library only.

`prompts/maintenance.txt` and `schemas/maintenance.schema.json` belong to the curator's
maintenance pass (duplicate people and projects, conflicting decisions). The app uses
them byte for byte like the others, but they are not scored yet: the test set is made of
single sources, and the pass compares records across the whole library.

```sh
python3 -I evaluate.py validate
python3 -I -m unittest discover -s tests -v
python3 -I evaluate.py run --mock --models mock-good,mock-noisy,mock-bad --repeats 2 --out out/mock
```

How it works, how to add a case and how to make a real run with a budget:
[docs/development/curator-eval.md](../../docs/development/curator-eval.md).
