//! Doubts: answered, skipped or obsolete.

use super::*;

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
                            evidence: vec![quote_as(
                                version,
                                EvidenceRole::Opened,
                                "Send the quote",
                            )],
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
            evidence: vec![quote_as(version, EvidenceRole::Opened, "Send the quote")],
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
