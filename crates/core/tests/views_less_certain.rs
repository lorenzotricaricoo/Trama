//! #336: beside the counts of confident items, the counts of the less certain ones in
//! force: the Projects and People lists, the tiles of a project page and Home. Synthetic
//! data only.

mod common;

use common::knowledge::{fields, meeting, user_creates};
use serde_json::json;

use trama_core::knowledge::edits;
use trama_core::knowledge::views::home::home;
use trama_core::knowledge::views::lists::{person_rows, project_rows};
use trama_core::knowledge::views::pages::{person_page, project_page};
use trama_core::storage::{
    Actor, EvidenceRole, Id, Library, NewChange, NewEvidence, NewSegment, Role, TargetKind,
};

/// A curation run of `claude-haiku-5-5` (threshold 0.8).
fn run(library: &mut Library) -> Id {
    let meeting = library.create_meeting("en", 1_000).unwrap().id;
    let version = library
        .add_transcription(
            meeting,
            "fake-engine",
            &[NewSegment {
                role: Role::Others,
                start_ms: 0,
                end_ms: 1000,
                text: "Hello".into(),
            }],
        )
        .unwrap();
    library
        .start_curation(version.id, None, "claude-haiku-5-5", "test")
        .unwrap()
        .id
}

/// What the curator records at `confidence` for `project`, with `owner` when given.
fn record(
    library: &mut Library,
    run: Id,
    kind: &str,
    project: Id,
    owner: Option<Id>,
    confidence: f64,
) -> Id {
    let mut values = json!({"kind": kind, "text": format!("A {kind} at {confidence}"),
                            "project_id": project.to_string()});
    if let Some(owner) = owner {
        values["owner_id"] = json!(owner.to_string());
    }
    library
        .apply_change(
            NewChange::create(Actor::Curator, TargetKind::Item, fields(values))
                .from_curation(run, confidence),
        )
        .unwrap()
        .applied()
        .unwrap()
        .target_id
}

fn atlas(library: &mut Library) -> Id {
    user_creates(library, TargetKind::Project, json!({"name": "Atlas"}))
}

#[test]
fn a_project_with_only_less_certain_items_counts_them_apart() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut library = Library::open(dir.path()).unwrap();
    let run = run(&mut library);
    let atlas = atlas(&mut library);
    for kind in [
        "decision",
        "decision",
        "requirement",
        "action",
        "open_question",
    ] {
        record(&mut library, run, kind, atlas, None, 0.46);
    }

    let row = &project_rows(&library).unwrap()[0];
    assert_eq!((row.decisions, row.open_actions), (0, 0));
    assert_eq!(
        (row.less_certain_decisions, row.less_certain_open_actions),
        (2, 1)
    );

    let counts = project_page(&library, atlas).unwrap().counts;
    assert_eq!(
        (counts.decisions, counts.requirements, counts.open_actions),
        (0, 0, 0)
    );
    assert_eq!(counts.questions, 0);
    assert_eq!(counts.less_certain_decisions, 2);
    assert_eq!(counts.less_certain_requirements, 1);
    assert_eq!(counts.less_certain_open_actions, 1);
    assert_eq!(counts.less_certain_questions, 1);

    let page = home(&library, 0, library.now()).unwrap();
    assert_eq!((page.open_actions, page.less_certain_open_actions), (0, 1));
}

#[test]
fn a_mix_counts_each_side_and_a_closed_action_counts_on_neither_open_count() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut library = Library::open(dir.path()).unwrap();
    let run = run(&mut library);
    let atlas = atlas(&mut library);
    record(&mut library, run, "decision", atlas, None, 0.95);
    record(&mut library, run, "decision", atlas, None, 0.5);
    record(&mut library, run, "action", atlas, None, 0.9);
    record(&mut library, run, "action", atlas, None, 0.5);
    let done = record(&mut library, run, "action", atlas, None, 0.5);
    library
        .apply_change(NewChange::update(
            Actor::Curator,
            TargetKind::Item,
            done,
            fields(json!({"state": "done"})),
        ))
        .unwrap();

    let row = &project_rows(&library).unwrap()[0];
    assert_eq!((row.decisions, row.less_certain_decisions), (1, 1));
    assert_eq!((row.open_actions, row.less_certain_open_actions), (1, 1));
    let counts = project_page(&library, atlas).unwrap().counts;
    assert_eq!((counts.decisions, counts.less_certain_decisions), (1, 1));
    assert_eq!(
        (counts.open_actions, counts.less_certain_open_actions),
        (1, 1)
    );
    let page = home(&library, 0, library.now()).unwrap();
    assert_eq!((page.open_actions, page.less_certain_open_actions), (1, 1));
}

