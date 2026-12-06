//! The user, and projects, people and items written, removed, undone and redone.

use super::*;

#[test]
fn a_new_library_has_the_user() {
    let (_dir, _clock, library) = library();
    let me = library.me().unwrap();
    assert!(me.is_me);
    assert_eq!(me.name, "");
    assert_eq!(library.people().unwrap(), vec![me]);
    assert!(library.projects().unwrap().is_empty());
    assert!(library.open_doubts().unwrap().is_empty());
}

#[test]
fn the_user_is_created_only_once() {
    let dir = tempfile::TempDir::new().unwrap();
    let first = Library::open(dir.path()).unwrap().me().unwrap();
    let again = Library::open(dir.path()).unwrap();
    assert_eq!(again.me().unwrap().id, first.id);
    assert_eq!(again.people().unwrap().len(), 1);
}

#[test]
fn the_user_cannot_be_merged_or_removed() {
    let (_dir, _clock, mut library) = library();
    let me = library.me().unwrap();
    let (other, _) = create_person(&mut library, "Marco Rossi");
    assert!(
        library
            .apply_change(NewChange::merge(
                Actor::User,
                TargetKind::Person,
                me.id,
                other.id
            ))
            .is_err()
    );
    assert!(
        library
            .apply_change(NewChange::remove(Actor::User, TargetKind::Person, me.id))
            .is_err()
    );
    let named = applied(
        library
            .apply_change(NewChange::update(
                Actor::User,
                TargetKind::Person,
                me.id,
                fields(json!({"name": "Lorenzo"})),
            ))
            .unwrap(),
    );
    assert_eq!(named.before, Some(fields(json!({"name": ""}))));
    assert_eq!(library.me().unwrap().name, "Lorenzo");
}

#[test]
fn create_update_undo_and_redo_a_project() {
    let (_dir, clock, mut library) = library();
    let (project, created) = create_project(&mut library, "Atlas");
    assert_eq!(created.operation, Operation::Create);
    assert_eq!(created.before, None);
    assert_eq!(created.state, ChangeState::Applied);
    assert!(created.fingerprint.is_some());
    assert_eq!(project.color, Some(ProjectColor::Pc2));

    clock.advance(MINUTE);
    let update = applied(
        library
            .apply_change(NewChange::update(
                Actor::User,
                TargetKind::Project,
                project.id,
                fields(json!({
                    "name": "Atlas 2",
                    "description": "The new billing platform",
                    "aliases": ["ATL", " atlas-two ", "atl"],
                    "icon": "rocket",
                })),
            ))
            .unwrap(),
    );
    // Unchanged fields are left out; aliases are cleaned up.
    assert_eq!(
        update.before,
        Some(fields(
            json!({"name": "Atlas", "description": "", "aliases": []})
        ))
    );
    assert_eq!(
        update.after,
        fields(json!({
            "name": "Atlas 2",
            "description": "The new billing platform",
            "aliases": ["ATL", "atlas-two"],
        }))
    );
    let renamed = library.project(project.id).unwrap();
    assert_eq!(renamed.name, "Atlas 2");
    assert_eq!(renamed.aliases, ["ATL", "atlas-two"]);
    assert_eq!(renamed.updated_at, clock.now());

    clock.advance(MINUTE);
    let undo = library.undo_change(update.id).unwrap();
    assert_eq!(undo.len(), 1);
    assert_eq!(undo[0].undoes_id, Some(update.id));
    assert_eq!(undo[0].actor, Actor::User);
    assert_eq!(undo[0].fingerprint, None);
    let back = library.project(project.id).unwrap();
    assert_eq!(back.name, "Atlas");
    assert!(back.aliases.is_empty());
    assert_eq!(
        library.change(update.id).unwrap().state,
        ChangeState::Undone
    );
    // Undoing twice is refused.
    assert!(library.undo_change(update.id).is_err());

    clock.advance(MINUTE);
    let redo = library.redo_change(update.id).unwrap();
    assert_eq!(redo[0].undoes_id, Some(undo[0].id));
    assert_eq!(library.project(project.id).unwrap().name, "Atlas 2");
    assert_eq!(
        library.change(update.id).unwrap().state,
        ChangeState::Applied
    );
    assert_eq!(
        library.change(undo[0].id).unwrap().state,
        ChangeState::Undone
    );
    assert!(library.redo_change(update.id).is_err());

    // Undoing the redo undoes the change again.
    let again = library.undo_change(redo[0].id).unwrap();
    assert_eq!(again[0].undoes_id, Some(redo[0].id));
    assert_eq!(library.project(project.id).unwrap().name, "Atlas");

    let history = library.history(TargetKind::Project, project.id).unwrap();
    let ids: Vec<Id> = history.iter().map(|change| change.id).collect();
    assert_eq!(
        ids,
        [created.id, update.id, undo[0].id, redo[0].id, again[0].id]
    );
}

