//! Phase 2 knowledge: projects, people, items, evidence, changes with undo and redo,
//! doubts and curator notes, driven headless through the core API.

mod common;

use common::{DAY, MINUTE, ManualClock, library};
use serde_json::{Value, json};
use trama_core::knowledge::edits;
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

/// A note with some text, and its current version.
fn note(library: &mut Library, body: &str) -> (Source, Version) {
    let source = library.create_note("Weekly", body).unwrap();
    let version = library.current_version(source.id).unwrap().unwrap();
    (source, version)
}

fn quote(version: &Version, role: EvidenceRole, text: &str) -> NewEvidence {
    let body = version.body.as_deref().unwrap_or_default();
    let start = body.find(text).expect("quote is in the note") as u32;
    NewEvidence {
        role,
        version_id: version.id,
        segment_id: None,
        recording_note_id: None,
        char_start: Some(start),
        char_end: Some(start + text.chars().count() as u32),
        quote: text.to_owned(),
    }
}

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
                .with_evidence(vec![quote(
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
                .with_evidence(vec![quote(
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
                    .with_evidence(vec![quote(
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
                .with_evidence(vec![quote(version, EvidenceRole::Opened, text)]),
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

#[test]
fn curator_notes_are_written_edited_removed_and_undone() {
    let (_dir, clock, mut library) = library();
    let (atlas, _) = create_project(&mut library, "Atlas");
    let added = edits::add_note(
        &mut library,
        TargetKind::Project,
        atlas.id,
        "Marco left the project in October",
    )
    .unwrap()
    .target_id;
    let added = library.curator_note(added).unwrap();
    assert_eq!(
        library
            .curator_notes(TargetKind::Project, atlas.id)
            .unwrap(),
        std::slice::from_ref(&added)
    );
    let history = library.history(TargetKind::CuratorNote, added.id).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].operation, Operation::Note);
    assert_eq!(history[0].actor, Actor::User);

    clock.advance(MINUTE);
    edits::edit_note(&mut library, added.id, "Marco left in November")
        .unwrap()
        .unwrap();
    let edited = library.curator_note(added.id).unwrap();
    assert_eq!(edited.text, "Marco left in November");
    edits::remove_note(&mut library, added.id).unwrap();
    let removed = library.curator_note(added.id).unwrap();
    assert!(removed.removed_at.is_some());
    assert!(
        library
            .curator_notes(TargetKind::Project, atlas.id)
            .unwrap()
            .is_empty()
    );

    let history = library.history(TargetKind::CuratorNote, added.id).unwrap();
    assert_eq!(history.len(), 3);
    library.undo_change(history[2].id).unwrap();
    library.undo_change(history[1].id).unwrap();
    assert_eq!(
        library
            .curator_notes(TargetKind::Project, atlas.id)
            .unwrap()[0]
            .text,
        "Marco left the project in October"
    );
    library.undo_change(history[0].id).unwrap();
    assert!(
        library
            .curator_notes(TargetKind::Project, atlas.id)
            .unwrap()
            .is_empty()
    );
    library.redo_change(history[0].id).unwrap();
    assert_eq!(
        library
            .curator_notes(TargetKind::Project, atlas.id)
            .unwrap()
            .len(),
        1
    );

    // A note is about a project, a person or an item that exists.
    assert!(edits::add_note(&mut library, TargetKind::Project, Id::now_v7(), "Nope").is_err());
    assert!(edits::add_note(&mut library, TargetKind::Assignment, atlas.id, "Nope").is_err());
    assert!(edits::add_note(&mut library, TargetKind::Project, atlas.id, "").is_err());
}

#[test]
fn curator_notes_follow_merged_projects_and_people() {
    let (_dir, clock, mut library) = library();
    let (atlas, _) = create_project(&mut library, "Atlas");
    let (billing, _) = create_project(&mut library, "Billing");
    let (invoices, _) = create_project(&mut library, "Invoices");
    let (marco, _) = create_person(&mut library, "Marco Rossi");
    let (mr, _) = create_person(&mut library, "Marco");
    let notes = [
        (TargetKind::Project, atlas.id, "Atlas note"),
        (TargetKind::Project, billing.id, "Billing note"),
        (TargetKind::Project, invoices.id, "Invoices note"),
        (TargetKind::Person, marco.id, "Marco note"),
        (TargetKind::Person, mr.id, "Mr note"),
    ];
    for (kind, id, text) in notes {
        clock.advance(MINUTE);
        edits::add_note(&mut library, kind, id, text).unwrap();
    }
    let texts = |library: &Library, kind, id| -> Vec<String> {
        library
            .curator_notes(kind, id)
            .unwrap()
            .into_iter()
            .map(|n| n.text)
            .collect()
    };

    // Invoices into Billing, then Billing into Atlas: Atlas shows all three, oldest first.
    let merge = |library: &mut Library, kind, id, into| {
        applied(
            library
                .apply_change(NewChange::merge(Actor::User, kind, id, into))
                .unwrap(),
        )
    };
    merge(&mut library, TargetKind::Project, invoices.id, billing.id);
    let projects = merge(&mut library, TargetKind::Project, billing.id, atlas.id);
    let people = merge(&mut library, TargetKind::Person, mr.id, marco.id);
    assert_eq!(
        texts(&library, TargetKind::Project, atlas.id),
        ["Atlas note", "Billing note", "Invoices note"]
    );
    assert_eq!(
        texts(&library, TargetKind::Person, marco.id),
        ["Marco note", "Mr note"]
    );
    // A project merged away still has its own family; a person merged away, their own.
    assert_eq!(
        texts(&library, TargetKind::Project, billing.id),
        ["Billing note", "Invoices note"]
    );
    assert_eq!(texts(&library, TargetKind::Person, mr.id), ["Mr note"]);

    // Undoing a merge gives each its notes back.
    library.undo_change(projects.id).unwrap();
    library.undo_change(people.id).unwrap();
    assert_eq!(
        texts(&library, TargetKind::Project, atlas.id),
        ["Atlas note"]
    );
    assert_eq!(
        texts(&library, TargetKind::Person, marco.id),
        ["Marco note"]
    );
}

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
                .with_evidence(vec![quote(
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

/// "Is this an action?" about a quote of `version`: yes creates the action.
fn item_doubt(library: &mut Library, version: &Version, values: Value) -> (Doubt, Id) {
    let item = Id::now_v7();
    let doubt = library
        .add_doubt(NewDoubt {
            kind: DoubtKind::Item,
            curation_id: None,
            question: DoubtQuestion {
                proposal: "yes".into(),
                confidence: Some(0.6),
                options: vec![
                    DoubtOption {
                        key: "yes".into(),
                        changes: vec![ProposedChange {
                            operation: Operation::Create,
                            target_kind: TargetKind::Item,
                            target_id: Some(item),
                            after: fields(values),
                            evidence: vec![quote(version, EvidenceRole::Opened, "Send the quote")],
                            depends_on: None,
                            depends_on_id: None,
                        }],
                    },
                    DoubtOption {
                        key: "no".into(),
                        changes: vec![],
                    },
                ],
            },
            evidence: vec![quote(version, EvidenceRole::Opened, "Send the quote")],
        })
        .unwrap();
    (doubt, item)
}

/// The created item of an answered doubt.
fn accepted(library: &mut Library, doubt: &Doubt) -> Id {
    let changes = library
        .answer_doubt(doubt.id, DoubtAnswer::choose("yes"))
        .unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].actor, Actor::User);
    assert_eq!(changes[0].doubt_id, Some(doubt.id));
    changes[0].target_id
}

#[test]
fn an_item_accepted_through_a_doubt_is_the_curators_to_update_and_close() {
    let (_dir, clock, mut library) = library();
    let (_, version) = note(&mut library, "Send the quote to Bruno by Friday.");
    let action = json!({"kind": "action", "text": "Send the quote", "due_on": "2026-12-04"});

    // Accepting is not an edit: the curator rewords it, moves its deadline and closes it.
    let (doubt, _) = item_doubt(&mut library, &version, action.clone());
    let item = accepted(&mut library, &doubt);
    clock.advance(MINUTE);
    let update = applied(
        library
            .apply_change(NewChange::update(
                Actor::Curator,
                TargetKind::Item,
                item,
                fields(json!({"text": "Send the signed quote", "due_on": "2026-12-11"})),
            ))
            .unwrap(),
    );
    assert_eq!(
        update.after,
        fields(json!({"text": "Send the signed quote", "due_on": "2026-12-11"}))
    );
    applied(
        library
            .apply_change(NewChange::close(Actor::Curator, item, ItemState::Done))
            .unwrap(),
    );
    assert_eq!(library.item(item).unwrap().item.state, ItemState::Done);

    // Edited by hand after it was accepted: that field is the user's again.
    let (doubt, _) = item_doubt(&mut library, &version, action.clone());
    let item = accepted(&mut library, &doubt);
    clock.advance(MINUTE);
    library
        .apply_change(NewChange::update(
            Actor::User,
            TargetKind::Item,
            item,
            fields(json!({"due_on": "2026-12-18"})),
        ))
        .unwrap();
    let partial = applied(
        library
            .apply_change(NewChange::update(
                Actor::Curator,
                TargetKind::Item,
                item,
                fields(json!({"text": "Send the signed quote", "due_on": "2026-12-11"})),
            ))
            .unwrap(),
    );
    assert_eq!(
        partial.after,
        fields(json!({"text": "Send the signed quote"}))
    );
    assert_eq!(
        library.item(item).unwrap().item.due_on.as_deref(),
        Some("2026-12-18")
    );

    // A change of the curator the user undid stays undone, accepted item or not.
    let (doubt, _) = item_doubt(&mut library, &version, action.clone());
    let item = accepted(&mut library, &doubt);
    let closed = applied(
        library
            .apply_change(NewChange::close(Actor::Curator, item, ItemState::Done))
            .unwrap(),
    );
    library.undo_change(closed.id).unwrap();
    assert!(matches!(
        library
            .apply_change(NewChange::close(Actor::Curator, item, ItemState::Done))
            .unwrap(),
        ChangeOutcome::Skipped(_)
    ));
    assert_eq!(library.item(item).unwrap().item.state, ItemState::Open);

    // An answer taken back removes the item: the curator does not create it again.
    let (doubt, _) = item_doubt(&mut library, &version, action.clone());
    accepted(&mut library, &doubt);
    library.unanswer_doubt(doubt.id).unwrap();
    assert_eq!(
        library
            .apply_change(NewChange::create(
                Actor::Curator,
                TargetKind::Item,
                fields(action),
            ))
            .unwrap(),
        ChangeOutcome::Skipped(SkipReason::RefusedByUser)
    );

    // An item the user created by hand stays theirs in every field.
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
                fields(json!({"due_on": "2026-12-02"})),
            ))
            .unwrap(),
        ChangeOutcome::Skipped(SkipReason::ChangedByUser)
    );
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
            evidence: vec![quote(version, EvidenceRole::Mentioned, "Orion")],
        })
        .unwrap();
    (doubt, project)
}

#[test]
fn answering_a_new_project_doubt_with_another_name_and_colour() {
    let (_dir, clock, mut library) = library();
    let (source, version) = note(&mut library, "Kickoff of Orion with the client.");
    let (doubt, project) = new_project_doubt(&mut library, source.id, &version, None);
    assert_eq!(library.open_doubts().unwrap(), std::slice::from_ref(&doubt));
    assert_eq!(doubt.state, DoubtState::Open);
    assert_eq!(doubt.evidence[0].quote, "Orion");

    clock.advance(MINUTE);
    let answer = DoubtAnswer {
        option: "yes".into(),
        project: Some(ProjectOverrides {
            name: Some("Orion Platform".into()),
            icon: Some("planet".into()),
            color: Some(ProjectColor::Pc5),
        }),
        other: None,
    };
    let changes = library.answer_doubt(doubt.id, answer.clone()).unwrap();
    assert_eq!(changes.len(), 2);
    assert!(changes.iter().all(|change| change.actor == Actor::User
        && change.doubt_id == Some(doubt.id)
        && change.curation_id.is_none()
        && change.confidence == Some(0.7)));
    assert_eq!(changes[1].depends_on_id, Some(changes[0].id));

    let created = library.project(project).unwrap();
    assert_eq!(created.name, "Orion Platform");
    assert_eq!(created.icon.as_deref(), Some("planet"));
    assert_eq!(created.color, Some(ProjectColor::Pc5));
    assert_eq!(created.aliases, ["ORN"]);
    assert_eq!(library.project_sources(project).unwrap(), [source.id]);

    let answered = library.doubt(doubt.id).unwrap();
    assert_eq!(answered.state, DoubtState::Answered);
    assert_eq!(answered.answer, Some(answer));
    assert_eq!(answered.answered_at, Some(clock.now()));
    assert!(library.open_doubts().unwrap().is_empty());
    assert!(
        library
            .answer_doubt(doubt.id, DoubtAnswer::choose("no"))
            .is_err()
    );

    // Undoing the project takes the assignment with it.
    library.undo_change(changes[0].id).unwrap();
    assert!(library.projects().unwrap().is_empty());
    assert!(library.assignments(source.id).unwrap().is_empty());
}

#[test]
fn answering_no_applies_nothing() {
    let (_dir, _clock, mut library) = library();
    let (source, version) = note(&mut library, "Orion again");
    let (doubt, project) = new_project_doubt(&mut library, source.id, &version, None);
    assert!(
        library
            .answer_doubt(doubt.id, DoubtAnswer::choose("no"))
            .unwrap()
            .is_empty()
    );
    assert!(library.project(project).is_err());
    assert_eq!(library.doubt(doubt.id).unwrap().state, DoubtState::Answered);

    let (doubt, _) = new_project_doubt(&mut library, source.id, &version, None);
    assert!(
        library
            .answer_doubt(doubt.id, DoubtAnswer::choose("maybe"))
            .is_err()
    );
    assert_eq!(library.doubt(doubt.id).unwrap().state, DoubtState::Open);
}

#[test]
fn answering_a_same_person_doubt_merges_them() {
    let (_dir, _clock, mut library) = library();
    let (marco, _) = create_person(&mut library, "Marco Rossi");
    let (mr, _) = create_person(&mut library, "Marco R.");
    let doubt = library
        .add_doubt(NewDoubt {
            kind: DoubtKind::SamePerson,
            curation_id: None,
            question: DoubtQuestion {
                proposal: "yes".into(),
                confidence: Some(0.6),
                options: vec![
                    DoubtOption {
                        key: "yes".into(),
                        changes: vec![ProposedChange {
                            operation: Operation::Merge,
                            target_kind: TargetKind::Person,
                            target_id: Some(mr.id),
                            after: fields(json!({"merged_into_id": marco.id.to_string()})),
                            evidence: vec![],
                            depends_on: None,
                            depends_on_id: None,
                        }],
                    },
                    DoubtOption {
                        key: "no".into(),
                        changes: vec![],
                    },
                ],
            },
            evidence: vec![],
        })
        .unwrap();
    // "Yes, but" applies only to new projects.
    assert!(
        library
            .answer_doubt(
                doubt.id,
                DoubtAnswer {
                    option: "yes".into(),
                    project: Some(ProjectOverrides::default()),
                    other: None,
                }
            )
            .is_err()
    );
    let changes = library
        .answer_doubt(doubt.id, DoubtAnswer::choose("yes"))
        .unwrap();
    assert_eq!(changes[0].operation, Operation::Merge);
    assert_eq!(
        library.person(mr.id).unwrap().merged_into_id,
        Some(marco.id)
    );
}

#[test]
fn doubts_can_be_skipped_or_become_obsolete() {
    let (_dir, _clock, mut library) = library();
    let (source, version) = note(&mut library, "Orion");
    let (skipped, _) = new_project_doubt(&mut library, source.id, &version, None);
    let (obsolete, _) = new_project_doubt(&mut library, source.id, &version, None);
    assert_eq!(
        library.skip_doubt(skipped.id).unwrap().state,
        DoubtState::Skipped
    );
    assert_eq!(
        library.mark_doubt_obsolete(obsolete.id).unwrap().state,
        DoubtState::Obsolete
    );
    assert!(library.open_doubts().unwrap().is_empty());
    // A skipped doubt can still be answered; an obsolete one cannot.
    library
        .answer_doubt(skipped.id, DoubtAnswer::choose("no"))
        .unwrap();
    assert!(
        library
            .answer_doubt(obsolete.id, DoubtAnswer::choose("no"))
            .is_err()
    );

    // The proposal must be one of the options.
    let mut bad = library.doubt(skipped.id).unwrap().question;
    bad.proposal = "perhaps".into();
    assert!(
        library
            .add_doubt(NewDoubt {
                kind: DoubtKind::Item,
                curation_id: None,
                question: bad,
                evidence: vec![],
            })
            .is_err()
    );
}

#[test]
fn curations_record_the_runs_and_their_changes() {
    let (_dir, _clock, mut library) = library();
    let (source, version) = note(&mut library, "Orion");
    library.seal_current_version(source.id).unwrap();
    let job = library.enqueue_job(JobKind::Curate, source.id).unwrap();
    assert_eq!(job.kind, JobKind::Curate);
    let run = library
        .start_curation(version.id, Some(job.id), "claude-haiku-5-5", "curator-v1")
        .unwrap();
    assert_eq!(run.state, CurationState::Running);
    let change = applied(
        library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Person,
                    fields(json!({"name": "Anna Verdi", "role": "Acme"})),
                )
                .from_curation(run.id, 0.95),
            )
            .unwrap(),
    );
    assert_eq!(change.curation_id, Some(run.id));
    assert_eq!(change.confidence, Some(0.95));
    let done = library
        .finish_curation(run.id, CurationState::Done)
        .unwrap();
    assert_eq!(done.state, CurationState::Done);
    assert!(done.finished_at.is_some());
    assert!(
        library
            .finish_curation(run.id, CurationState::Running)
            .is_err()
    );
    assert!(
        library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Person,
                    fields(json!({"name": "Bad"}))
                )
                .from_curation(run.id, 1.5)
            )
            .is_err()
    );
}

