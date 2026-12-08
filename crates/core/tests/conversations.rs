//! Conversations with Trama, kept (#432): a question and its answer written and read back,
//! a follow-up, deleting one, what a source deleted for good takes with it, and a backup
//! that holds them. Synthetic data only.

mod common;

use common::knowledge::meeting;
use common::{MINUTE, ManualClock};
use tempfile::TempDir;
use trama_core::storage::*;

fn open(dir: &TempDir, backups: &TempDir, clock: &ManualClock) -> Library {
    Library::open_with(
        dir.path(),
        OpenOptions::new()
            .clock(Box::new(clock.clone()))
            .backups(backups.path()),
    )
    .unwrap()
}

fn cite(source: Id, at_ms: i64) -> NewTurnCitation {
    NewTurnCitation {
        source_id: source,
        at_ms: Some(at_ms),
        char_start: None,
        char_end: None,
        item_id: None,
    }
}

fn sentence(text: &str, citations: Vec<NewTurnCitation>) -> NewTurnSentence {
    NewTurnSentence {
        text: text.to_owned(),
        citations,
    }
}

fn turn(question: &str, sentences: Vec<NewTurnSentence>) -> NewTurn {
    NewTurn {
        question: question.to_owned(),
        answered: !sentences.is_empty(),
        sentences,
        left_out: 1,
        items_given: 2,
        passages_given: 5,
        searched_by_meaning: true,
        provider_id: None,
        model_id: Some("answer-model".into()),
        prompt_version: Some("answer-v1".into()),
    }
}

struct Setup {
    _dir: TempDir,
    backups: TempDir,
    clock: ManualClock,
    library: Library,
    kickoff: Id,
    review: Id,
}

fn setup() -> Setup {
    let dir = TempDir::new().unwrap();
    let backups = TempDir::new().unwrap();
    let clock = ManualClock::new();
    let mut library = open(&dir, &backups, &clock);
    let (kickoff, _) = meeting(&mut library, &["We agreed to move the launch to May."]);
    let (review, _) = meeting(&mut library, &["The launch date is confirmed."]);
    Setup {
        _dir: dir,
        backups,
        clock,
        library,
        kickoff,
        review,
    }
}

#[test]
fn a_conversation_is_kept_with_its_turns_in_order() {
    let mut s = setup();
    let (conversation, first) = s
        .library
        .start_conversation(
            None,
            &turn(
                "  When is   the launch?  ",
                vec![
                    sentence("The launch moved to May.", vec![cite(s.kickoff, 60_000)]),
                    sentence(
                        "The date was confirmed later.",
                        vec![cite(s.review, 60_000), cite(s.kickoff, 60_000)],
                    ),
                ],
            ),
        )
        .unwrap();
    assert_eq!(conversation.title, "When is the launch?");
    assert_eq!(conversation.scope_project_id, None);
    assert_eq!(first.position, 1);
    assert_eq!(first.question, "When is   the launch?");
    assert_eq!(first.sentences.len(), 2);
    assert_eq!(first.sentences[1].citations[0].source_id, s.review);
    assert_eq!(first.sentences[1].citations[1].at_ms, Some(60_000));
    assert_eq!(
        (first.left_out, first.items_given, first.passages_given),
        (1, 2, 5)
    );
    assert!(first.searched_by_meaning);
    assert_eq!(first.model_id.as_deref(), Some("answer-model"));

    s.clock.advance(MINUTE);
    let second = s
        .library
        .add_turn(conversation.id, &turn("And who decided it?", Vec::new()))
        .unwrap();
    assert_eq!(second.position, 2);
    assert!(!second.answered);

    let turns = s.library.turns(conversation.id).unwrap();
    let questions: Vec<&str> = turns.iter().map(|t| t.question.as_str()).collect();
    assert_eq!(questions, ["When is   the launch?", "And who decided it?"]);
    // The conversation with the latest question comes first.
    let (other, _) = s
        .library
        .start_conversation(None, &turn("What is the budget?", Vec::new()))
        .unwrap();
    s.clock.advance(MINUTE);
    s.library
        .add_turn(conversation.id, &turn("Is it final?", Vec::new()))
        .unwrap();
    let ids: Vec<Id> = s
        .library
        .conversations()
        .unwrap()
        .iter()
        .map(|c| c.id)
        .collect();
    assert_eq!(ids, [conversation.id, other.id]);
}