#[test]
fn no_less_certain_item_counts_zero() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut library = Library::open(dir.path()).unwrap();
    let run = run(&mut library);
    let atlas = atlas(&mut library);
    record(&mut library, run, "decision", atlas, None, 0.95);
    record(&mut library, run, "action", atlas, None, 0.9);
    user_creates(
        &mut library,
        TargetKind::Item,
        json!({"kind": "action", "text": "Mine", "project_id": atlas.to_string()}),
    );

    let row = &project_rows(&library).unwrap()[0];
    assert_eq!(
        (row.less_certain_decisions, row.less_certain_open_actions),
        (0, 0)
    );
    assert_eq!((row.decisions, row.open_actions), (1, 2));
    let counts = project_page(&library, atlas).unwrap().counts;
    assert_eq!(
        counts.less_certain_decisions + counts.less_certain_open_actions,
        0
    );
    assert_eq!(
        counts.less_certain_requirements + counts.less_certain_questions,
        0
    );
    let page = home(&library, 0, library.now()).unwrap();
    assert_eq!(page.less_certain_open_actions, 0);
}

#[test]
fn an_item_the_user_edited_counts_as_confident() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut library = Library::open(dir.path()).unwrap();
    let run = run(&mut library);
    let atlas = atlas(&mut library);
    let decision = record(&mut library, run, "decision", atlas, None, 0.4);
    assert_eq!(project_rows(&library).unwrap()[0].less_certain_decisions, 1);
    library
        .apply_change(NewChange::update(
            Actor::User,
            TargetKind::Item,
            decision,
            fields(json!({"text": "Edited by hand"})),
        ))
        .unwrap();

    let row = &project_rows(&library).unwrap()[0];
    assert_eq!((row.decisions, row.less_certain_decisions), (1, 0));
    let counts = project_page(&library, atlas).unwrap().counts;
    assert_eq!((counts.decisions, counts.less_certain_decisions), (1, 0));
}

#[test]
fn a_person_counts_their_less_certain_open_actions_apart() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut library = Library::open(dir.path()).unwrap();
    let run = run(&mut library);
    let atlas = atlas(&mut library);
    let marco = user_creates(&mut library, TargetKind::Person, json!({"name": "Marco"}));
    record(&mut library, run, "action", atlas, Some(marco), 0.9);
    record(&mut library, run, "action", atlas, Some(marco), 0.4);
    record(&mut library, run, "action", atlas, Some(marco), 0.4);

    let rows = person_rows(&library).unwrap();
    let row = rows.iter().find(|row| row.person.name == "Marco").unwrap();
    assert_eq!((row.open_actions, row.less_certain_open_actions), (1, 2));
    let page = person_page(&library, marco).unwrap();
    assert_eq!(page.less_certain_open_actions, 2);
}

/// The state a less certain item is moved to, by the curator.
fn set_state(library: &mut Library, item: Id, state: &str) {
    library
        .apply_change(NewChange::update(
            Actor::Curator,
            TargetKind::Item,
            item,
            fields(json!({ "state": state })),
        ))
        .unwrap();
}

#[test]
fn a_less_certain_closed_action_counts_in_the_closed_count_not_the_open_one() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut library = Library::open(dir.path()).unwrap();
    let run = run(&mut library);
    let atlas = atlas(&mut library);
    record(&mut library, run, "action", atlas, None, 0.5);
    let done = record(&mut library, run, "action", atlas, None, 0.5);
    let dropped = record(&mut library, run, "action", atlas, None, 0.5);
    set_state(&mut library, done, "done");
    set_state(&mut library, dropped, "dropped");

    let counts = project_page(&library, atlas).unwrap().counts;
    assert_eq!(counts.less_certain_open_actions, 1);
    assert_eq!(counts.less_certain_closed_actions, 2);
    assert_eq!((counts.open_actions, counts.closed_actions), (0, 0));
    let row = &project_rows(&library).unwrap()[0];
    assert_eq!(row.less_certain_open_actions, 1);
}

