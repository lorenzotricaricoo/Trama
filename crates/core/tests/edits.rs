//! The user's edits of the knowledge (`trama_core::knowledge::edits`): the rules the
//! desktop shell used to hold (#229), with the tests that came with them.

mod common;

use std::sync::{Arc, Mutex};

use common::knowledge::{create, fields, meeting, mentioned, said};
use common::open;
use serde_json::json;
use trama_core::knowledge::edits::{self, EditError, ItemPatch, MAX_ALIASES, MAX_NAME_CHARS};
use trama_core::knowledge::{live_person, live_project};
use trama_core::storage::{
    Actor, EvidenceRole, Id, ItemFilter, ItemState, KnowledgeKind, Library, NewChange, Operation,
    PageSubject, ProjectColor, TargetKind,
};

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
fn renaming_a_person_keeps_the_role_the_curator_wrote() {
    let (_dir, mut library) = open();
    let sara = create(
        &mut library,
        Actor::Curator,
        TargetKind::Person,
        json!({"name": "Sara", "role": "Acme"}),
    );

    // The interface renames with no role (`None`): that leaves the role as it is.
    edits::update_person(&mut library, sara, Some("Sara Conti"), None)
        .unwrap()
        .expect("a change");
    let person = library.person(sara).unwrap();
    assert_eq!(
        (person.name.as_str(), person.role.as_str()),
        ("Sara Conti", "Acme")
    );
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

/// An action of Atlas that the curator gave Giulia for 15 May, and the people and
/// projects it can be given to instead (#386).
struct Correctable {
    atlas: Id,
    orbit: Id,
    giulia: Id,
    marco: Id,
    action: Id,
}

fn correctable(library: &mut Library) -> Correctable {
    let project = |library: &mut Library, name: &str| {
        create(
            library,
            Actor::User,
            TargetKind::Project,
            json!({ "name": name }),
        )
    };
    let person = |library: &mut Library, name: &str| {
        create(
            library,
            Actor::Curator,
            TargetKind::Person,
            json!({ "name": name }),
        )
    };
    let (atlas, orbit) = (project(library, "Atlas"), project(library, "Orbit"));
    let (giulia, marco) = (person(library, "Giulia"), person(library, "Marco"));
    let action = create(
        library,
        Actor::Curator,
        TargetKind::Item,
        json!({"kind": "action", "text": "Send the keys", "project_id": atlas.to_string(),
               "owner_id": giulia.to_string(), "due_on": "2026-05-15"}),
    );
    Correctable {
        atlas,
        orbit,
        giulia,
        marco,
        action,
    }
}

/// The text, owner, due date and project of an item.
fn fields_of(library: &Library, id: Id) -> (String, Option<Id>, Option<String>, Option<Id>) {
    let item = library.item(id).unwrap().item;
    (item.text, item.owner_id, item.due_on, item.project_id)
}

#[test]
fn correcting_an_item_is_one_change_by_the_user_that_can_be_undone_and_redone() {
    let (_dir, mut library) = open();
    let c = correctable(&mut library);
    let patch = ItemPatch {
        text: Some("  Send the  keys\nto the office ".into()),
        owner_id: Some(Some(c.marco)),
        due_on: Some(Some("2026-05-22".into())),
        project_id: Some(Some(c.orbit)),
        ..ItemPatch::default()
    };
    let change = edits::update_item(&mut library, c.action, &patch).unwrap();
    assert_eq!(change.actor, Actor::User);
    assert_eq!(change.operation, Operation::Update);
    assert_eq!(
        change.before,
        Some(fields(
            json!({"text": "Send the keys", "owner_id": c.giulia.to_string(),
                           "due_on": "2026-05-15", "project_id": c.atlas.to_string()})
        ))
    );
    let corrected = (
        "Send the keys to the office".to_owned(),
        Some(c.marco),
        Some("2026-05-22".to_owned()),
        Some(c.orbit),
    );
    assert_eq!(fields_of(&library, c.action), corrected);
    // One change, after the creation.
    assert_eq!(
        library.history(TargetKind::Item, c.action).unwrap().len(),
        2
    );

    library.undo_change(change.id).unwrap();
    assert_eq!(
        fields_of(&library, c.action),
        (
            "Send the keys".to_owned(),
            Some(c.giulia),
            Some("2026-05-15".to_owned()),
            Some(c.atlas)
        )
    );
    library.redo_change(change.id).unwrap();
    assert_eq!(fields_of(&library, c.action), corrected);
}

#[test]
fn each_field_is_corrected_on_its_own_and_cleared_where_it_may_be_empty() {
    let (_dir, mut library) = open();
    let c = correctable(&mut library);
    for (patch, key) in [
        (
            ItemPatch {
                owner_id: Some(None),
                ..ItemPatch::default()
            },
            "owner_id",
        ),
        (
            ItemPatch {
                due_on: Some(None),
                ..ItemPatch::default()
            },
            "due_on",
        ),
        (
            ItemPatch {
                project_id: Some(None),
                ..ItemPatch::default()
            },
            "project_id",
        ),
        (
            ItemPatch {
                text: Some("Send both keys".into()),
                ..ItemPatch::default()
            },
            "text",
        ),
    ] {
        let change = edits::update_item(&mut library, c.action, &patch).unwrap();
        // Only that field is written.
        assert_eq!(change.after.keys().collect::<Vec<_>>(), [key], "{patch:?}");
    }
    assert_eq!(
        fields_of(&library, c.action),
        ("Send both keys".to_owned(), None, None, None)
    );

    // A decision has its date, a text and a project.
    let decision = create(
        &mut library,
        Actor::Curator,
        TargetKind::Item,
        json!({"kind": "decision", "text": "OAuth", "decided_on": "2026-05-01"}),
    );
    let patch = ItemPatch {
        text: Some("OAuth for every client".into()),
        decided_on: Some(Some("2026-04-30".into())),
        project_id: Some(Some(c.atlas)),
        ..ItemPatch::default()
    };
    edits::update_item(&mut library, decision, &patch).unwrap();
    let item = library.item(decision).unwrap().item;
    assert_eq!(item.text, "OAuth for every client");
    assert_eq!(item.decided_on.as_deref(), Some("2026-04-30"));
    assert_eq!(item.project_id, Some(c.atlas));
}

#[test]
fn a_correction_that_makes_no_sense_is_refused_and_writes_nothing() {
    let (_dir, mut library) = open();
    let c = correctable(&mut library);
    let question = create(
        &mut library,
        Actor::Curator,
        TargetKind::Item,
        json!({"kind": "open_question", "text": "Which hotel?"}),
    );
    let archived = create(
        &mut library,
        Actor::User,
        TargetKind::Project,
        json!({"name": "Old"}),
    );
    library
        .apply_change(NewChange::update(
            Actor::User,
            TargetKind::Project,
            archived,
            fields(json!({"archived_at": 1})),
        ))
        .unwrap();
    let merged = create(
        &mut library,
        Actor::User,
        TargetKind::Project,
        json!({"name": "Orbit app"}),
    );
    edits::merge_project(&mut library, merged, c.orbit).unwrap();
    let removed = create(
        &mut library,
        Actor::Curator,
        TargetKind::Person,
        json!({"name": "Paolo"}),
    );
    library
        .apply_change(NewChange::remove(Actor::User, TargetKind::Person, removed))
        .unwrap();
    let gone = create(
        &mut library,
        Actor::Curator,
        TargetKind::Item,
        json!({"kind": "action", "text": "Call the hotel"}),
    );
    library
        .apply_change(NewChange::remove(Actor::User, TargetKind::Item, gone))
        .unwrap();
    let before = changes(&library);

    let unknown = Id::now_v7();
    let text = |text: &str| ItemPatch {
        text: Some(text.into()),
        ..ItemPatch::default()
    };
    let owner = |id: Id| ItemPatch {
        owner_id: Some(Some(id)),
        ..ItemPatch::default()
    };
    let due = |date: &str| ItemPatch {
        due_on: Some(Some(date.into())),
        ..ItemPatch::default()
    };
    let project = |id: Id| ItemPatch {
        project_id: Some(Some(id)),
        ..ItemPatch::default()
    };
    let decided = ItemPatch {
        decided_on: Some(Some("2026-05-01".into())),
        ..ItemPatch::default()
    };
    for (id, patch, expected) in [
        (c.action, text(" \n "), "empty_text"),
        (c.action, text(" Send the  keys "), "nothing_to_change"),
        (c.action, owner(c.giulia), "nothing_to_change"),
        (c.action, due("2026-05-15"), "nothing_to_change"),
        (c.action, project(c.atlas), "nothing_to_change"),
        (c.action, ItemPatch::default(), "nothing_to_change"),
        (c.action, owner(removed), "person_not_found"),
        (c.action, owner(unknown), "person_not_found"),
        (c.action, due("2026-02-30"), "invalid_date"),
        (c.action, due("next friday"), "invalid_date"),
        (c.action, project(unknown), "project_not_found"),
        (c.action, project(merged), "project_not_found"),
        (c.action, project(archived), "project_archived"),
        (c.action, decided, "field_not_for_kind"),
        (question, owner(c.marco), "field_not_for_kind"),
        (question, due("2026-05-15"), "field_not_for_kind"),
        (gone, text("Call the other hotel"), "item_not_found"),
        (unknown, text("Anything"), "item_not_found"),
    ] {
        assert_eq!(
            code(edits::update_item(&mut library, id, &patch)),
            expected,
            "{patch:?}"
        );
    }
    assert!(matches!(
        edits::update_item(&mut library, c.action, &text("")),
        Err(EditError::EmptyText)
    ));
    assert_eq!(changes(&library), before, "nothing is written");
}

/// The pages that show the item are written again: those of its project and owner
/// before the correction, and after it.
#[test]
fn a_correction_marks_stale_the_pages_of_the_item_before_and_after() {
    let (_dir, mut library) = open();
    let c = correctable(&mut library);
    let subjects = [
        (PageSubject::Project, c.atlas),
        (PageSubject::Project, c.orbit),
        (PageSubject::Person, c.giulia),
        (PageSubject::Person, c.marco),
    ];
    let written = |library: &mut Library| {
        for (kind, id) in subjects {
            let page = library.mark_page_stale(kind, id).unwrap();
            library.take_page_stale(page.id).unwrap();
        }
    };
    let stale = |library: &Library| -> Vec<bool> {
        subjects
            .iter()
            .map(|(kind, id)| {
                library
                    .page_for(*kind, *id)
                    .unwrap()
                    .unwrap()
                    .stale_since
                    .is_some()
            })
            .collect()
    };
    written(&mut library);
    assert_eq!(stale(&library), [false; 4]);
    let patch = ItemPatch {
        owner_id: Some(Some(c.marco)),
        project_id: Some(Some(c.orbit)),
        ..ItemPatch::default()
    };
    edits::update_item(&mut library, c.action, &patch).unwrap();
    assert_eq!(stale(&library), [true; 4]);

    // A new text alone: the pages of where the item is now.
    written(&mut library);
    let patch = ItemPatch {
        text: Some("Send the spare keys".into()),
        ..ItemPatch::default()
    };
    edits::update_item(&mut library, c.action, &patch).unwrap();
    assert_eq!(stale(&library), [false, true, false, true]);
}

/// The quotes stay with an item the user rewrote: they show what the source said.
#[test]
fn a_rewritten_item_keeps_its_quotes() {
    let (_dir, mut library) = open();
    let (_, version) = meeting(&mut library, &["Giulia sends the keys on Friday."]);
    let quote = said(&library, &version, 0, EvidenceRole::Opened);
    let action = library
        .apply_change(
            NewChange::create(
                Actor::Curator,
                TargetKind::Item,
                fields(json!({"kind": "action", "text": "Send the keys"})),
            )
            .with_evidence(vec![quote]),
        )
        .unwrap()
        .applied()
        .unwrap()
        .target_id;
    let patch = ItemPatch {
        text: Some("Send the spare keys".into()),
        ..ItemPatch::default()
    };
    edits::update_item(&mut library, action, &patch).unwrap();
    let entry = library.item(action).unwrap();
    assert_eq!(entry.item.text, "Send the spare keys");
    assert_eq!(entry.evidence.len(), 1);
    assert_eq!(entry.evidence[0].quote, "Giulia sends the keys on Friday.");
}

/// A field the user corrected stays theirs: a change by the curator that would write it
/// leaves it alone and writes the others (the change API's guard, which every path of
/// the curator goes through; `curator_job.rs` runs those paths).
#[test]
fn the_curator_leaves_alone_each_field_the_user_corrected() {
    let (_dir, mut library) = open();
    let c = correctable(&mut library);
    let decision = create(
        &mut library,
        Actor::Curator,
        TargetKind::Item,
        json!({"kind": "decision", "text": "OAuth", "decided_on": "2026-05-01"}),
    );
    edits::update_item(
        &mut library,
        c.action,
        &ItemPatch {
            text: Some("Send the spare keys".into()),
            owner_id: Some(None),
            due_on: Some(Some("2026-05-22".into())),
            project_id: Some(Some(c.orbit)),
            ..ItemPatch::default()
        },
    )
    .unwrap();
    edits::update_item(
        &mut library,
        decision,
        &ItemPatch {
            decided_on: Some(Some("2026-04-30".into())),
            ..ItemPatch::default()
        },
    )
    .unwrap();
    let outcome = library
        .apply_change(NewChange::update(
            Actor::Curator,
            TargetKind::Item,
            c.action,
            fields(
                json!({"text": "Send the keys", "owner_id": c.giulia.to_string(),
                          "due_on": "2026-05-15", "project_id": c.atlas.to_string()}),
            ),
        ))
        .unwrap();
    assert!(outcome.applied().is_none());
    library
        .apply_change(NewChange::update(
            Actor::Curator,
            TargetKind::Item,
            decision,
            fields(json!({"decided_on": "2026-05-01", "text": "OAuth everywhere"})),
        ))
        .unwrap();
    assert_eq!(
        fields_of(&library, c.action),
        (
            "Send the spare keys".to_owned(),
            None,
            Some("2026-05-22".to_owned()),
            Some(c.orbit)
        )
    );
    let decision = library.item(decision).unwrap().item;
    // The date stays the user's; the text, which they left, is the curator's to update.
    assert_eq!(decision.decided_on.as_deref(), Some("2026-04-30"));
    assert_eq!(decision.text, "OAuth everywhere");

    // Undoing the correction is the user's last word on those fields too (data model,
    // "What counts as the user's edit of a field"): the values before stay.
    let history = library.history(TargetKind::Item, c.action).unwrap();
    let correction = history
        .iter()
        .find(|change| change.actor == Actor::User)
        .unwrap()
        .id;
    library.undo_change(correction).unwrap();
    let outcome = library
        .apply_change(NewChange::update(
            Actor::Curator,
            TargetKind::Item,
            c.action,
            fields(json!({"text": "Send the other keys"})),
        ))
        .unwrap();
    assert!(outcome.applied().is_none());
}