#[test]
fn a_long_question_is_cut_for_the_title_and_an_empty_one_is_refused() {
    let mut s = setup();
    let long = "word ".repeat(100);
    let (conversation, _) = s
        .library
        .start_conversation(None, &turn(&long, Vec::new()))
        .unwrap();
    assert_eq!(
        conversation.title.chars().count(),
        CONVERSATION_TITLE_CHARS + 1
    );
    assert!(conversation.title.ends_with('…'));
    assert!(
        s.library
            .start_conversation(None, &turn("   ", Vec::new()))
            .is_err()
    );
    // A sentence without a citation is not an answer to keep.
    let uncited = turn("When?", vec![sentence("In May.", Vec::new())]);
    assert!(s.library.add_turn(conversation.id, &uncited).is_err());
    assert_eq!(s.library.turns(conversation.id).unwrap().len(), 1);
}

#[test]
fn deleting_a_conversation_takes_everything_of_it() {
    let mut s = setup();
    let (conversation, _) = s
        .library
        .start_conversation(
            None,
            &turn(
                "When is the launch?",
                vec![sentence("In May.", vec![cite(s.kickoff, 60_000)])],
            ),
        )
        .unwrap();
    s.library.delete_conversation(conversation.id).unwrap();
    assert!(s.library.conversation(conversation.id).unwrap().is_none());
    assert!(s.library.turns(conversation.id).unwrap().is_empty());
    assert!(s.library.conversations().unwrap().is_empty());
    assert!(matches!(
        s.library.delete_conversation(conversation.id),
        Err(StorageError::NotFound { .. })
    ));
}

#[test]
fn a_source_deleted_for_good_takes_the_sentences_it_alone_supports() {
    let mut s = setup();
    let (conversation, _) = s
        .library
        .start_conversation(
            None,
            &turn(
                "When is the launch?",
                vec![
                    sentence("The launch moved to May.", vec![cite(s.kickoff, 60_000)]),
                    sentence(
                        "The date was confirmed.",
                        vec![cite(s.kickoff, 60_000), cite(s.review, 60_000)],
                    ),
                ],
            ),
        )
        .unwrap();

    // In the trash, nothing changes: it can come back.
    s.library.trash(s.kickoff).unwrap();
    let turns = s.library.turns(conversation.id).unwrap();
    assert_eq!(turns[0].sentences.len(), 2);

    s.library.delete_for_good(s.kickoff).unwrap();
    let turns = s.library.turns(conversation.id).unwrap();
    assert_eq!(turns[0].question, "When is the launch?");
    assert_eq!(turns[0].sentences.len(), 1);
    assert_eq!(turns[0].sentences[0].text, "The date was confirmed.");
    let cited: Vec<Id> = turns[0].sentences[0]
        .citations
        .iter()
        .map(|c| c.source_id)
        .collect();
    assert_eq!(cited, [s.review]);
}

#[test]
fn a_backup_holds_the_conversations_and_a_restore_brings_them_back() {
    let mut s = setup();
    let (conversation, _) = s
        .library
        .start_conversation(
            None,
            &turn(
                "When is the launch?",
                vec![sentence("In May.", vec![cite(s.kickoff, 60_000)])],
            ),
        )
        .unwrap();
    let backup = s
        .library
        .prepare_backup(BackupReason::Manual)
        .unwrap()
        .write(s.backups.path())
        .unwrap();
    s.clock.advance(MINUTE);
    s.library.delete_conversation(conversation.id).unwrap();

    let name = backup
        .path
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    s.library.restore_backup(s.backups.path(), &name).unwrap();
    let turns = s.library.turns(conversation.id).unwrap();
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0].sentences[0].citations[0].source_id, s.kickoff);
}
