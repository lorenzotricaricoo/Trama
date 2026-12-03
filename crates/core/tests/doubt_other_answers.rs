//! Answering a doubt with another person or project than the proposed ones (#148), and
//! taking that answer back.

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

fn note(library: &mut Library, body: &str) -> (Source, Version) {
    let source = library.create_note("Weekly", body).unwrap();
    let version = library.current_version(source.id).unwrap().unwrap();
    (source, version)
}

fn quote(version: &Version, text: &str) -> NewEvidence {
    let body = version.body.as_deref().unwrap_or_default();
    let start = body.find(text).expect("quote is in the note") as u32;
    NewEvidence {
        role: EvidenceRole::Mentioned,
        version_id: version.id,
        segment_id: None,
        recording_note_id: None,
        char_start: Some(start),
        char_end: Some(start + text.chars().count() as u32),
        quote: text.to_owned(),
    }
}

fn create(library: &mut Library, kind: TargetKind, value: Value) -> Id {
    library
        .apply_change(NewChange::create(Actor::User, kind, fields(value)))
        .unwrap()
        .applied()
        .unwrap()
        .target_id
}

fn proposed(
    operation: Operation,
    kind: TargetKind,
    id: Option<Id>,
    after: Value,
) -> ProposedChange {
    ProposedChange {
        operation,
        target_kind: kind,
        target_id: id,
        after: fields(after),
        evidence: vec![],
        depends_on: None,
        depends_on_id: None,
    }
}

fn merge_option(kind: TargetKind, from: Id, into: Id) -> DoubtOption {
    let prefix = if kind == TargetKind::Person {
        "person"
    } else {
        "project"
    };
    DoubtOption {
        key: format!("{prefix}:{into}"),
        changes: vec![proposed(
            Operation::Merge,
            kind,
            Some(from),
            json!({"merged_into_id": into.to_string()}),
        )],
    }
}

fn no() -> DoubtOption {
    DoubtOption {
        key: "no".into(),
        changes: vec![],
    }
}

fn ask(
    library: &mut Library,
    kind: DoubtKind,
    options: Vec<DoubtOption>,
    evidence: Vec<NewEvidence>,
) -> Doubt {
    library
        .add_doubt(NewDoubt {
            kind,
            curation_id: None,
            question: DoubtQuestion {
                proposal: options[0].key.clone(),
                confidence: Some(0.6),
                options,
            },
            evidence,
        })
        .unwrap()
}

/// A note says "Anna Rossi", whom the curator made a new person with that quote, and
/// asks whether she is Anna Bianchi. She is in fact Marco Rossi.
struct People {
    source: Source,
    anna_rossi: Id,
    anna_bianchi: Id,
    marco: Id,
    doubt: Doubt,
}

fn people(library: &mut Library) -> People {
    let (source, version) = note(library, "Anna Rossi sends the budget on Friday.");
    let anna_bianchi = create(library, TargetKind::Person, json!({"name": "Anna Bianchi"}));
    let marco = create(
        library,
        TargetKind::Person,
        json!({"name": "Marco Rossi", "aliases": ["Marco"]}),
    );
    let said = quote(&version, "Anna Rossi sends");
    let anna_rossi = library
        .apply_change(
            NewChange::create(
                Actor::Curator,
                TargetKind::Person,
                fields(json!({"name": "Anna Rossi"})),
            )
            .with_evidence(vec![said.clone()]),
        )
        .unwrap()
        .applied()
        .unwrap()
        .target_id;
    let doubt = ask(
        library,
        DoubtKind::SamePerson,
        vec![
            merge_option(TargetKind::Person, anna_rossi, anna_bianchi),
            no(),
        ],
        vec![said],
    );
    People {
        source,
        anna_rossi,
        anna_bianchi,
        marco,
        doubt,
    }
}

fn quotes_of(library: &Library, person: Id) -> Vec<String> {
    library
        .person_evidence(person)
        .unwrap()
        .into_iter()
        .map(|e| e.quote)
        .collect()
}

