//! The history drawer of a page, as the core's read model gives it (#230; moved from the
//! desktop shell).

use serde_json::{Value, json};

use trama_core::knowledge::edits;
use trama_core::knowledge::views::history::{HistoryField, person_history, project_history};
use trama_core::knowledge::views::pages::{person_page, project_page};
use trama_core::storage::{
    Actor, EvidenceRole, Fields, Id, Library, NewChange, NewEvidence, TargetKind,
};

fn fields(value: Value) -> Fields {
    match value {
        Value::Object(map) => map,
        _ => panic!("fields are an object"),
    }
}

fn create(library: &mut Library, actor: Actor, kind: TargetKind, values: Value) -> Id {
    library
        .apply_change(NewChange::create(actor, kind, fields(values)))
        .unwrap()
        .applied()
        .unwrap()
        .target_id
}

fn open() -> (tempfile::TempDir, Library) {
    let dir = tempfile::TempDir::new().unwrap();
    let library = Library::open(dir.path()).unwrap();
    (dir, library)
}

#[test]
fn closing_an_action_by_hand_shows_in_the_history_and_can_be_undone() {
    let (_dir, mut library) = open();
    let atlas = create(
        &mut library,
        Actor::User,
        TargetKind::Project,
        json!({"name": "Atlas"}),
    );
    let action = create(
        &mut library,
        Actor::Curator,
        TargetKind::Item,
        json!({"kind": "action", "text": "Send the keys", "project_id": atlas.to_string()}),
    );

    let change = edits::close_action(&mut library, action, true)
        .unwrap()
        .unwrap()
        .id
        .to_string();
    let page = project_page(&library, atlas).unwrap();
    assert_eq!(page.items[0].state, "done");
    assert_eq!(page.items[0].closed_by, Some("user"));
    // Already closed: nothing to do.
    assert!(
        edits::close_action(&mut library, action, true)
            .unwrap()
            .is_none()
    );

    let history = project_history(&library, atlas).unwrap();
    assert_eq!(page.history as usize, history.len());
    let row = &history[0];
    assert_eq!(row.id, change);
    assert_eq!(row.actor, "user");
    assert_eq!(row.operation, "close");
    assert_eq!(row.subject, "Send the keys");
    assert_eq!(row.item_kind, Some("action"));
    assert_eq!(history[1].actor, "curator");
    assert_eq!(history[1].operation, "create");

    library
        .undo_change(Id::parse_str(&change).unwrap())
        .unwrap();
    let history = project_history(&library, atlas).unwrap();
    assert_eq!(history[0].state, "undone");
    assert_eq!(
        project_page(&library, atlas).unwrap().items[0].state,
        "open"
    );

    library
        .redo_change(Id::parse_str(&change).unwrap())
        .unwrap();
    assert_eq!(
        project_page(&library, atlas).unwrap().items[0].state,
        "done"
    );
}

/// The rules of the notes are the core's (`crates/core/tests/edits.rs`); here, how
/// the page and the history show them.
#[test]
fn notes_for_the_curator_show_on_the_page_and_in_the_history() {
    let (_dir, mut library) = open();
    let giulia = create(
        &mut library,
        Actor::Curator,
        TargetKind::Person,
        json!({"name": "Giulia"}),
    );
    let action = create(
        &mut library,
        Actor::Curator,
        TargetKind::Item,
        json!({"kind": "action", "text": "Send the keys", "owner_id": giulia.to_string()}),
    );
    edits::add_note(&mut library, TargetKind::Person, giulia, "  Works at Acme ").unwrap();
    edits::add_note(
        &mut library,
        TargetKind::Item,
        action,
        "Due after the audit",
    )
    .unwrap();

    let page = person_page(&library, giulia).unwrap();
    assert_eq!(page.notes.len(), 2);
    assert_eq!(page.notes[0].text, "Works at Acme");
    assert_eq!(page.notes[0].target_kind, "person");
    assert_eq!(page.notes[1].target_kind, "item");
    assert_eq!(page.notes[1].target_id, action.to_string());

    let note = Id::parse_str(&page.notes[0].id).unwrap();
    let edit = edits::edit_note(&mut library, note, "Works at Acme, Milan")
        .unwrap()
        .unwrap()
        .id
        .to_string();
    let history = person_history(&library, giulia).unwrap();
    let row = history.iter().find(|row| row.id == edit).unwrap();
    assert_eq!(row.target_kind, "curatorNote");
    assert_eq!(row.fields[0].key, "text");
    assert_eq!(row.fields[0].before.as_deref(), Some("Works at Acme"));
    assert_eq!(row.fields[0].after.as_deref(), Some("Works at Acme, Milan"));
    let on_item = history
        .iter()
        .find(|row| row.operation == "note" && row.about.is_some())
        .unwrap();
    assert_eq!(on_item.about.as_deref(), Some("Send the keys"));
    assert_eq!(on_item.subject, "Due after the audit");

    let removal = edits::remove_note(&mut library, note).unwrap();
    assert_eq!(person_page(&library, giulia).unwrap().notes.len(), 1);
    library.undo_change(removal.id).unwrap();
    assert_eq!(person_page(&library, giulia).unwrap().notes.len(), 2);
}

