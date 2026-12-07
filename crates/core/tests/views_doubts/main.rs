//! Pins the cards of the Doubts screen on one fixture library with every kind of doubt,
//! skipped ones, merged, removed and unknown records, quotes from a meeting, a note and a
//! source in the trash, and doubts without quotes (#230).
//!
//! The payloads are compared with `tests/golden/views_doubts.json`, ids replaced by names.
//! The file was written by the desktop shell's cards before they moved to the core, and
//! the core's give the same payloads. `TRAMA_UPDATE_GOLDEN=1` writes the file again.

#[path = "../common/mod.rs"]
mod common;
mod fixture;

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::AtomicI64;

use common::check_golden;
use common::knowledge::{fields, proposed};
use common::{T0, Ticking};
use fixture::fixture;
use serde_json::{Value, json};
use trama_core::knowledge::views::doubts;
use trama_core::storage::{
    Actor, DoubtAnswer, DoubtKind, DoubtOption, DoubtQuestion, EvidenceRole, Id, Library,
    NewChange, NewDoubt, NewEvidence, NewSegment, Operation, ProposedChange, Role, TargetKind,
    Timestamp, Version,
};

fn option(key: &str, changes: Vec<ProposedChange>) -> DoubtOption {
    DoubtOption {
        key: key.to_owned(),
        changes,
    }
}

struct Builder {
    library: Library,
    ids: HashMap<String, Id>,
}

impl Builder {
    fn name(&mut self, name: &str, id: Id) -> Id {
        self.ids.insert(name.to_owned(), id);
        id
    }

    fn create(&mut self, name: &str, actor: Actor, kind: TargetKind, values: Value) -> Id {
        let id = self
            .library
            .apply_change(NewChange::create(actor, kind, fields(values)))
            .unwrap()
            .applied()
            .unwrap()
            .target_id;
        self.name(name, id)
    }

    fn change(&mut self, change: NewChange) {
        self.library.apply_change(change).unwrap();
    }

    fn meeting(&mut self, name: &str, at: Timestamp, lines: &[&str]) -> Version {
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

    fn note(&mut self, name: &str, title: &str, body: &str) -> Version {
        let source = self.library.create_note(title, body).unwrap();
        self.name(name, source.id);
        self.library
            .seal_current_version(source.id)
            .unwrap()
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

    fn written(version: &Version, start: u32, end: u32, quote: &str) -> NewEvidence {
        NewEvidence {
            role: EvidenceRole::Mentioned,
            version_id: version.id,
            segment_id: None,
            recording_note_id: None,
            char_start: Some(start),
            char_end: Some(end),
            quote: quote.to_owned(),
        }
    }

    fn ask(
        &mut self,
        name: &str,
        kind: DoubtKind,
        curation_id: Option<Id>,
        options: Vec<DoubtOption>,
        evidence: Vec<NewEvidence>,
    ) -> Id {
        let id = self
            .library
            .add_doubt(NewDoubt {
                kind,
                curation_id,
                question: DoubtQuestion {
                    proposal: options[0].key.clone(),
                    confidence: Some(0.6),
                    options,
                },
                evidence,
            })
            .unwrap()
            .id;
        self.name(name, id)
    }
}

pub struct Fixture {
    pub _dir: tempfile::TempDir,
    pub library: Library,
    pub names: HashMap<Id, String>,
    pub ids: HashMap<String, Id>,
}

impl Fixture {
    pub fn id(&self, name: &str) -> Id {
        self.ids[name]
    }
}

/// Replaces every id with its name in the fixture, or `#n` in order of appearance.
fn named(value: Value, names: &HashMap<Id, String>) -> Value {
    fn walk(value: Value, names: &HashMap<Id, String>, seen: &mut HashMap<Id, String>) -> Value {
        match value {
            Value::String(text) => {
                let (prefix, id) = match text.split_once(':') {
                    Some((prefix, id)) => (Some(prefix), id),
                    None => (None, text.as_str()),
                };
                match Id::parse_str(id) {
                    Ok(id) => {
                        let next = seen.len() + 1;
                        let name = names.get(&id).cloned().unwrap_or_else(|| {
                            seen.entry(id).or_insert(format!("#{next}")).clone()
                        });
                        Value::String(match prefix {
                            Some(prefix) => format!("{prefix}:{name}"),
                            None => name,
                        })
                    }
                    Err(_) => Value::String(text),
                }
            }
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

#[test]
fn every_card_the_doubts_screen_shows_is_pinned() {
    let f = fixture();
    let cards = serde_json::to_value(doubts::cards(&f.library).unwrap()).unwrap();
    let mut out = serde_json::Map::new();
    for card in cards.as_array().unwrap() {
        let card = named(card.clone(), &f.names);
        out.insert(card["id"].as_str().unwrap().to_owned(), card);
    }
    out.insert(
        "order".to_owned(),
        named(
            Value::Array(
                cards
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|card| card["id"].clone())
                    .collect(),
            ),
            &f.names,
        ),
    );
    let golden =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/views_doubts.json");
    check_golden(&golden, Value::Object(out));
}