#[test]
fn someone_else_moves_the_quote_and_keeps_the_wrong_name_as_an_alias() {
    let (_dir, clock, mut library) = library();
    let p = people(&mut library);
    clock.advance(MINUTE);
    let changes = library
        .answer_doubt(p.doubt.id, DoubtAnswer::other(vec![p.marco], None))
        .unwrap();
    assert_eq!(
        changes
            .iter()
            .map(|c| (c.operation, c.target_id))
            .collect::<Vec<_>>(),
        [
            (Operation::Merge, p.anna_rossi),
            (Operation::Update, p.marco)
        ]
    );
    assert!(changes.iter().all(|c| c.actor == Actor::User));
    assert!(changes.iter().all(|c| c.doubt_id == Some(p.doubt.id)));
    assert_eq!(
        library.person(p.anna_rossi).unwrap().merged_into_id,
        Some(p.marco)
    );
    assert_eq!(
        library.person(p.marco).unwrap().aliases,
        ["Anna Rossi", "Marco"]
    );
    assert_eq!(quotes_of(&library, p.marco), ["Anna Rossi sends"]);
    assert_eq!(
        library.person(p.anna_bianchi).unwrap().aliases,
        Vec::<String>::new()
    );

    let answered = library.doubt(p.doubt.id).unwrap();
    assert_eq!(answered.state, DoubtState::Answered);
    let answer = answered.answer.unwrap();
    assert_eq!(answer.option, OTHER_OPTION);
    assert_eq!(
        answer.other,
        Some(OtherAnswer {
            ids: vec![p.marco],
            new_name: None,
            created_id: None,
        })
    );
    assert_eq!(library.pending_doubt_count().unwrap(), 0);

    // Taking it back restores exactly what was there.
    clock.advance(MINUTE);
    library.unanswer_doubt(p.doubt.id).unwrap();
    assert_eq!(library.person(p.anna_rossi).unwrap().merged_into_id, None);
    assert_eq!(library.person(p.marco).unwrap().aliases, ["Marco"]);
    assert!(quotes_of(&library, p.marco).is_empty());
    assert_eq!(quotes_of(&library, p.anna_rossi), ["Anna Rossi sends"]);
    let reopened = library.doubt(p.doubt.id).unwrap();
    assert_eq!((reopened.state, reopened.answer), (DoubtState::Open, None));

    // And it can be answered again.
    clock.advance(MINUTE);
    library
        .answer_doubt(p.doubt.id, DoubtAnswer::other(vec![p.marco], None))
        .unwrap();
    assert_eq!(
        library.person(p.anna_rossi).unwrap().merged_into_id,
        Some(p.marco)
    );
}

#[test]
fn someone_new_is_created_and_removed_again_with_the_answer() {
    let (_dir, clock, mut library) = library();
    let p = people(&mut library);
    clock.advance(MINUTE);
    let changes = library
        .answer_doubt(
            p.doubt.id,
            DoubtAnswer::other(vec![], Some("  Anna   Russo ".into())),
        )
        .unwrap();
    let created = changes[0].target_id;
    assert_eq!(changes[0].operation, Operation::Create);
    let anna_russo = library.person(created).unwrap();
    assert_eq!(anna_russo.name, "Anna Russo");
    assert_eq!(anna_russo.aliases, ["Anna Rossi"]);
    assert_eq!(
        library.person(p.anna_rossi).unwrap().merged_into_id,
        Some(created)
    );
    let answer = library.doubt(p.doubt.id).unwrap().answer.unwrap();
    assert_eq!(answer.other.unwrap().created_id, Some(created));

    clock.advance(MINUTE);
    library.unanswer_doubt(p.doubt.id).unwrap();
    assert!(library.person(created).unwrap().removed_at.is_some());
    assert_eq!(library.person(p.anna_rossi).unwrap().merged_into_id, None);
    assert!(library.people().unwrap().iter().all(|p| p.id != created));
}

#[test]
fn a_new_record_something_else_uses_stays_when_the_answer_is_taken_back() {
    let (_dir, clock, mut library) = library();
    let p = people(&mut library);
    let changes = library
        .answer_doubt(
            p.doubt.id,
            DoubtAnswer::other(vec![], Some("Anna Russo".into())),
        )
        .unwrap();
    let created = changes[0].target_id;
    // Meanwhile the user writes a note to the curator about her.
    library
        .apply_change(NewChange::note(
            TargetKind::Person,
            created,
            "She joined in November.",
        ))
        .unwrap();
    clock.advance(MINUTE);
    library.unanswer_doubt(p.doubt.id).unwrap();
    let kept = library.person(created).unwrap();
    assert_eq!(kept.removed_at, None);
    assert_eq!(kept.aliases, Vec::<String>::new(), "the alias goes");
    assert_eq!(library.person(p.anna_rossi).unwrap().merged_into_id, None);
}

