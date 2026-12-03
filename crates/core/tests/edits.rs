//! The user's edits of the knowledge (`trama_core::knowledge::edits`): the rules the
//! desktop shell used to hold (#229), with the tests that came with them.

use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use trama_core::knowledge::edits::{self, EditError, MAX_ALIASES, MAX_NAME_CHARS};
use trama_core::knowledge::{live_person, live_project};
use trama_core::storage::{
    Actor, EvidenceRole, Fields, Id, ItemFilter, ItemState, KnowledgeKind, Library, NewChange,
    NewEvidence, NewSegment, Operation, ProjectColor, Role, TargetKind, Version,
};

fn open() -> (tempfile::TempDir, Library) {
    let dir = tempfile::TempDir::new().unwrap();
    let library = Library::open(dir.path()).unwrap();
    (dir, library)
}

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

/// A meeting transcribed into the given lines, a minute apart, with its version.
fn meeting(library: &mut Library, lines: &[&str]) -> (Id, Version) {
    let source = library.create_meeting("en", 1_000).unwrap();
    let segments: Vec<NewSegment> = lines
        .iter()
        .enumerate()
        .map(|(i, text)| NewSegment {
            role: Role::Others,
            start_ms: 60_000 * (i as i64 + 1),
            end_ms: 60_000 * (i as i64 + 1) + 900,
            text: (*text).to_owned(),
        })
        .collect();
    let version = library
        .complete_transcription(source.id, "test", &segments)
        .unwrap();
    (source.id, version)
}

fn said(library: &Library, version: &Version, line: usize, role: EvidenceRole) -> NewEvidence {
    let segment = &library.segments(version.id).unwrap()[line];
    NewEvidence {
        role,
        version_id: version.id,
        segment_id: Some(segment.id),
        recording_note_id: None,
        char_start: None,
        char_end: None,
        quote: segment.text.clone(),
    }
}

/// A person created by the curator with a quote that mentions them.
fn mentioned(library: &mut Library, name: &str, quote: NewEvidence) -> Id {
    library
        .apply_change(
            NewChange::create(
                Actor::Curator,
                TargetKind::Person,
                fields(json!({ "name": name })),
            )
            .with_evidence(vec![quote]),
        )
        .unwrap()
        .applied()
        .unwrap()
        .target_id
}

/// How many items a project has, the items of those merged into it included.
fn project_items(library: &Library, project: Id) -> usize {
    library
        .items(&ItemFilter {
            project_id: Some(project),
            ..ItemFilter::default()
        })
        .unwrap()
        .len()
}

/// The people listed: the user only once they have a name.
fn listed_people(library: &Library) -> usize {
    library
        .people()
        .unwrap()
        .iter()
        .filter(|person| !(person.is_me && person.name.trim().is_empty()))
        .count()
}

fn code<T: std::fmt::Debug>(result: Result<T, EditError>) -> String {
    result.unwrap_err().to_string()
}

/// Makes a later write fail: `trigger` is created from a second connection, as a full
/// disk or a damaged database would refuse it.
fn refuse(library: &Library, trigger: &str) {
    rusqlite::Connection::open(library.root().join(trama_core::storage::DATABASE_FILE))
        .unwrap()
        .execute_batch(trigger)
        .unwrap();
}

/// The knowledge events the library publishes from now on.
fn observe(library: &mut Library) -> Arc<Mutex<Vec<Vec<KnowledgeKind>>>> {
    let events = Arc::new(Mutex::new(Vec::new()));
    let observed = Arc::clone(&events);
    library
        .observe_knowledge(move |_, kinds| observed.lock().unwrap().push(kinds))
        .unwrap();
    events
}

/// How many changes the library holds.
fn changes(library: &Library) -> i64 {
    rusqlite::Connection::open(library.root().join(trama_core::storage::DATABASE_FILE))
        .unwrap()
        .query_row("SELECT COUNT(*) FROM change", [], |row| row.get(0))
        .unwrap()
}

