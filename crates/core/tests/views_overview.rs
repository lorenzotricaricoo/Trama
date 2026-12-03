//! The cited overview of a page and its past versions, as the core's read models give them
//! (#230; moved from the desktop shell).

use serde_json::{Value, json};

use trama_core::knowledge::views::Citations;
use trama_core::knowledge::views::pages::{
    overview_status, overview_versions, page_version, page_versions,
};
use trama_core::storage::{
    Actor, EvidenceRole, Fields, Id, Library, ModelTask, NewChange, NewEvidence, NewPageVersion,
    NewProvider, NewSegment, PageCitation, PageSubject, Role, TargetKind,
};

fn fields(value: Value) -> Fields {
    value.as_object().unwrap().clone()
}

fn library() -> (tempfile::TempDir, Library) {
    let dir = tempfile::TempDir::new().unwrap();
    let library = Library::open(dir.path()).unwrap();
    (dir, library)
}

/// A project with one decision quoted from a meeting at 1:00.
fn project(library: &mut Library) -> (Id, Id, Id) {
    let meeting = library.create_meeting("it", 1_000).unwrap().id;
    let version = library
        .add_transcription(
            meeting,
            "fake",
            &[
                NewSegment {
                    role: Role::Others,
                    start_ms: 0,
                    end_ms: 5_000,
                    text: "Buongiorno".into(),
                },
                NewSegment {
                    role: Role::Others,
                    start_ms: 60_000,
                    end_ms: 65_000,
                    text: "Usiamo OAuth".into(),
                },
            ],
        )
        .unwrap();
    let segment = library.segments(version.id).unwrap()[1].id;
    let project = library
        .apply_change(NewChange::create(
            Actor::User,
            TargetKind::Project,
            fields(json!({"name": "Atlas"})),
        ))
        .unwrap()
        .applied()
        .unwrap()
        .target_id;
    let item = library
        .apply_change(
            NewChange::create(
                Actor::Curator,
                TargetKind::Item,
                fields(json!({"kind": "decision", "text": "OAuth",
                              "project_id": project.to_string()})),
            )
            .with_evidence(vec![NewEvidence {
                role: EvidenceRole::Opened,
                version_id: version.id,
                segment_id: Some(segment),
                recording_note_id: None,
                char_start: None,
                char_end: None,
                quote: "Usiamo OAuth".into(),
            }]),
        )
        .unwrap()
        .applied()
        .unwrap()
        .target_id;
    (project, item, meeting)
}

/// Chooses a model for the page writer.
fn with_writer(library: &mut Library) {
    let provider = library
        .add_provider(&NewProvider {
            name: "Local".into(),
            base_url: "http://127.0.0.1:9/v1".into(),
            needs_key: false,
        })
        .unwrap();
    library
        .replace_catalog(
            provider.id,
            &[trama_core::storage::CatalogEntry {
                model_id: "strong".into(),
                limits: Default::default(),
            }],
        )
        .unwrap();
    library
        .set_task_model(ModelTask::PageWriting, provider.id, "strong")
        .unwrap();
}

#[test]
fn without_a_page_writer_the_overview_says_why() {
    let (_dir, mut library) = library();
    let (project, _, _) = project(&mut library);
    let mut citations = Citations::new();
    let (overview, status) = trama_core::knowledge::views::pages::overview(
        &library,
        &mut citations,
        PageSubject::Project,
        project,
    )
    .unwrap();
    assert!(overview.is_none());
    assert_eq!(status, overview_status::NO_MODEL);
}

