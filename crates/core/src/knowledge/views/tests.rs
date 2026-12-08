//! No read model runs a statement per record (#230): each one runs the same number of
//! statements on a library with a few records and on one with many.

use serde_json::{Value, json};

use super::*;
use crate::knowledge::edits;
use crate::storage::{
    Actor, DoubtKind, DoubtOption, DoubtQuestion, EvidenceRole, Fields, JobKind, NewChange,
    NewDoubt, NewEvidence, NewSegment, Operation, ProjectFilter, ProposedChange, Role, TargetKind,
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

/// What the views are read about.
#[derive(Clone, Copy)]
struct Subjects {
    project: Id,
    person: Id,
    meeting: Id,
}

/// Adds `n` of everything: projects (one merged into the first), people mentioned in
/// meetings, items confident and less certain with their quotes, notes to the curator,
/// a source in the trash, doubts of every kind.
fn grow(library: &mut Library, n: usize, subjects: &mut Option<Subjects>) {
    for i in 0..n {
        let project = create(
            library,
            Actor::User,
            TargetKind::Project,
            json!({"name": format!("Project {i}"), "aliases": [format!("P{i}")]}),
        );
        let meeting = library.create_meeting("en", 1_000 + i as i64).unwrap();
        let version = library
            .complete_transcription(
                meeting.id,
                "test",
                &[
                    NewSegment {
                        role: Role::Others,
                        start_ms: 0,
                        end_ms: 900,
                        text: format!("Person {i} sends item {i}"),
                    },
                    NewSegment {
                        role: Role::Others,
                        start_ms: 1_000,
                        end_ms: 1_900,
                        text: "Agreed".into(),
                    },
                ],
            )
            .unwrap();
        library
            .add_recording_note(meeting.id, 500, "Budget?")
            .unwrap();
        let segments = library.segments(version.id).unwrap();
        let quote = |role, line: usize| NewEvidence {
            role,
            version_id: version.id,
            segment_id: Some(segments[line].id),
            recording_note_id: None,
            char_start: None,
            char_end: None,
            quote: segments[line].text.clone(),
        };
        library
            .apply_change(NewChange::assign(
                Actor::Curator,
                meeting.id,
                project,
                Some(0.9),
            ))
            .unwrap();
        let first = subjects.as_ref().map(|s| s.project);
        let person = library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Person,
                    fields(json!({"name": format!("Person {i}")})),
                )
                .with_evidence(vec![quote(EvidenceRole::Mentioned, 0)]),
            )
            .unwrap()
            .applied()
            .unwrap()
            .target_id;
        let run = library
            .start_curation(version.id, None, "claude-haiku-5-5", "test")
            .unwrap()
            .id;
        let mut items = Vec::new();
        for (text, confidence) in [("sure", 0.95), ("unsure", 0.3)] {
            let item = library
                .apply_change(
                    NewChange::create(
                        Actor::Curator,
                        TargetKind::Item,
                        fields(json!({"kind": "action", "text": format!("Item {i} {text}"),
                                      "project_id": first.unwrap_or(project).to_string(),
                                      "owner_id": person.to_string()})),
                    )
                    .with_evidence(vec![
                        quote(EvidenceRole::Opened, 0),
                        quote(EvidenceRole::Updated, 1),
                    ])
                    .from_curation(run, confidence),
                )
                .unwrap()
                .applied()
                .unwrap()
                .target_id;
            edits::add_note(library, TargetKind::Item, item, "Check it").unwrap();
            items.push(item);
        }
        ask_doubts(
            library,
            run,
            &items,
            person,
            project,
            first,
            meeting.id,
            &quote(EvidenceRole::Mentioned, 1),
        );
        library
            .finish_curation(run, crate::storage::CurationState::Done)
            .unwrap();
        library.enqueue_job(JobKind::Curate, meeting.id).unwrap();
        if let Some(subject) = *subjects {
            // The subjects grow too: the person owns one more action and is mentioned
            // once more, the meeting has one more item first said in it, so a statement
            // per record of theirs shows in the counts.
            let said = library.current_version(subject.meeting).unwrap().unwrap();
            let line = &library.segments(said.id).unwrap()[0];
            let subject_quote = |role| NewEvidence {
                role,
                version_id: said.id,
                segment_id: Some(line.id),
                recording_note_id: None,
                char_start: None,
                char_end: None,
                quote: line.text.clone(),
            };
            library
                .apply_change(
                    NewChange::create(
                        Actor::Curator,
                        TargetKind::Item,
                        fields(json!({"kind": "action", "text": format!("Subject's {i}"),
                                      "project_id": subject.project.to_string(),
                                      "owner_id": subject.person.to_string()})),
                    )
                    .with_evidence(vec![subject_quote(EvidenceRole::Opened)]),
                )
                .unwrap();
            library
                .apply_change(
                    NewChange::update(
                        Actor::Curator,
                        TargetKind::Person,
                        subject.person,
                        fields(json!({"role": format!("Role {i}")})),
                    )
                    .with_evidence(vec![quote(EvidenceRole::Mentioned, 1)]),
                )
                .unwrap();
        }
        if let Some(first) = first {
            if i % 3 == 0 {
                edits::merge_project(library, project, first).unwrap();
            }
            if i % 4 == 0 {
                library.trash(meeting.id).unwrap();
            }
        } else {
            *subjects = Some(Subjects {
                project,
                person,
                meeting: meeting.id,
            });
        }
    }
}

