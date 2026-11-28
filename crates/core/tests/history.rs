//! The history of a project or person page: what the Cronologia drawer lists.

mod common;

use common::{MINUTE, library};
use serde_json::{Value, json};
use trama_core::storage::*;

fn fields(value: Value) -> Fields {
    match value {
        Value::Object(map) => map,
        _ => panic!("fields are an object"),
    }
}

fn applied(outcome: ChangeOutcome) -> Change {
    match outcome {
        ChangeOutcome::Applied(change) => *change,
        ChangeOutcome::Skipped(reason) => panic!("change skipped: {reason:?}"),
    }
}

fn create(library: &mut Library, actor: Actor, kind: TargetKind, values: Value) -> Change {
    applied(
        library
            .apply_change(NewChange::create(actor, kind, fields(values)))
            .unwrap(),
    )
}

#[test]
fn a_project_history_lists_its_changes_newest_first_without_undos() {
    let (_dir, clock, mut library) = library();
    let atlas = create(
        &mut library,
        Actor::User,
        TargetKind::Project,
        json!({"name": "Atlas"}),
    );
    let other = create(
        &mut library,
        Actor::User,
        TargetKind::Project,
        json!({"name": "Other"}),
    );
    clock.advance(MINUTE);
    let action = create(
        &mut library,
        Actor::Curator,
        TargetKind::Item,
        json!({"kind": "action", "text": "Send the keys",
               "project_id": atlas.target_id.to_string()}),
    );
    create(
        &mut library,
        Actor::Curator,
        TargetKind::Item,
        json!({"kind": "decision", "text": "Elsewhere",
               "project_id": other.target_id.to_string()}),
    );
    clock.advance(MINUTE);
    let close = applied(
        library
            .apply_change(NewChange::close(
                Actor::User,
                action.target_id,
                ItemState::Done,
            ))
            .unwrap(),
    );
    let note = applied(
        library
            .apply_change(NewChange::note(
                TargetKind::Item,
                action.target_id,
                "It was Giulia, not Marco",
            ))
            .unwrap(),
    );
    library.undo_change(close.id).unwrap();

    let history = library.project_history(atlas.target_id).unwrap();
    let ids: Vec<Id> = history.iter().map(|change| change.id).collect();
    assert_eq!(ids, vec![note.id, close.id, action.id, atlas.id]);
    assert_eq!(history[1].state, ChangeState::Undone);
    assert!(history.iter().all(|change| change.undoes_id.is_none()));

    // A redo flips the row back, and still adds no row.
    library.redo_change(close.id).unwrap();
    let history = library.project_history(atlas.target_id).unwrap();
    assert_eq!(history.len(), 4);
    assert_eq!(history[1].state, ChangeState::Applied);
}

#[test]
fn an_undone_merge_stays_in_the_history_of_the_project_it_went_into() {
    let (_dir, _clock, mut library) = library();
    let atlas = create(
        &mut library,
        Actor::User,
        TargetKind::Project,
        json!({"name": "Atlas"}),
    );
    let hosting = create(
        &mut library,
        Actor::User,
        TargetKind::Project,
        json!({"name": "Hosting"}),
    );
    let merge = applied(
        library
            .apply_change(NewChange::merge(
                Actor::User,
                TargetKind::Project,
                hosting.target_id,
                atlas.target_id,
            ))
            .unwrap(),
    );
    library.undo_change(merge.id).unwrap();
    let history = library.project_history(atlas.target_id).unwrap();
    assert!(history.iter().any(|change| change.id == merge.id));
    assert!(!history.iter().any(|change| change.id == hosting.id));
}

#[test]
fn a_person_history_holds_their_actions_and_the_notes_about_them() {
    let (_dir, _clock, mut library) = library();
    let giulia = create(
        &mut library,
        Actor::Curator,
        TargetKind::Person,
        json!({"name": "Giulia"}),
    );
    let action = create(
        &mut library,
        Actor::Curator,
        TargetKind::Item,
        json!({"kind": "action", "text": "Send the keys",
               "owner_id": giulia.target_id.to_string()}),
    );
    let note = applied(
        library
            .apply_change(NewChange::note(
                TargetKind::Person,
                giulia.target_id,
                "Works at Acme",
            ))
            .unwrap(),
    );
    create(
        &mut library,
        Actor::Curator,
        TargetKind::Person,
        json!({"name": "Someone else"}),
    );
    let ids: Vec<Id> = library
        .person_history(giulia.target_id)
        .unwrap()
        .iter()
        .map(|change| change.id)
        .collect();
    assert_eq!(ids, vec![note.id, action.id, giulia.id]);
}

#[test]
fn a_change_keeps_the_quotes_it_added() {
    let (_dir, _clock, mut library) = library();
    let source = library
        .create_note("Weekly", "Giulia sends the keys")
        .unwrap();
    let version = library.current_version(source.id).unwrap().unwrap();
    let quote = NewEvidence {
        role: EvidenceRole::Opened,
        version_id: version.id,
        segment_id: None,
        recording_note_id: None,
        char_start: Some(0),
        char_end: Some(21),
        quote: "Giulia sends the keys".into(),
    };
    let change = applied(
        library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Item,
                    fields(json!({"kind": "action", "text": "Send the keys"})),
                )
                .with_evidence(vec![quote]),
            )
            .unwrap(),
    );
    let evidence = library.change_evidence(change.id).unwrap();
    assert_eq!(evidence.len(), 1);
    assert_eq!(evidence[0].quote, "Giulia sends the keys");
    assert_eq!(evidence[0].version_id, version.id);
}
