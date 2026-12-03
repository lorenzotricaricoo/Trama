//! The knowledge kept in step with sources moved to the trash, restored and purged, and
//! the new projects several sources propose, driven headless through the core API with
//! synthetic notes. No model is called: the curator's changes are written as its runs
//! would.

mod common;

use common::{DAY, ManualClock, library};
use serde_json::{Value, json};
use trama_core::storage::*;

fn fields(value: Value) -> Fields {
    value.as_object().unwrap().clone()
}

fn applied(outcome: ChangeOutcome) -> Change {
    match outcome {
        ChangeOutcome::Applied(change) => *change,
        ChangeOutcome::Skipped(reason) => panic!("change skipped: {reason:?}"),
    }
}

/// An imported note (its version is sealed), its version and a run of the curator on it.
fn source(library: &mut Library, title: &str, body: &str) -> (Id, Version, Id) {
    let id = library
        .import_note(title, body, ManualClock::START)
        .unwrap()
        .unwrap()
        .id;
    let version = library.current_version(id).unwrap().unwrap();
    let run = library
        .start_curation(version.id, None, "cheap-model", "curator-v2")
        .unwrap()
        .id;
    (id, version, run)
}

fn quote(version: &Version, role: EvidenceRole, text: &str) -> NewEvidence {
    let body = version.body.as_deref().unwrap_or_default();
    let start = body.find(text).expect("the quote is in the note") as u32;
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

fn project(library: &mut Library, name: &str) -> Id {
    applied(
        library
            .apply_change(NewChange::create(
                Actor::User,
                TargetKind::Project,
                fields(json!({"name": name})),
            ))
            .unwrap(),
    )
    .target_id
}

/// An item created by a run, quoting `text` from `version`.
fn found_item(
    library: &mut Library,
    run: Id,
    version: &Version,
    values: Value,
    text: &str,
    depends_on: Option<Id>,
) -> Id {
    let mut change = NewChange::create(Actor::Curator, TargetKind::Item, fields(values))
        .with_evidence(vec![quote(version, EvidenceRole::Opened, text)])
        .from_curation(run, 0.92);
    change.depends_on_id = depends_on;
    applied(library.apply_change(change).unwrap()).target_id
}

/// Ids of the items shown, removed and merged ones left out.
fn shown(library: &Library) -> Vec<Id> {
    library
        .items(&ItemFilter::default())
        .unwrap()
        .into_iter()
        .map(|i| i.item.id)
        .collect()
}

fn last_change(library: &Library, kind: TargetKind, id: Id) -> Change {
    library.history(kind, id).unwrap().pop().unwrap()
}

/// The knowledge of two notes: A ("kickoff") and B ("review").
struct World {
    atlas: Id,
    a: Id,
    b: Id,
    /// An action only A backs, in Atlas, through A's assignment.
    only_a: Id,
    /// A decision first said in A and mentioned again in B.
    both: Id,
    /// A requirement only A backs that the user rewrote.
    edited: Id,
    /// An open question only A backs, created by answering a doubt.
    answered: Id,
    /// An action first said in B that A's run closed.
    closed_by_a: Id,
    anna: Id,
    assignment: Id,
    doubt: Id,
}

const A_TEXT: &str = "Kickoff Atlas. Anna Verdi reviews the contract by Friday. \
    We use Postgres. The portal needs single sign-on. Who pays the hosting? \
    Luca sent the budget.";
const B_TEXT: &str = "Review Atlas. Luca prepares the budget. Postgres confirmed.";

fn world(library: &mut Library) -> World {
    let atlas = project(library, "Atlas");
    let (a, va, run_a) = source(library, "Kickoff", A_TEXT);
    let (b, vb, run_b) = source(library, "Review", B_TEXT);

    let assign = applied(
        library
            .apply_change(
                NewChange::assign(Actor::Curator, a, atlas, Some(0.9)).from_curation(run_a, 0.9),
            )
            .unwrap(),
    );
    let anna = applied(
        library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Person,
                    fields(json!({"name": "Anna Verdi"})),
                )
                .with_evidence(vec![quote(&va, EvidenceRole::Mentioned, "Anna Verdi")])
                .from_curation(run_a, 0.95),
            )
            .unwrap(),
    )
    .target_id;
    let only_a = found_item(
        library,
        run_a,
        &va,
        json!({"kind": "action", "text": "Review the contract",
               "project_id": atlas.to_string(), "owner_id": anna.to_string()}),
        "Anna Verdi reviews the contract by Friday",
        Some(assign.id),
    );
    let both = found_item(
        library,
        run_a,
        &va,
        json!({"kind": "decision", "text": "Use Postgres", "project_id": atlas.to_string()}),
        "We use Postgres",
        Some(assign.id),
    );
    library
        .apply_change(
            NewChange::update(Actor::Curator, TargetKind::Item, both, Fields::new())
                .with_evidence(vec![quote(
                    &vb,
                    EvidenceRole::Mentioned,
                    "Postgres confirmed",
                )])
                .from_curation(run_b, 0.9),
        )
        .unwrap();
    let edited = found_item(
        library,
        run_a,
        &va,
        json!({"kind": "requirement", "text": "Single sign-on"}),
        "The portal needs single sign-on",
        None,
    );
    library
        .apply_change(NewChange::update(
            Actor::User,
            TargetKind::Item,
            edited,
            fields(json!({"text": "Single sign-on with the company accounts"})),
        ))
        .unwrap();
    let answered = applied(
        library
            .apply_change(
                NewChange::create(
                    Actor::User,
                    TargetKind::Item,
                    fields(json!({"kind": "open_question", "text": "Who pays the hosting?"})),
                )
                .with_evidence(vec![quote(
                    &va,
                    EvidenceRole::Opened,
                    "Who pays the hosting?",
                )]),
            )
            .unwrap(),
    )
    .target_id;
    let closed_by_a = found_item(
        library,
        run_b,
        &vb,
        json!({"kind": "action", "text": "Prepare the budget"}),
        "Luca prepares the budget",
        None,
    );
    library
        .apply_change(
            NewChange::close(Actor::Curator, closed_by_a, ItemState::Done)
                .with_evidence(vec![quote(
                    &va,
                    EvidenceRole::Closed,
                    "Luca sent the budget",
                )])
                .from_curation(run_a, 0.93),
        )
        .unwrap();
    let doubt = library
        .add_doubt(NewDoubt {
            kind: DoubtKind::Item,
            curation_id: Some(run_a),
            question: DoubtQuestion {
                proposal: "yes".into(),
                confidence: Some(0.6),
                options: vec![
                    DoubtOption {
                        key: "yes".into(),
                        changes: vec![ProposedChange {
                            operation: Operation::Create,
                            target_kind: TargetKind::Item,
                            target_id: Some(Id::now_v7()),
                            after: fields(json!({"kind": "decision", "text": "Friday deadline"})),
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
        .unwrap()
        .id;
    World {
        atlas,
        a,
        b,
        only_a,
        both,
        edited,
        answered,
        closed_by_a,
        anna,
        assignment: assign.target_id,
        doubt,
    }
}

#[test]
fn the_trash_hides_what_only_the_source_backs_and_restore_brings_it_back() {
    let (_dir, _clock, mut library) = library();
    let w = world(&mut library);
    assert_eq!(
        library.item(w.closed_by_a).unwrap().item.state,
        ItemState::Done
    );

    library.trash(w.a).unwrap();

    // Only the action A alone backs is hidden: by the curator, because A is in the trash.
    let visible = shown(&library);
    assert!(!visible.contains(&w.only_a));
    let hide = last_change(&library, TargetKind::Item, w.only_a);
    assert_eq!(hide.operation, Operation::Remove);
    assert_eq!(hide.actor, Actor::Curator);
    assert_eq!(hide.reason, Some(ChangeReason::SourceTrashed));
    assert_eq!(hide.source_id, Some(w.a));
    // B still backs the decision, which shows only B's quote now.
    assert!(visible.contains(&w.both));
    let quotes: Vec<String> = library
        .item(w.both)
        .unwrap()
        .evidence
        .into_iter()
        .map(|e| e.quote)
        .collect();
    assert_eq!(quotes, vec!["Postgres confirmed".to_owned()]);
    // What the user edited or answered stays, without the quote of the trashed source.
    assert!(visible.contains(&w.edited));
    assert!(visible.contains(&w.answered));
    assert!(library.item(w.answered).unwrap().evidence.is_empty());
    // The action A said was done is open again.
    let budget = library.item(w.closed_by_a).unwrap().item;
    assert_eq!(budget.state, ItemState::Open);
    assert_eq!(budget.closed_by, None);
    let reopened = last_change(&library, TargetKind::Item, w.closed_by_a);
    assert!(reopened.undoes_id.is_some());
    assert_eq!(
        (reopened.actor, reopened.reason, reopened.source_id),
        (Actor::Curator, Some(ChangeReason::SourceTrashed), Some(w.a))
    );
    // The assignment is hidden, the person stays without A's mention, and A's doubts wait.
    assert!(library.assignments(w.a).unwrap().is_empty());
    let unassign = last_change(&library, TargetKind::Assignment, w.assignment);
    assert_eq!(unassign.operation, Operation::Unassign);
    assert_eq!(unassign.reason, Some(ChangeReason::SourceTrashed));
    assert!(library.people().unwrap().iter().any(|p| p.id == w.anna));
    assert!(library.person_evidence(w.anna).unwrap().is_empty());
    assert!(library.open_doubts().unwrap().is_empty());
    assert!(library.project_sources(w.atlas).unwrap().is_empty());

    library.restore(w.a).unwrap();

    let visible = shown(&library);
    for item in [w.only_a, w.both, w.edited, w.answered, w.closed_by_a] {
        assert!(visible.contains(&item), "{item} is back");
    }
    assert_eq!(library.item(w.both).unwrap().evidence.len(), 2);
    let budget = library.item(w.closed_by_a).unwrap().item;
    assert_eq!(
        (budget.state, budget.closed_by),
        (ItemState::Done, Some(Actor::Curator))
    );
    assert_eq!(library.assignments(w.a).unwrap().len(), 1);
    assert_eq!(library.person_evidence(w.anna).unwrap().len(), 1);
    assert_eq!(library.open_doubts().unwrap()[0].id, w.doubt);
    assert_eq!(library.project_sources(w.atlas).unwrap(), vec![w.a]);
    // Each step is in the history, undone by the curator because A was restored.
    let back = last_change(&library, TargetKind::Item, w.only_a);
    assert_eq!(back.undoes_id, Some(hide.id));
    assert_eq!(
        (back.actor, back.reason, back.source_id),
        (
            Actor::Curator,
            Some(ChangeReason::SourceRestored),
            Some(w.a)
        )
    );
    assert_eq!(library.change(hide.id).unwrap().state, ChangeState::Undone);

    // An undo by the curator is not the user's refusal: trashing again hides again.
    library.trash(w.a).unwrap();
    assert!(!shown(&library).contains(&w.only_a));
    library.restore(w.a).unwrap();
    assert!(shown(&library).contains(&w.only_a));
}

#[test]
fn what_the_user_brought_back_from_a_trashed_source_stays() {
    let (_dir, _clock, mut library) = library();
    let w = world(&mut library);
    library.trash(w.a).unwrap();
    let hide = last_change(&library, TargetKind::Item, w.only_a);
    library.undo_change(hide.id).unwrap();
    assert!(shown(&library).contains(&w.only_a));

    library.restore(w.a).unwrap();
    assert!(shown(&library).contains(&w.only_a));
    // The user wanted it: trashing the source again leaves it alone.
    library.trash(w.a).unwrap();
    assert!(shown(&library).contains(&w.only_a));
}

#[test]
fn an_item_two_trashed_sources_back_comes_back_with_either() {
    let (_dir, _clock, mut library) = library();
    let w = world(&mut library);
    library.trash(w.a).unwrap();
    assert!(shown(&library).contains(&w.both), "B still backs it");
    library.trash(w.b).unwrap();
    assert!(!shown(&library).contains(&w.both));
    assert_eq!(
        last_change(&library, TargetKind::Item, w.both).source_id,
        Some(w.b)
    );

    library.restore(w.a).unwrap();
    assert!(shown(&library).contains(&w.both));
    let back = last_change(&library, TargetKind::Item, w.both);
    assert_eq!(back.reason, Some(ChangeReason::SourceRestored));
    assert_eq!(back.source_id, Some(w.a));
    // Restoring B later finds nothing left to bring back for it.
    library.restore(w.b).unwrap();
    assert!(shown(&library).contains(&w.both));
}

#[test]
fn purging_removes_the_items_left_without_evidence_and_keeps_the_history() {
    let (_dir, clock, mut library) = library();
    let w = world(&mut library);
    // A note trashed before the curator kept the knowledge in step (an older library):
    // nothing hid the item it backs.
    let (old, old_version, old_run) = source(&mut library, "Old", "Marta books the room.");
    library.trash(old).unwrap();
    let left = found_item(
        &mut library,
        old_run,
        &old_version,
        json!({"kind": "action", "text": "Book the room"}),
        "Marta books the room",
        None,
    );
    assert!(shown(&library).contains(&left));

    library.trash(w.a).unwrap();
    let hide = last_change(&library, TargetKind::Item, w.only_a);
    clock.advance(31 * DAY);
    let purged = library.purge_trash(clock.now() - 30 * DAY).unwrap();
    assert_eq!(purged.sources.len(), 2);

    // The item only the old note backed is removed, as a change caused by its purge.
    assert!(!shown(&library).contains(&left));
    let removed = last_change(&library, TargetKind::Item, left);
    assert_eq!(
        (
            removed.operation,
            removed.actor,
            removed.reason,
            removed.source_id
        ),
        (
            Operation::Remove,
            Actor::Curator,
            Some(ChangeReason::SourcePurged),
            Some(old)
        )
    );
    // B's decision keeps B's quote; the user's items stay with no quote at all.
    let visible = shown(&library);
    assert!(visible.contains(&w.both));
    assert_eq!(library.item(w.both).unwrap().evidence.len(), 1);
    for item in [w.edited, w.answered] {
        assert!(visible.contains(&item));
        assert!(library.item(item).unwrap().evidence.is_empty());
    }
    assert!(!visible.contains(&w.only_a));
    // Projects and people stay unless the user removes them.
    assert!(library.projects().unwrap().iter().any(|p| p.id == w.atlas));
    assert!(library.people().unwrap().iter().any(|p| p.id == w.anna));
    // The history stays, still says which source caused each change, and still works:
    // the assignment is gone, but its change can be undone and redone.
    let created = library.history(TargetKind::Item, w.only_a).unwrap()[0].clone();
    assert_eq!(created.curation_id, None);
    assert_eq!(created.source_id, Some(w.a));
    assert!(library.assignment(w.assignment).is_err());
    let assign = library
        .history(TargetKind::Assignment, w.assignment)
        .unwrap()[0]
        .clone();
    assert_eq!(assign.source_id, Some(w.a));
    library.undo_change(hide.id).unwrap();
    assert!(shown(&library).contains(&w.only_a));
    library.undo_change(created.id).unwrap();
    assert!(!shown(&library).contains(&w.only_a));
    library.undo_change(assign.id).unwrap();
    library.redo_change(assign.id).unwrap();
    assert_eq!(
        library.change(assign.id).unwrap().state,
        ChangeState::Applied
    );
}

#[test]
fn a_source_can_be_deleted_for_good_from_the_trash_only() {
    let (_dir, _clock, mut library) = library();
    let w = world(&mut library);
    assert!(matches!(
        library.delete_for_good(w.b),
        Err(StorageError::Invalid(_))
    ));
    library.trash(w.b).unwrap();
    let purged = library.delete_for_good(w.b).unwrap();
    assert_eq!(purged.sources, vec![w.b]);
    assert!(library.source(w.b).is_err());
    // A still backs the decision and the action it closed, with its own quotes.
    let visible = shown(&library);
    for item in [w.both, w.closed_by_a] {
        assert!(visible.contains(&item));
        let quotes = library.item(item).unwrap().evidence;
        assert_eq!(quotes.len(), 1);
        assert_eq!(
            library.version(quotes[0].version_id).unwrap().source_id,
            w.a
        );
    }
}

/// A `new_project` doubt like the curator asks it: create the project, assign the source,
/// move its item there.
fn propose_project(
    library: &mut Library,
    source: Id,
    run: Id,
    item: Id,
    name: &str,
    confidence: f64,
) -> Id {
    let project = Id::now_v7();
    library
        .add_doubt(NewDoubt {
            kind: DoubtKind::NewProject,
            curation_id: Some(run),
            question: DoubtQuestion {
                proposal: "yes".into(),
                confidence: Some(confidence),
                options: vec![
                    DoubtOption {
                        key: "yes".into(),
                        changes: vec![
                            ProposedChange {
                                operation: Operation::Create,
                                target_kind: TargetKind::Project,
                                target_id: Some(project),
                                after: fields(json!({"name": name, "description": "A fair."})),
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
                            ProposedChange {
                                operation: Operation::Update,
                                target_kind: TargetKind::Item,
                                target_id: Some(item),
                                after: fields(json!({"project_id": project.to_string()})),
                                evidence: vec![],
                                depends_on: Some(1),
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
            evidence: vec![],
        })
        .unwrap()
        .id
}

/// Two notes that both propose the spring fair, each with an action of its own.
fn two_proposals(library: &mut Library) -> [(Id, Id, Id); 2] {
    let mut out = Vec::new();
    for (title, body, text, said) in [
        (
            "Fair 1",
            "For the spring fair, Marco books the stand.",
            "Book the stand",
            "Marco books the stand",
        ),
        (
            "Fair 2",
            "Spring Fair: Paola orders the banners.",
            "Order the banners",
            "Paola orders the banners",
        ),
    ] {
        let (id, version, run) = source(library, title, body);
        let item = found_item(
            library,
            run,
            &version,
            json!({"kind": "action", "text": text}),
            said,
            None,
        );
        out.push((id, run, item));
    }
    [out[0], out[1]]
}

#[test]
fn accepting_a_new_project_assigns_every_source_that_proposed_it() {
    let (_dir, _clock, mut library) = library();
    let [
        (first, first_run, first_item),
        (second, second_run, second_item),
    ] = two_proposals(&mut library);
    let asked = propose_project(
        &mut library,
        first,
        first_run,
        first_item,
        "Spring fair",
        0.9,
    );
    let also = propose_project(
        &mut library,
        second,
        second_run,
        second_item,
        "spring  FAIR",
        0.85,
    );

    // One question in the queue.
    let open = library.open_doubts().unwrap();
    assert_eq!(open.iter().map(|d| d.id).collect::<Vec<_>>(), vec![asked]);

    library
        .answer_doubt(
            asked,
            DoubtAnswer {
                option: "yes".into(),
                project: Some(ProjectOverrides {
                    name: Some("Spring fair 2027".into()),
                    ..ProjectOverrides::default()
                }),
                other: None,
            },
        )
        .unwrap();
    let projects = library.projects().unwrap();
    assert_eq!(projects.len(), 1);
    let fair = projects[0].id;
    assert_eq!(projects[0].name, "Spring fair 2027");

    // The first source by the user's answer; the second at its own run's confidence.
    let first_assignment = &library.assignments(first).unwrap()[0];
    assert_eq!(
        (first_assignment.project_id, first_assignment.confidence),
        (fair, None)
    );
    let second_assignment = &library.assignments(second).unwrap()[0];
    assert_eq!(
        (second_assignment.project_id, second_assignment.confidence),
        (fair, Some(0.85))
    );
    let assign = library
        .history(TargetKind::Assignment, second_assignment.id)
        .unwrap()[0]
        .clone();
    assert_eq!(assign.actor, Actor::Curator);
    assert_eq!(assign.curation_id, Some(second_run));
    assert_eq!(assign.doubt_id, Some(also));
    assert_eq!(assign.source_id, Some(second));
    // Both items moved to the project.
    for item in [first_item, second_item] {
        assert_eq!(library.item(item).unwrap().item.project_id, Some(fair));
    }
    let sibling = library.doubt(also).unwrap();
    assert_eq!(sibling.state, DoubtState::Answered);
    assert!(library.open_doubts().unwrap().is_empty());

    // Undoing the project's creation takes both assignments and moves with it.
    let created = library.history(TargetKind::Project, fair).unwrap()[0].id;
    library.undo_change(created).unwrap();
    assert!(library.assignments(first).unwrap().is_empty());
    assert!(library.assignments(second).unwrap().is_empty());
    assert_eq!(library.item(second_item).unwrap().item.project_id, None);
}

#[test]
fn refusing_a_new_project_answers_every_source_that_proposed_it() {
    let (_dir, _clock, mut library) = library();
    let [
        (first, first_run, first_item),
        (second, second_run, second_item),
    ] = two_proposals(&mut library);
    let asked = propose_project(
        &mut library,
        first,
        first_run,
        first_item,
        "Spring fair",
        0.9,
    );
    let also = propose_project(
        &mut library,
        second,
        second_run,
        second_item,
        "Spring fair",
        0.85,
    );
    // The first source in the trash: its doubt waits, and the other one is listed.
    library.trash(first).unwrap();
    assert_eq!(
        library
            .open_doubts()
            .unwrap()
            .iter()
            .map(|d| d.id)
            .collect::<Vec<_>>(),
        vec![also]
    );
    library.restore(first).unwrap();

    library
        .answer_doubt(asked, DoubtAnswer::choose("no"))
        .unwrap();
    assert!(library.projects().unwrap().is_empty());
    assert_eq!(library.doubt(also).unwrap().state, DoubtState::Answered);
    assert_eq!(
        library.doubt(also).unwrap().answer,
        Some(DoubtAnswer::choose("no"))
    );
    assert!(library.assignments(second).unwrap().is_empty());
}

#[test]
fn the_changes_of_a_run_and_of_its_answers_record_their_source() {
    let (_dir, _clock, mut library) = library();
    let w = world(&mut library);
    let created = library.history(TargetKind::Item, w.only_a).unwrap()[0].clone();
    assert_eq!((created.source_id, created.reason), (Some(w.a), None));
    let answered = library
        .answer_doubt(w.doubt, DoubtAnswer::choose("yes"))
        .unwrap();
    assert_eq!(answered[0].actor, Actor::User);
    assert_eq!(answered[0].source_id, Some(w.a));
    // A change by the user that answers nothing has no source.
    let edit = library.history(TargetKind::Item, w.edited).unwrap()[1].clone();
    assert_eq!((edit.actor, edit.source_id), (Actor::User, None));
}