#[test]
fn naming_the_proposed_person_is_the_proposal() {
    let (_dir, _clock, mut library) = library();
    let p = people(&mut library);
    library
        .answer_doubt(p.doubt.id, DoubtAnswer::other(vec![p.anna_bianchi], None))
        .unwrap();
    let answer = library.doubt(p.doubt.id).unwrap().answer.unwrap();
    assert_eq!(
        answer,
        DoubtAnswer::choose(format!("person:{}", p.anna_bianchi))
    );
    assert_eq!(
        library.person(p.anna_rossi).unwrap().merged_into_id,
        Some(p.anna_bianchi)
    );
    // As the existing answer: no alias.
    assert!(library.person(p.anna_bianchi).unwrap().aliases.is_empty());
}

#[test]
fn a_chosen_person_merged_meanwhile_is_the_one_they_joined_and_a_removed_one_is_refused() {
    let (_dir, _clock, mut library) = library();
    let p = people(&mut library);
    let marco_r = create(
        &mut library,
        TargetKind::Person,
        json!({"name": "Marco R."}),
    );
    library
        .apply_change(NewChange::merge(
            Actor::User,
            TargetKind::Person,
            marco_r,
            p.marco,
        ))
        .unwrap();
    let gone = create(&mut library, TargetKind::Person, json!({"name": "Mario"}));
    library
        .apply_change(NewChange::remove(Actor::User, TargetKind::Person, gone))
        .unwrap();

    let err = library
        .answer_doubt(p.doubt.id, DoubtAnswer::other(vec![gone], None))
        .unwrap_err();
    assert!(matches!(err, StorageError::Invalid(_)), "{err:?}");
    assert_eq!(library.doubt(p.doubt.id).unwrap().state, DoubtState::Open);

    library
        .answer_doubt(p.doubt.id, DoubtAnswer::other(vec![marco_r], None))
        .unwrap();
    assert_eq!(
        library.person(p.anna_rossi).unwrap().merged_into_id,
        Some(p.marco)
    );
    let answer = library.doubt(p.doubt.id).unwrap().answer.unwrap();
    assert_eq!(answer.other.unwrap().ids, [p.marco]);
}

#[test]
fn the_same_answer_twice_is_refused_and_repeated_records_count_once() {
    let (_dir, clock, mut library) = library();
    let p = people(&mut library);
    library
        .answer_doubt(p.doubt.id, DoubtAnswer::other(vec![p.marco, p.marco], None))
        .unwrap();
    let err = library
        .answer_doubt(p.doubt.id, DoubtAnswer::other(vec![p.marco], None))
        .unwrap_err();
    assert!(matches!(err, StorageError::Invalid(_)), "{err:?}");
    assert_eq!(
        library.person(p.marco).unwrap().aliases,
        ["Anna Rossi", "Marco"]
    );
    clock.advance(MINUTE);
    library.unanswer_doubt(p.doubt.id).unwrap();
    assert_eq!(library.person(p.marco).unwrap().aliases, ["Marco"]);
}

#[test]
fn a_name_someone_else_goes_by_is_not_added_as_an_alias() {
    let (_dir, _clock, mut library) = library();
    let p = people(&mut library);
    // Another Anna Rossi exists (by another spelling of the same words).
    create(
        &mut library,
        TargetKind::Person,
        json!({"name": "Gianna", "aliases": ["anna  rossi"]}),
    );
    let changes = library
        .answer_doubt(p.doubt.id, DoubtAnswer::other(vec![p.marco], None))
        .unwrap();
    assert_eq!(changes.len(), 1, "only the merge");
    assert_eq!(library.person(p.marco).unwrap().aliases, ["Marco"]);
    assert_eq!(
        library.person(p.anna_rossi).unwrap().merged_into_id,
        Some(p.marco)
    );
}

