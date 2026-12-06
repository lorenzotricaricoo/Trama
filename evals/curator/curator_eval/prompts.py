"""Prompt and response_format construction for the curator steps of ADR 0009, and the
parsing of the replies.

Steps (one model call each):

- ``assignment``: which projects the source belongs to;
- ``extraction``: people, decisions, actions, requirements and open questions;
- ``filter``: second pass over the extracted actions and requirements (keep or drop);
- ``linking``: which new decisions and actions close, update or replace known ones.

The app has a fifth step, ``copies`` (#235): on a source read in parts, which of its items
are copies of one another. Only the Rust curator runs it (the runner here sends every
source whole); its lines are checked and scored here (``RECORDED_TASKS``).
"""

from __future__ import annotations

import copy
import json
import re
from pathlib import Path

from .dataset import ENTITY_TYPES, FILTER_TYPES

TASKS = ("assignment", "extraction", "filter", "linking")
# The steps a recorded line may hold: those of the runner, and the copies step of the Rust
# curator (#235), whose prompt and schema are here too.
RECORDED_TASKS = TASKS + ("copies",)
FORMATS = ("json_schema", "json_object", "none")
RELATIONS = ("closes", "updates", "replaces")
LANGUAGES = {"en": "English", "it": "Italian", "fr": "French", "de": "German", "es": "Spanish"}


def in_language(text: str, language: str) -> str:
    """The prompts and schemas say "Italian" where they mean the language of the source
    (as the app's ``in_language`` does)."""
    name = LANGUAGES.get(language.split("-")[0].lower(), "English")
    return text if name == "Italian" else text.replace("Italian", name)


def language_of(source: dict) -> str:
    """The language a source is written in: its truth's ``language``, Italian by default."""
    return (source.get("truth") or {}).get("language", "it")


class PromptKit:
    def __init__(self, root: Path, projects: list[dict]):
        self.projects = projects
        self.templates = {t: (root / "prompts" / f"{t}.txt").read_text(encoding="utf-8") for t in TASKS}
        self.schemas = {}
        for t in TASKS:
            with open(root / "schemas" / f"{t}.schema.json", encoding="utf-8") as f:
                self.schemas[t] = json.load(f)
        ids = [p["id"] for p in projects]
        item = self.schemas["assignment"]["properties"]["assignments"]["items"]
        item["properties"]["project_id"]["enum"] = ids

    def project_block(self) -> str:
        return "\n".join(f"- {p['id']}: {p['name']} — {p['description']}" for p in self.projects)

    def schema(self, task: str, language: str = "it") -> dict:
        schema = copy.deepcopy(self.schemas[task])
        if language_name_is_italian(language):
            return schema
        return json.loads(in_language(json.dumps(schema, ensure_ascii=False), language))

    def messages(self, task: str, source: dict, fmt: str, context=None) -> list[dict]:
        """``context``: the candidates for ``filter`` ({type: [items]}), the linking case
        (dataset.linking_case) for ``linking``; unused otherwise."""
        if fmt == "json_schema":
            hint = "\nRespond with the JSON object only."
        else:
            hint = ("\nRespond with a single JSON object (no prose, no code fences) that follows "
                    "this JSON schema exactly:\n" + json.dumps(self.schemas[task], ensure_ascii=False))
        language = language_of(source)
        system = self.templates[task].replace("{format_hint}", hint)
        if task in ("assignment", "extraction"):
            system = system.replace("{projects}", self.project_block())
        system = in_language(system, language)
        header = f"SOURCE (type: {source['type']}, date: {source['date']})"
        if task == "linking":
            user = linking_user_message(header, context)
        else:
            user = f"{header}\n<source_text>\n{fenced(source['text'].strip())}\n</source_text>"
            if task == "filter":
                user += "\n\nCANDIDATES\n" + json.dumps(filter_candidates_view(context), ensure_ascii=False, indent=1)
        return [{"role": "system", "content": system}, {"role": "user", "content": user}]

    def response_format(self, task: str, fmt: str, language: str = "it") -> dict | None:
        if fmt == "json_schema":
            return {"type": "json_schema",
                    "json_schema": {"name": f"curator_{task}", "strict": True,
                                    "schema": self.schema(task, language)}}
        if fmt == "json_object":
            return {"type": "json_object"}
        return None


