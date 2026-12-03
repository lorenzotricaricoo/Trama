//! What the command bar finds in the knowledge, as the core's read model gives it (#230;
//! moved from the desktop shell).

use serde_json::{Value, json};

use trama_core::knowledge::views::search::{ItemPlace, knowledge_hits};
use trama_core::storage::{Actor, ChangeOutcome, Fields, Id, Library, NewChange, TargetKind};

fn create(library: &mut Library, kind: TargetKind, values: Value) -> Id {
    let Value::Object(fields) = values else {
        panic!("fields are an object");
    };
    let fields: Fields = fields;
    match library
        .apply_change(NewChange::create(Actor::User, kind, fields))
        .unwrap()
    {
        ChangeOutcome::Applied(change) => change.target_id,
        ChangeOutcome::Skipped(reason) => panic!("skipped: {reason:?}"),
    }
}

#[test]
fn each_item_opens_where_it_is_shown() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut library = Library::open(dir.path()).unwrap();
    let note = library
        .create_note("Weekly", "Budget: si decide il budget del lancio.")
        .unwrap();
    let version = library.current_version(note.id).unwrap().unwrap();
    let atlas = create(
        &mut library,
        TargetKind::Project,
        json!({"name": "Atlas", "aliases": ["ATL"]}),
    );
    let sara = create(
        &mut library,
        TargetKind::Person,
        json!({"name": "Sara Neri", "aliases": ["Sarina"]}),
    );
    let in_project = create(
        &mut library,
        TargetKind::Item,
        json!({"kind": "decision", "text": "Budget del lancio approvato", "project_id": atlas.to_string()}),
    );
    let owned = create(
        &mut library,
        TargetKind::Item,
        json!({"kind": "action", "text": "Budget da rivedere", "owner_id": sara.to_string()}),
    );
    let quoted = library
        .apply_change(
            NewChange::create(
                Actor::User,
                TargetKind::Item,
                json!({"kind": "requirement", "text": "Budget sotto la soglia"})
                    .as_object()
                    .unwrap()
                    .clone(),
            )
            .with_evidence(vec![trama_core::storage::NewEvidence {
                role: trama_core::storage::EvidenceRole::Opened,
                version_id: version.id,
                segment_id: None,
                recording_note_id: None,
                char_start: Some(0),
                char_end: Some(6),
                quote: "Budget".into(),
            }]),
        )
        .unwrap()
        .applied()
        .unwrap()
        .target_id;
    create(
        &mut library,
        TargetKind::Item,
        json!({"kind": "open_question", "text": "Budget senza fonte?"}),
    );

    let results = library.search_knowledge("budget", 10).unwrap();
    let payload = knowledge_hits(&library, &results).unwrap();
    let opens = |id: Id| {
        payload
            .items
            .iter()
            .find(|hit| hit.item.id == id.to_string())
            .map(|hit| hit.opens.clone())
    };
    assert_eq!(
        opens(in_project),
        Some(ItemPlace::Project {
            id: atlas.to_string()
        })
    );
    assert_eq!(
        opens(owned),
        Some(ItemPlace::Person {
            id: sara.to_string()
        })
    );
    match opens(quoted) {
        Some(ItemPlace::Source { source, citation }) => {
            assert_eq!(source.id, note.id.to_string());
            assert_eq!(citation.char_start, Some(0));
        }
        other => panic!("unexpected place {other:?}"),
    }
    assert_eq!(payload.items.len(), 3, "an item nothing shows is left out");
    let item = payload
        .items
        .iter()
        .find(|hit| hit.item.id == in_project.to_string())
        .unwrap();
    assert_eq!(item.project.as_ref().unwrap().name, "Atlas");

    let people = knowledge_hits(&library, &library.search_knowledge("sarina", 10).unwrap())
        .unwrap()
        .people;
    assert_eq!(people[0].person.name, "Sara Neri");
    assert_eq!(people[0].field, "alias");
    let json = serde_json::to_value(&payload).unwrap();
    let pages: Vec<&str> = json["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|hit| hit["opens"]["page"].as_str().unwrap())
        .collect();
    assert!(pages.contains(&"project") && pages.contains(&"person"));
    assert!(pages.contains(&"source"));
}

/// ADR 0010: search finds every item, the less certain ones too, with the same mark
/// the lists read.
#[test]
fn search_finds_the_less_certain_items_and_marks_them() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut library = Library::open(dir.path()).unwrap();
    let meeting = library.create_meeting("it", 1_000).unwrap();
    let version = library
        .complete_transcription(
            meeting.id,
            "test",
            &[trama_core::storage::NewSegment {
                role: trama_core::storage::Role::Others,
                start_ms: 0,
                end_ms: 900,
                text: "Forse rivediamo il budget".into(),
            }],
        )
        .unwrap();
    let run = library
        .start_curation(version.id, None, "claude-haiku-5-5", "test")
        .unwrap()
        .id;
    let atlas = create(&mut library, TargetKind::Project, json!({"name": "Atlas"}));
    let mut item = |text: &str, confidence: f64| {
        let Value::Object(fields) =
            json!({"kind": "action", "text": text, "project_id": atlas.to_string()})
        else {
            unreachable!()
        };
        library
            .apply_change(
                NewChange::create(Actor::Curator, TargetKind::Item, fields)
                    .from_curation(run, confidence),
            )
            .unwrap()
            .applied()
            .unwrap()
            .target_id
    };
    let sure = item("Budget da approvare", 0.9);
    let unsure = item("Budget forse da rivedere", 0.4);
    let payload =
        knowledge_hits(&library, &library.search_knowledge("budget", 10).unwrap()).unwrap();
    let confident = |id: Id| {
        payload
            .items
            .iter()
            .find(|hit| hit.item.id == id.to_string())
            .map(|hit| hit.item.confident)
    };
    assert_eq!(confident(sure), Some(true));
    assert_eq!(confident(unsure), Some(false));
}