#[test]
fn renaming_and_restyling_a_project_can_be_undone() {
    let (_dir, mut library) = open();
    let atlas = create(
        &mut library,
        Actor::User,
        TargetKind::Project,
        json!({"name": "Atlas"}),
    );

    let change = edits::update_project(&mut library, atlas, Some("  Atlas \n portal "), None, None)
        .unwrap()
        .expect("a change");
    assert_eq!(library.project(atlas).unwrap().name, "Atlas portal");
    library.undo_change(change.id).unwrap();
    assert_eq!(library.project(atlas).unwrap().name, "Atlas");

    edits::update_project(
        &mut library,
        atlas,
        None,
        Some("rocket-launch"),
        Some("pc4"),
    )
    .unwrap();
    let project = library.project(atlas).unwrap();
    assert_eq!(project.icon.as_deref(), Some("rocket-launch"));
    assert_eq!(project.color, Some(ProjectColor::Pc4));
    // The same values again change nothing.
    assert!(
        edits::update_project(&mut library, atlas, None, Some("rocket-launch"), None)
            .unwrap()
            .is_none()
    );

    for (name, icon, color, expected) in [
        (Some("   "), None, None, "empty_name"),
        (None, Some("Rocket"), None, "invalid_icon"),
        (None, Some("../x"), None, "invalid_icon"),
        (None, None, Some("red"), "invalid_color"),
    ] {
        assert_eq!(
            code(edits::update_project(
                &mut library,
                atlas,
                name,
                icon,
                color
            )),
            expected
        );
    }
}

#[test]
fn merging_projects_moves_items_and_aliases_and_can_be_undone() {
    let (_dir, mut library) = open();
    let atlas = create(
        &mut library,
        Actor::User,
        TargetKind::Project,
        json!({"name": "Atlas", "aliases": ["Portal"]}),
    );
    let sso = create(
        &mut library,
        Actor::User,
        TargetKind::Project,
        json!({"name": "SSO login", "aliases": ["Login"]}),
    );
    create(
        &mut library,
        Actor::User,
        TargetKind::Item,
        json!({"kind": "requirement", "text": "Company SSO only", "project_id": sso.to_string()}),
    );

    assert_eq!(
        code(edits::merge_project(&mut library, atlas, atlas)),
        "same_project"
    );
    let merge = edits::merge_project(&mut library, sso, atlas).unwrap();
    assert_eq!(merge.operation, Operation::Merge);
    assert_eq!(project_items(&library, atlas), 1);
    assert_eq!(
        library.project(atlas).unwrap().aliases,
        ["Login", "Portal", "SSO login"]
    );
    // The merged project reads as the other one, and leaves the list.
    assert_eq!(live_project(&library, sso).unwrap().unwrap().id, atlas);
    assert_eq!(library.projects().unwrap().len(), 1);
    assert!(edits::update_project(&mut library, sso, Some("Again"), None, None).is_err());

    library.undo_change(merge.id).unwrap();
    assert_eq!(library.projects().unwrap().len(), 2);
    assert_eq!(project_items(&library, atlas), 0);
    assert_eq!(library.project(atlas).unwrap().aliases, ["Portal"]);
    assert_eq!(project_items(&library, sso), 1);
}

/// B14: the merge and the aliases it gives are written together, or not at all.
#[test]
fn a_merge_and_its_aliases_are_one_transaction() {
    let (_dir, mut library) = open();
    let atlas = create(
        &mut library,
        Actor::User,
        TargetKind::Project,
        json!({"name": "Atlas"}),
    );
    let sso = create(
        &mut library,
        Actor::User,
        TargetKind::Project,
        json!({"name": "SSO"}),
    );
    let merge = edits::merge_project(&mut library, sso, atlas).unwrap();
    // Both changes, the alias one depending on the merge.
    let history = library.history(TargetKind::Project, atlas).unwrap();
    let aliases = history
        .iter()
        .find(|change| change.operation == Operation::Update)
        .unwrap();
    assert_eq!(aliases.depends_on_id, Some(merge.id));

    assert_eq!(library.project(atlas).unwrap().aliases, ["SSO"]);
    // Undoing the merge undoes the aliases with it.
    library.undo_change(merge.id).unwrap();
    assert!(library.project(atlas).unwrap().aliases.is_empty());
}

