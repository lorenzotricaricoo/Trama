#!/usr/bin/env python3
"""Prints the form of meeting transcripts: how much they read like machine-transcribed
speech (#336).

Every line `[hh:mm:ss] Io|Altri: text` of a source counts; the header and other lines are
left out. Measures, per source:

- words per line (a word is a run of letters or digits; "l'ho" is two);
- share of lines with fewer than 5 words;
- share of lines whose text ends with ".", "?" or "!";
- share of words that repeat the word before them in the same line ("il il", "sì sì");
- fillers per 1000 words (`FILLERS`);
- capitalised words per 1000 words, the first word of each line left out;
- words per minute and speaker changes per minute, over the time from the first line to
  the last;
- mean characters of the text of `Io` lines and of `Altri` lines.

Standard library only. From `evals/curator/`:

    python3 -I tools/speech_form.py data/sources/S27.md data/sources/S28.md
"""

import argparse
import re
import sys

LINE = re.compile(r"^\[(\d\d):(\d\d):(\d\d)\] (Io|Altri): (.*)$")
WORD = re.compile(r"[^\W_]+")
FILLERS = {
    "eh", "ehm", "uhm", "mh", "mhm", "beh", "cioè", "allora", "diciamo", "ok", "okay",
    "sì", "no", "ecco", "quindi", "insomma", "tipo", "praticamente", "vabbè", "boh",
    "comunque", "esatto", "guarda", "senti",
}
# The ranges measured on the user's real meetings (#336), shown next to each number.
REAL = {
    "words per line": "17–18",
    "lines < 5 words": "32–36%",
    "lines ending . ? !": "77–82%",
    "repeated words": "0.8–1.7%",
    "fillers / 1000 words": "60–64",
    "capitalised / 1000 words": "55–77",
    "words per minute": "105–123",
    "speaker changes / minute": "2.4–4.2",
    "Io line, characters": "~79",
    "Altri line, characters": "~127",
}


def form(text):
    rows = [m for m in map(LINE.match, text.splitlines()) if m]
    if not rows:
        return None
    seconds = [int(h) * 3600 + int(m) * 60 + int(s) for h, m, s, _, _ in (r.groups() for r in rows)]
    minutes = max((seconds[-1] - seconds[0]) / 60, 1 / 60)
    words = short = ended = repeated = fillers = capitals = changes = 0
    chars = {"Io": [], "Altri": []}
    previous = None
    for row in rows:
        speaker, line = row.group(4), row.group(5).strip()
        tokens = WORD.findall(line)
        words += len(tokens)
        short += len(tokens) < 5
        ended += line.endswith((".", "?", "!"))
        lower = [t.lower() for t in tokens]
        repeated += sum(a == b for a, b in zip(lower, lower[1:]))
        fillers += sum(t in FILLERS for t in lower)
        capitals += sum(t[0].isupper() for t in tokens[1:])
        chars[speaker].append(len(line))
        changes += previous is not None and speaker != previous
        previous = speaker
    n = len(rows)
    mean = lambda xs: sum(xs) / len(xs) if xs else 0.0  # noqa: E731
    return {
        "lines": n,
        "characters": len(text),
        "minutes": round(minutes, 1),
        "words": words,
        "words per line": round(words / n, 1),
        "lines < 5 words": f"{100 * short / n:.0f}%",
        "lines ending . ? !": f"{100 * ended / n:.0f}%",
        "repeated words": f"{100 * repeated / words:.1f}%",
        "fillers / 1000 words": round(1000 * fillers / words),
        "capitalised / 1000 words": round(1000 * capitals / words),
        "words per minute": round(words / minutes),
        "speaker changes / minute": round(changes / minutes, 1),
        "Io line, characters": round(mean(chars["Io"])),
        "Altri line, characters": round(mean(chars["Altri"])),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("sources", nargs="+", help="source files (.md)")
    args = parser.parse_args()
    results = {}
    for path in args.sources:
        with open(path, encoding="utf-8") as f:
            results[path.rsplit("/", 1)[-1].removesuffix(".md")] = form(f.read())
    names = [k for k, v in results.items() if v]
    if not names:
        sys.exit("no transcript lines found")
    keys = list(results[names[0]])
    print("| Measure | " + " | ".join(names) + " | Real meetings |")
    print("|---" * (len(names) + 2) + "|")
    for key in keys:
        cells = [str(results[n][key]) for n in names]
        print(f"| {key} | " + " | ".join(cells) + f" | {REAL.get(key, '')} |")


if __name__ == "__main__":
    main()
