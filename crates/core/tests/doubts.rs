//! The review queue: what is waiting, skipping and reopening a doubt, taking an answer back.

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

/// "Create the project `name`?": yes creates it and assigns the note to it.
fn new_project_doubt(
    library: &mut Library,
    source: &Source,
    version: &Version,
    name: &str,
) -> (Doubt, Id) {
    let project = Id::now_v7();
    let change = |operation, target_kind, target_id, after: Value, depends_on| ProposedChange {
        operation,
        target_kind,
        target_id,
        after: fields(after),
        evidence: vec![],
        depends_on,
        depends_on_id: None,
    };
    let doubt = library
        .add_doubt(NewDoubt {
            kind: DoubtKind::NewProject,
            curation_id: None,
            question: DoubtQuestion {
                proposal: "yes".into(),
                confidence: Some(0.7),
                options: vec![
                    DoubtOption {
                        key: "yes".into(),
                        changes: vec![
                            change(
                                Operation::Create,
                                TargetKind::Project,
                                Some(project),
                                json!({"name": name}),
                                None,
                            ),
                            change(
                                Operation::Assign,
                                TargetKind::Assignment,
                                None,
                                json!({"source_id": source.id.to_string(),
                                       "project_id": project.to_string()}),
                                Some(0),
                            ),
                        ],
                    },
                    DoubtOption {
                        key: "no".into(),
                        changes: vec![],
                    },
                ],
            },
            evidence: vec![quote(version, name)],
        })
        .unwrap();
    (doubt, project)
}

#[test]
fn skipped_doubts_keep_waiting_and_can_be_reopened() {
    let (_dir, clock, mut library) = library();
    let (source, version) = note(&mut library, "Kickoff of Orion. Then Vega.");
    let (first, _) = new_project_doubt(&mut library, &source, &version, "Orion");
    clock.advance(MINUTE);
    let (second, _) = new_project_doubt(&mut library, &source, &version, "Vega");
    assert_eq!(library.pending_doubt_count().unwrap(), 2);
    assert_eq!(library.doubt_source(&first).unwrap(), Some(source.id));

    library.skip_doubt(first.id).unwrap();
    let pending = library.pending_doubts().unwrap();
    assert_eq!(
        pending.iter().map(|d| (d.id, d.state)).collect::<Vec<_>>(),
        [
            (first.id, DoubtState::Skipped),
            (second.id, DoubtState::Open)
        ]
    );
    assert_eq!(library.pending_doubt_count().unwrap(), 2);

    assert_eq!(
        library.reopen_doubt(first.id).unwrap().state,
        DoubtState::Open
    );
    assert!(
        library.reopen_doubt(first.id).is_err(),
        "it is open already"
    );

    library
        .answer_doubt(second.id, DoubtAnswer::choose("no"))
        .unwrap();
    assert_eq!(library.pending_doubt_count().unwrap(), 1);
}

#[test]
fn taking_an_answer_back_undoes_its_changes_and_opens_the_doubt_again() {
    let (_dir, clock, mut library) = library();
    let (source, version) = note(&mut library, "Kickoff of Orion with the client.");
    let (doubt, project) = new_project_doubt(&mut library, &source, &version, "Orion");
    clock.advance(MINUTE);
    let applied = library
        .answer_doubt(doubt.id, DoubtAnswer::choose("yes"))
        .unwrap();
    assert_eq!(applied.len(), 2);
    assert_eq!(library.pending_doubt_count().unwrap(), 0);

    clock.advance(MINUTE);
    let undos = library.unanswer_doubt(doubt.id).unwrap();
    assert_eq!(undos.len(), 2, "the assignment goes with the project");
    for change in &applied {
        assert_eq!(
            library.change(change.id).unwrap().state,
            ChangeState::Undone
        );
    }
    assert!(library.project(project).unwrap().removed_at.is_some());
    let reopened = library.doubt(doubt.id).unwrap();
    assert_eq!(reopened.state, DoubtState::Open);
    assert_eq!(reopened.answer, None);
    assert!(
        library.unanswer_doubt(doubt.id).is_err(),
        "not answered now"
    );

    // Answering again makes a new project rather than clashing with the removed one.
    clock.advance(MINUTE);
    let again = library
        .answer_doubt(doubt.id, DoubtAnswer::choose("yes"))
        .unwrap();
    assert_eq!(again.len(), 2);
    let created = again[0].target_id;
    assert_ne!(created, project);
    assert_eq!(library.project(created).unwrap().name, "Orion");
    assert_eq!(
        again[1].after.get("project_id").and_then(Value::as_str),
        Some(created.to_string().as_str()),
        "the assignment follows the new id"
    );
}

#[test]
fn taking_back_an_answer_whose_changes_were_undone_only_opens_the_doubt() {
    let (_dir, _clock, mut library) = library();
    let (source, version) = note(&mut library, "Kickoff of Orion with the client.");
    let (doubt, _) = new_project_doubt(&mut library, &source, &version, "Orion");
    let applied = library
        .answer_doubt(doubt.id, DoubtAnswer::choose("yes"))
        .unwrap();
    library.undo_change(applied[0].id).unwrap();
    assert!(library.unanswer_doubt(doubt.id).unwrap().is_empty());
    assert_eq!(library.doubt(doubt.id).unwrap().state, DoubtState::Open);
}

#[test]
fn taking_an_answer_back_also_reopens_the_doubts_answered_with_it() {
    let (_dir, clock, mut library) = library();
    let (first_source, first_version) = note(&mut library, "Kickoff of Orion.");
    let (doubt, _) = new_project_doubt(&mut library, &first_source, &first_version, "Orion");
    clock.advance(MINUTE);
    let (other_source, other_version) = note(&mut library, "Orion budget review.");
    let (sibling, _) = new_project_doubt(&mut library, &other_source, &other_version, "Orion");
    clock.advance(MINUTE);

    library
        .answer_doubt(doubt.id, DoubtAnswer::choose("yes"))
        .unwrap();
    assert_eq!(
        library.doubt(sibling.id).unwrap().state,
        DoubtState::Answered
    );
    assert_eq!(library.pending_doubt_count().unwrap(), 0);

    clock.advance(MINUTE);
    library.unanswer_doubt(doubt.id).unwrap();
    assert_eq!(library.doubt(sibling.id).unwrap().state, DoubtState::Open);
    assert_eq!(library.pending_doubt_count().unwrap(), 2);

    // Answering again creates the project with a new id, and the other source follows it.
    clock.advance(MINUTE);
    let again = library
        .answer_doubt(doubt.id, DoubtAnswer::choose("yes"))
        .unwrap();
    let created = again[0].target_id;
    let assigned: Vec<_> = again
        .iter()
        .filter(|change| change.operation == Operation::Assign)
        .map(|change| {
            (
                change
                    .after
                    .get("source_id")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                change
                    .after
                    .get("project_id")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            )
        })
        .collect();
    assert_eq!(
        assigned,
        [
            (Some(first_source.id.to_string()), Some(created.to_string())),
            (Some(other_source.id.to_string()), Some(created.to_string())),
        ]
    );
}
