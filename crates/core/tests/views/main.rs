//! Pins the payload of every read model the knowledge screens show, on one fixture library
//! with merged, removed, archived, trashed, confident and less certain records (#230).
//!
//! The payloads are compared with `tests/golden/views.json`, ids replaced by names. The
//! file was written by the desktop shell's read models before they moved to the core, and
//! the core's give the same payloads. `TRAMA_UPDATE_GOLDEN=1` writes the file again.

mod edge_cases;
mod empty_library;
mod export;
mod main_library;

#[path = "../common/mod.rs"]
mod common;

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::AtomicI64;

use common::check_golden;
use common::knowledge::fields;
use common::{T0, Ticking};
use serde_json::{Value, json};
use trama_core::knowledge::edits;
use trama_core::knowledge::views::actions::{ActionsFilter, Whose};
use trama_core::knowledge::views::{actions, history, home, lists, pages, search, source, trash};
use trama_core::storage::{
    Actor, CatalogEntry, CurationState, EvidenceRole, Id, JOB_ERROR_BUDGET_EXCEEDED,
    JOB_ERROR_NO_MODEL, JOB_WAITS_FOR_USER, JobKind, Library, ModelTask, NewChange, NewEvidence,
    NewPageVersion, NewProvider, NewSegment, PageCitation, PageSubject, ProjectFilter, Role,
    TargetKind, Timestamp, Version,
};

/// The library and the names of its records.
pub struct Fixture {
    pub _dir: tempfile::TempDir,
    pub library: Library,
    pub names: HashMap<Id, String>,
    pub ids: HashMap<&'static str, Id>,
    pub now: Timestamp,
}

impl Fixture {
    pub fn id(&self, name: &str) -> Id {
        self.ids[name]
    }
}

struct Builder {
    library: Library,
    ids: HashMap<&'static str, Id>,
}

impl Builder {
    fn id(&self, name: &str) -> Id {
        self.ids[name]
    }

    fn name(&mut self, name: &'static str, id: Id) -> Id {
        self.ids.insert(name, id);
        id
    }

    fn create(&mut self, name: &'static str, actor: Actor, kind: TargetKind, values: Value) -> Id {
        let id = self
            .library
            .apply_change(NewChange::create(actor, kind, fields(values)))
            .unwrap()
            .applied()
            .unwrap()
            .target_id;
        self.name(name, id)
    }

    fn create_with(&mut self, name: &'static str, change: NewChange) -> Id {
        let id = self
            .library
            .apply_change(change)
            .unwrap()
            .applied()
            .unwrap()
            .target_id;
        self.name(name, id)
    }

    fn update(&mut self, actor: Actor, kind: TargetKind, id: Id, values: Value) {
        self.library
            .apply_change(NewChange::update(actor, kind, id, fields(values)))
            .unwrap();
    }

    fn remove(&mut self, kind: TargetKind, id: Id) {
        self.library
            .apply_change(NewChange::remove(Actor::User, kind, id))
            .unwrap();
    }

    fn meeting(&mut self, name: &'static str, at: Timestamp, lines: &[&str]) -> Version {
        let source = self.library.create_meeting("en", at).unwrap();
        self.name(name, source.id);
        let segments: Vec<NewSegment> = lines
            .iter()
            .enumerate()
            .map(|(i, text)| NewSegment {
                role: Role::Others,
                start_ms: 60_000 * (i as i64 + 1),
                end_ms: 60_000 * (i as i64 + 1) + 900,
                text: (*text).to_owned(),
            })
            .collect();
        self.library
            .complete_transcription(source.id, "test", &segments)
            .unwrap()
    }

    fn said(&self, version: &Version, line: usize, role: EvidenceRole) -> NewEvidence {
        let segment = &self.library.segments(version.id).unwrap()[line];
        NewEvidence {
            role,
            version_id: version.id,
            segment_id: Some(segment.id),
            recording_note_id: None,
            char_start: None,
            char_end: None,
            quote: segment.text.clone(),
        }
    }
}

/// Replaces every id with its name in the fixture, or `#n` in order of appearance.
pub fn named(value: Value, names: &HashMap<Id, String>) -> Value {
    fn walk(value: Value, names: &HashMap<Id, String>, seen: &mut HashMap<Id, String>) -> Value {
        match value {
            Value::String(text) => match Id::parse_str(&text) {
                Ok(id) => {
                    let next = seen.len() + 1;
                    let name = names
                        .get(&id)
                        .cloned()
                        .unwrap_or_else(|| seen.entry(id).or_insert(format!("#{next}")).clone());
                    Value::String(name)
                }
                Err(_) => Value::String(text),
            },
            Value::Array(values) => Value::Array(
                values
                    .into_iter()
                    .map(|value| walk(value, names, seen))
                    .collect(),
            ),
            Value::Object(map) => Value::Object(
                map.into_iter()
                    .map(|(key, value)| (key, walk(value, names, seen)))
                    .collect(),
            ),
            other => other,
        }
    }
    walk(value, names, &mut HashMap::new())
}

/// A payload, or the error the command returns.
pub fn outcome<T: serde::Serialize, E: std::fmt::Display>(result: Result<T, E>) -> Value {
    match result {
        Ok(payload) => serde_json::to_value(payload).unwrap(),
        Err(code) => json!({ "error": code.to_string() }),
    }
}

/// Opens the fixture's library: a ticking clock from [`T0`].
fn builder(dir: &tempfile::TempDir) -> Builder {
    let clock = Ticking(Arc::new(AtomicI64::new(T0)));
    Builder {
        library: Library::open_with_clock(dir.path(), Box::new(clock)).unwrap(),
        ids: HashMap::new(),
    }
}

/// Every payload of the screens, for the projects and people named.
fn payloads(f: &Fixture, projects: &[&str], people: &[&str], sources: &[&str]) -> Value {
    let library = &f.library;
    let mut out = serde_json::Map::new();
    let mut put = |key: &str, value: Value| {
        out.insert(key.to_owned(), named(value, &f.names));
    };
    put("projects", outcome(lists::project_rows(library)));
    for name in projects {
        put(
            &format!("project_page:{name}"),
            outcome(pages::project_page(library, f.id(name))),
        );
        put(
            &format!("project_history:{name}"),
            outcome(history::project_history(library, f.id(name))),
        );
    }
    put("people", outcome(lists::person_rows(library)));
    for name in people {
        put(
            &format!("person_page:{name}"),
            outcome(pages::person_page(library, f.id(name))),
        );
        put(
            &format!("person_history:{name}"),
            outcome(history::person_history(library, f.id(name))),
        );
    }
    put("home", outcome(home::home(library, T0, f.now)));
    for name in sources {
        put(
            &format!("source_knowledge:{name}"),
            outcome(source::source_knowledge(library, f.id(name))),
        );
    }
    for query in ["émile", "orn", "OBERG", "edited", "chain", "maybe"] {
        let results = library.search_knowledge(query, 10).unwrap();
        put(
            &format!("search:{query}"),
            outcome(search::knowledge_hits(library, &results)),
        );
    }
    put("trash", outcome(trash::trash_list(library)));
    Value::Object(out)
}
