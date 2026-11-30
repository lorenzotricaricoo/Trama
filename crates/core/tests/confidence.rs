//! Whether an item is confident (ADR 0010, "What the confidence is for"): the confidence
//! the curator recorded it with against the threshold of the model of its run, or the
//! user's own hand. Synthetic data only.

mod common;

use common::library;
use serde_json::{Value, json};
use trama_core::curator::confidence::item_is_confident;
use trama_core::storage::*;

fn fields(value: Value) -> Fields {
    value.as_object().unwrap().clone()
}

/// A run of `model` on a meeting.
fn curation(library: &mut Library, model: &str) -> Id {
    let at = library.now();
    let meeting = library.create_meeting("it", at).unwrap().id;
    let version = library
        .add_transcription(
            meeting,
            "fake-engine",
            &[NewSegment {
                role: Role::Others,
                start_ms: 0,
                end_ms: 1000,
                text: "Giulia manda le chiavi".into(),
            }],
        )
        .unwrap();
    library
        .start_curation(version.id, None, model, "test")
        .unwrap()
        .id
}

fn action(library: &mut Library, text: &str, run: Option<(Id, f64)>, actor: Actor) -> Id {
    let mut change = NewChange::create(
        actor,
        TargetKind::Item,
        fields(json!({"kind": "action", "text": text})),
    );
    if let Some((curation, confidence)) = run {
        change = change.from_curation(curation, confidence);
    }
    library
        .apply_change(change)
        .unwrap()
        .applied()
        .unwrap()
        .target_id
}

fn confident(library: &Library, id: Id) -> bool {
    item_is_confident(library, &library.item(id).unwrap().item).unwrap()
}

#[test]
fn the_curator_s_confidence_against_its_model_s_threshold_decides() {
    let (_dir, _clock, mut library) = library();
    let haiku = curation(&mut library, "claude-haiku-5-5");
    let other = curation(&mut library, "gpt-6-luna");
    let sure = action(
        &mut library,
        "Mandare le chiavi",
        Some((haiku, 0.8)),
        Actor::Curator,
    );
    let unsure = action(
        &mut library,
        "Rivedere i testi",
        Some((haiku, 0.79)),
        Actor::Curator,
    );
    // A model that was not calibrated has the conservative threshold, 0.9.
    let uncalibrated = action(
        &mut library,
        "Chiamare Paolo",
        Some((other, 0.85)),
        Actor::Curator,
    );
    assert!(confident(&library, sure));
    assert!(!confident(&library, unsure));
    assert!(!confident(&library, uncalibrated));
}

#[test]
fn what_the_user_writes_or_edits_is_confident_and_an_undone_edit_is_not() {
    let (_dir, _clock, mut library) = library();
    let haiku = curation(&mut library, "claude-haiku-5-5");
    let mine = action(&mut library, "Prenotare la sala", None, Actor::User);
    assert!(confident(&library, mine));

    let unsure = action(
        &mut library,
        "Rivedere i testi",
        Some((haiku, 0.4)),
        Actor::Curator,
    );
    let edit = library
        .apply_change(NewChange::update(
            Actor::User,
            TargetKind::Item,
            unsure,
            fields(json!({"text": "Rivedere i testi della home"})),
        ))
        .unwrap()
        .applied()
        .unwrap();
    assert!(confident(&library, unsure), "editing it makes it confident");
    library.undo_change(edit.id).unwrap();
    assert!(!confident(&library, unsure), "the edit was undone");

    // Closing it by hand is an edit too.
    let closed = action(
        &mut library,
        "Mandare il verbale",
        Some((haiku, 0.4)),
        Actor::Curator,
    );
    library
        .apply_change(NewChange::close(Actor::User, closed, ItemState::Done))
        .unwrap();
    assert!(confident(&library, closed));
}

#[test]
fn moving_an_item_or_writing_a_note_about_it_says_nothing_of_whether_it_is_right() {
    let (_dir, _clock, mut library) = library();
    let haiku = curation(&mut library, "claude-haiku-5-5");
    let project = library
        .apply_change(NewChange::create(
            Actor::User,
            TargetKind::Project,
            fields(json!({"name": "Atlas"})),
        ))
        .unwrap()
        .applied()
        .unwrap()
        .target_id;
    let unsure = action(
        &mut library,
        "Rivedere i testi",
        Some((haiku, 0.4)),
        Actor::Curator,
    );
    library
        .apply_change(NewChange::update(
            Actor::User,
            TargetKind::Item,
            unsure,
            fields(json!({"project_id": project.to_string()})),
        ))
        .unwrap();
    library
        .apply_change(NewChange::note(
            TargetKind::Item,
            unsure,
            "Forse era la pagina dei prezzi",
        ))
        .unwrap();
    assert!(!confident(&library, unsure));
}

/// An item doubt of a library used with 0.2.2, answered "yes": the item is applied as a
/// change of the user's, with the doubt's low confidence on it.
#[test]
fn an_accepted_doubt_counts_as_the_user_s() {
    let (_dir, _clock, mut library) = library();
    let haiku = curation(&mut library, "claude-haiku-5-5");
    let item = Id::now_v7();
    let yes = ProposedChange {
        operation: Operation::Create,
        target_kind: TargetKind::Item,
        target_id: Some(item),
        after: fields(json!({"kind": "decision", "text": "OAuth per l'SSO"})),
        evidence: Vec::new(),
        depends_on: None,
        depends_on_id: None,
    };
    let doubt = library
        .add_doubt(NewDoubt {
            kind: DoubtKind::Item,
            curation_id: Some(haiku),
            question: DoubtQuestion {
                proposal: "yes".into(),
                confidence: Some(0.4),
                options: vec![
                    DoubtOption {
                        key: "yes".into(),
                        changes: vec![yes],
                    },
                    DoubtOption {
                        key: "no".into(),
                        changes: Vec::new(),
                    },
                ],
            },
            evidence: Vec::new(),
        })
        .unwrap();
    let applied = library
        .answer_doubt(doubt.id, DoubtAnswer::choose("yes"))
        .unwrap();
    assert!(confident(&library, applied[0].target_id));
}
