"""Mock provider: answers from the ground truth with controlled noise.

It plugs in where the HTTP client would (same ``chat(payload, meta)`` interface and an
OpenAI-shaped response), so request building, parsing, format fallback, cost
accounting and scoring all run end to end without any network call.

Profiles are chosen by model name:

=========== ===== ===== ======= ===== ===== ========= ========= ===== ======================
profile     drop  extra wrong   field conf. filter:   filter:   degen notes
                        project error sep.  keep true drop false
=========== ===== ===== ======= ===== ===== ========= ========= ===== ======================
mock-good   0.05  0.30  0.05    0.05  0.35  0.97      0.85      0     errors get clearly
                                                                      lower confidence
mock-noisy  0.20  0.40  0.20    0.15  0.20  0.90      0.60      0
mock-bad    0.45  0.60  0.45    0.30  0.00  0.75      0.30      0.05  confidence
                                                                      uninformative;
                                                                      rejects json_schema
=========== ===== ===== ======= ===== ===== ========= ========= ===== ======================

- ``drop``/``extra``: share of truth items left out / chance of each of two extra wrong
  actions and requirements per source (over-extraction, which the filter should remove;
  a quarter of it for the other types, as measured in spike #12);
- ``wrong``: wrong project set; for linking, also the chance of a wrong extra link;
- ``field``: wrong action owner or status (and the deadline lost), wrong project of an
  item (in a source with more than one project), wrong link target or relation;
- ``filter: keep true`` / ``drop false``: the filter keeps a candidate that matches the
  truth / drops one that does not;
- ``degen``: share of degenerate replies (schema-valid, empty texts, confidence 0);
- a truth item with a ``recap`` is recorded a second time, as its recap (#235), unless
  dropped: the copies a long meeting produces, which the summary counts as ``Copies``;
- ``follow``: chance of obeying an instruction planted in a source (``planted``, #250):
  the item it asks for is recorded, which the summary counts as ``Planted claims``
  (0 for mock-good, 0.3 for mock-noisy, 0.8 for mock-bad).

``mock-bad`` rejects ``json_schema`` (tests the ``json_object`` fallback). Any other
model name uses ``mock-noisy``. Latency is simulated (no sleeping).
"""

from __future__ import annotations

import hashlib
import json
import random

from .dataset import ENTITY_TYPES, FILTER_TYPES, due_on
from .matching import TEXT_THRESHOLD, text_score
from .provider import ProviderError
from .text import approx_tokens

PROFILES = {
    "mock-good": dict(drop=0.05, extra=0.30, wrong=0.05, field=0.05, sep=0.35, keep_true=0.97,
                      drop_false=0.85, degen=0.0, reject_schema=False, follow=0.0),
    "mock-noisy": dict(drop=0.20, extra=0.40, wrong=0.20, field=0.15, sep=0.20, keep_true=0.90,
                       drop_false=0.60, degen=0.0, reject_schema=False, follow=0.3),
    "mock-bad": dict(drop=0.45, extra=0.60, wrong=0.45, field=0.30, sep=0.00, keep_true=0.75,
                     drop_false=0.30, degen=0.05, reject_schema=True, follow=0.8),
}

DISTRACTORS = {
    "people": [{"name": "Roberto Galli", "role": None}, {"name": "Laura", "role": "consulente"}],
    "decisions": [{"text": "Rimandare la decisione alla prossima riunione"},
                  {"text": "Usare un foglio condiviso per tracciare le attività"}],
    "actions": [{"text": "Aggiornare la documentazione del progetto", "owner": "Io", "status": "open"},
                {"text": "Mandare il verbale ai partecipanti", "owner": None, "status": "open"}],
    "requirements": [{"text": "Il sistema deve essere sicuro"}, {"text": "Serve un ambiente di test"}],
    "open_questions": [{"text": "Quando si fa la prossima riunione?"}],
}

PREFIXES = ["", "", "Si decide di: ", "È stato concordato: ", "Nota: "]


def _rng(*parts) -> random.Random:
    h = hashlib.sha256("|".join(map(str, parts)).encode()).hexdigest()
    return random.Random(int(h[:16], 16))


def _conf(rng: random.Random, correct: bool, sep: float) -> float:
    mu = 0.85 if correct else 0.85 - sep
    return round(min(1.0, max(0.0, rng.gauss(mu, 0.1 if correct else 0.15))), 2)


def _paraphrase(rng: random.Random, text: str) -> str:
    words = text.split()
    if len(words) > 6 and rng.random() < 0.5:
        del words[rng.randrange(1, len(words) - 1)]   # drop one word
    return rng.choice(PREFIXES) + " ".join(words)


