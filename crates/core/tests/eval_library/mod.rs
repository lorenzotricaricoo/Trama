//! The library of the question set (#287, #324): the 26 synthetic sources of
//! `evals/curator/data/` and the knowledge a right curator would have kept from them,
//! written from the ground truth through the storage calls the curator uses.
//!
//! Shared by the test `crates/core/tests/search_eval.rs` (`mod eval_library;`) and the
//! example `crates/mcp/examples/demo_library.rs` (`#[path]`), which serves it to an agent.
//! It uses only `trama_core` and `serde_json`, and panics on a broken test set.

#![allow(dead_code)] // Each user reads a different part of what is built.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};
use trama_core::storage::{
    Actor, EvidenceRole, Id, ItemState, Library, NewChange, NewEvidence, NewSegment, Role,
    TargetKind, Timestamp, Version,
};

/// A day in milliseconds: the sources are a day apart.
const DAY: i64 = 24 * 60 * 60 * 1000;

/// `evals/curator/data`, from the crate that includes this file (both are two folders
/// under the repository root).
pub fn data_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../evals/curator/data")
}

pub fn read(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

pub fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|list| {
            list.iter()
                .map(|v| v.as_str().unwrap().to_owned())
                .collect()
        })
        .unwrap_or_default()
}

/// The truth of every source, in the order the curator reads them, each with its text.
pub fn truths(root: &Path) -> Vec<Value> {
    let mut truths: Vec<Value> = std::fs::read_dir(root.join("truth"))
        .unwrap()
        .map(|entry| read(&entry.unwrap().path()))
        .collect();
    truths.sort_by_key(|t| {
        (
            t["date"].as_str().unwrap().to_owned(),
            t["id"].as_str().unwrap().to_owned(),
        )
    });
    for truth in &mut truths {
        let text = std::fs::read_to_string(root.join(truth["file"].as_str().unwrap())).unwrap();
        truth["text"] = Value::from(text);
    }
    truths
}

/// What [`build`] wrote, by the keys of the truth.
pub struct Built {
    /// Items by the key a question uses (`S19-d2`, `S03-r1`).
    pub item_ids: HashMap<String, Id>,
    /// People by name.
    pub person_ids: HashMap<String, Id>,
    /// Projects by the id of `projects.json`.
    pub project_ids: HashMap<String, Id>,
    /// Sources by the id of the truth (`S07`).
    pub source_ids: HashMap<String, Id>,
    /// The key of every id above.
    pub names: HashMap<Id, String>,
    /// The source each version belongs to.
    pub version_sources: HashMap<Id, Id>,
    /// What one search matches in a source: each line of a transcript, or the whole text
    /// of a note.
    pub lines: HashMap<Id, Vec<String>>,
}

impl Built {
    /// The map from the keys of the truth to the ids of the library, as JSON:
    /// `{"items": {"S19-d2": "<id>"}, "people": {…}, "projects": {…}, "sources": {…}}`.
    pub fn keys(&self) -> Value {
        let map = |ids: &HashMap<String, Id>| -> BTreeMap<String, String> {
            ids.iter()
                .map(|(key, id)| (key.clone(), id.to_string()))
                .collect()
        };
        json!({
            "items": map(&self.item_ids),
            "people": map(&self.person_ids),
            "projects": map(&self.project_ids),
            "sources": map(&self.source_ids),
        })
    }
}

/// The title the app would give a source: the heading of a note, the quoted name of a
/// document. A meeting has none until its summary writes one, so it has none here.
fn title_of(truth: &Value) -> String {
    let text = truth["text"].as_str().unwrap();
    if truth["type"] == "document" {
        let first = text.lines().next().unwrap_or_default();
        return first
            .split('"')
            .nth(1)
            .map(str::to_owned)
            .unwrap_or_default();
    }
    text.lines()
        .find_map(|line| line.strip_prefix("# "))
        .unwrap_or_default()
        .to_owned()
}

/// The lines of a transcript file as segments: `[00:01:12] Altri: text`.
fn segments_of(text: &str) -> Vec<NewSegment> {
    text.lines()
        .filter_map(|line| {
            let (clock, rest) = line.strip_prefix('[')?.split_once("] ")?;
            let mut parts = clock.split(':').map(|n| n.parse::<i64>().unwrap());
            let (h, m, s) = (parts.next()?, parts.next()?, parts.next()?);
            let (who, said) = rest.split_once(": ")?;
            let role = match who {
                "Io" => Role::Me,
                "Altri" => Role::Others,
                _ => return None,
            };
            let start_ms = ((h * 60 + m) * 60 + s) * 1000;
            Some(NewSegment {
                role,
                start_ms,
                end_ms: start_ms + 900,
                text: said.to_owned(),
            })
        })
        .collect()
}