#[test]
fn purging_a_source_keeps_the_knowledge_and_drops_its_quotes() {
    let (_dir, clock, mut library) = library();
    let (source, version) = note(&mut library, "Anna will review the contract for Orion.");
    let (atlas, _) = create_project(&mut library, "Atlas");
    let run = library
        .start_curation(version.id, None, "model", "curator-v1")
        .unwrap();
    applied(
        library
            .apply_change(NewChange::assign(
                Actor::Curator,
                source.id,
                atlas.id,
                Some(0.9),
            ))
            .unwrap(),
    );
    let (anna, _) = create_person(&mut library, "Anna Verdi");
    let action = applied(
        library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Item,
                    fields(json!({
                        "kind": "action",
                        "text": "Review the contract",
                        "owner_id": anna.id.to_string(),
                    })),
                )
                .with_evidence(vec![quote(
                    &version,
                    EvidenceRole::Opened,
                    "Anna will review the contract",
                )])
                .from_curation(run.id, 0.9),
            )
            .unwrap(),
    );
    let (doubt, _) = new_project_doubt(&mut library, source.id, &version, Some(run.id));
    let job = library.enqueue_job(JobKind::Curate, source.id).unwrap();

    library.trash(source.id).unwrap();
    clock.advance(31 * DAY);
    let purged = library.purge_trash(clock.now() - 30 * DAY).unwrap();
    assert_eq!(purged.sources, [source.id]);

    let item = library.item(action.target_id).unwrap();
    assert!(item.evidence.is_empty());
    assert_eq!(item.item.text, "Review the contract");
    assert!(library.project_sources(atlas.id).unwrap().is_empty());
    assert!(library.curation(run.id).is_err());
    assert!(library.doubt(doubt.id).is_err());
    assert!(library.job(job.id).is_err());
    let change = library.change(action.id).unwrap();
    assert_eq!(change.curation_id, None);
    // The history can still be undone.
    library.undo_change(action.id).unwrap();
    assert!(live_items(&library, ItemFilter::default()).is_empty());
}

