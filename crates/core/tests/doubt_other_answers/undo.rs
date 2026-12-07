//! Taking back an answer that created records.

use super::*;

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