# A tag the source writes that a model could read as one of the tags it sits between: `<`,
# spaces, an optional `/`, spaces, `source` and `text` joined by `_`, `-` or spaces, not
# followed by a letter, digit, `_` or `-`, then anything but `<` up to the next `>`. Spaces
# are ASCII ones and the non-breaking ones; letters are ASCII in any case. Look-alike
# characters (fullwidth, Cyrillic) are left as they are. As the app's `tag_space` and
# `fenced` (crates/core/src/curator/prompt.rs); both run tests/fenced_cases.json.
_S = "[ \t\n\f\r  ]"
_SOURCE_TAG = re.compile(rf"<{_S}*/?{_S}*source(?:[_-]|{_S}+)text(?![a-z0-9_-])[^<>]*>",
                         re.IGNORECASE | re.ASCII)


def fenced(text: str) -> str:
    """The source text with every such tag made harmless, its ``<`` and ``>`` turned into
    ``‹`` and ``›``, so that it cannot close the tags it sits between (#250)."""
    return _SOURCE_TAG.sub(lambda m: "‹" + m.group(0)[1:-1] + "›", text)


def language_name_is_italian(language: str) -> bool:
    return LANGUAGES.get(language.split("-")[0].lower(), "English") == "Italian"


def filter_candidates_view(candidates: dict) -> dict:
    """What the filter sees of each candidate: its index and the extracted fields."""
    out = {}
    for typ in FILTER_TYPES:
        rows = []
        for i, e in enumerate(candidates.get(typ, [])):
            row = {"index": i, "text": e.get("text")}
            if typ == "actions":
                row.update(owner=e.get("owner"), status=e.get("status"))
            row["evidence"] = e.get("evidence")
            rows.append(row)
        out[typ] = rows
    return out


def linking_user_message(header: str, case: dict) -> str:
    def rows(items, with_source):
        out = []
        for e in items:
            r = {"id": e["id"], "type": e["type"][:-1], "text": e["text"]}
            if e["type"] == "actions":
                r.update(owner=e.get("owner"), status=e.get("status"), due_on=e.get("due_on"))
            if with_source:
                r["from_source_of"] = e["date"]
            else:
                r["evidence"] = e.get("evidence")
            out.append(r)
        return json.dumps(out, ensure_ascii=False, indent=1)

    return (f"NEW {header}\n\nKNOWN ITEMS (decisions in force and open actions of the same projects)\n"
            f"{rows(case['known'], True)}\n\nNEW ITEMS (from this source)\n{rows(case['new'], False)}")


def parse_json_content(content: str | None):
    """Parse a model reply into JSON. Tolerates code fences and leading/trailing prose.
    Returns (obj, error)."""
    if content is None:
        return None, "empty content"
    s = content.strip()
    if s.startswith("```"):
        s = s.split("\n", 1)[1] if "\n" in s else s[3:]
        if s.rstrip().endswith("```"):
            s = s.rstrip()[:-3]
    try:
        return json.loads(s), None
    except json.JSONDecodeError:
        a, b = s.find("{"), s.rfind("}")
        if a != -1 and b > a:
            try:
                return json.loads(s[a:b + 1]), None
            except json.JSONDecodeError as e:
                return None, f"invalid JSON: {e}"
        return None, "no JSON object found"


def _num(x):
    if isinstance(x, bool):
        return None
    try:
        v = float(x)
    except (TypeError, ValueError, OverflowError):
        return None
    return None if v != v else min(1.0, max(0.0, v))  # NaN -> None


def _list(x) -> list:
    return x if isinstance(x, list) else []


def _empty(task: str) -> dict:
    if task == "assignment":
        return {"assignments": [], "decision_confidence": None, "new_project": None}
    if task == "extraction":
        return {k: [] for k in ENTITY_TYPES}
    if task == "filter":
        return {k: [] for k in FILTER_TYPES}
    if task == "copies":
        return {"groups": []}
    return {"links": []}


