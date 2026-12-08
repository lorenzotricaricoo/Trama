//! Answering a question (#432) on a library: what is gathered for it, in its scope, and an
//! answer through a fake provider on localhost whose citations open the meeting at the
//! minute. Synthetic data only; no real provider is called.

mod common;

use common::http::MockServer;
use common::knowledge::{fields, meeting, named_project, said};
use common::library;
use common::llm::{chat, config, context_window, mock_provider};
use serde_json::{Value, json};
use trama_core::answer::{self, Question, Scope};
use trama_core::providers::{self, MemorySecrets};
use trama_core::storage::*;

const KEY: &str = "sk-test-answer-0123";
const MODEL: &str = "answer-model";

struct Setup {
    library: Library,
    atlas: Id,
    kickoff: Id,
    other: Id,
    decision: Id,
}

/// Atlas's kick-off, where the launch moved to May, and a meeting of no project that
/// also speaks of a launch.
fn setup() -> (tempfile::TempDir, Setup) {
    let (dir, _clock, mut library) = library();
    let atlas = named_project(&mut library, "Atlas");
    let (kickoff, version) = meeting(
        &mut library,
        &[
            "Good morning, let us start with the plan.",
            "We agreed to move the launch to May.",
            "The budget stays at ten thousand.",
        ],
    );
    library
        .apply_change(NewChange::assign(Actor::User, kickoff, atlas, None))
        .unwrap();
    let (other, _) = meeting(&mut library, &["The bakery launch is in June."]);
    let evidence = said(&library, &version, 1, EvidenceRole::Opened);
    let decision = library
        .apply_change(
            NewChange::create(
                Actor::User,
                TargetKind::Item,
                fields(json!({
                    "kind": "decision",
                    "text": "The launch moves to May",
                    "project_id": atlas.to_string(),
                })),
            )
            .with_evidence(vec![evidence]),
        )
        .unwrap()
        .applied()
        .unwrap()
        .target_id;
    (
        dir,
        Setup {
            library,
            atlas,
            kickoff,
            other,
            decision,
        },
    )
}

fn question(text: &str, scope: Scope) -> Question {
    Question {
        text: text.to_owned(),
        scope,
        earlier: Vec::new(),
    }
}

#[test]
fn a_question_gathers_items_and_the_passages_around_its_words() {
    let (_dir, setup) = setup();
    let gathered = answer::gather(
        &setup.library,
        &question("When is the launch?", Scope::Everything),
    )
    .unwrap();
    assert_eq!(gathered.items.len(), 1);
    let item = &gathered.items[0];
    assert_eq!(item.id, setup.decision.to_string());
    assert_eq!(item.project.as_deref(), Some("Atlas"));
    let place = item.place.as_ref().unwrap();
    assert_eq!(place.source_id, setup.kickoff.to_string());
    assert_eq!(place.at_ms, Some(120_000));

    let kickoff = gathered
        .passages
        .iter()
        .find(|passage| passage.place.source_id == setup.kickoff.to_string())
        .expect("a passage of the kick-off");
    // The hit's line with the lines around it, each with its minute and speaker.
    assert_eq!(kickoff.place.at_ms, Some(120_000));
    assert!(
        kickoff
            .text
            .contains("[02:00] others: We agreed to move the launch to May.")
    );
    assert!(kickoff.text.contains("The budget stays at ten thousand."));
    assert!(
        gathered
            .passages
            .iter()
            .any(|passage| passage.place.source_id == setup.other.to_string())
    );
    // One passage per stretch of a meeting, not one per line found.
    let of_kickoff = gathered
        .passages
        .iter()
        .filter(|passage| passage.place.source_id == setup.kickoff.to_string())
        .count();
    assert_eq!(of_kickoff, 1);
    assert!(gathered.sources.contains_key(&setup.kickoff.to_string()));
}

#[test]
fn a_project_scope_keeps_its_sources_and_items_only() {
    let (_dir, setup) = setup();
    let gathered = answer::gather(
        &setup.library,
        &question("When is the launch?", Scope::Project(setup.atlas)),
    )
    .unwrap();
    assert_eq!(gathered.items.len(), 1);
    assert!(
        gathered
            .passages
            .iter()
            .all(|passage| passage.place.source_id == setup.kickoff.to_string())
    );
}

