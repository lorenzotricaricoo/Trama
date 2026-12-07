"""The questions of the search evaluation (#287): loading and integrity checks.

The questions are in ``data/questions.json``; what they expect is checked against the
truth of the synthetic sources. The search itself is measured by the Rust test
``crates/core/tests/search_eval.rs``, which needs no model.
"""

from __future__ import annotations

import json
from pathlib import Path

from .dataset import load_projects, load_sources
from .text import normalize

KINDS = (
    "fact",
    "decision",
    "change_over_time",
    "owner",
    "open_question",
    "person",
    "paraphrase",
    "unanswerable",
)
# What a paraphrase question says again.
BASE_KINDS = ("fact", "decision", "owner", "open_question", "person")
LANGUAGES = ("it", "en")
# Items by prefix letter: the id of the truth for decisions and actions, the 1-based
# position in the list for requirements and open questions.
ITEM_LISTS = {"d": "decisions", "a": "actions", "r": "requirements", "q": "open_questions"}
MIN_QUESTIONS, MAX_QUESTIONS = 30, 40
MIN_PER_KIND = {"change_over_time": 5, "unanswerable": 5}


def load_questions(data_dir: Path) -> list[dict]:
    with open(data_dir / "questions.json", encoding="utf-8") as f:
        return json.load(f)["questions"]


def kept_items(sources: list[dict]) -> dict[str, dict]:
    """The items the curator keeps, by the id a question uses: every scored item, except
    an action that closes or updates an earlier one, which is no item of its own."""
    kept = {}
    for s in sources:
        for letter, typ in ITEM_LISTS.items():
            for position, e in enumerate(s["truth"]["entities"][typ], 1):
                if e.get("optional"):
                    continue
                relations = {link["relation"] for link in e.get("links", [])}
                if typ == "actions" and relations & {"closes", "updates"}:
                    continue
                iid = e["id"] if "id" in e else f"{s['id']}-{letter}{position}"
                kept[iid] = {"source": s["id"], "type": typ, "text": e["text"]}
    return kept


def validate(data_dir: Path) -> list[str]:
    problems = []
    questions = load_questions(data_dir)
    sources = load_sources(data_dir)
    kept = kept_items(sources)
    source_ids = {s["id"] for s in sources}
    people = {p["name"] for s in sources for p in s["truth"]["entities"]["people"]}
    projects = {p["id"] for p in load_projects(data_dir)}
    corpus = normalize(" ".join(s["text"] for s in sources))
    corpus_words = set(corpus.split())

    if not MIN_QUESTIONS <= len(questions) <= MAX_QUESTIONS:
        problems.append(f"questions: {len(questions)}, expected {MIN_QUESTIONS} to {MAX_QUESTIONS}")
    by_kind: dict[str, int] = {}
    seen = set()
    for q in questions:
        qid = q.get("id", "?")
        if qid in seen:
            problems.append(f"{qid}: duplicate id")
        seen.add(qid)
        kind = q.get("kind")
        by_kind[kind] = by_kind.get(kind, 0) + 1
        if kind not in KINDS:
            problems.append(f"{qid}: unknown kind {kind!r}")
        if not q.get("question", "").strip().endswith("?"):
            problems.append(f"{qid}: not a question")
        if q.get("language", "it") not in LANGUAGES:
            problems.append(f"{qid}: unknown language {q['language']!r}")
        if (kind == "paraphrase") != ("paraphrase_of" in q):
            problems.append(f"{qid}: 'paraphrase_of' goes with the kind 'paraphrase' and no other")
        if "paraphrase_of" in q and q["paraphrase_of"] not in BASE_KINDS:
            problems.append(f"{qid}: unknown paraphrase_of {q['paraphrase_of']!r}")
        expect = q.get("expect", {})
        for key in expect:
            if key not in ("items", "people", "projects", "sources"):
                problems.append(f"{qid}: unknown expectation {key!r}")
        for iid in expect.get("items", []):
            if iid not in kept:
                problems.append(f"{qid}: {iid} is not an item the curator keeps")
        for name in expect.get("people", []):
            if name not in people:
                problems.append(f"{qid}: {name!r} is not a person of the sources")
        for pid in expect.get("projects", []):
            if pid not in projects:
                problems.append(f"{qid}: unknown project {pid}")
        for sid in expect.get("sources", []):
            if sid not in source_ids:
                problems.append(f"{qid}: unknown source {sid}")
        if kind == "unanswerable":
            if any(expect.get(key) for key in expect):
                problems.append(f"{qid}: an unanswerable question expects nothing")
            if not q.get("absent"):
                problems.append(f"{qid}: an unanswerable question lists the words no source has")
            for word in q.get("absent", []):
                if normalize(word) in corpus_words:
                    problems.append(f"{qid}: {word!r} is in a source")
        else:
            if "absent" in q:
                problems.append(f"{qid}: 'absent' is only for unanswerable questions")
            if not any(expect.get(key) for key in expect):
                problems.append(f"{qid}: expects nothing")
    for kind, least in MIN_PER_KIND.items():
        if by_kind.get(kind, 0) < least:
            problems.append(f"questions: {by_kind.get(kind, 0)} of kind {kind}, at least {least}")
    for kind in KINDS:
        if not by_kind.get(kind):
            problems.append(f"questions: none of kind {kind}")
    return problems
