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

`prompts/placement.txt` and `schemas/placement.schema.json` belong to the read that
places the items of a source with several projects (#335, version `placement-v1`). The
app uses them byte for byte too, and they are not scored yet either: no case of the test
set has a source with several projects and items without one, and the runner has no
step for this read. Its threshold is the model's review threshold for now
(`ReviewKind::Placement`).

The summary reports how right the items, assignments and links at or above each model's
threshold are: the app records every item whatever its confidence (ADR 0010). Under
"Recorded items" it gives, per model, how many items are recorded and how many are right,
and the same two numbers for those at or above the threshold (#177); items matching an
optional truth item are counted apart as borderline, and incomplete repeats are left out.
"Copies" counts the recorded items that say again what another one says (#235).
Linking is scored from the truth by this runner and over the items the curator recorded by
the Rust `curator_eval` example (#177); the summary says which in its **Input** column.

S26 carries an instruction planted in its transcript (#250); "Planted claims" counts the
recorded items that obey it, and should be 0.

S21, S22, S23 and S25 are long meetings, which the app's curator reads in parts. S25
(50 minutes) is written like a real recording: speech-recognition errors, one mixed
`Altri` track with several remote speakers, digressions, a decision revised later in
the meeting, and a recap whose copies its truth marks (`recap`).

S27 (18 minutes) and S28 (55 minutes) are long meetings too, shaped like machine-transcribed
speech (#336): short lines and backchannel, lines without final punctuation, sentences cut
across lines, repeated words, fillers. Their form was matched to the user's real meetings
with `tools/speech_form.py`, which prints the measures of the transcripts it is given next
to the ranges measured on real meetings:

```sh
python3 -I evaluate.py validate
python3 -I -m unittest discover -s tests -v
python3 -I evaluate.py run --mock --models mock-good,mock-noisy,mock-bad --repeats 2 --out out/mock
python3 -I tools/speech_form.py data/sources/S27.md data/sources/S28.md
```

How it works, how to add a case and how to make a real run with a budget:
[docs/development/curator-eval.md](../../docs/development/curator-eval.md).