#[test]
fn a_written_page_opens_its_citations_at_the_minute() {
    let (_dir, mut library) = library();
    let (project, item, meeting) = project(&mut library);
    let page = library
        .page_for(PageSubject::Project, project)
        .unwrap()
        .unwrap();
    let body = format!(
        "## state\nSi usa OAuth. [item:{item}]\n## goal\nAtlas è un portale. [item:{item}]\n"
    );
    for _ in 0..2 {
        library
            .add_page_version(
                page.id,
                &NewPageVersion {
                    body: body.clone(),
                    language: "it".into(),
                    model: "strong".into(),
                    prompt_version: "pages-v1".into(),
                    sections: Default::default(),
                    citations: vec![PageCitation::Item(item)],
                },
            )
            .unwrap();
    }
    let mut citations = Citations::new();
    let (overview, status) = trama_core::knowledge::views::pages::overview(
        &library,
        &mut citations,
        PageSubject::Project,
        project,
    )
    .unwrap();
    assert_eq!(status, overview_status::READY);
    let written = overview.unwrap();
    assert_eq!(written.number, 2);
    assert_eq!(written.versions, 2);
    // The goal comes first, whatever the order of the body.
    assert_eq!(written.sections[0].key, "goal");
    assert_eq!(written.sentences[0].text, "Atlas è un portale.");
    let cite = &written.sentences[0].citations[0];
    assert_eq!(cite.source_id, meeting.to_string());
    assert_eq!(cite.at_ms, Some(60_000));

    let rows = page_versions(&library, page.id).unwrap();
    assert_eq!(
        rows.iter().map(|r| r.number).collect::<Vec<_>>(),
        vec![2, 1]
    );
    assert_eq!(rows[0].sentences, 2);
    let old = page_version(&library, Id::parse_str(&rows[1].id).unwrap()).unwrap();
    assert_eq!(old.overview.number, 1);
    assert_eq!(old.sources.len(), 1);
    assert_eq!(old.sources[0].id, meeting.to_string());

    // Once its source is in the trash, nothing is left to cite.
    library
        .set_meeting_status(
            meeting,
            trama_core::storage::MeetingStatus::Ready,
            Some(60_000),
        )
        .unwrap();
    library.trash(meeting).unwrap();
    let mut citations = Citations::new();
    let (overview, _) = trama_core::knowledge::views::pages::overview(
        &library,
        &mut citations,
        PageSubject::Project,
        project,
    )
    .unwrap();
    assert!(overview.is_none());
}

#[test]
fn a_page_with_nothing_left_to_say_still_reaches_its_versions() {
    let (_dir, mut library) = library();
    let (project, item, _) = project(&mut library);
    with_writer(&mut library);
    // A page that never had a version has nothing to reach.
    assert!(
        overview_versions(&library, PageSubject::Project, project)
            .unwrap()
            .is_none()
    );
    let page = library
        .page_for(PageSubject::Project, project)
        .unwrap()
        .unwrap();
    let written = |body: &str, citations: Vec<PageCitation>| NewPageVersion {
        body: body.into(),
        language: "it".into(),
        model: "strong".into(),
        prompt_version: "pages-v1".into(),
        sections: Default::default(),
        citations,
    };
    let body = format!("## state\nSi usa OAuth. [item:{item}]\n");
    library
        .add_page_version(page.id, &written(&body, vec![PageCitation::Item(item)]))
        .unwrap();
    // What #191 stores is an empty body; until it lands, a body with no statement stands
    // in for it (the shell reads both the same way).
    let empty = library
        .add_page_version(page.id, &written("## state\n", vec![]))
        .unwrap();
    // The job took the page's staleness when it wrote.
    library.take_page_stale(page.id).unwrap();
    let mut citations = Citations::new();
    let (overview, status) = trama_core::knowledge::views::pages::overview(
        &library,
        &mut citations,
        PageSubject::Project,
        project,
    )
    .unwrap();
    assert!(overview.is_none());
    assert_eq!(status, overview_status::EMPTY);
    let reach = overview_versions(&library, PageSubject::Project, project)
        .unwrap()
        .unwrap();
    assert_eq!(reach.page_id, page.id.to_string());
    assert_eq!(reach.version_id, empty.id.to_string());
    assert_eq!(reach.versions, 2);
    // Both versions are listed; the empty one has no statement and opens without an error.
    let rows = page_versions(&library, page.id).unwrap();
    assert_eq!(rows.iter().map(|r| r.sentences).collect::<Vec<_>>(), [0, 1]);
    let read = page_version(&library, empty.id).unwrap();
    assert!(read.overview.sentences.is_empty());
    assert!(read.sources.is_empty());
}

#[test]
fn a_stale_page_with_a_writer_is_being_written() {
    let (_dir, mut library) = library();
    with_writer(&mut library);
    let (project, _, _) = project(&mut library);
    let mut citations = Citations::new();
    let (_, status) = trama_core::knowledge::views::pages::overview(
        &library,
        &mut citations,
        PageSubject::Project,
        project,
    )
    .unwrap();
    assert_eq!(status, overview_status::WRITING);
}
