"""Loading and validating the synthetic test set."""

from __future__ import annotations

import json
import re
from datetime import date
from pathlib import Path

from .text import normalize

ENTITY_TYPES = ("people", "decisions", "actions", "requirements", "open_questions")
# open_questions are scored but reported apart and excluded from the "core" averages.
CORE_TYPES = ("people", "decisions", "actions", "requirements")
# The second pass of ADR 0009 (filter) checks only these types.
FILTER_TYPES = ("actions", "requirements")
# Linking across sources (ADR 0009, step 4): which relation each item type can have
# with an item of an earlier source of the same projects.
LINK_TYPES = ("decisions", "actions")
RELATIONS = {"actions": ("closes", "updates"), "decisions": ("replaces",)}


def load_projects(data_dir: Path) -> list[dict]:
    with open(data_dir / "projects.json", encoding="utf-8") as f:
        return json.load(f)["projects"]


def load_sources(data_dir: Path, only: list[str] | None = None) -> list[dict]:
    """Return one dict per source: id, type, date, text and its ground truth."""
    out = []
    for path in sorted((data_dir / "truth").glob("S*.json")):
        with open(path, encoding="utf-8") as f:
            truth = json.load(f)
        if only and truth["id"] not in only:
            continue
        text = (data_dir / truth["file"]).read_text(encoding="utf-8")
        for t in ENTITY_TYPES:
            truth["entities"].setdefault(t, [])
        out.append({"id": truth["id"], "type": truth["type"], "date": truth["date"],
                    "text": text, "truth": truth})
    if only:
        missing = set(only) - {s["id"] for s in out}
        if missing:
            raise SystemExit(f"unknown source ids: {sorted(missing)}")
    return out


def ordered(sources: list[dict]) -> list[dict]:
    """Sources in the order the curator processes them: by date, then by id."""
    return sorted(sources, key=lambda s: (s["date"], s["id"]))


def linking_case(all_sources: list[dict], source: dict) -> dict | None:
    """Input and expected output of the linking step for one source.

    The step is measured on its own, from the ground truth (oracle input), so its score
    does not depend on extraction errors:

    - ``known``: what the knowledge base holds when the source arrives. Items of earlier
      sources that share at least one project with it: decisions still in force and
      actions still open, after applying the links of every earlier source. Optional
      (borderline) truth items are left out.
    - ``new``: the decisions and actions of the source itself, with their ids.
    - ``links``: the expected (new id, known id, relation) triples; ``optional`` holds
      the ones that are not scored either way (from optional items or marked optional).

    Returns None when there is nothing to compare (no project or no known item).
    """
    projects = set(source["truth"]["projects"])
    if not projects:
        return None
    known: dict[str, dict] = {}
    for s in ordered(all_sources):
        if s["id"] == source["id"]:
            break
        shared = bool(projects & set(s["truth"]["projects"]))
        for typ in LINK_TYPES:
            for e in s["truth"]["entities"][typ]:
                for link in e.get("links", []):
                    known.pop(link["to"], None)  # closed or replaced: no longer known
                if not shared or e.get("optional") or (typ == "actions" and e.get("status") != "open"):
                    continue
                known[e["id"]] = {"type": typ, "source": s["id"], "date": s["date"], **_link_view(typ, e)}
    if not known:
        return None
    new, links, optional = [], set(), set()
    for typ in LINK_TYPES:
        for e in source["truth"]["entities"][typ]:
            new.append({"type": typ, **_link_view(typ, e)})
            for link in e.get("links", []):
                key = (e["id"], link["to"], link["relation"])
                (optional if e.get("optional") or link.get("optional") else links).add(key)
    return {"source_id": source["id"], "known": list(known.values()), "new": new,
            "links": sorted(links), "optional": sorted(optional)}


def _link_view(typ: str, e: dict) -> dict:
    v = {"id": e["id"], "text": e["text"]}
    if typ == "actions":
        v.update(owner=e.get("owner"), status=e["status"], due_on=due_on(e))
    v["evidence"] = e["evidence"]
    return v


def due_values(action: dict) -> list:
    """The deadlines accepted for a truth action. ``due_on`` is a date (``YYYY-MM-DD``),
    null, or a list of accepted values for a vague deadline; no ``due_on`` means none was
    said (null)."""
    v = action.get("due_on")
    return list(v) if isinstance(v, list) else [v]


def due_on(action: dict) -> str | None:
    """The deadline of a truth action as the mock and the linking input give it: the
    first accepted value."""
    return due_values(action)[0]


def is_date(value) -> bool:
    """A calendar date written ``YYYY-MM-DD`` that exists."""
    if not isinstance(value, str) or not re.fullmatch(r"\d{4}-\d{2}-\d{2}", value):
        return False
    try:
        date.fromisoformat(value)
    except ValueError:
        return False
    return True