/// A change a doubt proposes.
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

/// One doubt of every kind about the records of one meeting, quoting it, and one of the
/// maintenance pass without quotes.
#[allow(clippy::too_many_arguments)]
fn ask_doubts(
    library: &mut Library,
    run: Id,
    items: &[Id],
    person: Id,
    project: Id,
    first: Option<Id>,
    source: Id,
    quote: &NewEvidence,
) {
    let into = first.unwrap_or(project);
    let merge = |kind, id: Id| {
        proposed(
            Operation::Merge,
            kind,
            Some(id),
            json!({"merged_into_id": into.to_string()}),
        )
    };
    let update =
        |id: Id, after: Value| proposed(Operation::Update, TargetKind::Item, Some(id), after);
    let kinds = [
        (
            DoubtKind::NewProject,
            vec![proposed(
                Operation::Create,
                TargetKind::Project,
                Some(Id::now_v7()),
                json!({"name": "New one"}),
            )],
        ),
        (
            DoubtKind::Assignment,
            vec![proposed(
                Operation::Assign,
                TargetKind::Assignment,
                None,
                json!({"source_id": source.to_string(), "project_id": into.to_string()}),
            )],
        ),
        (
            DoubtKind::SamePerson,
            vec![merge(TargetKind::Person, person)],
        ),
        (
            DoubtKind::SameProject,
            vec![merge(TargetKind::Project, project)],
        ),
        (
            DoubtKind::Item,
            vec![update(items[0], json!({"text": "Changed"}))],
        ),
        (
            DoubtKind::CloseAction,
            vec![update(items[1], json!({"state": "done"}))],
        ),
        (
            DoubtKind::ReplaceDecision,
            vec![update(
                items[0],
                json!({"replaced_by_id": items[1].to_string()}),
            )],
        ),
    ];
    for (kind, changes) in kinds {
        library
            .add_doubt(NewDoubt {
                kind,
                curation_id: Some(run),
                question: DoubtQuestion {
                    proposal: format!("project:{into}"),
                    confidence: Some(0.5),
                    options: vec![
                        DoubtOption {
                            key: format!("project:{into}"),
                            changes,
                        },
                        DoubtOption {
                            key: format!("person:{person}"),
                            changes: vec![],
                        },
                    ],
                },
                evidence: vec![quote.clone()],
            })
            .unwrap();
    }
    library
        .add_doubt(NewDoubt {
            kind: DoubtKind::CloseAction,
            curation_id: Some(run),
            question: DoubtQuestion {
                proposal: "yes".into(),
                confidence: None,
                options: vec![DoubtOption {
                    key: "yes".into(),
                    changes: vec![update(items[0], json!({"state": "done"}))],
                }],
            },
            evidence: vec![],
        })
        .unwrap();
}

/// The statements each view runs.
fn statements(library: &mut Library, subjects: &Subjects) -> Vec<(&'static str, usize)> {
    let now = library.now();
    let mut counts = Vec::new();
    let mut count = |name: &'static str, read: &dyn Fn(&Library)| {
        let ((), n) = library.count_statements(|library| read(library));
        counts.push((name, n));
    };
    count("project_rows", &|l| {
        lists::project_rows(l).unwrap();
    });
    count("person_rows", &|l| {
        lists::person_rows(l).unwrap();
    });
    count("project_page", &|l| {
        pages::project_page(l, subjects.project).unwrap();
    });
    count("person_page", &|l| {
        pages::person_page(l, subjects.person).unwrap();
    });
    count("project_history", &|l| {
        history::project_history(l, subjects.project).unwrap();
    });
    count("person_history", &|l| {
        history::person_history(l, subjects.person).unwrap();
    });
    count("home", &|l| {
        home::home(l, 0, now).unwrap();
    });
    count("source_knowledge", &|l| {
        source::source_knowledge(l, subjects.meeting).unwrap();
    });
    count("search", &|l| {
        let results = l.search_knowledge("item", 10).unwrap();
        search::knowledge_hits(l, &results).unwrap();
    });
    count("trash", &|l| {
        trash::trash_list(l).unwrap();
    });
    count("source_counts", &|l| {
        trash::source_counts(l, ProjectFilter::Any).unwrap();
    });
    count("doubts", &|l| {
        assert!(!doubts::cards(l).unwrap().is_empty());
    });
    counts
}

