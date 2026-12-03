//! The user chooses the model of a task (`Library::choose_task_model`, #229): choosing
//! the extraction model also starts the curator's backlog, in the same transaction.

mod common;

use std::sync::{Arc, Mutex};

use common::library;
use trama_core::storage::{CatalogEntry, Id, Library, ModelTask, NewProvider, setting_key};

/// A library with a provider that lists one model, `cheap`, and a meeting recorded
/// before the curator when `phase_1` (the backlog of a library upgraded from 0.1.0).
fn backlog_library(phase_1: bool) -> (tempfile::TempDir, Library, Id, Option<Id>) {
    let (dir, _clock, mut library) = library();
    let meeting = phase_1.then(|| {
        let meeting = library.create_meeting("it", 1_000).unwrap().id;
        // Sources created before `curator.since` are the backlog.
        let since = library.now() + 1;
        library
            .set_setting(setting_key::CURATOR_SINCE, &since.to_string())
            .unwrap();
        meeting
    });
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
            &[CatalogEntry {
                model_id: "cheap".into(),
                limits: Default::default(),
            }],
        )
        .unwrap();
    (dir, library, provider.id, meeting)
}

#[test]
fn choosing_the_extraction_model_starts_a_backlog_that_never_started() {
    let (_dir, mut library, provider, meeting) = backlog_library(true);
    assert_eq!(library.next_backlog_source().unwrap(), None);

    // Other tasks, and leaving `extraction` without a model, start nothing.
    for (task, choice) in [
        (ModelTask::Summary, Some((provider, "cheap"))),
        (ModelTask::PageWriting, Some((provider, "cheap"))),
        (ModelTask::Extraction, None),
    ] {
        assert!(!library.choose_task_model(task, choice).unwrap());
        assert!(!library.curator_backlog_ready().unwrap());
    }

    let cheap = Some((provider, "cheap"));
    assert!(
        library
            .choose_task_model(ModelTask::Extraction, cheap)
            .unwrap()
    );
    assert!(library.curator_backlog().unwrap().started);
    assert_eq!(library.next_backlog_source().unwrap(), meeting);
    // The welcome is not shown any more, and choosing again changes nothing.
    assert!(!library.needs_curator_welcome().unwrap());
    assert!(
        !library
            .choose_task_model(ModelTask::Extraction, cheap)
            .unwrap()
    );
    // Leaving the task without a model later does not stop the backlog: its jobs wait
    // for a model.
    library
        .choose_task_model(ModelTask::Extraction, None)
        .unwrap();
    assert!(library.curator_backlog_ready().unwrap());
}

#[test]
fn a_backlog_started_by_the_welcome_is_left_as_it_is() {
    let (_dir, mut library, provider, _) = backlog_library(true);
    library.set_curator_backlog_ready().unwrap();
    let cheap = Some((provider, "cheap"));
    assert!(
        !library
            .choose_task_model(ModelTask::Extraction, cheap)
            .unwrap()
    );
    assert!(library.curator_backlog_ready().unwrap());
}

#[test]
fn on_a_new_library_choosing_the_extraction_model_is_harmless() {
    let (_dir, mut library, provider, _) = backlog_library(false);
    let cheap = Some((provider, "cheap"));
    assert!(
        library
            .choose_task_model(ModelTask::Extraction, cheap)
            .unwrap()
    );
    let backlog = library.curator_backlog().unwrap();
    assert_eq!((backlog.total, backlog.remaining()), (0, 0));
    assert_eq!(library.next_backlog_source().unwrap(), None);
    // Nothing to read again either, and no pass is recorded.
    assert_eq!(library.next_backlog_reread().unwrap(), None);
    assert_eq!(
        library
            .setting(setting_key::CURATOR_BACKLOG_REREAD)
            .unwrap(),
        None
    );
    assert!(library.active_jobs().unwrap().is_empty());
}

/// B14: a model the library does not know is refused, and nothing else is written.
#[test]
fn a_refused_model_does_not_start_the_backlog() {
    let (_dir, mut library, provider, _) = backlog_library(true);
    assert!(
        library
            .choose_task_model(ModelTask::Extraction, Some((provider, "unknown")))
            .is_err()
    );
    assert!(!library.curator_backlog_ready().unwrap());
    assert!(library.task_model(ModelTask::Extraction).unwrap().is_none());
}

/// B14: when the backlog can't be started, the model is not chosen either, and no
/// knowledge event is published.
#[test]
fn a_backlog_that_cannot_start_leaves_the_model_unchosen() {
    let (_dir, mut library, provider, _) = backlog_library(true);
    rusqlite::Connection::open(library.root().join(trama_core::storage::DATABASE_FILE))
        .unwrap()
        .execute_batch(&format!(
            "CREATE TRIGGER test_refuse BEFORE INSERT ON setting
             WHEN NEW.key = '{}'
             BEGIN SELECT RAISE(ABORT, 'refused by the test'); END;",
            setting_key::CURATOR_BACKLOG_READY
        ))
        .unwrap();
    let events = Arc::new(Mutex::new(Vec::new()));
    let observed = Arc::clone(&events);
    library
        .observe_knowledge(move |_, kinds| observed.lock().unwrap().push(kinds))
        .unwrap();

    assert!(
        library
            .choose_task_model(ModelTask::Extraction, Some((provider, "cheap")))
            .is_err()
    );
    assert!(library.task_model(ModelTask::Extraction).unwrap().is_none());
    assert!(!library.curator_backlog_ready().unwrap());
    assert!(events.lock().unwrap().is_empty());
}
