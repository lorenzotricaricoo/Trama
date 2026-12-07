//! Curator notes.

use super::*;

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