#[test]
fn answers_that_cannot_be_given_are_refused() {
    let (_dir, _clock, mut library) = library();
    let p = people(&mut library);
    for answer in [
        DoubtAnswer::other(vec![], None),
        DoubtAnswer::other(vec![], Some("   ".into())),
        DoubtAnswer::other(vec![p.marco], Some("Anna Russo".into())),
        DoubtAnswer::other(vec![p.anna_rossi], None),
        DoubtAnswer {
            other: Some(OtherAnswer::default()),
            ..DoubtAnswer::choose("no")
        },
    ] {
        let err = library
            .answer_doubt(p.doubt.id, answer.clone())
            .unwrap_err();
        assert!(
            matches!(err, StorageError::Invalid(_)),
            "{answer:?}: {err:?}"
        );
    }
    // A refused answer leaves the doubt waiting.
    assert_eq!(library.doubt(p.doubt.id).unwrap().state, DoubtState::Open);
    // The person asked about merged meanwhile: see
    // `a_doubt_whose_person_was_merged_elsewhere_leaves_the_queue`.
    let _ = p.source;
}

#[test]
fn another_project_merges_the_project_asked_about_and_keeps_its_name() {
    let (_dir, clock, mut library) = library();
    let orsa = create(&mut library, TargetKind::Project, json!({"name": "Orsa"}));
    let orsa_app = create(
        &mut library,
        TargetKind::Project,
        json!({"name": "Orsa app"}),
    );
    let mobile = create(&mut library, TargetKind::Project, json!({"name": "Mobile"}));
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

/// "Does this note belong to Orion?", with the item the note gave, still without a
/// project.
fn assignment_doubt(library: &mut Library, project: Id) -> (Doubt, Source, Id) {
    let (source, version) = note(library, "Send the slides to the client.");
    let item = library
        .apply_change(
            NewChange::create(
                Actor::Curator,
                TargetKind::Item,
                fields(json!({"kind": "action", "text": "Send the slides"})),
            )
            .with_evidence(vec![NewEvidence {
                role: EvidenceRole::Opened,
                ..quote(&version, "Send the slides")
            }]),
        )
        .unwrap()
        .applied()
        .unwrap()
        .target_id;
    let assign = proposed(
        Operation::Assign,
        TargetKind::Assignment,
        None,
        json!({"source_id": source.id.to_string(), "project_id": project.to_string()}),
    );
    let mut moves = proposed(
        Operation::Update,
        TargetKind::Item,
        Some(item),
        json!({"project_id": project.to_string()}),
    );
    moves.depends_on = Some(0);
    let doubt = ask(
        library,
        DoubtKind::Assignment,
        vec![
            DoubtOption {
                key: "yes".into(),
                changes: vec![assign, moves],
            },
            no(),
        ],
        vec![quote(&version, "Send the slides")],
    );
    (doubt, source, item)
}

fn projects_of(library: &Library, source: Id) -> Vec<Id> {
    let mut ids: Vec<Id> = library
        .assignments(source)
        .unwrap()
        .into_iter()
        .filter(|a| a.removed_at.is_none())
        .map(|a| a.project_id)
        .collect();
    ids.sort();
    ids
}

#[test]
fn an_assignment_can_go_to_several_other_projects_and_come_back() {
    let (_dir, clock, mut library) = library();
    let orion = create(&mut library, TargetKind::Project, json!({"name": "Orion"}));
    let vega = create(&mut library, TargetKind::Project, json!({"name": "Vega"}));
    let lyra = create(&mut library, TargetKind::Project, json!({"name": "Lyra"}));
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
    let vega = create(&mut library, TargetKind::Project, json!({"name": "Vega"}));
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
    let vega = create(&mut library, TargetKind::Project, json!({"name": "Vega"}));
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

/// Answers "someone new: Anna Russo" and returns her.
fn anna_russo(library: &mut Library, p: &People) -> Id {
    let changes = library
        .answer_doubt(
            p.doubt.id,
            DoubtAnswer::other(vec![], Some("Anna Russo".into())),
        )
        .unwrap();
    assert_eq!(changes[0].operation, Operation::Create);
    changes[0].target_id
}

#[test]
fn a_kept_new_person_stays_when_a_later_answer_of_the_doubt_is_taken_back() {
    let (_dir, clock, mut library) = library();
    let p = people(&mut library);
    let created = anna_russo(&mut library, &p);
    library
        .apply_change(NewChange::note(
            TargetKind::Person,
            created,
            "She joined in November.",
        ))
        .unwrap();
    clock.advance(MINUTE);
    library.unanswer_doubt(p.doubt.id).unwrap();
    assert_eq!(library.person(created).unwrap().removed_at, None);

    // Then the user answers the proposal instead, and takes that back too.
    clock.advance(MINUTE);
    let yes = format!("person:{}", p.anna_bianchi);
    library
        .answer_doubt(p.doubt.id, DoubtAnswer::choose(yes))
        .unwrap();
    clock.advance(MINUTE);
    library.unanswer_doubt(p.doubt.id).unwrap();
    assert_eq!(
        library.person(created).unwrap().removed_at,
        None,
        "the note still points at her"
    );
    assert_eq!(library.person(p.anna_rossi).unwrap().merged_into_id, None);
}

#[test]
fn undo_takes_away_only_the_names_the_answer_added() {
    let (_dir, clock, mut library) = library();
    let p = people(&mut library);
    library
        .answer_doubt(p.doubt.id, DoubtAnswer::other(vec![p.marco], None))
        .unwrap();
    // Meanwhile the user gives Marco another name.
    clock.advance(MINUTE);
    library
        .apply_change(NewChange::update(
            Actor::User,
            TargetKind::Person,
            p.marco,
            fields(json!({"aliases": ["Anna Rossi", "Marco", "Rossi"]})),
        ))
        .unwrap();
    clock.advance(MINUTE);
    library.unanswer_doubt(p.doubt.id).unwrap();
    assert_eq!(library.person(p.anna_rossi).unwrap().merged_into_id, None);
    assert_eq!(
        library.person(p.marco).unwrap().aliases,
        ["Marco", "Rossi"],
        "Anna Rossi is a person of her own again, not a name of Marco"
    );

    // Answered again, the name is added again, and the user's stays.
    clock.advance(MINUTE);
    library
        .answer_doubt(p.doubt.id, DoubtAnswer::other(vec![p.marco], None))
        .unwrap();
    assert_eq!(
        library.person(p.marco).unwrap().aliases,
        ["Anna Rossi", "Marco", "Rossi"]
    );
}

#[test]
fn a_new_person_the_user_changed_or_another_doubt_names_stays_on_undo() {
    let (_dir, clock, mut library) = library();
    let p = people(&mut library);
    let created = anna_russo(&mut library, &p);
    clock.advance(MINUTE);
    library
        .apply_change(NewChange::update(
            Actor::User,
            TargetKind::Person,
            created,
            fields(json!({"role": "Legal counsel"})),
        ))
        .unwrap();
    clock.advance(MINUTE);
    library.unanswer_doubt(p.doubt.id).unwrap();
    assert_eq!(library.person(created).unwrap().removed_at, None);
    assert_eq!(library.person(created).unwrap().role, "Legal counsel");

    // Another doubt waiting about her keeps her too.
    let (_dir, clock, mut library) = common::library();
    let p = people(&mut library);
    let created = anna_russo(&mut library, &p);
    let bianchi = p.anna_bianchi;
    ask(
        &mut library,
        DoubtKind::SamePerson,
        vec![merge_option(TargetKind::Person, created, bianchi), no()],
        vec![],
    );
    clock.advance(MINUTE);
    library.unanswer_doubt(p.doubt.id).unwrap();
    assert_eq!(library.person(created).unwrap().removed_at, None);
}

#[test]
fn an_assignment_can_keep_the_proposed_project_besides_another() {
    let (_dir, clock, mut library) = library();
    let orion = create(&mut library, TargetKind::Project, json!({"name": "Orion"}));
    let vega = create(&mut library, TargetKind::Project, json!({"name": "Vega"}));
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

#[test]
fn a_new_name_somebody_already_goes_by_is_refused() {
    let (_dir, _clock, mut library) = library();
    let p = people(&mut library);
    for name in ["marco", "  ANNA   bianchi "] {
        let refused =
            library.answer_doubt(p.doubt.id, DoubtAnswer::other(vec![], Some(name.into())));
        assert!(
            matches!(refused, Err(StorageError::Invalid(NAME_TAKEN))),
            "{name}: {refused:?}"
        );
    }
    // An archived project's name too.
    let orion = create(&mut library, TargetKind::Project, json!({"name": "Orion"}));
    let old = create(
        &mut library,
        TargetKind::Project,
        json!({"name": "Old intranet"}),
    );
    library
        .apply_change(NewChange::update(
            Actor::User,
            TargetKind::Project,
            old,
            fields(json!({"archived_at": 1})),
        ))
        .unwrap();
    assert!(library.project(old).unwrap().archived_at.is_some());
    let (doubt, _, _) = assignment_doubt(&mut library, orion);
    let refused = library.answer_doubt(
        doubt.id,
        DoubtAnswer::other(vec![], Some("old Intranet".into())),
    );
    assert!(matches!(refused, Err(StorageError::Invalid(NAME_TAKEN))));
    assert_eq!(library.doubt(doubt.id).unwrap().state, DoubtState::Open);
}

/// A page the writer wrote on its own about `subject`, as the page job does minutes after
/// a change.
fn written_page(library: &mut Library, kind: PageSubject, subject: Id) {
    let page = library.mark_page_stale(kind, subject).unwrap();
    library
        .add_page_version(
            page.id,
            &NewPageVersion {
                body: "Started in November.".into(),
                language: "en".into(),
                model: "mock-model".into(),
                prompt_version: "1".into(),
                sections: Default::default(),
                citations: vec![],
            },
        )
        .unwrap();
}

#[test]
fn a_page_written_meanwhile_does_not_keep_a_created_record() {
    // "Yes" to a new project, its page written, then undo: the project goes, as in 0.2.3.
    let (_dir, clock, mut library) = library();
    let (source, version) = note(&mut library, "Kickoff of Orion with the client.");
    let orion = Id::now_v7();
    let mut assign = proposed(
        Operation::Assign,
        TargetKind::Assignment,
        None,
        json!({"source_id": source.id.to_string(), "project_id": orion.to_string()}),
    );
    assign.depends_on = Some(0);
    let yes = DoubtOption {
        key: "yes".into(),
        changes: vec![
            proposed(
                Operation::Create,
                TargetKind::Project,
                Some(orion),
                json!({"name": "Orion"}),
            ),
            assign,
        ],
    };
    let doubt = ask(
        &mut library,
        DoubtKind::NewProject,
        vec![yes, no()],
        vec![quote(&version, "Orion")],
    );
    library
        .answer_doubt(doubt.id, DoubtAnswer::choose("yes"))
        .unwrap();
    written_page(&mut library, PageSubject::Project, orion);
    clock.advance(MINUTE);
    library.unanswer_doubt(doubt.id).unwrap();
    assert!(library.project(orion).unwrap().removed_at.is_some());

    // "Someone else", a new person, her page written, then undo: she goes too.
    let p = people(&mut library);
    let created = anna_russo(&mut library, &p);
    written_page(&mut library, PageSubject::Person, created);
    clock.advance(MINUTE);
    library.unanswer_doubt(p.doubt.id).unwrap();
    assert!(library.person(created).unwrap().removed_at.is_some());
}

#[test]
fn a_doubt_whose_person_was_merged_elsewhere_leaves_the_queue() {
    let (_dir, _clock, mut library) = library();
    let p = people(&mut library);
    // Meanwhile Anna Rossi was merged into Anna Bianchi by hand.
    library
        .apply_change(NewChange::merge(
            Actor::User,
            TargetKind::Person,
            p.anna_rossi,
            p.anna_bianchi,
        ))
        .unwrap();
    let refused = library.answer_doubt(p.doubt.id, DoubtAnswer::other(vec![p.marco], None));
    assert!(
        matches!(refused, Err(StorageError::Invalid(DOUBT_NO_LONGER_APPLIES))),
        "{refused:?}"
    );
    assert_eq!(
        library.doubt(p.doubt.id).unwrap().state,
        DoubtState::Obsolete
    );
    assert_eq!(library.pending_doubt_count().unwrap(), 0);
    // Nothing of the answer was applied.
    assert_eq!(library.person(p.marco).unwrap().aliases, ["Marco"]);
}