#[test]
fn undoing_a_creation_removes_the_record_and_redo_brings_it_back() {
    let (_dir, clock, mut library) = library();
    let (project, created) = create_project(&mut library, "Atlas");
    clock.advance(MINUTE);
    let undo = library.undo_change(created.id).unwrap();
    assert_eq!(undo[0].before, Some(fields(json!({"removed_at": null}))));
    assert_eq!(undo[0].after, fields(json!({"removed_at": clock.now()})));
    assert!(library.projects().unwrap().is_empty());
    assert_eq!(
        library.project(project.id).unwrap().removed_at,
        Some(clock.now())
    );

    clock.advance(MINUTE);
    library.redo_change(created.id).unwrap();
    assert_eq!(library.projects().unwrap().len(), 1);
    assert_eq!(library.project(project.id).unwrap().removed_at, None);

    let (person, created) = create_person(&mut library, "Giulia Bianchi");
    library.undo_change(created.id).unwrap();
    assert!(library.people().unwrap().iter().all(|p| p.id != person.id));
    library.redo_change(created.id).unwrap();
    assert!(library.people().unwrap().iter().any(|p| p.id == person.id));
}

#[test]
fn items_are_read_with_their_evidence() {
    let (_dir, clock, mut library) = library();
    let (_, version) = note(
        &mut library,
        "We decided to launch in March. Marco will send the quote by Friday.",
    );
    let (project, _) = create_project(&mut library, "Atlas");
    let (marco, _) = create_person(&mut library, "Marco Rossi");
    let decision = applied(
        library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Item,
                    fields(json!({
                        "kind": "decision",
                        "text": "Launch in March",
                        "project_id": project.id.to_string(),
                        "decided_on": "2026-11-27",
                    })),
                )
                .with_evidence(vec![quote_as(
                    &version,
                    EvidenceRole::Opened,
                    "We decided to launch in March.",
                )]),
            )
            .unwrap(),
    );
    clock.advance(MINUTE);
    let action = applied(
        library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Item,
                    fields(json!({
                        "kind": "action",
                        "text": "Send the quote",
                        "project_id": project.id.to_string(),
                        "owner_id": marco.id.to_string(),
                        "due_on": "2026-11-28",
                    })),
                )
                .with_evidence(vec![quote_as(
                    &version,
                    EvidenceRole::Opened,
                    "Marco will send the quote by Friday.",
                )]),
            )
            .unwrap(),
    );

    let items = library
        .items(&ItemFilter {
            project_id: Some(project.id),
            ..ItemFilter::default()
        })
        .unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].item.id, decision.target_id);
    assert_eq!(items[0].item.kind, ItemKind::Decision);
    assert_eq!(items[0].item.state, ItemState::Active);
    assert_eq!(items[0].item.decided_on.as_deref(), Some("2026-11-27"));
    assert_eq!(items[0].evidence.len(), 1);
    assert_eq!(items[0].evidence[0].change_id, Some(decision.id));
    assert_eq!(items[0].evidence[0].char_start, Some(0));
    assert_eq!(items[1].item.state, ItemState::Open);
    assert_eq!(items[1].item.owner_id, Some(marco.id));
    assert_eq!(
        items[1].evidence[0].quote,
        "Marco will send the quote by Friday."
    );

    let actions = live_items(
        &library,
        ItemFilter {
            owner_id: Some(marco.id),
            kind: Some(ItemKind::Action),
            ..ItemFilter::default()
        },
    );
    assert_eq!(actions, [action.target_id]);
    assert!(
        live_items(
            &library,
            ItemFilter {
                state: Some(ItemState::Done),
                ..ItemFilter::default()
            }
        )
        .is_empty()
    );
}

#[test]
fn the_schema_refuses_fields_that_do_not_fit_the_kind() {
    let (_dir, _clock, mut library) = library();
    let (marco, _) = create_person(&mut library, "Marco Rossi");
    let bad = [
        json!({"kind": "decision", "text": "Ship", "owner_id": marco.id.to_string()}),
        json!({"kind": "action", "text": "Ship", "state": "replaced"}),
        json!({"kind": "action", "text": "Ship", "due_on": "next Friday"}),
        json!({"kind": "action", "text": ""}),
        json!({"kind": "rumour", "text": "Ship"}),
        json!({"kind": "action", "text": "Ship", "colour": "pc1"}),
        json!({"text": "Ship"}),
    ];
    for values in bad {
        assert!(
            library
                .apply_change(NewChange::create(
                    Actor::Curator,
                    TargetKind::Item,
                    fields(values.clone())
                ))
                .is_err(),
            "{values}"
        );
    }
    let (item, _) = create_item(
        &mut library,
        Actor::User,
        json!({"kind": "action", "text": "Ship"}),
    );
    // The kind is given only when the item is created.
    assert!(
        library
            .apply_change(NewChange::update(
                Actor::User,
                TargetKind::Item,
                item.id,
                fields(json!({"kind": "decision"}))
            ))
            .is_err()
    );
    assert!(
        library
            .apply_change(NewChange::close(Actor::User, Id::now_v7(), ItemState::Done))
            .is_err()
    );
    // Nothing failed half-way.
    assert_eq!(library.items(&ItemFilter::default()).unwrap().len(), 1);
}