#[test]
fn deleting_a_recording_note_keeps_the_quote() {
    let (_dir, _clock, mut library) = library();
    let meeting = library.create_meeting("it", ManualClock::START).unwrap();
    let recording_note = library
        .add_recording_note(meeting.id, 1_000, "Budget approved")
        .unwrap();
    let version = library
        .add_transcription(
            meeting.id,
            "parakeet-ultra-fp32",
            &[NewSegment {
                role: Role::Others,
                start_ms: 0,
                end_ms: 2_000,
                text: "The budget is approved.".into(),
            }],
        )
        .unwrap();
    let segment = library.segments(version.id).unwrap()[0].id;
    let change = applied(
        library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Item,
                    fields(json!({"kind": "decision", "text": "Approve the budget"})),
                )
                .with_evidence(vec![
                    NewEvidence {
                        role: EvidenceRole::Opened,
                        version_id: version.id,
                        segment_id: Some(segment),
                        recording_note_id: None,
                        char_start: None,
                        char_end: None,
                        quote: "The budget is approved.".into(),
                    },
                    NewEvidence {
                        role: EvidenceRole::Mentioned,
                        version_id: version.id,
                        segment_id: None,
                        recording_note_id: Some(recording_note.id),
                        char_start: None,
                        char_end: None,
                        quote: "Budget approved".into(),
                    },
                ]),
            )
            .unwrap(),
    );
    library
        .delete_recording_note(meeting.id, recording_note.id)
        .unwrap();
    let evidence = library.item(change.target_id).unwrap().evidence;
    assert_eq!(evidence.len(), 2);
    assert_eq!(evidence[0].segment_id, Some(segment));
    assert_eq!(evidence[1].recording_note_id, None);
    assert_eq!(evidence[1].quote, "Budget approved");
}

