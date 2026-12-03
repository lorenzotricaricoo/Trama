//! The Projects and People lists and the page of a project or a person, as the core's read
//! models give them (#230; moved from the desktop shell).

use serde_json::{Value, json};

use trama_core::knowledge::edits;
use trama_core::knowledge::views::lists::{person_rows, project_rows};
use trama_core::knowledge::views::pages::{person_page, project_page};
use trama_core::storage::{
    Actor, EvidenceRole, Fields, Id, Library, NewChange, NewEvidence, NewSegment, Role, SourceKind,
    TargetKind, Version,
};

fn is_meeting(library: &Library, id: Id) -> bool {
    library
        .source(id)
        .is_ok_and(|s| s.kind == SourceKind::Meeting)
}

fn fields(value: Value) -> Fields {
    match value {
        Value::Object(map) => map,
        _ => panic!("fields are an object"),
    }
}

fn create(library: &mut Library, kind: TargetKind, values: Value) -> Id {
    library
        .apply_change(NewChange::create(Actor::User, kind, fields(values)))
        .unwrap()
        .applied()
        .unwrap()
        .target_id
}

/// A meeting transcribed into the given lines, one second apart, with its version.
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

fn assign(library: &mut Library, source: Id, project: Id) {
    library
        .apply_change(NewChange::assign(Actor::User, source, project, None))
        .unwrap();
}

#[test]
fn a_citation_opens_the_meeting_at_the_minute() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut library = Library::open(dir.path()).unwrap();
    let atlas = create(
        &mut library,
        TargetKind::Project,
        json!({"name": "Atlas", "icon": "globe-hemisphere-west", "color": "pc1"}),
    );
    let (kickoff, version) = meeting(&mut library, &["Hello", "We go with OAuth"]);
    assign(&mut library, kickoff, atlas);
    let evidence = said(&library, &version, 1, EvidenceRole::Opened);
    library
        .apply_change(
            NewChange::create(
                Actor::Curator,
                TargetKind::Item,
                fields(json!({"kind": "decision", "text": "OAuth for the SSO",
                              "project_id": atlas.to_string()})),
            )
            .with_evidence(vec![evidence]),
        )
        .unwrap();

    let page = project_page(&library, atlas).unwrap();
    assert_eq!(page.project.name, "Atlas");
    assert_eq!(page.project.color, Some("pc1"));
    assert_eq!(page.sources.len(), 1);
    assert!(is_meeting(&library, kickoff));
    let decision = &page.items[0];
    assert_eq!(decision.kind, "decision");
    assert_eq!(decision.state, "active");
    assert_eq!(decision.citations.len(), 1);
    assert_eq!(decision.citations[0].source_id, kickoff.to_string());
    assert_eq!(decision.citations[0].at_ms, Some(120_000));
    assert_eq!(decision.citations[0].quote, "We go with OAuth");

    let rows = project_rows(&library).unwrap();
    assert_eq!(rows[0].decisions, 1);
    assert_eq!(rows[0].sources, 1);
    assert_eq!(rows[0].open_actions, 0);
}

#[test]
fn the_people_of_a_project_own_its_actions_or_are_mentioned() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut library = Library::open(dir.path()).unwrap();
    let atlas = create(&mut library, TargetKind::Project, json!({"name": "Atlas"}));
    let (call, version) = meeting(&mut library, &["Giulia sends the keys", "Marco joins"]);
    assign(&mut library, call, atlas);
    let giulia = create(
        &mut library,
        TargetKind::Person,
        json!({"name": "Giulia Rossi", "role": "Acme"}),
    );
    let marco = library
        .apply_change(
            NewChange::create(
                Actor::Curator,
                TargetKind::Person,
                fields(json!({"name": "Marco Bassi"})),
            )
            .with_evidence(vec![said(&library, &version, 1, EvidenceRole::Mentioned)]),
        )
        .unwrap()
        .applied()
        .unwrap()
        .target_id;
    create(
        &mut library,
        TargetKind::Person,
        json!({"name": "Unrelated"}),
    );
    library
        .apply_change(
            NewChange::create(
                Actor::Curator,
                TargetKind::Item,
                fields(json!({"kind": "action", "text": "Send the keys",
                              "project_id": atlas.to_string(),
                              "owner_id": giulia.to_string()})),
            )
            .with_evidence(vec![said(&library, &version, 0, EvidenceRole::Opened)]),
        )
        .unwrap();

    let page = project_page(&library, atlas).unwrap();
    let names: Vec<_> = page.people.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["Giulia Rossi", "Marco Bassi"]);
    assert_eq!(page.items[0].owner_id, Some(giulia.to_string()));
    assert_eq!(page.people[1].id, marco.to_string());
    assert_eq!(project_rows(&library).unwrap()[0].open_actions, 1);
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

