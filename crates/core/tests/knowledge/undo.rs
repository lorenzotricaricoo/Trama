//! Undo and redo through dependent changes, and the curator leaving alone what the
//! user undid or changed last.

use super::*;

#[test]
fn undo_cascades_through_dependent_changes_and_redo_restores_them() {
    let (_dir, clock, mut library) = library();
    let (source, version) = note(&mut library, "Atlas: we ship the beta in May.");
    let (atlas, created) = create_project(&mut library, "Atlas");
    let assigned = applied(
        library
            .apply_change(
                NewChange::assign(Actor::Curator, source.id, atlas.id, Some(0.9))
                    .depending_on(created.id),
            )
            .unwrap(),
    );
    let decision = applied(
        library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Item,
                    fields(json!({
                        "kind": "decision",
                        "text": "Ship the beta in May",
                        "project_id": atlas.id.to_string(),
                    })),
                )
                .with_evidence(vec![quote_as(
                    &version,
                    EvidenceRole::Opened,
                    "we ship the beta in May",
                )])
                .depending_on(assigned.id),
            )
            .unwrap(),
    );

    clock.advance(MINUTE);
    let undone = library.undo_change(created.id).unwrap();
    assert_eq!(undone.len(), 3);
    assert_eq!(undone[0].undoes_id, Some(created.id));
    assert_eq!(undone[1].undoes_id, Some(assigned.id));
    assert_eq!(undone[1].depends_on_id, Some(undone[0].id));
    assert_eq!(undone[2].undoes_id, Some(decision.id));
    assert_eq!(undone[2].depends_on_id, Some(undone[1].id));
    assert!(library.projects().unwrap().is_empty());
    assert!(library.assignments(source.id).unwrap().is_empty());
    assert!(live_items(&library, ItemFilter::default()).is_empty());
    for id in [created.id, assigned.id, decision.id] {
        assert_eq!(library.change(id).unwrap().state, ChangeState::Undone);
    }

    clock.advance(MINUTE);
    let redone = library.redo_change(created.id).unwrap();
    assert_eq!(redone.len(), 3);
    assert_eq!(library.projects().unwrap().len(), 1);
    assert_eq!(library.assignments(source.id).unwrap().len(), 1);
    let items = library.items(&ItemFilter::default()).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].evidence.len(), 1);
    for id in [created.id, assigned.id, decision.id] {
        assert_eq!(library.change(id).unwrap().state, ChangeState::Applied);
    }

    // A dependent the user undid on its own stays undone when the cascade is redone.
    clock.advance(MINUTE);
    library.undo_change(decision.id).unwrap();
    library.undo_change(created.id).unwrap();
    library.redo_change(created.id).unwrap();
    assert_eq!(library.assignments(source.id).unwrap().len(), 1);
    assert!(live_items(&library, ItemFilter::default()).is_empty());
    assert_eq!(
        library.change(decision.id).unwrap().state,
        ChangeState::Undone
    );
}

#[test]
fn undo_keeps_values_changed_later() {
    let (_dir, clock, mut library) = library();
    let (item, _) = create_item(
        &mut library,
        Actor::Curator,
        json!({"kind": "action", "text": "Send the quote"}),
    );
    let first = applied(
        library
            .apply_change(NewChange::update(
                Actor::Curator,
                TargetKind::Item,
                item.id,
                fields(json!({"text": "Send the quote to Acme", "due_on": "2026-12-01"})),
            ))
            .unwrap(),
    );
    clock.advance(MINUTE);
    library
        .apply_change(NewChange::update(
            Actor::User,
            TargetKind::Item,
            item.id,
            fields(json!({"text": "Send the signed quote to Acme"})),
        ))
        .unwrap();
    let undo = library.undo_change(first.id).unwrap();
    // Only the due date still held the value of the undone change.
    assert_eq!(
        undo[0].before,
        Some(fields(json!({"due_on": "2026-12-01"})))
    );
    assert_eq!(undo[0].after, fields(json!({"due_on": null})));
    let item = library.item(item.id).unwrap().item;
    assert_eq!(item.text, "Send the signed quote to Acme");
    assert_eq!(item.due_on, None);
}

