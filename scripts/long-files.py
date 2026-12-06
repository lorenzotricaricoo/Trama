#!/usr/bin/env python3
"""Lists the tracked source files longer than a limit (800 lines by default).

Rust, TypeScript, CSS and Python files only. Left out: the generated TypeScript bindings
(`apps/desktop/src/bindings.ts`, see docs/development/bindings.md) and test fixtures. Lock
files and data (JSON, Markdown) are not source files, so their extensions are not scanned.

This is a warning, never a failure: the exit code is 0 whatever it finds, so a long file
does not block a merge (#278). In GitHub Actions it prints one `::warning` annotation and
appends the table to the job summary; elsewhere it just prints the table.

Standard library only. Run it from anywhere inside the repository:

    python3 -I scripts/long-files.py [--limit N]
"""

import argparse
import os
import subprocess
import sys

EXTENSIONS = (".rs", ".ts", ".tsx", ".css", ".py")

# Generated or fixture files, by path from the repository root.
EXCLUDED_FILES = {"apps/desktop/src/bindings.ts"}
EXCLUDED_DIRS = ("fixtures/", "testdata/")
EXCLUDED_NAMES = {"fixtures.ts"}


def is_excluded(path):
    name = path.rsplit("/", 1)[-1]
    return (
        path in EXCLUDED_FILES
        or name in EXCLUDED_NAMES
        or any(path.startswith(d) or f"/{d}" in path for d in EXCLUDED_DIRS)
    )


def tracked_files():
    out = subprocess.run(
        ["git", "ls-files", "-z"], check=True, capture_output=True
    ).stdout.decode()
    return [p for p in out.split("\0") if p.endswith(EXTENSIONS) and not is_excluded(p)]


def line_count(path):
    with open(path, "rb") as f:
        return sum(chunk.count(b"\n") for chunk in iter(lambda: f.read(1 << 16), b""))


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--limit", type=int, default=800, help="longest allowed file")
    limit = parser.parse_args().limit

    root = subprocess.run(
        ["git", "rev-parse", "--show-toplevel"], check=True, capture_output=True, text=True
    ).stdout.strip()
    os.chdir(root)

    long_files = sorted(
        ((n, p) for p in tracked_files() if (n := line_count(p)) > limit),
        key=lambda item: (-item[0], item[1]),
    )

    print(f"{len(long_files)} source files over {limit} lines")
    for n, path in long_files:
        print(f"{n:6}  {path}")

    if long_files and os.environ.get("GITHUB_ACTIONS") == "true":
        print(
            f"::warning title=Long source files::{len(long_files)} source files are over "
            f"{limit} lines; the longest is {long_files[0][1]} ({long_files[0][0]}). "
            "The full list is in the job summary."
        )
        summary = os.environ.get("GITHUB_STEP_SUMMARY")
        if summary:
            with open(summary, "a", encoding="utf-8") as f:
                f.write(f"### {len(long_files)} source files over {limit} lines\n\n")
                f.write("| Lines | File |\n|------:|------|\n")
                for n, path in long_files:
                    f.write(f"| {n} | `{path}` |\n")

    return 0


if __name__ == "__main__":
    sys.exit(main())