/// One more quote that mentions a person.
fn mention(library: &mut Library, person: Id, quote: NewEvidence) {
    library
        .apply_change(
            NewChange::update(
                Actor::Curator,
                TargetKind::Person,
                person,
                fields(json!({ "role": "Acme" })),
            )
            .with_evidence(vec![quote]),
        )
        .unwrap();
}

#[test]
fn a_person_mentioned_in_two_projects_shows_both() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut library = Library::open(dir.path()).unwrap();
    let atlas = create(&mut library, TargetKind::Project, json!({"name": "Atlas"}));
    let hosting = create(
        &mut library,
        TargetKind::Project,
        json!({"name": "Hosting move"}),
    );
    let (kickoff, v1) = meeting(&mut library, &["Hi", "Giulia has the keys"]);
    assign(&mut library, kickoff, atlas);
    let (review, v2) = meeting(&mut library, &["Giulia moves the servers"]);
    assign(&mut library, review, hosting);

    let quote = said(&library, &v1, 1, EvidenceRole::Mentioned);
    let giulia = mentioned(&mut library, "Giulia Rossi", quote);
    let quote = said(&library, &v2, 0, EvidenceRole::Mentioned);
    mention(&mut library, giulia, quote);

    let page = person_page(&library, giulia).unwrap();
    let projects: Vec<_> = page.projects.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(projects, ["Atlas", "Hosting move"]);
    assert_eq!(page.mentions.len(), 2);
    // The most recent meeting first, each at its minute.
    assert_eq!(page.mentions[0].source_id, review.to_string());
    assert_eq!(page.mentions[0].at_ms, Some(60_000));
    assert_eq!(page.mentions[1].source_id, kickoff.to_string());
    assert_eq!(page.mentions[1].at_ms, Some(120_000));
    assert_eq!(page.meetings, 2);
    assert_eq!(page.sources.len(), 2);

    let rows = person_rows(&library).unwrap();
    assert_eq!(rows.len(), 1, "the user is not listed without a name");
    assert_eq!(rows[0].person.name, "Giulia Rossi");
    assert_eq!(rows[0].mentions, 2);

    // With a name (Settings › Profile) the user is listed first, like anyone else.
    let me = library.me().unwrap().id;
    edits::update_person(&mut library, me, Some("Sara Conti"), None).unwrap();
    let rows = person_rows(&library).unwrap();
    let names: Vec<_> = rows.iter().map(|r| r.person.name.as_str()).collect();
    assert_eq!(names, ["Sara Conti", "Giulia Rossi"]);
    assert!(rows[0].person.is_me);
}

#[test]
fn the_page_of_a_person_lists_their_actions_with_their_project() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut library = Library::open(dir.path()).unwrap();
    let atlas = create(&mut library, TargetKind::Project, json!({"name": "Atlas"}));
    let (call, version) = meeting(&mut library, &["Marco sends the spec"]);
    assign(&mut library, call, atlas);
    let marco = create(&mut library, TargetKind::Person, json!({"name": "Marco"}));
    library
        .apply_change(
            NewChange::create(
                Actor::Curator,
                TargetKind::Item,
                fields(json!({"kind": "action", "text": "Send the spec",
                              "project_id": atlas.to_string(),
                              "owner_id": marco.to_string()})),
            )
            .with_evidence(vec![said(&library, &version, 0, EvidenceRole::Opened)]),
        )
        .unwrap();

    let page = person_page(&library, marco).unwrap();
    assert_eq!(page.actions.len(), 1);
    assert_eq!(page.actions[0].project_id, Some(atlas.to_string()));
    assert_eq!(page.actions[0].citations[0].at_ms, Some(60_000));
    assert_eq!(page.projects[0].name, "Atlas");
    assert!(page.mentions.is_empty());
    assert_eq!(page.meetings, 1);
    assert_eq!(person_rows(&library).unwrap()[0].open_actions, 1);
    assert!(person_page(&library, Id::now_v7()).is_err());
}