#[test]
fn the_curator_never_applies_again_what_the_user_undid() {
    let (_dir, clock, mut library) = library();
    let proposal = || {
        NewChange::create(
            Actor::Curator,
            TargetKind::Item,
            fields(json!({"kind": "requirement", "text": "Support SSO"})),
        )
    };
    let first = applied(
        library
            .apply_change(proposal().with_test_confidence())
            .unwrap(),
    );
    clock.advance(MINUTE);
    library.undo_change(first.id).unwrap();

    // A later run proposes the same item, with another confidence.
    let mut again = proposal();
    again.confidence = Some(0.99);
    assert_eq!(
        library.apply_change(again).unwrap(),
        ChangeOutcome::Skipped(SkipReason::RefusedByUser)
    );
    // The user can still create it by hand.
    let mut by_hand = proposal();
    by_hand.actor = Actor::User;
    applied(library.apply_change(by_hand).unwrap());

    // Removing what the curator created is a refusal too.
    let other = || {
        NewChange::create(
            Actor::Curator,
            TargetKind::Item,
            fields(json!({"kind": "open_question", "text": "Who owns the budget?"})),
        )
    };
    let created = applied(library.apply_change(other()).unwrap());
    library
        .apply_change(NewChange::remove(
            Actor::User,
            TargetKind::Item,
            created.target_id,
        ))
        .unwrap();
    assert_eq!(
        library.apply_change(other()).unwrap(),
        ChangeOutcome::Skipped(SkipReason::RefusedByUser)
    );

    // So is removing an assignment.
    let (source, _) = note(&mut library, "Atlas sync");
    let (atlas, _) = create_project(&mut library, "Atlas");
    let assigned = applied(
        library
            .apply_change(NewChange::assign(
                Actor::Curator,
                source.id,
                atlas.id,
                Some(0.85),
            ))
            .unwrap(),
    );
    library
        .apply_change(NewChange::unassign(Actor::User, assigned.target_id))
        .unwrap();
    assert!(matches!(
        library
            .apply_change(NewChange::assign(
                Actor::Curator,
                source.id,
                atlas.id,
                Some(0.95)
            ))
            .unwrap(),
        ChangeOutcome::Skipped(SkipReason::RefusedByUser | SkipReason::ChangedByUser)
    ));
    assert!(library.assignments(source.id).unwrap().is_empty());
}

#[test]
fn the_curator_leaves_alone_the_fields_the_user_changed_last() {
    let (_dir, clock, mut library) = library();
    let (item, _) = create_item(
        &mut library,
        Actor::Curator,
        json!({"kind": "action", "text": "Send the quote"}),
    );
    clock.advance(MINUTE);
    library
        .apply_change(NewChange::update(
            Actor::User,
            TargetKind::Item,
            item.id,
            fields(json!({"text": "Send the signed quote"})),
        ))
        .unwrap();

    assert_eq!(
        library
            .apply_change(NewChange::update(
                Actor::Curator,
                TargetKind::Item,
                item.id,
                fields(json!({"text": "Send the quote today"})),
            ))
            .unwrap(),
        ChangeOutcome::Skipped(SkipReason::ChangedByUser)
    );
    // Other fields are still the curator's.
    let partial = applied(
        library
            .apply_change(NewChange::update(
                Actor::Curator,
                TargetKind::Item,
                item.id,
                fields(json!({"text": "Send the quote today", "due_on": "2026-12-02"})),
            ))
            .unwrap(),
    );
    assert_eq!(partial.after, fields(json!({"due_on": "2026-12-02"})));
    assert_eq!(
        library.item(item.id).unwrap().item.text,
        "Send the signed quote"
    );

    // Undoing a curator change is a change by the user too.
    let closed = applied(
        library
            .apply_change(NewChange::close(Actor::Curator, item.id, ItemState::Done))
            .unwrap(),
    );
    library.undo_change(closed.id).unwrap();
    assert!(matches!(
        library
            .apply_change(NewChange::close(Actor::Curator, item.id, ItemState::Done))
            .unwrap(),
        ChangeOutcome::Skipped(_)
    ));
    assert_eq!(library.item(item.id).unwrap().item.state, ItemState::Open);

    // Records the user created are theirs: the curator does not edit them.
    let (mine, _) = create_item(
        &mut library,
        Actor::User,
        json!({"kind": "action", "text": "Call the bank"}),
    );
    assert_eq!(
        library
            .apply_change(NewChange::update(
                Actor::Curator,
                TargetKind::Item,
                mine.id,
                fields(json!({"text": "Call the bank on Monday"})),
            ))
            .unwrap(),
        ChangeOutcome::Skipped(SkipReason::ChangedByUser)
    );
}
