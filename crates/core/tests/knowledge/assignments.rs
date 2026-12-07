//! Merges of people and projects, assignments of sources, and the items that follow
//! the project of their source.

use super::*;

#[test]
fn merge_people_and_projects_undo_and_redo() {
    let (_dir, _clock, mut library) = library();
    let (marco, _) = create_person(&mut library, "Marco Rossi");
    let (mr, _) = create_person(&mut library, "Marco");
    let (atlas, _) = create_project(&mut library, "Atlas");
    let (billing, _) = create_project(&mut library, "Billing");
    let (action, _) = create_item(
        &mut library,
        Actor::Curator,
        json!({
            "kind": "action",
            "text": "Send the quote",
            "owner_id": mr.id.to_string(),
            "project_id": billing.id.to_string(),
        }),
    );

    let merged = applied(
        library
            .apply_change(NewChange::merge(
                Actor::User,
                TargetKind::Person,
                mr.id,
                marco.id,
            ))
            .unwrap(),
    );
    assert_eq!(merged.operation, Operation::Merge);
    assert!(library.people().unwrap().iter().all(|p| p.id != mr.id));
    // Actions of a merged person count as the other person's.
    let owned = ItemFilter {
        owner_id: Some(marco.id),
        ..ItemFilter::default()
    };
    assert_eq!(live_items(&library, owned.clone()), [action.id]);

    let projects = applied(
        library
            .apply_change(NewChange::merge(
                Actor::User,
                TargetKind::Project,
                billing.id,
                atlas.id,
            ))
            .unwrap(),
    );
    let of_atlas = ItemFilter {
        project_id: Some(atlas.id),
        ..ItemFilter::default()
    };
    assert_eq!(live_items(&library, of_atlas.clone()), [action.id]);
    assert_eq!(
        library
            .projects()
            .unwrap()
            .iter()
            .map(|p| p.id)
            .collect::<Vec<_>>(),
        [atlas.id]
    );

    library.undo_change(merged.id).unwrap();
    library.undo_change(projects.id).unwrap();
    assert!(live_items(&library, owned.clone()).is_empty());
    assert!(live_items(&library, of_atlas.clone()).is_empty());
    assert_eq!(library.people().unwrap().len(), 3);

    library.redo_change(merged.id).unwrap();
    library.redo_change(projects.id).unwrap();
    assert_eq!(live_items(&library, owned), [action.id]);
    assert_eq!(live_items(&library, of_atlas), [action.id]);

    // Items merge too.
    let (twin, _) = create_item(
        &mut library,
        Actor::Curator,
        json!({"kind": "action", "text": "Send quote"}),
    );
    let merged = applied(
        library
            .apply_change(NewChange::merge(
                Actor::User,
                TargetKind::Item,
                twin.id,
                action.id,
            ))
            .unwrap(),
    );
    assert!(!live_items(&library, ItemFilter::default()).contains(&twin.id));
    library.undo_change(merged.id).unwrap();
    assert!(live_items(&library, ItemFilter::default()).contains(&twin.id));
}

