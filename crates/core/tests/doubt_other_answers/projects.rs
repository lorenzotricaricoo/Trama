//! Answering with another project, or several, and assignments.

use super::*;

#[test]
fn another_project_merges_the_project_asked_about_and_keeps_its_name() {
    let (_dir, clock, mut library) = library();
    let orsa = user_creates(&mut library, TargetKind::Project, json!({"name": "Orsa"}));
    let orsa_app = user_creates(
        &mut library,
        TargetKind::Project,
        json!({"name": "Orsa app"}),
    );
    let mobile = user_creates(&mut library, TargetKind::Project, json!({"name": "Mobile"}));
    let doubt = ask(
        &mut library,
        DoubtKind::SameProject,
        vec![merge_option(TargetKind::Project, orsa_app, orsa), no()],
        vec![],
    );
    library
        .answer_doubt(doubt.id, DoubtAnswer::other(vec![mobile], None))
        .unwrap();
    assert_eq!(
        library.project(orsa_app).unwrap().merged_into_id,
        Some(mobile)
    );
    assert_eq!(library.project(mobile).unwrap().aliases, ["Orsa app"]);
    assert_eq!(library.project(orsa).unwrap().merged_into_id, None);

    clock.advance(MINUTE);
    library.unanswer_doubt(doubt.id).unwrap();
    assert_eq!(library.project(orsa_app).unwrap().merged_into_id, None);
    assert!(library.project(mobile).unwrap().aliases.is_empty());

    // Naming the proposed project is the proposal.
    library
        .answer_doubt(doubt.id, DoubtAnswer::other(vec![orsa], None))
        .unwrap();
    assert_eq!(
        library.doubt(doubt.id).unwrap().answer.unwrap().option,
        format!("project:{orsa}")
    );
}

#[test]
fn an_assignment_can_go_to_several_other_projects_and_come_back() {
    let (_dir, clock, mut library) = library();
    let orion = user_creates(&mut library, TargetKind::Project, json!({"name": "Orion"}));
    let vega = user_creates(&mut library, TargetKind::Project, json!({"name": "Vega"}));
    let lyra = user_creates(&mut library, TargetKind::Project, json!({"name": "Lyra"}));
    let (doubt, source, item) = assignment_doubt(&mut library, orion);
    clock.advance(MINUTE);
    let changes = library
        .answer_doubt(doubt.id, DoubtAnswer::other(vec![vega, lyra], None))
        .unwrap();
    assert_eq!(changes.len(), 2);
    assert!(changes.iter().all(|c| c.operation == Operation::Assign));
    let mut both = vec![vega, lyra];
    both.sort();
    assert_eq!(projects_of(&library, source.id), both);
    // Two projects: the item stays without one.
    assert_eq!(library.item(item).unwrap().item.project_id, None);

    clock.advance(MINUTE);
    library.unanswer_doubt(doubt.id).unwrap();
    assert!(projects_of(&library, source.id).is_empty());
    assert_eq!(library.doubt(doubt.id).unwrap().state, DoubtState::Open);

    // One other project: the item follows its source there, and back on undo.
    clock.advance(MINUTE);
    library
        .answer_doubt(doubt.id, DoubtAnswer::other(vec![vega], None))
        .unwrap();
    assert_eq!(projects_of(&library, source.id), [vega]);
    assert_eq!(library.item(item).unwrap().item.project_id, Some(vega));
    clock.advance(MINUTE);
    library.unanswer_doubt(doubt.id).unwrap();
    assert_eq!(library.item(item).unwrap().item.project_id, None);
    assert!(projects_of(&library, source.id).is_empty());

    // Only the proposed project is "yes": its item moves with it.
    library
        .answer_doubt(doubt.id, DoubtAnswer::other(vec![orion], None))
        .unwrap();
    assert_eq!(
        library.doubt(doubt.id).unwrap().answer.unwrap().option,
        "yes"
    );
    assert_eq!(library.item(item).unwrap().item.project_id, Some(orion));
}