#[test]
fn remove_an_item_undo_and_redo() {
    let (_dir, clock, mut library) = library();
    let (item, _) = create_item(
        &mut library,
        Actor::Curator,
        json!({"kind": "requirement", "text": "Export to PDF"}),
    );
    clock.advance(MINUTE);
    let removed = applied(
        library
            .apply_change(NewChange::remove(Actor::User, TargetKind::Item, item.id))
            .unwrap(),
    );
    assert_eq!(removed.operation, Operation::Remove);
    assert_eq!(removed.after, fields(json!({"removed_at": clock.now()})));
    assert!(live_items(&library, ItemFilter::default()).is_empty());

    library.undo_change(removed.id).unwrap();
    assert_eq!(live_items(&library, ItemFilter::default()), [item.id]);
    library.redo_change(removed.id).unwrap();
    assert!(live_items(&library, ItemFilter::default()).is_empty());
}

#[test]
fn close_an_action_undo_and_redo_with_its_evidence() {
    let (_dir, clock, mut library) = library();
    let (_, version) = note(&mut library, "Marco sent the quote yesterday.");
    let (action, _) = create_item(
        &mut library,
        Actor::Curator,
        json!({"kind": "action", "text": "Send the quote"}),
    );
    clock.advance(MINUTE);
    let closed = applied(
        library
            .apply_change(
                NewChange::close(Actor::Curator, action.id, ItemState::Done)
                    .with_evidence(vec![quote_as(
                        &version,
                        EvidenceRole::Closed,
                        "Marco sent the quote yesterday.",
                    )])
                    .with_test_confidence(),
            )
            .unwrap(),
    );
    assert_eq!(
        closed.after,
        fields(json!({"state": "done", "closed_by": "curator"}))
    );
    let now = library.item(action.id).unwrap();
    assert_eq!(now.item.state, ItemState::Done);
    assert_eq!(now.item.closed_by, Some(Actor::Curator));
    assert_eq!(now.evidence.len(), 1);
    assert_eq!(now.evidence[0].role, EvidenceRole::Closed);

    library.undo_change(closed.id).unwrap();
    let reopened = library.item(action.id).unwrap();
    assert_eq!(reopened.item.state, ItemState::Open);
    assert_eq!(reopened.item.closed_by, None);
    // The quote of an undone change is no longer shown.
    assert!(reopened.evidence.is_empty());

    library.redo_change(closed.id).unwrap();
    let again = library.item(action.id).unwrap();
    assert_eq!(again.item.state, ItemState::Done);
    assert_eq!(again.evidence.len(), 1);

    // Closing by hand is recorded as closed by the user.
    let (other, _) = create_item(
        &mut library,
        Actor::Curator,
        json!({"kind": "action", "text": "Book the room"}),
    );
    library
        .apply_change(NewChange::close(Actor::User, other.id, ItemState::Dropped))
        .unwrap();
    let other = library.item(other.id).unwrap().item;
    assert_eq!(
        (other.state, other.closed_by),
        (ItemState::Dropped, Some(Actor::User))
    );
}

#[test]
fn replace_a_decision_undo_and_redo() {
    let (_dir, _clock, mut library) = library();
    let (old, _) = create_item(
        &mut library,
        Actor::Curator,
        json!({"kind": "decision", "text": "Launch in March"}),
    );
    let (new, _) = create_item(
        &mut library,
        Actor::Curator,
        json!({"kind": "decision", "text": "Launch in April"}),
    );
    let replaced = applied(
        library
            .apply_change(NewChange::update(
                Actor::Curator,
                TargetKind::Item,
                old.id,
                fields(json!({"state": "replaced", "replaced_by_id": new.id.to_string()})),
            ))
            .unwrap(),
    );
    let item = library.item(old.id).unwrap().item;
    assert_eq!(item.state, ItemState::Replaced);
    assert_eq!(item.replaced_by_id, Some(new.id));
    library.undo_change(replaced.id).unwrap();
    let item = library.item(old.id).unwrap().item;
    assert_eq!((item.state, item.replaced_by_id), (ItemState::Active, None));
    library.redo_change(replaced.id).unwrap();
    assert_eq!(
        library.item(old.id).unwrap().item.state,
        ItemState::Replaced
    );
}