#[test]
fn assign_unassign_and_assign_again() {
    let (_dir, clock, mut library) = library();
    let (source, _) = note(&mut library, "Atlas kickoff");
    let (atlas, _) = create_project(&mut library, "Atlas");

    let assigned = applied(
        library
            .apply_change(NewChange::assign(
                Actor::Curator,
                source.id,
                atlas.id,
                Some(0.92),
            ))
            .unwrap(),
    );
    assert_eq!(assigned.operation, Operation::Assign);
    assert_eq!(assigned.before, None);
    assert_eq!(assigned.confidence, Some(0.92));
    let assignments = library.assignments(source.id).unwrap();
    assert_eq!(assignments.len(), 1);
    assert_eq!(assignments[0].confidence, Some(0.92));
    assert_eq!(assignments[0].id, assigned.target_id);
    assert_eq!(library.project_sources(atlas.id).unwrap(), [source.id]);

    // The same assignment again changes nothing.
    assert_eq!(
        library
            .apply_change(NewChange::assign(
                Actor::Curator,
                source.id,
                atlas.id,
                Some(0.92)
            ))
            .unwrap(),
        ChangeOutcome::Skipped(SkipReason::NoChange)
    );

    clock.advance(MINUTE);
    let unassigned = applied(
        library
            .apply_change(NewChange::unassign(Actor::User, assigned.target_id))
            .unwrap(),
    );
    assert!(library.assignments(source.id).unwrap().is_empty());
    assert!(library.project_sources(atlas.id).unwrap().is_empty());

    library.undo_change(unassigned.id).unwrap();
    assert_eq!(library.assignments(source.id).unwrap().len(), 1);
    library.redo_change(unassigned.id).unwrap();
    assert!(library.assignments(source.id).unwrap().is_empty());

    // The user assigns it again by hand: the same row comes back, without a confidence.
    clock.advance(MINUTE);
    let again = applied(
        library
            .apply_change(NewChange::assign(Actor::User, source.id, atlas.id, None))
            .unwrap(),
    );
    assert_eq!(again.target_id, assigned.target_id);
    assert_eq!(
        again.after,
        fields(json!({"removed_at": null, "confidence": null}))
    );
    let row = library.assignment(assigned.target_id).unwrap();
    assert_eq!((row.removed_at, row.confidence), (None, None));
    library.undo_change(again.id).unwrap();
    assert!(library.assignments(source.id).unwrap().is_empty());
}

/// An item first said in `version`, created by `actor` without a project.
fn item_of(library: &mut Library, actor: Actor, version: &Version, text: &str) -> Id {
    applied(
        library
            .apply_change(
                NewChange::create(
                    actor,
                    TargetKind::Item,
                    fields(json!({"kind": "action", "text": text})),
                )
                .with_evidence(vec![quote_as(version, EvidenceRole::Opened, text)]),
            )
            .unwrap(),
    )
    .target_id
}

fn project_of(library: &Library, item: Id) -> Option<Id> {
    library.item(item).unwrap().item.project_id
}

/// The last change that wrote the project of an item.
fn project_change(library: &Library, item: Id) -> Change {
    library
        .history(TargetKind::Item, item)
        .unwrap()
        .into_iter()
        .rfind(|c| c.after.contains_key("project_id"))
        .unwrap()
}

#[test]
fn items_take_the_project_of_their_source_when_it_has_one() {
    let (_dir, clock, mut library) = library();
    let (source, version) = note(&mut library, "Send the quote. Book the room. Call Anna.");
    let (atlas, _) = create_project(&mut library, "Atlas");
    let quote_item = item_of(&mut library, Actor::User, &version, "Send the quote");
    let room = item_of(&mut library, Actor::Curator, &version, "Book the room");
    assert_eq!(project_of(&library, quote_item), None);

    // The user takes one out of any project by hand: it stays out.
    let out = item_of(&mut library, Actor::User, &version, "Call Anna");
    applied(
        library
            .apply_change(NewChange::update(
                Actor::User,
                TargetKind::Item,
                out,
                fields(json!({"project_id": atlas.id.to_string()})),
            ))
            .unwrap(),
    );
    applied(
        library
            .apply_change(NewChange::update(
                Actor::User,
                TargetKind::Item,
                out,
                fields(json!({"project_id": null})),
            ))
            .unwrap(),
    );

    // Linking the note to Atlas by hand brings its items, as changes by the user that
    // depend on the assignment.
    clock.advance(MINUTE);
    let assign = applied(
        library
            .apply_change(NewChange::assign(Actor::User, source.id, atlas.id, None))
            .unwrap(),
    );
    for item in [quote_item, room] {
        assert_eq!(project_of(&library, item), Some(atlas.id));
        let moved = project_change(&library, item);
        assert_eq!(moved.actor, Actor::User);
        assert_eq!(moved.depends_on_id, Some(assign.id));
        assert_eq!(moved.doubt_id, None);
    }
    assert_eq!(project_of(&library, out), None);
    // Moving an item to a project by following its source does not make it the user's.
    assert!(!library.item_is_users(room).unwrap());

    // An item created later, answering a doubt, goes there too.
    let later = item_of(&mut library, Actor::User, &version, "Call Anna");
    assert_eq!(project_of(&library, later), Some(atlas.id));
    assert_eq!(
        project_change(&library, later).depends_on_id,
        Some(assign.id)
    );

    // Undoing the assignment takes them out, and redoing it brings them back.
    library.undo_change(assign.id).unwrap();
    for item in [quote_item, room, later] {
        assert_eq!(project_of(&library, item), None);
    }
    library.redo_change(assign.id).unwrap();
    for item in [quote_item, room, later] {
        assert_eq!(project_of(&library, item), Some(atlas.id));
    }
    assert_eq!(project_of(&library, out), None);
}

