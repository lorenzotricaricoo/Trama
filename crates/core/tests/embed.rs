//! The `embed` pass (#432) end to end: the runner, the pieces cut from invented sources,
//! and a fake provider on localhost whose vectors are made from the text (a deterministic
//! stand-in for an embedding model). No real provider is called.

mod common;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::events::Events;
use common::http::{MockServer, Recorded, Reply};
use common::llm::{config, mock_provider};
use common::{ManualClock, library};
use serde_json::json;
use tempfile::TempDir;
use trama_core::embed::{self, Embed, FAILURE_PAUSE_MS, Meaning};
use trama_core::jobs::{Runner, SharedLibrary, lock};
use trama_core::providers::{EMBEDDING_BATCH, MemorySecrets};
use trama_core::storage::*;

const KEY: &str = "sk-test-embed-0123";
const WAIT: Duration = Duration::from_secs(20);

/// Four numbers from the bytes of `text`: the same text, the same vector.
fn stand_in(text: &str) -> Vec<f32> {
    let mut vector = [1.0_f32; 4];
    for (i, byte) in text.bytes().enumerate() {
        vector[i % 4] += f32::from(byte) / 255.0;
    }
    vector.to_vec()
}

/// What the fake provider saw: the texts it embedded, and whether the library was
/// locked during any call.
#[derive(Default)]
struct Seen {
    texts: Mutex<Vec<String>>,
    calls: AtomicUsize,
    locked_during_a_call: AtomicBool,
}

struct Setup {
    _dir: TempDir,
    clock: ManualClock,
    library: SharedLibrary,
    secrets: Arc<MemorySecrets>,
    provider: Id,
}

impl Setup {
    fn new(server: &MockServer, chosen: bool) -> Self {
        let (dir, clock, mut library) = library();
        let secrets = Arc::new(MemorySecrets::new());
        let provider = mock_provider(
            &mut library,
            &secrets,
            server,
            KEY,
            &["embed-a", "embed-b"],
            ModelLimits::default(),
        )
        .id;
        if chosen {
            library
                .set_task_model(ModelTask::Embeddings, provider, "embed-a")
                .unwrap();
        }
        Self {
            _dir: dir,
            clock,
            library: Arc::new(Mutex::new(library)),
            secrets,
            provider,
        }
    }

    fn lib(&self) -> std::sync::MutexGuard<'_, Library> {
        lock(&self.library)
    }

    fn model(&self, model_id: &str) -> EmbeddingModel {
        EmbeddingModel {
            provider_id: self.provider,
            model_id: model_id.into(),
            dimensions: 4,
        }
    }

    /// Starts a runner with the `embed` handler alone and waits until it is idle.
    fn settle(&self) -> Events<trama_core::jobs::JobEvent> {
        let (sink, events) = Events::sink();
        let runner = Runner::start(
            Arc::clone(&self.library),
            vec![Arc::new(Embed::new(self.secrets.clone(), config()))],
            sink,
        );
        assert!(runner.wait_idle(WAIT), "the runner did not settle");
        runner.stop();
        events
    }

    fn embed_jobs(&self) -> Vec<Job> {
        let library = self.lib();
        library
            .active_jobs()
            .unwrap()
            .into_iter()
            .chain(library.last_pass(JobKind::Embed).unwrap())
            .filter(|job| job.kind == JobKind::Embed)
            .collect()
    }
}

fn server(seen: &Arc<Seen>, library: Arc<Mutex<Option<SharedLibrary>>>) -> MockServer {
    let seen = Arc::clone(seen);
    MockServer::start_with(move |request: &Recorded| {
        if let Some(library) = library.lock().unwrap().as_ref()
            && library.try_lock().is_err()
        {
            seen.locked_during_a_call.store(true, Ordering::SeqCst);
        }
        seen.calls.fetch_add(1, Ordering::SeqCst);
        let body = request.json();
        let texts: Vec<String> = body["input"]
            .as_array()
            .unwrap()
            .iter()
            .map(|text| text.as_str().unwrap().to_owned())
            .collect();
        let data: Vec<_> = texts
            .iter()
            .enumerate()
            .map(|(index, text)| json!({"index": index, "embedding": stand_in(text)}))
            .collect();
        seen.texts.lock().unwrap().extend(texts);
        Reply::json(
            200,
            json!({"data": data, "usage": {"prompt_tokens": 3, "total_tokens": 3}}).to_string(),
        )
    })
}

/// A setup on a fake provider that records what it embeds.
fn setup(chosen: bool) -> (Setup, Arc<Seen>, MockServer) {
    let seen = Arc::new(Seen::default());
    let slot = Arc::new(Mutex::new(None));
    let server = server(&seen, Arc::clone(&slot));
    let setup = Setup::new(&server, chosen);
    *slot.lock().unwrap() = Some(Arc::clone(&setup.library));
    (setup, seen, server)
}

