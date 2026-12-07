//! Answering a doubt with another person or project than the proposed ones (#148), and
//! taking that answer back.

#[path = "../common/mod.rs"]
mod common;
mod people;
mod projects;
mod undo;

use common::knowledge::{ask, fields, note, proposed, quote, quotes_of, user_creates};
use common::{MINUTE, library};
use serde_json::json;
use trama_core::storage::*;

fn merge_option(kind: TargetKind, from: Id, into: Id) -> DoubtOption {
    let prefix = if kind == TargetKind::Person {
        "person"
    } else {
        "project"
    };
    DoubtOption {
        key: format!("{prefix}:{into}"),
        changes: vec![proposed(
            Operation::Merge,
            kind,
            Some(from),
            json!({"merged_into_id": into.to_string()}),
        )],
    }
}

fn no() -> DoubtOption {
    DoubtOption {
        key: "no".into(),
        changes: vec![],
    }
}

/// A note says "Anna Rossi", whom the curator made a new person with that quote, and
/// asks whether she is Anna Bianchi. She is in fact Marco Rossi.
struct People {
    source: Source,
    anna_rossi: Id,
    anna_bianchi: Id,
    marco: Id,
    doubt: Doubt,
}

fn people(library: &mut Library) -> People {
    let (source, version) = note(library, "Anna Rossi sends the budget on Friday.");
    let anna_bianchi = user_creates(library, TargetKind::Person, json!({"name": "Anna Bianchi"}));
    let marco = user_creates(
        library,
        TargetKind::Person,
        json!({"name": "Marco Rossi", "aliases": ["Marco"]}),
    );
    let said = quote(&version, "Anna Rossi sends");
    let anna_rossi = library
        .apply_change(
            NewChange::create(
                Actor::Curator,
                TargetKind::Person,
                fields(json!({"name": "Anna Rossi"})),
            )
            .with_evidence(vec![said.clone()]),
        )
        .unwrap()
        .applied()
        .unwrap()
        .target_id;
    let doubt = ask(
        library,
        DoubtKind::SamePerson,
        vec![
            merge_option(TargetKind::Person, anna_rossi, anna_bianchi),
            no(),
        ],
        vec![said],
    );
    People {
        source,
        anna_rossi,
        anna_bianchi,
        marco,
        doubt,
    }
}

/// "Does this note belong to Orion?", with the item the note gave, still without a
/// project.
fn assignment_doubt(library: &mut Library, project: Id) -> (Doubt, Source, Id) {
    let (source, version) = note(library, "Send the slides to the client.");
    let item = library
        .apply_change(
            NewChange::create(
                Actor::Curator,
                TargetKind::Item,
                fields(json!({"kind": "action", "text": "Send the slides"})),
            )
            .with_evidence(vec![NewEvidence {
                role: EvidenceRole::Opened,
                ..quote(&version, "Send the slides")
            }]),
        )
        .unwrap()
        .applied()
        .unwrap()
        .target_id;
    let assign = proposed(
        Operation::Assign,
        TargetKind::Assignment,
        None,
        json!({"source_id": source.id.to_string(), "project_id": project.to_string()}),
    );
    let mut moves = proposed(
        Operation::Update,
        TargetKind::Item,
        Some(item),
        json!({"project_id": project.to_string()}),
    );
    moves.depends_on = Some(0);
    let doubt = ask(
        library,
        DoubtKind::Assignment,
        vec![
            DoubtOption {
                key: "yes".into(),
                changes: vec![assign, moves],
            },
            no(),
        ],
        vec![quote(&version, "Send the slides")],
    );
    (doubt, source, item)
}

fn projects_of(library: &Library, source: Id) -> Vec<Id> {
    let mut ids: Vec<Id> = library
        .assignments(source)
        .unwrap()
        .into_iter()
        .filter(|a| a.removed_at.is_none())
        .map(|a| a.project_id)
        .collect();
    ids.sort();
    ids
}