/// B14: when the aliases a project merge gives cannot be written, the merge is undone
/// too, and no knowledge event is published.
#[test]
fn a_project_merge_whose_aliases_fail_is_rolled_back() {
    let (_dir, mut library) = open();
    let atlas = create(
        &mut library,
        Actor::User,
        TargetKind::Project,
        json!({"name": "Atlas"}),
    );
    let sso = create(
        &mut library,
        Actor::User,
        TargetKind::Project,
        json!({"name": "SSO"}),
    );
    let before = changes(&library);
    refuse(
        &library,
        "CREATE TRIGGER test_refuse BEFORE INSERT ON project_alias
         BEGIN SELECT RAISE(ABORT, 'refused by the test'); END;",
    );
    let events = observe(&mut library);

    assert!(matches!(
        edits::merge_project(&mut library, sso, atlas),
        Err(EditError::Storage(_))
    ));
    assert_eq!(library.project(sso).unwrap().merged_into_id, None);
    assert!(library.project(atlas).unwrap().aliases.is_empty());
    assert_eq!(library.projects().unwrap().len(), 2);
    assert_eq!(changes(&library), before);
    assert!(events.lock().unwrap().is_empty());
}

/// B14: the same for a person merge.
#[test]
fn a_person_merge_whose_aliases_fail_is_rolled_back() {
    let (_dir, mut library) = open();
    let giulia = create(
        &mut library,
        Actor::User,
        TargetKind::Person,
        json!({"name": "Giulia Rossi"}),
    );
    let short = create(
        &mut library,
        Actor::User,
        TargetKind::Person,
        json!({"name": "G. Rossi"}),
    );
    let before = changes(&library);
    refuse(
        &library,
        "CREATE TRIGGER test_refuse BEFORE INSERT ON person_alias
         BEGIN SELECT RAISE(ABORT, 'refused by the test'); END;",
    );
    let events = observe(&mut library);

    assert!(matches!(
        edits::merge_person(&mut library, short, giulia),
        Err(EditError::Storage(_))
    ));
    assert_eq!(library.person(short).unwrap().merged_into_id, None);
    assert!(library.person(giulia).unwrap().aliases.is_empty());
    assert_eq!(changes(&library), before);
    assert!(events.lock().unwrap().is_empty());
}

/// B14: when the second assignment cannot be taken away, the first one comes back.
#[test]
fn an_unlink_whose_second_change_fails_is_rolled_back() {
    let (_dir, mut library) = open();
    let atlas = create(
        &mut library,
        Actor::User,
        TargetKind::Project,
        json!({"name": "Atlas"}),
    );
    let sso = create(
        &mut library,
        Actor::User,
        TargetKind::Project,
        json!({"name": "SSO"}),
    );
    let (kickoff, _) = meeting(&mut library, &["Hello"]);
    edits::assign(&mut library, kickoff, atlas).unwrap();
    edits::assign(&mut library, kickoff, sso).unwrap();
    edits::merge_project(&mut library, sso, atlas).unwrap();
    let before = changes(&library);
    refuse(
        &library,
        "CREATE TRIGGER test_refuse BEFORE INSERT ON change
         WHEN NEW.operation = 'unassign' AND NEW.depends_on_id IS NOT NULL
         BEGIN SELECT RAISE(ABORT, 'refused by the test'); END;",
    );
    let events = observe(&mut library);

    assert!(matches!(
        edits::unassign(&mut library, kickoff, atlas),
        Err(EditError::Storage(_))
    ));
    assert_eq!(library.assignments(kickoff).unwrap().len(), 2);
    assert_eq!(changes(&library), before);
    assert!(events.lock().unwrap().is_empty());
}

#[test]
fn renaming_a_person_and_adding_a_name_can_be_undone() {
    let (_dir, mut library) = open();
    let sara = create(
        &mut library,
        Actor::User,
        TargetKind::Person,
        json!({"name": "Sara"}),
    );

    let rename = edits::update_person(&mut library, sara, Some(" Sara  Conti "), Some("Acme"))
        .unwrap()
        .expect("a change");
    let person = library.person(sara).unwrap();
    assert_eq!(
        (person.name.as_str(), person.role.as_str()),
        ("Sara Conti", "Acme")
    );
    library.undo_change(rename.id).unwrap();
    assert_eq!(library.person(sara).unwrap().name, "Sara");
    assert_eq!(
        code(edits::update_person(&mut library, sara, Some("  "), None)),
        "empty_name"
    );
    // The user may clear their own name.
    let me = library.me().unwrap().id;
    edits::update_person(&mut library, me, Some("Io"), None).unwrap();
    edits::update_person(&mut library, me, Some(""), None).unwrap();

    let alias = edits::add_person_alias(&mut library, sara, "S. Conti")
        .unwrap()
        .expect("a change");
    assert_eq!(library.person(sara).unwrap().aliases, ["S. Conti"]);
    // A name she already has changes nothing.
    assert!(
        edits::add_person_alias(&mut library, sara, "s. conti")
            .unwrap()
            .is_none()
    );
    assert!(
        edits::add_person_alias(&mut library, sara, "SARA")
            .unwrap()
            .is_none()
    );
    assert_eq!(
        code(edits::add_person_alias(&mut library, sara, " ")),
        "empty_name"
    );
    library.undo_change(alias.id).unwrap();
    assert!(library.person(sara).unwrap().aliases.is_empty());
}