fn squash(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A quote of a source, anchored where it is said: its characters in a note, its
/// segment in a transcript.
fn anchored(library: &Library, version: &Version, role: EvidenceRole, quote: &str) -> NewEvidence {
    let mut evidence = NewEvidence {
        role,
        version_id: version.id,
        segment_id: None,
        recording_note_id: None,
        char_start: None,
        char_end: None,
        quote: quote.to_owned(),
    };
    if let Some(body) = &version.body {
        let at = body
            .find(quote)
            .unwrap_or_else(|| panic!("{quote:?} is not in the note"));
        let start = body[..at].chars().count() as u32;
        evidence.char_start = Some(start);
        evidence.char_end = Some(start + quote.chars().count() as u32);
    } else {
        let wanted = squash(quote);
        let segments = library.segments(version.id).unwrap();
        let segment = segments
            .iter()
            .find(|s| squash(&s.text).contains(&wanted))
            .unwrap_or_else(|| panic!("{quote:?} is in no segment"));
        evidence.segment_id = Some(segment.id);
    }
    evidence
}

fn apply(library: &mut Library, change: NewChange) -> Id {
    library
        .apply_change(change)
        .unwrap()
        .applied()
        .expect("the change is applied")
        .target_id
}

fn fields(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map,
        _ => panic!("fields are an object"),
    }
}

fn user_creates(library: &mut Library, kind: TargetKind, value: Value) -> Id {
    apply(library, NewChange::create(Actor::User, kind, fields(value)))
}

/// The key of a truth item: the id of a decision or an action, and the position in the
/// list (from 1, optional items included) for a requirement or an open question.
fn item_key(source: &str, letter: &str, position: usize, entry: &Value) -> String {
    entry["id"]
        .as_str()
        .map_or_else(|| format!("{source}-{letter}{position}"), str::to_owned)
}

const KINDS: [(&str, &str, &str); 4] = [
    ("d", "decisions", "decision"),
    ("a", "actions", "action"),
    ("r", "requirements", "requirement"),
    ("q", "open_questions", "open_question"),
];