def coerce(task: str, obj, project_ids: set[str]) -> tuple[dict, list[str]]:
    """Bring a parsed reply to the expected shape; report what had to be fixed."""
    warnings = []
    if not isinstance(obj, dict):
        return _empty(task), ["reply is not an object"]
    if task == "assignment":
        out, seen = [], set()
        for a in _list(obj.get("assignments")):
            if not isinstance(a, dict):
                warnings.append("non-object assignment")
                continue
            pid = str(a.get("project_id", "")).strip()
            if pid not in project_ids:
                warnings.append(f"unknown project id {pid!r}")
                continue
            if pid in seen:
                continue
            seen.add(pid)
            out.append({"project_id": pid, "confidence": _num(a.get("confidence")), "reason": a.get("reason")})
        # A proposed new project is kept as it is: the scoring does not measure it.
        new_project = obj.get("new_project") if isinstance(obj.get("new_project"), dict) else None
        return {"assignments": out, "decision_confidence": _num(obj.get("decision_confidence")),
                "new_project": new_project}, warnings
    if task == "filter":
        res = {}
        for k in FILTER_TYPES:
            clean = []
            for v in _list(obj.get(k)):
                if not isinstance(v, dict) or isinstance(v.get("index"), bool):
                    warnings.append(f"bad verdict in {k}")
                    continue
                try:
                    idx = int(v.get("index"))
                except (TypeError, ValueError, OverflowError):
                    warnings.append(f"bad verdict index in {k}")
                    continue
                keep = v.get("keep")
                if not isinstance(keep, bool):
                    keep = str(keep).strip().lower() not in ("false", "no", "0", "drop")
                    warnings.append("verdict keep coerced")
                clean.append({"index": idx, "keep": keep, "reason": v.get("reason"),
                              "confidence": _num(v.get("confidence"))})
            res[k] = clean
        return res, warnings
    if task == "copies":
        clean = []
        for g in _list(obj.get("groups")):
            if not isinstance(g, dict):
                warnings.append("non-object group")
                continue
            labels = [str(x).strip() for x in _list(g.get("labels"))]
            clean.append({"labels": labels, "confidence": _num(g.get("confidence")), "reason": g.get("reason")})
        return {"groups": clean}, warnings
    if task == "linking":
        clean = []
        for v in _list(obj.get("links")):
            if not isinstance(v, dict):
                warnings.append("non-object link")
                continue
            rel = str(v.get("relation") or "").strip().lower()
            if rel not in RELATIONS:
                warnings.append(f"unknown relation {rel!r}")
                continue
            clean.append({"new_id": str(v.get("new_id") or "").strip(),
                          "known_id": str(v.get("known_id") or "").strip(),
                          "relation": rel, "confidence": _num(v.get("confidence")), "reason": v.get("reason")})
        return {"links": clean}, warnings
    res = {}
    for k in ENTITY_TYPES:
        items = obj.get(k)
        if items is None:
            warnings.append(f"missing {k}")
            items = []
        clean = []
        for e in items if isinstance(items, list) else []:
            if not isinstance(e, dict):
                warnings.append(f"non-object item in {k}")
                continue
            e = dict(e)
            e["confidence"] = _num(e.get("confidence"))
            if k != "people":
                pid = e.get("project")
                if pid is not None and str(pid).strip() not in project_ids:
                    warnings.append(f"unknown project id {pid!r} on an item")
                    pid = None
                e["project"] = None if pid is None else str(pid).strip()
            if k == "actions" and e.get("status") not in ("open", "closed"):
                st = str(e.get("status") or "").strip().lower()
                e["status"] = "closed" if st in ("closed", "done", "completed", "chiusa", "chiuso", "fatto") else "open"
                warnings.append("action status coerced")
            clean.append(e)
        res[k] = clean
    return res, warnings


def degenerate(task: str, parsed: dict) -> list[str]:
    """Signs of a schema-valid but degenerate reply (spike #12: empty strings,
    confidence 0, empty reasons). The curator retries such replies; the evaluation
    counts them."""
    problems = []

    def check(label, conf, *texts):
        if conf == 0.0:
            problems.append(f"{label}: confidence 0")
        if any(not isinstance(t, str) or not t.strip() for t in texts):
            problems.append(f"{label}: empty text")

    if task == "assignment":
        for a in parsed["assignments"]:
            check("assignment", a.get("confidence"), a.get("reason"))
    elif task == "extraction":
        for k in ENTITY_TYPES:
            for e in parsed[k]:
                check(k, e.get("confidence"), e.get("name") if k == "people" else e.get("text"), e.get("evidence"))
    elif task == "filter":
        for k in FILTER_TYPES:
            for v in parsed[k]:
                check(f"filter {k}", v.get("confidence"), v.get("reason"))
    elif task == "copies":
        for g in parsed["groups"]:
            check("copies group", g.get("confidence"), g.get("reason"))
            if len(g.get("labels") or []) < 2:
                problems.append("copies group: fewer than two labels")
    else:
        for v in parsed["links"]:
            check("link", v.get("confidence"), v.get("new_id"), v.get("known_id"), v.get("reason"))
    return sorted(set(problems))