#[test]
fn a_new_project_doubt_can_name_existing_and_new_projects_instead() {
    let (_dir, clock, mut library) = library();
    let vega = user_creates(&mut library, TargetKind::Project, json!({"name": "Vega"}));
    let (source, version) = note(&mut library, "Kickoff of Orion with the client.");
    let proposed_id = Id::now_v7();
    let mut assign = proposed(
        Operation::Assign,
        TargetKind::Assignment,
        None,
        json!({"source_id": source.id.to_string(), "project_id": proposed_id.to_string()}),
    );
    assign.depends_on = Some(0);
    let yes = DoubtOption {
        key: "yes".into(),
        changes: vec![
            proposed(
                Operation::Create,
                TargetKind::Project,
                Some(proposed_id),
                json!({"name": "Orion"}),
            ),
            assign,
        ],
    };
    let doubt = ask(
        &mut library,
        DoubtKind::NewProject,
        vec![yes.clone(), no()],
        vec![quote(&version, "Orion")],
    );
    // Another source proposes the same project: its doubt is about that source only.
    let (other_source, other_version) = note(&mut library, "Orion budget review.");
    let sibling = library
        .add_doubt(NewDoubt {
            kind: DoubtKind::NewProject,
            curation_id: None,
            question: DoubtQuestion {
                proposal: "yes".into(),
                confidence: Some(0.6),
                options: vec![
                    DoubtOption {
                        key: "yes".into(),
                        changes: vec![
                            proposed(
                                Operation::Create,
                                TargetKind::Project,
                                Some(Id::now_v7()),
                                json!({"name": "Orion"}),
                            ),
                            proposed(
                                Operation::Assign,
                                TargetKind::Assignment,
                                None,
                                json!({"source_id": other_source.id.to_string(),
                                       "project_id": proposed_id.to_string()}),
                            ),
                        ],
                    },
                    no(),
                ],
            },
            evidence: vec![quote(&other_version, "Orion")],
        })
        .unwrap();

    clock.advance(MINUTE);
    let changes = library
        .answer_doubt(
            doubt.id,
            DoubtAnswer::other(vec![vega], Some("Client portal".into())),
        )
        .unwrap();
    let created = changes
        .iter()
        .find(|c| c.operation == Operation::Create)
        .unwrap()
        .target_id;
    assert_eq!(library.project(created).unwrap().name, "Client portal");
    let mut both = vec![vega, created];
    both.sort();
    assert_eq!(projects_of(&library, source.id), both);
    assert!(
        library
            .projects()
            .unwrap()
            .iter()
            .all(|p| p.name != "Orion"),
        "the proposed project is not created"
    );
    assert_eq!(library.doubt(sibling.id).unwrap().state, DoubtState::Open);
    assert!(projects_of(&library, other_source.id).is_empty());

    clock.advance(MINUTE);
    library.unanswer_doubt(doubt.id).unwrap();
    assert!(projects_of(&library, source.id).is_empty());
    assert!(library.project(created).unwrap().removed_at.is_some());
    assert_eq!(library.project(vega).unwrap().removed_at, None);
    assert_eq!(library.doubt(sibling.id).unwrap().state, DoubtState::Open);
}

#[test]
fn a_doubt_about_an_item_has_no_other_answer() {
    let (_dir, _clock, mut library) = library();
    let vega = user_creates(&mut library, TargetKind::Project, json!({"name": "Vega"}));
    let doubt = ask(
        &mut library,
        DoubtKind::Item,
        vec![
            DoubtOption {
                key: "yes".into(),
                changes: vec![proposed(
                    Operation::Create,
                    TargetKind::Item,
                    Some(Id::now_v7()),
                    json!({"kind": "action", "text": "Send the keys"}),
                )],
            },
            no(),
        ],
        vec![],
    );
    assert!(
        library
            .answer_doubt(doubt.id, DoubtAnswer::other(vec![vega], None))
            .is_err()
    );
}

#[test]
fn an_answer_with_other_records_reads_back_from_its_json() {
    let answer = DoubtAnswer {
        other: Some(OtherAnswer {
            ids: vec![Id::nil()],
            new_name: Some("Vega".into()),
            created_id: None,
        }),
        ..DoubtAnswer::choose(OTHER_OPTION)
    };
    let json = serde_json::to_value(&answer).unwrap();
    assert_eq!(
        json,
        json!({"option": "other", "other": {"ids": [Id::nil().to_string()], "new_name": "Vega"}})
    );
    // An answer stored before #148 still reads.
    let old: DoubtAnswer = serde_json::from_value(json!({"option": "yes"})).unwrap();
    assert_eq!(old, DoubtAnswer::choose("yes"));
}

#[test]
fn an_assignment_can_keep_the_proposed_project_besides_another() {
    let (_dir, clock, mut library) = library();
    let orion = user_creates(&mut library, TargetKind::Project, json!({"name": "Orion"}));
    let vega = user_creates(&mut library, TargetKind::Project, json!({"name": "Vega"}));
    let (doubt, source, item) = assignment_doubt(&mut library, orion);
    clock.advance(MINUTE);
    library
        .answer_doubt(doubt.id, DoubtAnswer::other(vec![orion, vega], None))
        .unwrap();
    let mut both = vec![orion, vega];
    both.sort();
    assert_eq!(projects_of(&library, source.id), both);
    assert_eq!(library.item(item).unwrap().item.project_id, None);
    let answer = library.doubt(doubt.id).unwrap().answer.unwrap();
    assert_eq!(answer.option, OTHER_OPTION);
    assert_eq!(answer.other.unwrap().ids, [orion, vega]);

    clock.advance(MINUTE);
    library.unanswer_doubt(doubt.id).unwrap();
    assert!(projects_of(&library, source.id).is_empty());
}