/// Fills `library` (new and empty) with what a perfect curator would have written from
/// the sources of `root`: the items the truth keeps (the optional ones are left out), an
/// action closed or updated in a later source changed where it was first said, a
/// decision replaced marked so and pointing at its replacement. The meetings take place a
/// day apart from `start`.
pub fn build(library: &mut Library, root: &Path, start: Timestamp) -> Built {
    let truths = truths(root);
    let mut names: HashMap<Id, String> = HashMap::new();

    let mut project_ids = HashMap::new();
    let projects = read(&root.join("projects.json"));
    for project in projects["projects"].as_array().unwrap() {
        let id = user_creates(
            library,
            TargetKind::Project,
            json!({"name": project["name"], "description": project["description"]}),
        );
        let key = project["id"].as_str().unwrap().to_owned();
        names.insert(id, key.clone());
        project_ids.insert(key, id);
    }

    // A person named by a first name alone, when another is named in full with it, is a
    // doubt the app asks about, not a person.
    let people: Vec<(String, String)> = {
        let mut seen: Vec<(String, String)> = Vec::new();
        for truth in &truths {
            for person in truth["entities"]["people"].as_array().unwrap() {
                let name = person["name"].as_str().unwrap().to_owned();
                let role = person["role"].as_str().unwrap_or_default().to_owned();
                match seen.iter_mut().find(|(n, _)| *n == name) {
                    Some((_, known)) if known.is_empty() => *known = role,
                    Some(_) => {}
                    None => seen.push((name, role)),
                }
            }
        }
        let all: Vec<String> = seen.iter().map(|(n, _)| n.clone()).collect();
        seen.into_iter()
            .filter(|(name, _)| {
                name.contains(' ')
                    || !all
                        .iter()
                        .any(|other| other.starts_with(&format!("{name} ")))
            })
            .collect()
    };
    let mut person_ids = HashMap::new();
    for (name, role) in &people {
        let id = user_creates(
            library,
            TargetKind::Person,
            json!({"name": name, "role": role}),
        );
        names.insert(id, name.clone());
        person_ids.insert(name.clone(), id);
    }

    let mut source_ids = HashMap::new();
    let mut item_ids: HashMap<String, Id> = HashMap::new();
    let mut version_sources = HashMap::new();
    let mut source_lines: HashMap<Id, Vec<String>> = HashMap::new();
    for (n, truth) in truths.iter().enumerate() {
        let sid = truth["id"].as_str().unwrap().to_owned();
        let text = truth["text"].as_str().unwrap();
        let (source, version) = if truth["type"] == "meeting" {
            let language = truth["language"].as_str().unwrap_or("it");
            let source = library
                .create_meeting(language, start + n as i64 * DAY)
                .unwrap();
            let version = library
                .add_transcription(source.id, "synthetic", &segments_of(text))
                .unwrap();
            (source, version)
        } else {
            let source = library.create_note(&title_of(truth), text).unwrap();
            let version = library.current_version(source.id).unwrap().unwrap();
            (source, version)
        };
        let lines: Vec<String> = if version.body.is_some() {
            vec![text.to_owned()]
        } else {
            library
                .segments(version.id)
                .unwrap()
                .into_iter()
                .map(|s| s.text)
                .collect()
        };
        source_lines.insert(source.id, lines);
        names.insert(source.id, sid.clone());
        source_ids.insert(sid.clone(), source.id);
        version_sources.insert(version.id, source.id);

        let truth_projects = strings(&truth["projects"]);
        for (letter, list, kind) in KINDS {
            for (at, entry) in truth["entities"][list]
                .as_array()
                .unwrap()
                .iter()
                .enumerate()
            {
                if entry["optional"] == true {
                    continue;
                }
                let key = item_key(&sid, letter, at + 1, entry);
                let said = |library: &Library, role| {
                    anchored(library, &version, role, entry["evidence"].as_str().unwrap())
                };
                let links: Vec<(&str, &str)> = entry["links"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|l| (l["to"].as_str().unwrap(), l["relation"].as_str().unwrap()))
                    .collect();
                let linked_to = links
                    .first()
                    .map(|(to, _)| *item_ids.get(*to).expect("an earlier item"));
                let owner = entry["owner"]
                    .as_str()
                    .filter(|name| *name != "Io")
                    .map(|name| *person_ids.get(name).expect("a person of the sources"));
                let due_on = match &entry["due_on"] {
                    Value::Array(accepted) => accepted.first().cloned().unwrap_or(Value::Null),
                    other => other.clone(),
                };

                if let Some((_, "closes")) = links.first().copied() {
                    let change =
                        NewChange::close(Actor::Curator, linked_to.unwrap(), ItemState::Done)
                            .with_evidence(vec![said(library, EvidenceRole::Closed)]);
                    apply(library, change);
                    continue;
                }
                if let Some((_, "updates")) = links.first().copied() {
                    let mut after = fields(json!({"text": entry["text"]}));
                    if let Some(owner) = owner {
                        after.insert("owner_id".into(), owner.to_string().into());
                    }
                    if due_on.is_string() {
                        after.insert("due_on".into(), due_on.clone());
                    }
                    let change = NewChange::update(
                        Actor::Curator,
                        TargetKind::Item,
                        linked_to.unwrap(),
                        after,
                    )
                    .with_evidence(vec![said(library, EvidenceRole::Updated)]);
                    apply(library, change);
                    continue;
                }

                let project = match entry.get("project") {
                    Some(Value::String(p)) => Some(p.as_str()),
                    Some(_) => None,
                    None if truth_projects.len() == 1 => Some(truth_projects[0].as_str()),
                    None => None,
                };
                let state = match kind {
                    "action" if entry["status"] == "closed" => "done",
                    "action" | "open_question" => "open",
                    _ => "active",
                };
                let mut after = fields(json!({
                    "kind": kind,
                    "text": entry["text"],
                    "state": state,
                }));
                if let Some(project) = project {
                    after.insert("project_id".into(), project_ids[project].to_string().into());
                }
                if let Some(owner) = owner {
                    after.insert("owner_id".into(), owner.to_string().into());
                }
                if due_on.is_string() {
                    after.insert("due_on".into(), due_on.clone());
                }
                if let Some(date) = entry["date"].as_str() {
                    after.insert("decided_on".into(), date.into());
                }
                let change = NewChange::create(Actor::Curator, TargetKind::Item, after)
                    .with_evidence(vec![said(library, EvidenceRole::Opened)]);
                let replacing_quote = said(library, EvidenceRole::Closed);
                let id = apply(library, change);
                item_ids.insert(key.clone(), id);
                names.insert(id, key);

                if let Some((_, "replaces")) = links.first().copied() {
                    let after = fields(json!({
                        "state": "replaced",
                        "replaced_by_id": id.to_string(),
                    }));
                    let change = NewChange::update(
                        Actor::Curator,
                        TargetKind::Item,
                        linked_to.unwrap(),
                        after,
                    )
                    .with_evidence(vec![replacing_quote]);
                    apply(library, change);
                }
            }
        }
    }

    Built {
        item_ids,
        person_ids,
        project_ids,
        source_ids,
        names,
        version_sources,
        lines: source_lines,
    }
}