#[test]
fn a_person_page_counts_their_less_certain_closed_actions_apart() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut library = Library::open(dir.path()).unwrap();
    let run = run(&mut library);
    let atlas = atlas(&mut library);
    let marco = user_creates(&mut library, TargetKind::Person, json!({"name": "Marco"}));
    record(&mut library, run, "action", atlas, Some(marco), 0.4);
    let done = record(&mut library, run, "action", atlas, Some(marco), 0.4);
    set_state(&mut library, done, "done");

    let page = person_page(&library, marco).unwrap();
    assert_eq!(page.less_certain_open_actions, 1);
    assert_eq!(page.less_certain_closed_actions, 1);
}

#[test]
fn items_no_longer_in_force_are_in_neither_count() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut library = Library::open(dir.path()).unwrap();
    let run = run(&mut library);
    let atlas = atlas(&mut library);
    let replaced = record(&mut library, run, "decision", atlas, None, 0.4);
    let dropped = record(&mut library, run, "requirement", atlas, None, 0.4);
    let answered = record(&mut library, run, "open_question", atlas, None, 0.4);
    let sure = record(&mut library, run, "decision", atlas, None, 0.95);
    set_state(&mut library, replaced, "replaced");
    set_state(&mut library, dropped, "dropped");
    set_state(&mut library, answered, "answered");
    set_state(&mut library, sure, "replaced");

    let counts = project_page(&library, atlas).unwrap().counts;
    assert_eq!((counts.decisions, counts.less_certain_decisions), (0, 0));
    assert_eq!(
        (counts.requirements, counts.less_certain_requirements),
        (0, 0)
    );
    assert_eq!((counts.questions, counts.less_certain_questions), (0, 0));
    let row = &project_rows(&library).unwrap()[0];
    assert_eq!((row.decisions, row.less_certain_decisions), (0, 0));
}

#[test]
fn a_merged_project_counts_on_the_one_it_went_into() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut library = Library::open(dir.path()).unwrap();
    let run = run(&mut library);
    let atlas = atlas(&mut library);
    let sso = user_creates(
        &mut library,
        TargetKind::Project,
        json!({"name": "SSO login"}),
    );
    record(&mut library, run, "decision", atlas, None, 0.4);
    record(&mut library, run, "decision", sso, None, 0.4);
    record(&mut library, run, "decision", sso, None, 0.95);
    edits::merge_project(&mut library, sso, atlas).unwrap();

    let rows = project_rows(&library).unwrap();
    assert_eq!(rows.len(), 1, "the merged project has no row of its own");
    assert_eq!((rows[0].decisions, rows[0].less_certain_decisions), (1, 2));
    let counts = project_page(&library, sso).unwrap().counts;
    assert_eq!((counts.decisions, counts.less_certain_decisions), (1, 2));
}

#[test]
fn an_item_whose_only_source_is_in_the_trash_is_in_neither_count() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut library = Library::open(dir.path()).unwrap();
    let atlas = atlas(&mut library);
    let (meeting, version) = meeting(&mut library, &["Maybe SMS"]);
    let curation = library
        .start_curation(version.id, None, "claude-haiku-5-5", "test")
        .unwrap()
        .id;
    let segment = library.segments(version.id).unwrap()[0].id;
    for confidence in [0.4, 0.95] {
        library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Item,
                    fields(json!({"kind": "decision",
                                  "text": format!("From the trashed one {confidence}"),
                                  "project_id": atlas.to_string()})),
                )
                .with_evidence(vec![NewEvidence {
                    role: EvidenceRole::Opened,
                    version_id: version.id,
                    segment_id: Some(segment),
                    recording_note_id: None,
                    char_start: None,
                    char_end: None,
                    quote: "Maybe SMS".into(),
                }])
                .from_curation(curation, confidence),
            )
            .unwrap();
    }
    let row = &project_rows(&library).unwrap()[0];
    assert_eq!((row.decisions, row.less_certain_decisions), (1, 1));

    library.trash(meeting).unwrap();
    let row = &project_rows(&library).unwrap()[0];
    assert_eq!((row.decisions, row.less_certain_decisions), (0, 0));
    let counts = project_page(&library, atlas).unwrap().counts;
    assert_eq!((counts.decisions, counts.less_certain_decisions), (0, 0));
}