/// ADR 0010: the curator records every item, most of them below the threshold. The
/// pages mark those, and the counts leave them out.
#[test]
fn less_certain_items_are_marked_and_left_out_of_the_counts() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut library = Library::open(dir.path()).unwrap();
    let atlas = create(&mut library, TargetKind::Project, json!({"name": "Atlas"}));
    let (call, version) = meeting(&mut library, &["Marco sends the spec"]);
    assign(&mut library, call, atlas);
    let marco = create(&mut library, TargetKind::Person, json!({"name": "Marco"}));
    let run = library
        .start_curation(version.id, None, "claude-haiku-5-5", "test")
        .unwrap()
        .id;
    let mut item = |kind: &str, text: &str, confidence: f64| {
        let mut values = json!({"kind": kind, "text": text, "project_id": atlas.to_string()});
        if kind == "action" {
            values["owner_id"] = json!(marco.to_string());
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
    };
    let sure = item("action", "Send the spec", 0.9);
    let unsure = item("action", "Maybe call the vendor", 0.5);
    item("decision", "Perhaps move the launch", 0.3);

    let page = project_page(&library, atlas).unwrap();
    let confident = |id: Id| {
        page.items
            .iter()
            .find(|i| i.id == id.to_string())
            .unwrap()
            .confident
    };
    assert!(confident(sure));
    assert!(!confident(unsure));
    let row = &project_rows(&library).unwrap()[0];
    assert_eq!((row.decisions, row.open_actions), (0, 1));

    let person = person_page(&library, marco).unwrap();
    assert_eq!(person.actions.iter().filter(|a| a.confident).count(), 1);
    let marco_row = person_rows(&library)
        .unwrap()
        .into_iter()
        .find(|r| r.person.id == marco.to_string())
        .unwrap();
    assert_eq!(marco_row.open_actions, 1);
}

/// The merge rules are the core's (`crates/core/tests/edits.rs`); here, how the pages
/// and the list read a merged project.
#[test]
fn a_merged_project_reads_as_the_one_it_went_into() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut library = Library::open(dir.path()).unwrap();
    let atlas = create(
        &mut library,
        TargetKind::Project,
        json!({"name": "Atlas", "aliases": ["Portal"]}),
    );
    let sso = create(
        &mut library,
        TargetKind::Project,
        json!({"name": "SSO login", "aliases": ["Login"]}),
    );
    let (kickoff, _) = meeting(&mut library, &["Hello"]);
    assign(&mut library, kickoff, sso);
    create(
        &mut library,
        TargetKind::Item,
        json!({"kind": "requirement", "text": "Company SSO only", "project_id": sso.to_string()}),
    );

    let merge = edits::merge_project(&mut library, sso, atlas).unwrap();
    let page = project_page(&library, sso).unwrap();
    assert_eq!(page.project.id, atlas.to_string());
    assert_eq!(page.project.aliases, ["Login", "Portal", "SSO login"]);
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.sources.len(), 1);
    assert_eq!(page.sources[0].id, kickoff.to_string());
    let rows = project_rows(&library).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].project.id, atlas.to_string());
    assert_eq!(rows[0].sources, 1);

    library.undo_change(merge.id).unwrap();
    assert_eq!(project_rows(&library).unwrap().len(), 2);
    assert_eq!(
        project_page(&library, sso).unwrap().project.id,
        sso.to_string()
    );
}

/// The same for a merged person.
#[test]
fn a_merged_person_reads_as_the_one_they_went_into() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut library = Library::open(dir.path()).unwrap();
    let (call, version) = meeting(&mut library, &["Giulia agrees", "G. Rossi objects"]);
    let quote = said(&library, &version, 0, EvidenceRole::Mentioned);
    let giulia = mentioned(&mut library, "Giulia Rossi", quote);
    let quote = said(&library, &version, 1, EvidenceRole::Mentioned);
    let short = mentioned(&mut library, "G. Rossi", quote);

    let merge = edits::merge_person(&mut library, short, giulia).unwrap();
    let page = person_page(&library, short).unwrap();
    assert_eq!(page.person.id, giulia.to_string());
    assert_eq!(page.person.aliases, ["G. Rossi"]);
    assert_eq!(page.mentions.len(), 2);
    assert_eq!(page.sources.len(), 1);
    assert_eq!(page.sources[0].id, call.to_string());
    let rows = person_rows(&library).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].person.id, giulia.to_string());
    assert_eq!(rows[0].mentions, 2);

    library.undo_change(merge.id).unwrap();
    assert_eq!(person_rows(&library).unwrap().len(), 2);
    assert_eq!(person_page(&library, giulia).unwrap().mentions.len(), 1);
}