#[test]
fn people_carry_evidence_and_aliases() {
    let (_dir, _clock, mut library) = library();
    let (_, version) = note(&mut library, "Giulia from Acme joined the call.");
    let change = applied(
        library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Person,
                    fields(json!({
                        "name": "Giulia Bianchi",
                        "role": "Acme",
                        "aliases": ["Giulia", "G. Bianchi"],
                    })),
                )
                .with_evidence(vec![quote(
                    &version,
                    EvidenceRole::Mentioned,
                    "Giulia from Acme",
                )]),
            )
            .unwrap(),
    );
    let giulia = library.person(change.target_id).unwrap();
    assert_eq!(giulia.aliases, ["G. Bianchi", "Giulia"]);
    assert_eq!(giulia.role, "Acme");
    let evidence = library.person_evidence(giulia.id).unwrap();
    assert_eq!(evidence.len(), 1);
    assert_eq!(evidence[0].person_id, Some(giulia.id));
    assert_eq!(evidence[0].item_id, None);

    // Projects carry no evidence.
    let (atlas, _) = create_project(&mut library, "Atlas");
    assert!(
        library
            .apply_change(
                NewChange::update(
                    Actor::Curator,
                    TargetKind::Project,
                    atlas.id,
                    fields(json!({"name": "Atlas 2"}))
                )
                .with_evidence(vec![quote(
                    &version,
                    EvidenceRole::Mentioned,
                    "Acme"
                )])
            )
            .is_err()
    );
    assert_eq!(library.project(atlas.id).unwrap().name, "Atlas");
}