#[test]
fn nothing_found_asks_no_model() {
    let (_dir, mut setup) = setup();
    let server = MockServer::start();
    let secrets = MemorySecrets::new();
    let provider = mock_provider(
        &mut setup.library,
        &secrets,
        &server,
        KEY,
        &[MODEL],
        context_window(32_000),
    );
    setup
        .library
        .set_task_model(ModelTask::PageWriting, provider.id, MODEL)
        .unwrap();
    let model =
        providers::task_client(&setup.library, &secrets, ModelTask::PageWriting, config()).unwrap();
    let q = question("zebra quokka", Scope::Everything);
    let gathered = answer::gather(&setup.library, &q).unwrap();
    assert!(gathered.is_empty());
    let answer = answer::ask(&model, &q, &gathered).unwrap();
    assert!(!answer.answered);
    assert_eq!((answer.items_given, answer.passages_given), (0, 0));
    assert!(server.requests().is_empty());
}

#[test]
fn an_answer_cites_the_meeting_at_the_minute() {
    let (_dir, mut setup) = setup();
    let server = MockServer::start();
    let secrets = MemorySecrets::new();
    let provider = mock_provider(
        &mut setup.library,
        &secrets,
        &server,
        KEY,
        &[MODEL],
        context_window(32_000),
    );
    setup
        .library
        .set_task_model(ModelTask::PageWriting, provider.id, MODEL)
        .unwrap();
    let model =
        providers::task_client(&setup.library, &secrets, ModelTask::PageWriting, config()).unwrap();
    let q = question("When is the launch?", Scope::Project(setup.atlas));
    let gathered = answer::gather(&setup.library, &q).unwrap();
    server.push(chat(&json!({
        "answered": true,
        "sentences": [
            {"text": "The launch moved to May.", "citations": ["i1", "p1"]},
            {"text": "It will be a big party.", "citations": ["p7"]},
        ],
    })));
    let answer = answer::ask(&model, &q, &gathered).unwrap();

    assert!(answer.answered);
    assert_eq!(answer.sentences.len(), 1);
    assert_eq!(answer.left_out, vec!["It will be a big party."]);
    assert_eq!(answer.sources.len(), 1);
    assert_eq!(answer.sources[0].id, setup.kickoff.to_string());
    let citations = &answer.sentences[0].citations;
    // The item and the passage are both said at 02:00 of the kick-off.
    assert!(citations.iter().all(|citation| citation.source == 1));
    assert!(
        citations
            .iter()
            .all(|citation| citation.at_ms == Some(120_000))
    );
    assert_eq!(
        citations[0].item_id.as_deref(),
        Some(setup.decision.to_string().as_str())
    );

    // The model read labels and the text, never the library's ids.
    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    let body = requests[0].json();
    assert_eq!(body["response_format"]["json_schema"]["name"], "answer");
    let messages = body["messages"].as_array().unwrap();
    let user: Value = serde_json::from_str(messages[1]["content"].as_str().unwrap()).unwrap();
    assert_eq!(user["question"], "When is the launch?");
    assert_eq!(user["items"][0]["id"], "i1");
    assert_eq!(user["items"][0]["text"], "The launch moves to May");
    assert_eq!(user["passages"][0]["id"], "p1");
    let sent = messages[1]["content"].as_str().unwrap();
    assert!(!sent.contains(&setup.decision.to_string()));
    assert!(!sent.contains(&setup.kickoff.to_string()));
}

#[test]
fn a_reply_citing_only_labels_not_given_is_asked_again_once() {
    let (_dir, mut setup) = setup();
    let server = MockServer::start();
    let secrets = MemorySecrets::new();
    let provider = mock_provider(
        &mut setup.library,
        &secrets,
        &server,
        KEY,
        &[MODEL],
        context_window(32_000),
    );
    setup
        .library
        .set_task_model(ModelTask::PageWriting, provider.id, MODEL)
        .unwrap();
    let model =
        providers::task_client(&setup.library, &secrets, ModelTask::PageWriting, config()).unwrap();
    let q = question("When is the launch?", Scope::Everything);
    let gathered = answer::gather(&setup.library, &q).unwrap();
    let wrong = json!({
        "answered": true,
        "sentences": [{"text": "The launch moved to May.", "citations": ["S1"]}],
    });
    let right = json!({
        "answered": true,
        "sentences": [{"text": "The launch moved to May.", "citations": ["i1"]}],
    });
    server.push(chat(&wrong));
    server.push(chat(&right));
    let answer = answer::ask(&model, &q, &gathered).unwrap();
    assert!(answer.answered);
    assert_eq!(server.requests().len(), 2);
}