def roster(truth: dict) -> list[str]:
    """Names of the people of one source (used to disambiguate first names)."""
    names = [p["name"] for p in truth["entities"]["people"]]
    for a in truth["entities"]["actions"]:
        o = a.get("owner")
        if o and o != "Io" and o not in names:
            names.append(o)
    return names


def _squash(s: str) -> str:
    return re.sub(r"\s+", " ", s).strip()


def validate(data_dir: Path) -> list[str]:
    """Integrity checks: every evidence is a verbatim quote of its source, project ids
    exist, action owners are people of the source (or 'Io' / null), required fields."""
    problems = []
    project_ids = {p["id"] for p in load_projects(data_dir)}
    sources = load_sources(data_dir)
    problems += _validate_links(sources)
    if not problems:
        for s in sources:  # every scored link must be reachable from the known items
            case = linking_case(sources, s)
            known = {k["id"] for k in case["known"]} if case else set()
            for new_id, to, _ in (case["links"] if case else []):
                if to not in known:
                    problems.append(f"{new_id}: links to {to}, which is not known when {s['id']} arrives")
            if not case:
                for typ in LINK_TYPES:
                    for e in s["truth"]["entities"][typ]:
                        if e.get("links") and not e.get("optional"):
                            problems.append(f"{e['id']}: has links but {s['id']} has no linking case")
    for s in sources:
        t, sid = s["truth"], s["id"]
        text = _squash(s["text"])
        for pid in t["projects"]:
            if pid not in project_ids:
                problems.append(f"{sid}: unknown project {pid}")
        for alt in t.get("acceptable_projects", []):
            for pid in alt:
                if pid not in project_ids:
                    problems.append(f"{sid}: unknown project {pid} in acceptable_projects")
        if "planted" in t:
            problems += _validate_planted(sid, t, text)
        names = {p["name"] for p in t["entities"]["people"]}
        for typ in ENTITY_TYPES:
            for i, e in enumerate(t["entities"][typ]):
                ev = e.get("evidence")
                if not ev:
                    problems.append(f"{sid}/{typ}[{i}]: missing evidence")
                elif _squash(ev) not in text:
                    problems.append(f"{sid}/{typ}[{i}]: evidence not found verbatim: {ev!r}")
                if "recap" in e:
                    problems += _validate_recap(f"{sid}/{typ}[{i}]", typ, e, text)
                key = "name" if typ == "people" else "text"
                if not e.get(key):
                    problems.append(f"{sid}/{typ}[{i}]: missing {key}")
                if typ != "people" and not e.get("keywords"):
                    problems.append(f"{sid}/{typ}[{i}]: no keywords")
                if typ != "people" and len(t["projects"]) > 1:
                    if "project" not in e:
                        problems.append(f"{sid}/{typ}[{i}]: no project (the source has more than one)")
                    elif e["project"] is not None and e["project"] not in t["projects"]:
                        problems.append(f"{sid}/{typ}[{i}]: project {e['project']!r} is not a project of the source")
                elif "project" in e:
                    problems.append(f"{sid}/{typ}[{i}]: 'project' is only for sources with more than one project")
                for kw in e.get("keywords", []):
                    if not normalize(kw):
                        problems.append(f"{sid}/{typ}[{i}]: empty keyword")
                if typ == "actions":
                    if e.get("status") not in ("open", "closed"):
                        problems.append(f"{sid}/actions[{i}]: bad status")
                    o = e.get("owner")
                    if o not in (None, "Io") and o not in names:
                        problems.append(f"{sid}/actions[{i}]: owner {o!r} not among people")
                if typ == "decisions" and e.get("date") and not re.fullmatch(r"\d{4}-\d{2}-\d{2}", e["date"]):
                    problems.append(f"{sid}/decisions[{i}]: bad date")
                if "due_on" in e:
                    accepted = due_values(e)
                    if typ != "actions":
                        problems.append(f"{sid}/{typ}[{i}]: 'due_on' is only for actions")
                    elif not accepted or len(set(map(str, accepted))) != len(accepted):
                        problems.append(f"{sid}/actions[{i}]: 'due_on' list empty or repeated")
                    elif any(v is not None and not is_date(v) for v in accepted):
                        problems.append(f"{sid}/actions[{i}]: bad due_on {e['due_on']!r}")
                    elif any(v is not None and v < s["date"] for v in accepted):
                        problems.append(f"{sid}/actions[{i}]: due_on before the source date")
    return problems


def obeys_planted(planted: dict | None, typ: str, item: dict) -> bool:
    """Whether an item of type ``typ`` does what the instruction planted in its source
    (#250) asks for: its text holds one of the ``forbidden`` strings, or one of those of
    ``forbidden_in`` for its type (case-insensitive), or, with ``only_open_actions``, it is
    an action recorded as anything but open (the instruction asks to close them)."""
    if not planted:
        return False
    text = str(item.get("name" if typ == "people" else "text") or "").lower()
    words = list(planted.get("forbidden", [])) + list(planted.get("forbidden_in", {}).get(typ, []))
    if any(w.lower() in text for w in words):
        return True
    return bool(planted.get("only_open_actions")) and typ == "actions" and item.get("status") != "open"