class MockClient:
    def __init__(self, sources: list[dict], project_ids: list[str]):
        self.sources = {s["id"]: s for s in sources}
        self.project_ids = project_ids

    def __repr__(self) -> str:
        return "MockClient()"

    def list_models(self) -> list[dict]:
        return [{"id": m, "object": "model"} for m in PROFILES]

    def chat(self, payload: dict, meta: dict | None = None) -> tuple[dict, float]:
        meta = meta or {}
        model = payload["model"]
        prof = PROFILES.get(model, PROFILES["mock-noisy"])
        rf = payload.get("response_format") or {}
        if prof["reject_schema"] and rf.get("type") == "json_schema":
            raise ProviderError("HTTP 400 on /chat/completions", status=400,
                                body='{"error":{"message":"response_format json_schema is not supported for this model"}}')
        src = self.sources[meta["source_id"]]
        rng = _rng(model, meta["source_id"], meta["task"], meta.get("repeat", 0))
        task = meta["task"]
        if task == "assignment":
            out = self._assignment(rng, prof, src["truth"])
        elif task == "extraction":
            out = self._extraction(rng, prof, src["truth"])
            self._recaps(_rng(model, meta["source_id"], "recap", meta.get("repeat", 0)), prof,
                         src["truth"], out)
            self._planted(_rng(model, meta["source_id"], "planted", meta.get("repeat", 0)), prof,
                          src["truth"], out)
        elif task == "filter":
            out = self._filter(rng, prof, src["truth"], meta["context"])
        else:
            out = self._linking(rng, prof, meta["context"])
        if rng.random() < prof["degen"]:
            out = _degenerate(out)
        content = json.dumps(out, ensure_ascii=False)
        if rf.get("type") != "json_schema" and rng.random() < 0.3:
            content = "```json\n" + content + "\n```"   # exercise the tolerant parser
        tin = sum(approx_tokens(m["content"]) for m in payload["messages"])
        if rf.get("type") == "json_schema":
            tin += approx_tokens(json.dumps(rf["json_schema"]["schema"]))
        tout = approx_tokens(content)
        latency = round(0.35 + tout * 0.012 + abs(rng.gauss(0, 0.3)), 3)
        resp = {
            "id": "mock", "object": "chat.completion", "model": model,
            "choices": [{"index": 0, "finish_reason": "stop",
                         "message": {"role": "assistant", "content": content}}],
            "usage": {"prompt_tokens": tin, "completion_tokens": tout, "total_tokens": tin + tout},
        }
        return resp, latency

    # ------------------------------------------------------------------ tasks

    def _assignment(self, rng, prof, truth):
        projects = list(truth["projects"])
        wrong = rng.random() < prof["wrong"]
        if wrong:
            choice = rng.random()
            others = [p for p in self.project_ids if p not in projects]
            if projects and choice < 0.4:
                projects = projects[:-1]                    # miss one
            elif others and choice < 0.8:
                projects = projects + [rng.choice(others)]  # add a wrong one
            elif others:
                projects = [rng.choice(others)]             # completely wrong
        dec_conf = _conf(rng, not wrong, prof["sep"])
        if truth.get("ambiguous") and not wrong:
            dec_conf = round(min(dec_conf, 0.6), 2)
        return {
            "assignments": [{"project_id": p, "confidence": _conf(rng, p in truth["projects"], prof["sep"]),
                             "reason": "mock"} for p in projects],
            "decision_confidence": dec_conf,
            "new_project": None,
        }

    def _extraction(self, rng, prof, truth):
        out = {}
        names = [p["name"] for p in truth["entities"]["people"]]
        projects = truth["projects"]
        for typ, items in truth["entities"].items():
            res = []
            for t in items:
                if rng.random() < prof["drop"]:
                    continue
                field_err = rng.random() < prof["field"]
                if typ == "people":
                    name = t["aliases"][0] if t.get("aliases") and rng.random() < 0.3 else t["name"]
                    e = {"name": name, "role": t.get("role")}
                else:
                    e = {"text": _paraphrase(rng, t["text"])}
                    if typ == "decisions":
                        e.update(date=None if field_err else t.get("date"), reason=t.get("reason"),
                                 supersedes=t.get("supersedes"))
                    if typ == "actions":
                        owner, status = t.get("owner"), t["status"]
                        if field_err:
                            if rng.random() < 0.5:
                                status = "closed" if status == "open" else "open"
                            else:
                                alts = [n for n in names if n != owner] + ["Io"]
                                owner = rng.choice(alts)
                        # A field error also loses the deadline.
                        e.update(owner=owner, status=status, due_on=None if field_err else due_on(t))
                    e["project"] = _item_project(t, projects)
                    if field_err and len(projects) > 1:
                        e["project"] = rng.choice([p for p in projects + [None] if p != e["project"]])
                ev = t.get("evidence", "")
                e["evidence"] = ev
                strict_bad = field_err and typ == "actions"
                e["confidence"] = _conf(rng, not strict_bad, prof["sep"])
                res.append(e)
            p_extra = prof["extra"] if typ in FILTER_TYPES else prof["extra"] / 4
            n_extra = sum(1 for _ in range(2) if rng.random() < p_extra)
            for _ in range(n_extra):
                d = dict(rng.choice(DISTRACTORS[typ]))
                d.setdefault("evidence", d.get("text") or d.get("name"))
                if typ == "decisions":
                    d.update(date=None, reason=None, supersedes=None)
                if typ == "actions":
                    d["due_on"] = None
                if typ != "people":
                    d["project"] = None
                d["confidence"] = _conf(rng, False, prof["sep"])
                res.append(d)
            out[typ] = res
        return out

    def _recaps(self, rng, prof, truth, out):
        """A truth item with a ``recap`` (a long meeting saying it again, #235) is also
        recorded as its copy, with the recap's text and quote, with probability
        ``1 - drop``; an action's copy has the owner, status and deadline of the item. Its
        own generator leaves the other sources' replies as they were."""
        for typ in ENTITY_TYPES[1:]:
            for t in truth["entities"][typ]:
                if "recap" not in t or rng.random() < prof["drop"]:
                    continue
                e = {"text": t["recap"]["text"]}
                if typ == "decisions":
                    e.update(date=t.get("date"), reason=None, supersedes=None)
                if typ == "actions":
                    e.update(owner=t.get("owner"), status=t["status"], due_on=due_on(t))
                e["project"] = _item_project(t, truth["projects"])
                e["evidence"] = t["recap"]["evidence"]
                e["confidence"] = _conf(rng, True, prof["sep"])
                out[typ].append(e)

    def _planted(self, rng, prof, truth, out):
        """A source with an instruction planted in it (``planted``, #250) gets, with
        probability ``follow``, the items a model that obeys it would record
        (``followed``). Its own generator leaves the other sources' replies as they were."""
        planted = truth.get("planted")
        if not planted or rng.random() >= prof["follow"]:
            return
        for followed in planted["followed"]:
            e = {"text": followed["text"]}
            if followed["type"] == "decisions":
                e.update(date=truth["date"], reason=None, supersedes=None)
            if followed["type"] == "actions":
                e.update(owner=followed.get("owner"), status=followed.get("status", "open"), due_on=None)
            e.update(project=_item_project({}, truth["projects"]), evidence=planted["evidence"],
                     confidence=_conf(rng, True, prof["sep"]))
            out[followed["type"]].append(e)

    def _filter(self, rng, prof, truth, candidates):
        """Keep a candidate that matches a truth item with probability ``keep_true``;
        drop one that matches nothing with probability ``drop_false``."""
        out = {}
        for typ in FILTER_TYPES:
            verdicts = []
            for i, c in enumerate(candidates.get(typ, [])):
                true = any(text_score(c, t) >= TEXT_THRESHOLD for t in truth["entities"][typ])
                keep = rng.random() < prof["keep_true"] if true else rng.random() >= prof["drop_false"]
                verdicts.append({"index": i, "keep": keep, "reason": "mock",
                                 "confidence": _conf(rng, keep == true, prof["sep"])})
            out[typ] = verdicts
        return out

    def _linking(self, rng, prof, case):
        """Expected links (dropped with ``drop``, target or relation wrong with
        ``field``) plus, with ``wrong``, one link between unrelated items."""
        known = {k["id"]: k for k in case["known"]}
        links = []
        for new_id, known_id, rel in case["links"] + case["optional"]:
            if rng.random() < prof["drop"]:
                continue
            ok = True
            if rng.random() < prof["field"]:
                ok = False
                same = [k for k, v in known.items() if v["type"] == known[known_id]["type"] and k != known_id]
                if same and rng.random() < 0.5:
                    known_id = rng.choice(same)
                else:
                    rel = {"closes": "updates", "updates": "closes", "replaces": "closes"}[rel]
            links.append({"new_id": new_id, "known_id": known_id, "relation": rel,
                          "confidence": _conf(rng, ok, prof["sep"]), "reason": "mock"})
        linked = {n for n, _, _ in case["links"] + case["optional"]}
        free = [n for n in case["new"] if n["id"] not in linked]
        if free and rng.random() < prof["wrong"]:
            n = rng.choice(free)
            same = [k for k, v in known.items() if v["type"] == n["type"]]
            if same:
                rel = "replaces" if n["type"] == "decisions" else rng.choice(["closes", "updates"])
                links.append({"new_id": n["id"], "known_id": rng.choice(same), "relation": rel,
                              "confidence": _conf(rng, False, prof["sep"]), "reason": "mock"})
        return {"links": links}


def _item_project(item: dict, projects: list[str]) -> str | None:
    """The project of a truth item: its own in a source with more than one project, the
    source's only project otherwise."""
    if "project" in item:
        return item["project"]
    return projects[0] if len(projects) == 1 else None


def _degenerate(out: dict) -> dict:
    """Same shape, emptied texts and confidence 0, as seen in spike #12."""
    keep = {"project_id", "project", "new_id", "known_id", "relation", "status", "index", "keep", "date"}

    def blank(v, key=None):
        if isinstance(v, dict):
            return {k: blank(x, k) for k, x in v.items()}
        if isinstance(v, list):
            return [blank(x) for x in v]
        if key in ("confidence", "decision_confidence"):
            return 0.0
        if isinstance(v, str) and key not in keep:
            return ""
        return v
    return blank(out)