#[test]
fn merging_people_joins_their_mentions_and_can_be_undone() {
    let (_dir, mut library) = open();
    let (call, version) = meeting(&mut library, &["Giulia agrees", "G. Rossi objects"]);
    let quote = said(&library, &version, 0, EvidenceRole::Mentioned);
    let giulia = mentioned(&mut library, "Giulia Rossi", quote);
    let quote = said(&library, &version, 1, EvidenceRole::Mentioned);
    let short = mentioned(&mut library, "G. Rossi", quote);
    let me = library.me().unwrap().id;

    assert_eq!(
        code(edits::merge_person(&mut library, giulia, giulia)),
        "same_person"
    );
    assert_eq!(
        code(edits::merge_person(&mut library, me, giulia)),
        "cannot_merge_me"
    );
    let merge = edits::merge_person(&mut library, short, giulia).unwrap();
    let mentions = library.person_evidence(giulia).unwrap();
    assert_eq!(mentions.len(), 2);
    assert_eq!(library.person(giulia).unwrap().aliases, ["G. Rossi"]);
    assert_eq!(
        library.version(mentions[0].version_id).unwrap().source_id,
        call
    );
    // The merged person reads as the other one, and leaves the list.
    assert_eq!(live_person(&library, short).unwrap().unwrap().id, giulia);
    assert_eq!(listed_people(&library), 1);
    assert!(edits::add_person_alias(&mut library, short, "Again").is_err());

    library.undo_change(merge.id).unwrap();
    assert_eq!(listed_people(&library), 2);
    assert_eq!(library.person_evidence(giulia).unwrap().len(), 1);
    assert!(library.person(giulia).unwrap().aliases.is_empty());
}

#[test]
fn names_are_kept_on_one_short_line() {
    assert_eq!(
        edits::clean_name("  Migrazione\n hosting "),
        "Migrazione hosting"
    );
    assert_eq!(
        edits::clean_name(&"à".repeat(200)).chars().count(),
        MAX_NAME_CHARS
    );
    assert!(edits::valid_icon("globe-hemisphere-west"));
    assert!(!edits::valid_icon("globe--west"));
    assert!(!edits::valid_icon(""));
}

#[test]
fn closing_an_action_by_hand_can_be_undone() {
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
        .unwrap();
    let item = library.item(action).unwrap().item;
    assert_eq!(item.state, ItemState::Done);
    assert_eq!(item.closed_by, Some(Actor::User));
    // Already closed: nothing to do.
    assert!(
        edits::close_action(&mut library, action, true)
            .unwrap()
            .is_none()
    );

    let history = library.project_history(atlas).unwrap();
    assert_eq!(history[0].id, change.id);
    assert_eq!(history[0].actor, Actor::User);
    assert_eq!(history[0].operation, Operation::Close);
    assert_eq!(history[1].actor, Actor::Curator);
    assert_eq!(history[1].operation, Operation::Create);

    library.undo_change(change.id).unwrap();
    assert_eq!(library.item(action).unwrap().item.state, ItemState::Open);
    library.redo_change(change.id).unwrap();
    assert_eq!(library.item(action).unwrap().item.state, ItemState::Done);
}