#[test]
fn every_view_runs_the_same_statements_whatever_the_size_of_the_library() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut library = Library::open(dir.path()).unwrap();
    let mut subjects = None;
    // A few: enough for every kind of record to be there (merged, trashed, ...), so that
    // a read run only when there is something to read runs in both. Both end the same
    // way (the last meeting's project merged, the meeting trashed), for Home's latest
    // changes to be of the same kinds.
    grow(&mut library, 13, &mut subjects);
    let subjects = subjects.unwrap();
    let few = statements(&mut library, &subjects);
    grow(&mut library, 61, &mut Some(subjects));
    let many = statements(&mut library, &subjects);
    assert_eq!(few, many, "statements per view, few records then many");
    // And none reads a whole page of statements (Home, the most, reads five tiles).
    for (view, n) in &many {
        assert!(*n <= 60, "{view} runs {n} statements");
    }
}

#[test]
fn preview_is_the_first_line_with_text() {
    assert_eq!(preview(""), None);
    assert_eq!(preview("\n  \n# \n"), None);
    assert_eq!(
        preview("\n\n## Weekly sync  \nbody").as_deref(),
        Some("Weekly sync")
    );
    assert_eq!(preview("- [ ] call back").as_deref(), Some("[ ] call back"));
    assert_eq!(preview("> perché no").as_deref(), Some("perché no"));
    let long = "è".repeat(PREVIEW_CHARS + 5);
    let shortened = preview(&long).unwrap();
    assert_eq!(shortened.chars().count(), PREVIEW_CHARS + 1);
    assert!(shortened.ends_with('…'));
}

/// A page whose overview can't be read is `storage`, as before #230, not the text of the
/// storage error, and not a page without an overview.
#[test]
fn an_overview_that_cannot_be_read_is_a_storage_error() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut library = Library::open(dir.path()).unwrap();
    let mut subjects = None;
    grow(&mut library, 1, &mut subjects);
    let subjects = subjects.unwrap();
    library.execute_for_test("ALTER TABLE page RENAME TO page_gone;");
    let err = pages::project_page(&library, subjects.project).unwrap_err();
    assert!(matches!(err, ViewError::Page(_)), "{err:?}");
    assert_eq!(err.to_string(), "storage");
    let err = pages::person_page(&library, subjects.person).unwrap_err();
    assert_eq!(err.to_string(), "storage");
}

/// A quote of a PDF says the page it is on; a quote of a note has no page (#433).
#[test]
fn a_quote_of_a_pdf_says_its_page() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut library = Library::open(dir.path()).unwrap();
    let id = crate::storage::new_id();
    let text = "Ricavi in crescita\n\nCosti fermi al 2025";
    library
        .import_document(&crate::storage::NewDocument {
            id,
            title: "Bilancio",
            text,
            format: "pdf",
            file_name: "Bilancio.pdf",
            file_bytes: 1_000,
            sha256: &"0".repeat(64),
            original_path: None,
            occurred_at: 0,
        })
        .unwrap()
        .unwrap();
    let version = library.current_version(id).unwrap().unwrap();
    // Page 2 starts after the blank line.
    library.set_document_pages(version.id, &[0, 20]).unwrap();
    let note = library.create_note("Appunti", "Costi fermi").unwrap();
    let note_version = library.current_version(note.id).unwrap().unwrap();
    let quote = |version_id, start: u32, text: &str| NewEvidence {
        role: EvidenceRole::Opened,
        version_id,
        segment_id: None,
        recording_note_id: None,
        char_start: Some(start),
        char_end: Some(start + text.chars().count() as u32),
        quote: text.into(),
    };
    let item = create_with(
        &mut library,
        vec![
            quote(version.id, 20, "Costi fermi al 2025"),
            quote(version.id, 0, "Ricavi"),
            quote(note_version.id, 0, "Costi fermi"),
        ],
    );
    let evidence = library.item(item).unwrap().evidence;
    let mut citations = Citations::new();
    citations.read(&library, &evidence).unwrap();
    let pages: Vec<Option<u32>> = evidence
        .iter()
        .map(|quote| citations.citation(quote).unwrap().page)
        .collect();
    assert_eq!(pages, [Some(2), Some(1), None]);
}

fn create_with(library: &mut Library, evidence: Vec<NewEvidence>) -> Id {
    library
        .apply_change(
            NewChange::create(
                Actor::Curator,
                TargetKind::Item,
                fields(json!({"kind": "decision", "text": "Costi fermi"})),
            )
            .with_evidence(evidence),
        )
        .unwrap()
        .applied()
        .unwrap()
        .target_id
}

#[test]
fn a_page_is_found_from_where_the_pages_start() {
    use crate::storage::page_at;
    assert_eq!(page_at(&[], 5), None);
    assert_eq!(page_at(&[0, 20, 40], 0), Some(1));
    assert_eq!(page_at(&[0, 20, 40], 19), Some(1));
    assert_eq!(page_at(&[0, 20, 40], 20), Some(2));
    assert_eq!(page_at(&[0, 20, 40], 400), Some(3));
    // Page 2 has no text: it starts at the blank line before page 3, which starts 2 later.
    assert_eq!(page_at(&[0, 18, 20], 20), Some(3));
}
