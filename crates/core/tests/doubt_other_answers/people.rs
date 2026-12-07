//! Answering with another person, or someone new.

use super::*;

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
    let marco_r = user_creates(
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
    let gone = user_creates(&mut library, TargetKind::Person, json!({"name": "Mario"}));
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
    user_creates(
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
    let orion = user_creates(&mut library, TargetKind::Project, json!({"name": "Orion"}));
    let old = user_creates(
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