#[test]
fn reopening_an_action_clears_who_closed_it() {
    let (_dir, mut library) = open();
    let action = create(
        &mut library,
        Actor::Curator,
        TargetKind::Item,
        json!({"kind": "action", "text": "Send the keys"}),
    );
    library
        .apply_change(NewChange::close(Actor::Curator, action, ItemState::Done))
        .unwrap();
    let change = edits::close_action(&mut library, action, false).unwrap();
    assert!(change.is_some());
    let item = library.item(action).unwrap().item;
    assert_eq!(item.state, ItemState::Open);
    assert_eq!(item.closed_by, None);
}

#[test]
fn only_actions_can_be_closed() {
    let (_dir, mut library) = open();
    let decision = create(
        &mut library,
        Actor::Curator,
        TargetKind::Item,
        json!({"kind": "decision", "text": "OAuth"}),
    );
    assert!(matches!(
        edits::close_action(&mut library, decision, true),
        Err(EditError::ActionNotFound)
    ));
    assert_eq!(
        code(edits::close_action(&mut library, decision, true)),
        "action_not_found"
    );
}

#[test]
fn notes_for_the_curator_are_written_edited_and_removed_as_changes() {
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
    assert_eq!(
        code(edits::add_note(
            &mut library,
            TargetKind::Person,
            giulia,
            "   "
        )),
        "empty_note"
    );
    let note = edits::add_note(&mut library, TargetKind::Person, giulia, "  Works at Acme ")
        .unwrap()
        .target_id;
    edits::add_note(
        &mut library,
        TargetKind::Item,
        action,
        "Due after the audit",
    )
    .unwrap();

    let notes = library.curator_notes(TargetKind::Person, giulia).unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].id, note);
    assert_eq!(notes[0].text, "Works at Acme");
    assert_eq!(notes[0].target_kind, TargetKind::Person);
    let on_item = library.curator_notes(TargetKind::Item, action).unwrap();
    assert_eq!(on_item.len(), 1);
    assert_eq!(on_item[0].target_id, action);

    assert!(
        edits::edit_note(&mut library, note, "Works at Acme")
            .unwrap()
            .is_none()
    );
    let edit = edits::edit_note(&mut library, note, "Works at Acme, Milan")
        .unwrap()
        .unwrap();
    assert_eq!(edit.target_kind, TargetKind::CuratorNote);
    assert_eq!(edit.before.unwrap()["text"], "Works at Acme");
    assert_eq!(edit.after["text"], "Works at Acme, Milan");

    let removal = edits::remove_note(&mut library, note).unwrap();
    assert!(
        library
            .curator_notes(TargetKind::Person, giulia)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        code(edits::remove_note(&mut library, note)),
        "note_not_found"
    );
    library.undo_change(removal.id).unwrap();
    assert_eq!(
        library
            .curator_notes(TargetKind::Person, giulia)
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn the_user_links_and_unlinks_a_project_and_can_undo_it() {
    let (_dir, mut library) = open();
    let atlas = create(
        &mut library,
        Actor::User,
        TargetKind::Project,
        json!({"name": "Atlas"}),
    );
    let (kickoff, _) = meeting(&mut library, &["Hello"]);
    let linked = |library: &Library| library.assignments(kickoff).unwrap().len();

    let change = edits::assign(&mut library, kickoff, atlas)
        .unwrap()
        .unwrap();
    assert!(
        edits::assign(&mut library, kickoff, atlas)
            .unwrap()
            .is_none()
    );
    let assignments = library.assignments(kickoff).unwrap();
    assert_eq!(assignments[0].confidence, None, "linked by the user");
    assert_eq!(library.project_sources(atlas).unwrap(), vec![kickoff]);

    library.undo_change(change.id).unwrap();
    assert_eq!(linked(&library), 0);
    library.redo_change(change.id).unwrap();

    let removal = edits::unassign(&mut library, kickoff, atlas)
        .unwrap()
        .unwrap();
    assert_eq!(linked(&library), 0);
    assert!(
        edits::unassign(&mut library, kickoff, atlas)
            .unwrap()
            .is_none()
    );
    library.undo_change(removal.id).unwrap();
    assert_eq!(linked(&library), 1);
}

/// Taking a source out of a project takes it out of the projects merged into it too, in
/// one change to undo.
#[test]
fn unlinking_takes_the_source_out_of_merged_projects_in_one_undo() {
    let (_dir, mut library) = open();
    let atlas = create(
        &mut library,
        Actor::User,
        TargetKind::Project,
        json!({"name": "Atlas"}),
    );
    let sso = create(
        &mut library,
        Actor::User,
        TargetKind::Project,
        json!({"name": "SSO"}),
    );
    let (kickoff, _) = meeting(&mut library, &["Hello"]);
    edits::assign(&mut library, kickoff, atlas).unwrap();
    edits::assign(&mut library, kickoff, sso).unwrap();
    edits::merge_project(&mut library, sso, atlas).unwrap();

    let removal = edits::unassign(&mut library, kickoff, atlas)
        .unwrap()
        .unwrap();
    assert!(library.assignments(kickoff).unwrap().is_empty());
    library.undo_change(removal.id).unwrap();
    assert_eq!(library.assignments(kickoff).unwrap().len(), 2);
}

#[test]
fn a_project_merged_away_cannot_be_linked() {
    let (_dir, mut library) = open();
    let atlas = create(
        &mut library,
        Actor::User,
        TargetKind::Project,
        json!({"name": "Atlas"}),
    );
    let sso = create(
        &mut library,
        Actor::User,
        TargetKind::Project,
        json!({"name": "SSO"}),
    );
    edits::merge_project(&mut library, sso, atlas).unwrap();
    let (kickoff, _) = meeting(&mut library, &["Hello"]);
    assert_eq!(
        code(edits::assign(&mut library, kickoff, sso)),
        "project_not_found"
    );
    assert_eq!(
        code(edits::assign(&mut library, kickoff, Id::now_v7())),
        "project_not_found"
    );
}

#[test]
fn a_source_in_the_trash_cannot_be_linked_or_unlinked() {
    let (_dir, mut library) = open();
    let atlas = create(
        &mut library,
        Actor::User,
        TargetKind::Project,
        json!({"name": "Atlas"}),
    );
    let (kickoff, _) = meeting(&mut library, &["Hello"]);
    edits::assign(&mut library, kickoff, atlas).unwrap();
    library.trash(kickoff).unwrap();
    assert_eq!(
        code(edits::assign(&mut library, kickoff, atlas)),
        "source_not_found"
    );
    assert_eq!(
        code(edits::unassign(&mut library, kickoff, atlas)),
        "source_not_found"
    );
    assert_eq!(
        code(edits::assign(&mut library, Id::now_v7(), atlas)),
        "source_not_found"
    );
}

#[test]
fn the_profile_is_the_user_and_edits_are_the_users_changes() {
    let (_dir, mut library) = open();
    let me = library.me().unwrap();
    assert!(me.is_me);
    assert_eq!(me.name, "");

    let change = edits::update_profile(
        &mut library,
        "  Giulia   Conti ",
        "Product manager",
        &[
            "Giuli".into(),
            " giuli ".into(),
            "giulia conti".into(),
            " ".into(),
        ],
    )
    .unwrap()
    .expect("a change");
    let me = library.me().unwrap();
    assert_eq!(me.name, "Giulia Conti");
    assert_eq!(me.role, "Product manager");
    assert_eq!(me.aliases, vec!["Giuli".to_owned()]);
    let history = library.history(TargetKind::Person, me.id).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].id, change.id);
    assert_eq!(history[0].actor, Actor::User);

    // The same values again: nothing to record.
    assert!(
        edits::update_profile(
            &mut library,
            "Giulia Conti",
            "Product manager",
            &["Giuli".into()]
        )
        .unwrap()
        .is_none()
    );
    // Undone like any change.
    library.undo_change(history[0].id).unwrap();
    assert_eq!(library.me().unwrap().name, "");
}

#[test]
fn other_names_can_be_removed_and_the_name_emptied() {
    let (_dir, mut library) = open();
    edits::update_profile(&mut library, "Giulia", "", &["Giuli".into(), "G.".into()]).unwrap();
    edits::update_profile(&mut library, "", "", &[]).unwrap();
    let me = library.me().unwrap();
    assert_eq!(me.name, "");
    assert!(me.aliases.is_empty());
}

#[test]
fn other_names_are_capped() {
    let (_dir, mut library) = open();
    let many: Vec<String> = (0..20).map(|i| format!("Nome {i}")).collect();
    edits::update_profile(&mut library, "Giulia", "", &many).unwrap();
    assert_eq!(library.me().unwrap().aliases.len(), MAX_ALIASES);
}