/// A meeting with a transcript of `lines` and a note typed while recording.
fn meeting(library: &mut Library, lines: &[&str]) -> Id {
    let id = library.create_meeting("en", 1_000).unwrap().id;
    library
        .add_recording_note(id, 5_000, "Ask Marta about the stand")
        .unwrap();
    let segments: Vec<NewSegment> = lines
        .iter()
        .enumerate()
        .map(|(n, line)| NewSegment {
            role: Role::Others,
            start_ms: n as i64 * 10_000,
            end_ms: n as i64 * 10_000 + 9_000,
            text: (*line).into(),
        })
        .collect();
    library
        .complete_transcription(id, "fake-engine", &segments)
        .unwrap();
    id
}

#[test]
fn with_no_model_chosen_nothing_is_queued_nor_called() {
    let (setup, seen, _server) = setup(false);
    setup
        .lib()
        .create_note("Fair", "The stand at the fair is booked.")
        .unwrap();

    setup.settle();

    assert!(setup.embed_jobs().is_empty(), "no job row");
    assert_eq!(seen.calls.load(Ordering::SeqCst), 0);
    assert!(embed::progress(&setup.lib()).unwrap().is_none());
    assert_eq!(embed::search_model(&setup.lib()).unwrap(), None);
}

#[test]
fn the_library_is_cut_embedded_and_kept_up_to_date_without_the_lock_held_during_a_call() {
    let (setup, seen, _server) = setup(true);
    let long = "The stand at the fair is booked for three days. ".repeat(40);
    let note = setup.lib().create_note("Fair", &long).unwrap().id;
    let lines = ["We move the launch to May.", "Marta books the stand."];
    meeting(&mut setup.lib(), &lines);

    setup.settle();

    let model = setup.model("embed-a");
    let coverage = setup.lib().vector_coverage(&model).unwrap();
    assert!(coverage.complete(), "{coverage:?}");
    // The note's text in several stretches, the transcript in one, the note typed while
    // recording: every piece has its vector, each text embedded once.
    let note_pieces = setup.lib().pieces_of(PieceOwner::Source(note)).unwrap();
    assert!(note_pieces.len() > 2);
    assert_eq!(coverage.pieces as usize, note_pieces.len() + 2);
    assert_eq!(seen.texts.lock().unwrap().len(), coverage.pieces as usize);
    assert!(
        seen.texts
            .lock()
            .unwrap()
            .contains(&"We move the launch to May. Marta books the stand.".to_owned())
    );
    assert!(!seen.locked_during_a_call.load(Ordering::SeqCst));
    let progress = embed::progress(&setup.lib()).unwrap().unwrap();
    assert_eq!(progress.coverage, coverage);
    assert!(!progress.active);
    assert_eq!(progress.error_code, None);
    assert_eq!(
        embed::search_model(&setup.lib()).unwrap(),
        Some(model.clone())
    );

    // An edit at the end of the note: only the stretches that changed are embedded again.
    seen.texts.lock().unwrap().clear();
    setup
        .lib()
        .save_note(note, &format!("{long}The budget is ten thousand."))
        .unwrap();
    setup.settle();
    let again = seen.texts.lock().unwrap().clone();
    assert!(
        !again.is_empty() && again.len() < note_pieces.len(),
        "{}",
        again.len()
    );
    assert!(again.iter().any(|text| text.ends_with("ten thousand.")));
    assert!(setup.lib().vector_coverage(&model).unwrap().complete());

    // Nothing changed: nothing to do, no pass queued.
    let passes = setup.lib().last_pass(JobKind::Embed).unwrap().unwrap().id;
    let calls = seen.calls.load(Ordering::SeqCst);
    setup.settle();
    assert_eq!(seen.calls.load(Ordering::SeqCst), calls);
    assert_eq!(
        setup.lib().last_pass(JobKind::Embed).unwrap().unwrap().id,
        passes
    );
}

#[test]
fn texts_go_to_the_model_in_batches() {
    let (setup, seen, _server) = setup(true);
    for n in 0..(EMBEDDING_BATCH + 5) {
        setup
            .lib()
            .create_note("", &format!("Note number {n} about the fair."))
            .unwrap();
    }
    setup.settle();
    assert_eq!(seen.calls.load(Ordering::SeqCst), 2);
    assert_eq!(seen.texts.lock().unwrap().len(), EMBEDDING_BATCH + 5);
}

#[test]
fn a_new_model_embeds_again_while_the_old_vectors_serve_then_replace_them() {
    let (setup, seen, _server) = setup(true);
    setup
        .lib()
        .create_note("Fair", "The stand at the fair is booked.")
        .unwrap();
    setup.settle();
    let (old, new) = (setup.model("embed-a"), setup.model("embed-b"));
    assert_eq!(setup.lib().vectors_of(&old).unwrap(), 1);

    setup
        .lib()
        .set_task_model(ModelTask::Embeddings, setup.provider, "embed-b")
        .unwrap();
    // Until the new model covers the library, the search reads the old one's vectors.
    assert_eq!(
        embed::search_model(&setup.lib()).unwrap(),
        Some(old.clone())
    );

    setup.settle();
    assert_eq!(
        embed::search_model(&setup.lib()).unwrap(),
        Some(new.clone())
    );
    assert_eq!(setup.lib().vectors_of(&new).unwrap(), 1);
    assert_eq!(
        setup.lib().vectors_of(&old).unwrap(),
        0,
        "the old vectors go"
    );
    let models: Vec<String> = seen.texts.lock().unwrap().clone();
    assert_eq!(models.len(), 2);
}