#[test]
fn quotes_of_a_merged_person_are_read_as_the_other_persons() {
    let (_dir, _clock, mut library) = library();
    let (_, version) = note(
        &mut library,
        "Giulia sends the keys. G. Bianchi owns the budget.",
    );
    let mention = |library: &mut Library, name: &str, text: &str| {
        let change = applied(
            library
                .apply_change(
                    NewChange::create(
                        Actor::Curator,
                        TargetKind::Person,
                        fields(json!({ "name": name })),
                    )
                    .with_evidence(vec![quote(
                        &version,
                        EvidenceRole::Mentioned,
                        text,
                    )]),
                )
                .unwrap(),
        );
        change.target_id
    };
    let giulia = mention(&mut library, "Giulia Bianchi", "Giulia sends the keys");
    let duplicate = mention(&mut library, "G. Bianchi", "G. Bianchi owns the budget");
    let merge = applied(
        library
            .apply_change(NewChange::merge(
                Actor::User,
                TargetKind::Person,
                duplicate,
                giulia,
            ))
            .unwrap(),
    );
    let quotes = |library: &Library| -> Vec<String> {
        library
            .person_evidence(giulia)
            .unwrap()
            .into_iter()
            .map(|evidence| evidence.quote)
            .collect()
    };
    assert_eq!(
        quotes(&library),
        ["Giulia sends the keys", "G. Bianchi owns the budget"]
    );
    library.undo_change(merge.id).unwrap();
    assert_eq!(quotes(&library), ["Giulia sends the keys"]);
}
