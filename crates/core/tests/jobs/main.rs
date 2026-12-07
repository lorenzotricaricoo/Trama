//! Job queue and runner tests, headless: a real library on disk and the real worker thread.

#[path = "../common/mod.rs"]
mod common;
mod idle;
mod queue;
mod recovery;
mod runner;

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::events::Events;
use common::{DAY, ManualClock, library};
use tempfile::TempDir;
use trama_core::jobs::*;
use trama_core::storage::*;

/// How long to wait for an event here: this file kept its own wait, not
/// `common::events::PATIENCE` (15 s), when the event helpers were shared.
const PATIENCE: Duration = Duration::from_secs(10);

fn meeting(library: &mut Library) -> Id {
    library.create_meeting("it", ManualClock::START).unwrap().id
}

fn state_is(id: Id, state: JobState) -> impl Fn(&JobEvent) -> bool {
    move |event| event.job.id == id && event.job.state == state && event.progress.is_none()
}