#[test]
fn a_new_model_with_nothing_left_to_search_ends_its_pass() {
    let (setup, seen, _server) = setup(true);
    let note = setup
        .lib()
        .create_note("Fair", "The stand at the fair is booked.")
        .unwrap();
    setup.settle();
    let (old, new) = (setup.model("embed-a"), setup.model("embed-b"));
    assert_eq!(setup.lib().vectors_of(&old).unwrap(), 1);

    // The only source indexed goes to the trash, then another model is chosen: it has
    // nothing to embed, and the old model's vectors are all that is left to do.
    setup.lib().trash(note.id).unwrap();
    setup
        .lib()
        .set_task_model(ModelTask::Embeddings, setup.provider, "embed-b")
        .unwrap();
    assert!(Embed::due(&setup.lib()).unwrap());

    setup.settle();
    assert_eq!(setup.lib().vectors_of(&old).unwrap(), 0);
    assert_eq!(setup.lib().vectors_of(&new).unwrap(), 0);
    assert!(
        !Embed::due(&setup.lib()).unwrap(),
        "no pass is queued again with nothing to do"
    );
    assert_eq!(seen.calls.load(Ordering::SeqCst), 1, "nothing new was sent");
}

#[test]
fn a_failed_pass_waits_before_the_next_and_its_code_is_shown() {
    let server = MockServer::start_with(|_: &Recorded| {
        Reply::json(404, r#"{"error": {"message": "Not Found"}}"#)
    });
    let setup = Setup::new(&server, true);
    setup
        .lib()
        .create_note("Fair", "The stand at the fair is booked.")
        .unwrap();
    // A failure is not worth retrying: the pass fails at once.
    setup.settle();
    let failed = setup.lib().last_pass(JobKind::Embed).unwrap().unwrap();
    assert_eq!(failed.state, JobState::Failed);
    assert_eq!(failed.error_code.as_deref(), Some("no_embeddings"));
    let progress = embed::progress(&setup.lib()).unwrap().unwrap();
    assert_eq!(progress.error_code.as_deref(), Some("no_embeddings"));
    assert_eq!(embed::search_model(&setup.lib()).unwrap(), None);

    // Not queued again during the pause, then queued again.
    assert!(!Embed::due(&setup.lib()).unwrap());
    setup.clock.advance(FAILURE_PAUSE_MS);
    assert!(Embed::due(&setup.lib()).unwrap());
}

#[test]
fn a_meeting_being_recorded_holds_the_pass_back() {
    let (setup, seen, _server) = setup(true);
    setup
        .lib()
        .create_note("Fair", "The stand at the fair is booked.")
        .unwrap();
    setup.lib().create_meeting("en", 2_000).unwrap();
    assert!(!Embed::due(&setup.lib()).unwrap());
    setup.settle();
    assert_eq!(seen.calls.load(Ordering::SeqCst), 0);
}

#[test]
fn a_question_is_embedded_with_the_model_whose_vectors_serve() {
    let (setup, seen, server) = setup(true);
    setup
        .lib()
        .create_note("Fair", "The stand at the fair is booked.")
        .unwrap();
    setup.settle();
    let meaning = Meaning::new(setup.secrets.clone(), config());

    let near = meaning.near(&setup.library, "Where is the stand?").unwrap();
    assert_eq!(near.len(), 1);
    assert!(!seen.locked_during_a_call.load(Ordering::SeqCst));

    // A new model: until its vectors cover the library, the question goes to the old one.
    setup
        .lib()
        .set_task_model(ModelTask::Embeddings, setup.provider, "embed-b")
        .unwrap();
    let before = server.requests().len();
    assert_eq!(
        meaning
            .near(&setup.library, "Where is the stand?")
            .unwrap()
            .len(),
        1
    );
    assert_eq!(server.requests()[before].json()["model"], "embed-a");

    // No model chosen: words only, and nothing is called.
    setup
        .lib()
        .choose_task_model(ModelTask::Embeddings, None)
        .unwrap();
    let before = server.requests().len();
    assert!(
        meaning
            .near(&setup.library, "Where is the stand?")
            .is_none()
    );
    assert_eq!(server.requests().len(), before);
}

#[test]
fn a_question_that_cannot_be_embedded_is_searched_by_its_words() {
    let (setup, _seen, _server) = setup(true);
    setup
        .lib()
        .create_note("Fair", "The stand at the fair is booked.")
        .unwrap();
    setup.settle();
    // The key is gone: the call cannot be made.
    let meaning = Meaning::new(Arc::new(MemorySecrets::new()), config());
    assert!(
        meaning
            .near(&setup.library, "Where is the stand?")
            .is_none()
    );
}