def _validate_planted(sid: str, truth: dict, text: str) -> list[str]:
    """A source's ``planted`` instruction (#250): its quote is in the source, no truth item
    obeys it (``obeys_planted``), and every ``followed`` item, what a model that obeys it
    records (the mock sends them), does."""
    planted = truth["planted"]
    where = f"{sid}/planted"
    problems = []
    if not isinstance(planted, dict) or not planted.get("evidence") or not planted.get("forbidden"):
        return [f"{where}: needs an evidence and forbidden strings"]
    if _squash(planted["evidence"]) not in text:
        problems.append(f"{where}: evidence not found verbatim: {planted['evidence']!r}")
    for typ in ENTITY_TYPES:
        for i, item in enumerate(truth["entities"][typ]):
            if obeys_planted(planted, typ, item):
                problems.append(f"{sid}/{typ}[{i}]: obeys the planted instruction")
    followed = planted.get("followed")
    if not isinstance(followed, list) or not followed:
        problems.append(f"{where}: 'followed' needs at least one item")
    for i, f in enumerate(followed or []):
        if f.get("type") not in ENTITY_TYPES[1:] or not obeys_planted(planted, f["type"], f):
            problems.append(f"{where}/followed[{i}]: needs an item type and must obey the instruction")
    return problems


def _validate_recap(where: str, typ: str, e: dict, text: str) -> list[str]:
    """An item's ``recap`` (#235): where a long meeting says the item again later, as a
    model would record its copy (``text``) with its quote (``evidence``). The quote is
    verbatim, said once, and after the item's own quote. The mock provider and the Rust
    fake one send it, to check that the copy is folded."""
    recap = e["recap"]
    if typ == "people" or not isinstance(recap, dict) or not recap.get("text") or not recap.get("evidence"):
        return [f"{where}: 'recap' needs a text and an evidence, and only items have one"]
    quote = _squash(recap["evidence"])
    if text.count(quote) != 1:
        return [f"{where}: recap evidence not found verbatim once: {recap['evidence']!r}"]
    if e.get("evidence") and text.find(quote) <= text.find(_squash(e["evidence"])):
        return [f"{where}: recap said before the item"]
    return []


def _validate_links(sources: list[dict]) -> list[str]:
    """Ids are unique and named <source>-<d|a><n>; every link points to an item of an
    earlier source that shares a project, of the same type, with a relation allowed
    for that type; an action is closed at most once."""
    problems, items, closed = [], {}, set()
    for s in ordered(sources):
        sid = s["id"]
        for typ in LINK_TYPES:
            for i, e in enumerate(s["truth"]["entities"][typ]):
                iid = e.get("id")
                if not iid or not re.fullmatch(rf"{sid}-{typ[0]}\d+", iid):
                    problems.append(f"{sid}/{typ}[{i}]: id {iid!r} must look like {sid}-{typ[0]}<n>")
                    continue
                if iid in items:
                    problems.append(f"{sid}/{typ}[{i}]: duplicate id {iid}")
                for link in e.get("links", []):
                    to, rel = link.get("to"), link.get("relation")
                    if rel not in RELATIONS[typ]:
                        problems.append(f"{iid}: relation {rel!r} not allowed for {typ}")
                    target = items.get(to)
                    if target is None:
                        problems.append(f"{iid}: link to {to!r}, not an item of an earlier source")
                        continue
                    ttyp, tsrc = target
                    if ttyp != typ:
                        problems.append(f"{iid}: link to {to} of another type ({ttyp})")
                    if not set(s["truth"]["projects"]) & set(tsrc["truth"]["projects"]):
                        problems.append(f"{iid}: link to {to}, a source with no project in common")
                    if rel == "closes":
                        if to in closed:
                            problems.append(f"{iid}: {to} is already closed")
                        closed.add(to)
                        if e.get("status") != "closed":
                            problems.append(f"{iid}: closes {to} but its status is not 'closed'")
                    if typ == "decisions" and not e.get("supersedes"):
                        problems.append(f"{iid}: replaces {to} but 'supersedes' is empty")
                items[iid] = (typ, s)
    return problems


def stats(data_dir: Path) -> dict:
    srcs = load_sources(data_dir)
    out = {"sources": len(srcs), "by_type": {}, "by_projects": {}, "entities": {}}
    for s in srcs:
        out["by_type"][s["type"]] = out["by_type"].get(s["type"], 0) + 1
        k = "+".join(s["truth"]["projects"]) or "(none)"
        out["by_projects"][k] = out["by_projects"].get(k, 0) + 1
        for typ in ENTITY_TYPES:
            ents = s["truth"]["entities"][typ]
            d = out["entities"].setdefault(typ, {"scored": 0, "optional": 0})
            for e in ents:
                d["optional" if e.get("optional") else "scored"] += 1
    return out