#[test]
fn a_change_by_the_curator_cites_where_it_read_it() {
    let (_dir, mut library) = open();
    let source = library
        .create_note("Weekly", "Giulia sends the keys")
        .unwrap();
    let version = library.current_version(source.id).unwrap().unwrap();
    let atlas = create(
        &mut library,
        Actor::User,
        TargetKind::Project,
        json!({"name": "Atlas"}),
    );
    library
        .apply_change(
            NewChange::create(
                Actor::Curator,
                TargetKind::Item,
                fields(json!({"kind": "action", "text": "Send the keys",
                              "project_id": atlas.to_string()})),
            )
            .with_evidence(vec![NewEvidence {
                role: EvidenceRole::Opened,
                version_id: version.id,
                segment_id: None,
                recording_note_id: None,
                char_start: Some(0),
                char_end: Some(21),
                quote: "Giulia sends the keys".into(),
            }]),
        )
        .unwrap();
    let history = project_history(&library, atlas).unwrap();
    let row = &history[0];
    assert_eq!(row.actor, "curator");
    let citation = row.citation.as_ref().unwrap();
    assert_eq!(citation.source_id, source.id.to_string());
    assert_eq!(citation.char_start, Some(0));
    assert_eq!(row.source.as_ref().unwrap().title, "Weekly");
    assert_eq!(row.reason, None);
    assert_eq!(row.reason_source, None);
}

#[test]
fn the_trash_shows_in_the_history_with_its_reason() {
    let (_dir, mut library) = open();
    let source = library.create_note("", "Giulia sends the keys").unwrap();
    let version = library.current_version(source.id).unwrap().unwrap();
    let atlas = create(
        &mut library,
        Actor::User,
        TargetKind::Project,
        json!({"name": "Atlas"}),
    );
    library
        .apply_change(
            NewChange::create(
                Actor::Curator,
                TargetKind::Item,
                fields(json!({"kind": "action", "text": "Send the keys",
                              "project_id": atlas.to_string()})),
            )
            .with_evidence(vec![NewEvidence {
                role: EvidenceRole::Opened,
                version_id: version.id,
                segment_id: None,
                recording_note_id: None,
                char_start: Some(0),
                char_end: Some(21),
                quote: "Giulia sends the keys".into(),
            }]),
        )
        .unwrap();

    library.trash(source.id).unwrap();
    let history = project_history(&library, atlas).unwrap();
    let hidden = &history[0];
    assert_eq!(hidden.actor, "curator");
    assert_eq!(hidden.operation, "remove");
    assert_eq!(hidden.subject, "Send the keys");
    assert_eq!(hidden.reason, Some("sourceTrashed"));
    // Named while in the trash, by the start of its text since it has no title.
    assert_eq!(
        hidden.reason_source.as_deref(),
        Some("Giulia sends the keys")
    );
    // A source in the trash is not linked, nor its quote shown.
    assert!(hidden.source.is_none() && hidden.citation.is_none());
    let json = serde_json::to_value(hidden).unwrap();
    assert_eq!(json["reason"], "sourceTrashed");
    assert_eq!(json["reasonSource"], "Giulia sends the keys");

    // Restored: the curator undoes the hiding, and the row reads undone.
    library.restore(source.id).unwrap();
    let history = project_history(&library, atlas).unwrap();
    assert_eq!(history[0].id, hidden.id);
    assert_eq!(history[0].state, "undone");
    assert_eq!(history[0].reason, Some("sourceTrashed"));

    library.trash(source.id).unwrap();
    library.delete_for_good(source.id).unwrap();
    let history = project_history(&library, atlas).unwrap();
    let trashed = history
        .iter()
        .find(|row| row.reason == Some("sourceTrashed"))
        .unwrap();
    // Deleted for good: the reason stays, the name is gone.
    assert_eq!(trashed.reason_source, None);
}

#[test]
fn renaming_shows_the_name_before_and_after() {
    let (_dir, mut library) = open();
    let atlas = create(
        &mut library,
        Actor::User,
        TargetKind::Project,
        json!({"name": "Atlas"}),
    );
    edits::update_project(&mut library, atlas, Some("Atlas SSO"), None, None).unwrap();
    let history = project_history(&library, atlas).unwrap();
    assert_eq!(history[0].operation, "update");
    assert_eq!(history[0].subject, "Atlas SSO");
    assert_eq!(
        history[0].fields,
        vec![HistoryField {
            key: "name",
            before: Some("Atlas".into()),
            after: Some("Atlas SSO".into()),
        }]
    );
}
