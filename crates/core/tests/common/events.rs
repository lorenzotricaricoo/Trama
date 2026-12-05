//! What a runner or a model manager reports, and ways to wait for it.

use std::fmt::Debug;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use trama_core::jobs::{EventSink, JobEvent};
use trama_core::models::{ModelEventSink, ModelStatus};
use trama_core::storage::{Job, JobKind, JobState, KnowledgeKind, Library};

/// What the library reports to the `knowledge` event of the app, in order: the revision
/// and the kinds of knowledge that changed.
pub type Seen = Arc<Mutex<Vec<(u64, Vec<KnowledgeKind>)>>>;

/// Records what `library` reports to the `knowledge` event from now on.
pub fn observe_knowledge(library: &mut Library) -> Seen {
    let seen = Seen::default();
    let sink = Arc::clone(&seen);
    library
        .observe_knowledge(move |revision, kinds| sink.lock().unwrap().push((revision, kinds)))
        .unwrap();
    seen
}

/// How long a test waits for an event, unless its file says otherwise.
pub const PATIENCE: Duration = Duration::from_secs(15);

/// The events a sink received, in order, and how long to wait for each.
pub struct Events<T = JobEvent> {
    rx: Receiver<T>,
    patience: Duration,
}

impl Events<JobEvent> {
    /// A sink for a runner, and its events; waits [`PATIENCE`] for each.
    pub fn sink() -> (Arc<dyn EventSink>, Self) {
        Self::sink_with(PATIENCE)
    }

    /// A sink for a runner, and its events; waits `patience` for each.
    pub fn sink_with(patience: Duration) -> (Arc<dyn EventSink>, Self) {
        let (tx, rx) = channel();
        let tx = Mutex::new(tx);
        let sink = move |event: JobEvent| {
            let _ = tx.lock().unwrap().send(event);
        };
        (Arc::new(sink), Self { rx, patience })
    }

    /// Waits until a curate job finishes or waits in the queue after an attempt.
    #[track_caller]
    pub fn curation_settles(&self) -> Job {
        let seen = self.wait_for(|e| {
            e.job.kind == JobKind::Curate
                && e.progress.is_none()
                && match e.job.state {
                    JobState::Done | JobState::Failed => true,
                    // Back in the queue after an attempt: retried later, or paused.
                    JobState::Queued => e.job.error_code.is_some(),
                    _ => false,
                }
        });
        seen.last().unwrap().job.clone()
    }
}

impl Events<ModelStatus> {
    /// A sink for a model manager, and the statuses it reports; waits `patience` for each.
    pub fn model_sink(patience: Duration) -> (Arc<dyn ModelEventSink>, Self) {
        let (tx, rx) = channel();
        let tx = Mutex::new(tx);
        let sink = move |status: ModelStatus| {
            let _ = tx.lock().unwrap().send(status);
        };
        (Arc::new(sink), Self { rx, patience })
    }
}

impl<T: Debug> Events<T> {
    /// Waits for the first event `want` accepts; returns every event received until
    /// then, that one last. Fails after the patience with the events seen.
    #[track_caller]
    pub fn wait_for(&self, want: impl FnMut(&T) -> bool) -> Vec<T> {
        self.wait_until("event not received", want)
    }

    /// The first event `want` accepts; the ones before it are dropped.
    #[track_caller]
    pub fn wait_for_one(&self, want: impl FnMut(&T) -> bool) -> T {
        self.wait_for(want).pop().unwrap()
    }

    /// [`Events::wait_for`], failing with `missing` and the events seen.
    #[track_caller]
    pub fn wait_until(&self, missing: &str, mut want: impl FnMut(&T) -> bool) -> Vec<T> {
        let deadline = Instant::now() + self.patience;
        let mut seen = Vec::new();
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let Ok(event) = self.rx.recv_timeout(left) else {
                panic!("{missing}; seen: {seen:#?}");
            };
            let done = want(&event);
            seen.push(event);
            if done {
                return seen;
            }
        }
    }

    /// The next event, if one arrives within `wait`.
    pub fn next_within(&self, wait: Duration) -> Option<T> {
        self.rx.recv_timeout(wait).ok()
    }
}