#[test]
fn items_stay_without_a_project_while_their_source_has_two() {
    let (_dir, _clock, mut library) = library();
    let (source, version) = note(&mut library, "Send the quote.");
    let (atlas, _) = create_project(&mut library, "Atlas");
    let (billing, _) = create_project(&mut library, "Billing");
    for project in [atlas.id, billing.id] {
        applied(
            library
                .apply_change(NewChange::assign(Actor::User, source.id, project, None))
                .unwrap(),
        );
    }
    let item = item_of(&mut library, Actor::User, &version, "Send the quote");
    assert_eq!(project_of(&library, item), None);

    // Merging one project into the other leaves the source with one: the item goes
    // there, and undoing the merge takes it out.
    let merge = applied(
        library
            .apply_change(NewChange::merge(
                Actor::User,
                TargetKind::Project,
                billing.id,
                atlas.id,
            ))
            .unwrap(),
    );
    assert_eq!(project_of(&library, item), Some(atlas.id));
    assert_eq!(project_change(&library, item).depends_on_id, Some(merge.id));
    library.undo_change(merge.id).unwrap();
    assert_eq!(project_of(&library, item), None);
}

#[test]
fn the_curator_assigning_a_source_moves_the_items_the_user_accepted() {
    let (_dir, _clock, mut library) = library();
    let (source, version) = note(&mut library, "Send the quote.");
    let (atlas, _) = create_project(&mut library, "Atlas");
    // Accepted from a doubt while the source had no project: created by the user.
    let item = item_of(&mut library, Actor::User, &version, "Send the quote");

    let assign = applied(
        library
            .apply_change(NewChange::assign(
                Actor::Curator,
                source.id,
                atlas.id,
                Some(0.95),
            ))
            .unwrap(),
    );
    assert_eq!(project_of(&library, item), Some(atlas.id));
    let moved = project_change(&library, item);
    assert_eq!(moved.actor, Actor::Curator);
    assert_eq!(moved.depends_on_id, Some(assign.id));

    // The user undoes that move: a later assignment does not do it again.
    library.undo_change(moved.id).unwrap();
    assert_eq!(project_of(&library, item), None);
    library.undo_change(assign.id).unwrap();
    applied(
        library
            .apply_change(NewChange::assign(Actor::User, source.id, atlas.id, None))
            .unwrap(),
    );
    assert_eq!(project_of(&library, item), None);
}

#[test]
fn a_new_project_answered_again_brings_the_items_again() {
    let (_dir, _clock, mut library) = library();
    let (source, version) = note(&mut library, "Kickoff of Orion. Send the quote.");
    let item = item_of(&mut library, Actor::User, &version, "Send the quote");
    let (doubt, _) = new_project_doubt(&mut library, source.id, &version, None);

    library
        .answer_doubt(doubt.id, DoubtAnswer::choose("yes"))
        .unwrap();
    let orion = library.projects().unwrap()[0].id;
    assert_eq!(project_of(&library, item), Some(orion));

    // Taking the answer back takes the item out; answering again makes a new project,
    // and the item goes there.
    library.unanswer_doubt(doubt.id).unwrap();
    assert_eq!(project_of(&library, item), None);
    library
        .answer_doubt(doubt.id, DoubtAnswer::choose("yes"))
        .unwrap();
    let again = library.projects().unwrap()[0].id;
    assert_ne!(again, orion);
    assert_eq!(project_of(&library, item), Some(again));
}
