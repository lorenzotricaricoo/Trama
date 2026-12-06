//! Phase 2 knowledge: projects, people, items, evidence, changes with undo and redo,
//! doubts and curator notes, driven headless through the core API.

mod assignments;
#[path = "../common/mod.rs"]
mod common;
mod doubts;
mod notes;
mod records;
mod sources;
mod undo;

use common::knowledge::{applied, fields, note, quote_as};
use common::{DAY, MINUTE, ManualClock, library};
use serde_json::{Value, json};
use trama_core::knowledge::edits;
use trama_core::storage::*;

fn create_project(library: &mut Library, name: &str) -> (Project, Change) {
    let change = applied(
        library
            .apply_change(NewChange::create(
                Actor::User,
                TargetKind::Project,
                fields(json!({"name": name, "color": "pc2", "icon": "rocket"})),
            ))
            .unwrap(),
    );
    (library.project(change.target_id).unwrap(), change)
}

fn create_person(library: &mut Library, name: &str) -> (Person, Change) {
    let change = applied(
        library
            .apply_change(NewChange::create(
                Actor::Curator,
                TargetKind::Person,
                fields(json!({"name": name})),
            ))
            .unwrap(),
    );
    (library.person(change.target_id).unwrap(), change)
}

fn create_item(library: &mut Library, actor: Actor, values: Value) -> (Item, Change) {
    let change = applied(
        library
            .apply_change(NewChange::create(actor, TargetKind::Item, fields(values)))
            .unwrap(),
    );
    (library.item(change.target_id).unwrap().item, change)
}

fn live_items(library: &Library, filter: ItemFilter) -> Vec<Id> {
    library
        .items(&filter)
        .unwrap()
        .into_iter()
        .map(|item| item.item.id)
        .collect()
}

/// Test helper: a curator change without a run.
trait NoCuration {
    fn with_test_confidence(self) -> Self;
}

impl NoCuration for NewChange {
    fn with_test_confidence(mut self) -> Self {
        self.confidence = Some(0.9);
        self
    }
}

fn new_project_doubt(
    library: &mut Library,
    source: Id,
    version: &Version,
    curation: Option<Id>,
) -> (Doubt, Id) {
    let project = Id::now_v7();
    let doubt = library
        .add_doubt(NewDoubt {
            kind: DoubtKind::NewProject,
            curation_id: curation,
            question: DoubtQuestion {
                proposal: "yes".into(),
                confidence: Some(0.7),
                options: vec![
                    DoubtOption {
                        key: "yes".into(),
                        changes: vec![
                            ProposedChange {
                                operation: Operation::Create,
                                target_kind: TargetKind::Project,
                                target_id: Some(project),
                                after: fields(json!({"name": "Orion", "aliases": ["ORN"]})),
                                evidence: vec![],
                                depends_on: None,
                                depends_on_id: None,
                            },
                            ProposedChange {
                                operation: Operation::Assign,
                                target_kind: TargetKind::Assignment,
                                target_id: None,
                                after: fields(json!({
                                    "source_id": source.to_string(),
                                    "project_id": project.to_string(),
                                })),
                                evidence: vec![],
                                depends_on: Some(0),
                                depends_on_id: None,
                            },
                        ],
                    },
                    DoubtOption {
                        key: "no".into(),
                        changes: vec![],
                    },
                ],
            },
            evidence: vec![quote_as(version, EvidenceRole::Mentioned, "Orion")],
        })
        .unwrap();
    (doubt, project)
}
