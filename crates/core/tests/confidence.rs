//! Whether an item is confident (ADR 0010, "What the confidence is for"): the confidence
//! the curator recorded it with against the threshold of the model of its run, or the
//! user's own hand. Synthetic data only.

mod common;

use common::knowledge::{fields, quote_as};
use common::library;
use serde_json::json;
use trama_core::curator::confidence::item_is_confident;
use trama_core::storage::*;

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

/// Correcting an item's text, owner or due date by hand (#386) vouches for it: it is no
/// longer less certain, until the correction is undone, and again once it is redone.
#[test]
fn a_correction_by_hand_confirms_the_item() {
    use trama_core::knowledge::edits::{ItemPatch, update_item};
    let (_dir, _clock, mut library) = library();
    let haiku = curation(&mut library, "claude-haiku-5-5");
    let marco = library
        .apply_change(NewChange::create(
            Actor::Curator,
            TargetKind::Person,
            fields(json!({"name": "Marco"})),
        ))
        .unwrap()
        .applied()
        .unwrap()
        .target_id;
    for patch in [
        ItemPatch {
            text: Some("Rivedere i testi della home".into()),
            ..ItemPatch::default()
        },
        ItemPatch {
            owner_id: Some(Some(marco)),
            ..ItemPatch::default()
        },
        ItemPatch {
            due_on: Some(Some("2026-05-22".into())),
            ..ItemPatch::default()
        },
    ] {
        let unsure = action(
            &mut library,
            "Rivedere i testi",
            Some((haiku, 0.4)),
            Actor::Curator,
        );
        assert!(!confident(&library, unsure));
        let change = update_item(&mut library, unsure, &patch).unwrap();
        assert!(confident(&library, unsure), "{patch:?}");
        library.undo_change(change.id).unwrap();
        assert!(!confident(&library, unsure), "{patch:?} undone");
        library.redo_change(change.id).unwrap();
        assert!(confident(&library, unsure), "{patch:?} redone");
    }
    // Moving it to a project says where it belongs, not that it is right.
    let atlas = library
        .apply_change(NewChange::create(
            Actor::User,
            TargetKind::Project,
            fields(json!({"name": "Atlas"})),
        ))
        .unwrap()
        .applied()
        .unwrap()
        .target_id;
    let moved = action(
        &mut library,
        "Rivedere i prezzi",
        Some((haiku, 0.4)),
        Actor::Curator,
    );
    let patch = ItemPatch {
        project_id: Some(Some(atlas)),
        ..ItemPatch::default()
    };
    update_item(&mut library, moved, &patch).unwrap();
    assert!(!confident(&library, moved));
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

/// An imported note, its version and a run of `model` on it.
fn note(library: &mut Library, body: &str, model: &str) -> (Id, Version, Id) {
    let at = library.now();
    let id = library.import_note("Nota", body, at).unwrap().unwrap().id;
    let version = library.current_version(id).unwrap().unwrap();
    let run = library
        .start_curation(version.id, None, model, "test")
        .unwrap()
        .id;
    (id, version, run)
}

/// An action note A's run (Haiku) found at `confidence`, that note B's run updated, and
/// note A deleted for good: the item stays, backed by B.
fn purged_first_source(confidence: f64) -> (tempfile::TempDir, Library, Id) {
    let (dir, _clock, mut library) = library();
    let (a, a_version, a_run) = note(
        &mut library,
        "Giulia manda le chiavi venerdì.",
        "claude-haiku-5-5",
    );
    let (_b, b_version, b_run) = note(
        &mut library,
        "Le chiavi le manda Giulia lunedì.",
        "claude-haiku-5-5",
    );
    let item = library
        .apply_change(
            NewChange::create(
                Actor::Curator,
                TargetKind::Item,
                fields(json!({"kind": "action", "text": "Mandare le chiavi"})),
            )
            .with_evidence(vec![quote_as(
                &a_version,
                EvidenceRole::Opened,
                "Giulia manda le chiavi",
            )])
            .from_curation(a_run, confidence),
        )
        .unwrap()
        .applied()
        .unwrap()
        .target_id;
    library
        .apply_change(
            NewChange::update(
                Actor::Curator,
                TargetKind::Item,
                item,
                fields(json!({"text": "Mandare le chiavi lunedì"})),
            )
            .with_evidence(vec![quote_as(
                &b_version,
                EvidenceRole::Opened,
                "Le chiavi le manda Giulia",
            )])
            .from_curation(b_run, 0.95),
        )
        .unwrap();
    library.trash(a).unwrap();
    library.delete_for_good(a).unwrap();
    assert!(library.item(item).is_ok(), "B still backs the item");
    (dir, library, item)
}

/// Purging a source removes its runs (#213 review): the model the item was judged by is
/// kept on the change, so a purge does not change whether a surviving item is confident.
#[test]
fn purging_the_source_that_found_an_item_does_not_change_whether_it_is_confident() {
    // 0.85 is above Haiku's 0.8 but below the uncalibrated 0.9.
    let (_dir, library, item) = purged_first_source(0.85);
    assert!(confident(&library, item), "still Haiku's 0.85");

    let (_dir, library, item) = purged_first_source(0.3);
    assert!(!confident(&library, item), "0.3 stays less certain");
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
