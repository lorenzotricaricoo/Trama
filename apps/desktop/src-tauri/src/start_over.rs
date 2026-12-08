//! Starting over (#153), from Settings › Data and privacy › Library: *Clear what the
//! curator knows* and *Delete the library*. Neither is offered from ⌘K.
//!
//! The core does the work and refuses it while a meeting records or is transcribed
//! (`trama_core::storage::Library::clear_curator_knowledge` and `delete_library`). This
//! module adds what only the app knows: a recording still starting or stopping, the job
//! running outside the library lock (the curator, the maintenance pass, a summary), which
//! is told to stop once its row is gone, and the frontend, which hears that those jobs
//! ended.

use std::sync::Arc;

use serde::Serialize;
use tauri::{AppHandle, Manager, Runtime, State};
use trama_core::jobs::{EventSink, JobEvent, lock};
use trama_core::storage::{
    Job, JobState, Library, LibraryContents, SourceBusy, StorageError, move_to_system_trash,
};

use crate::command::{CommandError, CommandResult, STORAGE, blocking, core};
use crate::jobs::Core;
use crate::recording::Recorder;
use crate::settings::path_text;

/// A meeting is being recorded: its audio is still being written.
pub const LIBRARY_RECORDING: &str = "library_recording";
/// A meeting is being transcribed: its audio is being read.
pub const LIBRARY_TRANSCRIBING: &str = "library_transcribing";
/// The library folder holds files that are not the library's.
pub const LIBRARY_OTHER_FILES: &str = "library_other_files";
/// The library path is a link: the Trash would get the link, not the library.
pub const LIBRARY_IS_LINK: &str = "library_is_link";
/// The library could not be moved to the Trash: nothing changed, and it is open again.
pub const TRASH_FAILED: &str = "trash_failed";
/// The library could not be moved to the Trash, nor opened again: restart Trama.
pub const TRASH_FAILED_CLOSED: &str = "trash_failed_closed";
/// No new library could be created, so the old one was put back: nothing was deleted.
pub const LIBRARY_PUT_BACK: &str = "library_put_back";
/// The old library was put back, but could not be opened again: restart Trama.
pub const LIBRARY_PUT_BACK_CLOSED: &str = "library_put_back_closed";
/// The library is in the Trash, but no new one could be created: restart Trama.
pub const LIBRARY_NOT_RECREATED: &str = "library_not_recreated";

/// What starting over would remove, and whether it can be done now.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct StartOverState {
    /// Sources not in the trash: the curator reads them all again after a clear.
    pub sources: u32,
    pub sources_in_trash: u32,
    pub projects: u32,
    /// People, the user left out.
    pub people: u32,
    pub items: u32,
    /// Doubts waiting for an answer.
    pub doubts: u32,
    /// Why neither action is possible now (`library_recording`,
    /// `library_transcribing`); `null` when both are.
    #[cfg_attr(test, specta(type = Option<crate::bindings::unions::StartOverBusy>))]
    pub busy: Option<&'static str>,
    /// The folder *Delete the library* moves to the Trash.
    pub library: String,
}

impl StartOverState {
    fn new(contents: LibraryContents, busy: Option<&'static str>, library: String) -> Self {
        Self {
            sources: contents.sources,
            sources_in_trash: contents.sources_in_trash,
            projects: contents.projects,
            people: contents.people,
            items: contents.items,
            doubts: contents.doubts,
            busy,
            library,
        }
    }
}

/// A core error as a code the interface translates; the kind goes to the log, with how
/// many files are not the library's, never their names (#195). After a failed *Delete
/// the library* the core logs where the old library is in the Trash.
fn error_code(err: StorageError) -> CommandError {
    match &err {
        StorageError::OtherFiles { count, .. } => trama_core::diagnostic!(
            "WARN",
            "cannot start the library over: {count} files in the folder are not the library's"
        ),
        _ => trama_core::diagnostic!("WARN", "cannot start the library over: {}", err.code()),
    }
    match err {
        StorageError::LibraryBusy(busy) => CommandError::new(busy_code(busy)),
        StorageError::OtherFiles { .. } => CommandError::new(LIBRARY_OTHER_FILES),
        StorageError::LibraryIsLink(..) => CommandError::new(LIBRARY_IS_LINK),
        StorageError::TrashFailed { reopened: true, .. } => CommandError::new(TRASH_FAILED),
        StorageError::TrashFailed {
            reopened: false, ..
        } => CommandError::new(TRASH_FAILED_CLOSED),
        StorageError::PutBack { reopened: true, .. } => CommandError::new(LIBRARY_PUT_BACK),
        StorageError::PutBack {
            reopened: false, ..
        } => CommandError::new(LIBRARY_PUT_BACK_CLOSED),
        StorageError::NotRecreated { .. } => CommandError::new(LIBRARY_NOT_RECREATED),
        _ => CommandError::new(STORAGE),
    }
}

fn busy_code(busy: SourceBusy) -> &'static str {
    match busy {
        SourceBusy::Recording => LIBRARY_RECORDING,
        SourceBusy::Transcribing => LIBRARY_TRANSCRIBING,
    }
}

/// Why the library can't start over now: a recording the app is starting, running or
/// stopping, then what the core sees.
fn busy(recording: bool, library: &Library) -> CommandResult<Option<&'static str>> {
    if recording {
        return Ok(Some(LIBRARY_RECORDING));
    }
    let busy = library.start_over_busy().map_err(error_code)?;
    Ok(busy.map(busy_code))
}

/// Runs one way of starting over with the library locked. Afterwards the jobs whose rows
/// went with it are told to stop (one may be running outside the lock) and announced as
/// cancelled through `events`, and the runner looks at the queue again.
fn start_over<T>(
    events: &Arc<dyn EventSink>,
    core: &Core,
    recording: bool,
    work: impl FnOnce(&mut Library) -> Result<T, StorageError>,
) -> CommandResult<T> {
    let (value, gone) = {
        let mut library = lock(&core.library);
        if let Some(code) = busy(recording, &library)? {
            return Err(CommandError::new(code));
        }
        let before = library.active_jobs().map_err(error_code)?;
        let value = work(&mut library).map_err(error_code)?;
        let gone: Vec<Job> = before
            .into_iter()
            .filter(|job| library.job(job.id).is_err())
            .collect();
        // While the library is still locked: the job checks the flag before it writes.
        for job in &gone {
            core.runner.interrupt(job.id);
        }
        (value, gone)
    };
    for job in gone {
        events.send(JobEvent {
            job: Job {
                state: JobState::Cancelled,
                ..job
            },
            progress: None,
        });
    }
    core.runner.request_sweep();
    Ok(value)
}

/// Whether the app is starting, running or stopping a recording: the meeting's row may not
/// say so yet, or any more.
pub(crate) fn is_recording<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.try_state::<Recorder>()
        .is_some_and(|recorder| !recorder.is_idle())
}

/// What starting over would remove, and why it can't be done now, if so.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn start_over_state(app: AppHandle) -> CommandResult<StartOverState> {
    blocking(app, |app| {
        let core = core(app)?;
        let library = lock(&core.library);
        let contents = library.library_contents().map_err(error_code)?;
        let busy = busy(is_recording(app), &library)?;
        Ok(StartOverState::new(
            contents,
            busy,
            path_text(library.root()),
        ))
    })
    .await
}

/// Removes everything the curator made and queues every source for it again. Returns
/// how many sources it will read.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn clear_curator_knowledge(app: AppHandle) -> CommandResult<u32> {
    blocking(app, |app| {
        let core: State<'_, Core> = core(app)?;
        let events = crate::jobs::event_sink(app.clone());
        start_over(&events, &core, is_recording(app), |library| {
            library.clear_curator_knowledge()
        })
    })
    .await
}

/// Moves the library folder to the Trash and creates a new empty library in its place.
/// Returns where the old library went, or `null` when the Trash did not say.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn delete_library(app: AppHandle) -> CommandResult<Option<String>> {
    blocking(app, |app| {
        let core: State<'_, Core> = core(app)?;
        let events = crate::jobs::event_sink(app.clone());
        let work = || delete(&events, &core, is_recording(app), &move_to_system_trash);
        // The listener's `api.json` leaves the folder before it is checked and moved; the
        // listener starts again on the new library (or the old one, put back).
        #[cfg(any(unix, windows))]
        return crate::local_api::while_stopped(app, work);
        #[cfg(not(any(unix, windows)))]
        work()
    })
    .await
}

/// *Delete the library* with the given Trash; see [`delete_library`].
fn delete(
    events: &Arc<dyn EventSink>,
    core: &Core,
    recording: bool,
    trash: trama_core::storage::MoveToTrash<'_>,
) -> CommandResult<Option<String>> {
    let trashed = start_over(events, core, recording, |library| {
        library.delete_library(trash)
    })?;
    // Done: the interface shows where it went, so the path stays out of the log.
    trama_core::diagnostic!(
        "INFO",
        "the library went to the Trash ({}) and a new one was created",
        if trashed.is_some() {
            "the Trash said where"
        } else {
            "the Trash did not say where"
        }
    );
    Ok(trashed.as_deref().map(path_text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::test_library;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::mpsc::{Receiver, channel};
    use std::time::{Duration, Instant};
    use trama_core::jobs::{JobContext, JobError, JobHandler, Runner};
    use trama_core::storage::JobKind;

    #[test]
    fn the_state_uses_the_frontend_names() {
        let contents = LibraryContents {
            sources: 42,
            sources_in_trash: 3,
            projects: 5,
            people: 12,
            items: 180,
            doubts: 7,
        };
        let json = serde_json::to_value(StartOverState::new(
            contents,
            Some(LIBRARY_RECORDING),
            "/tmp/Library".into(),
        ))
        .unwrap();
        assert_eq!(json["sources"], 42);
        assert_eq!(json["sourcesInTrash"], 3);
        assert_eq!(json["doubts"], 7);
        assert_eq!(json["busy"], "library_recording");
        assert_eq!(json["library"], "/tmp/Library");
    }

    #[test]
    fn a_recording_the_app_runs_comes_first() {
        let (_dir, library) = test_library();
        assert_eq!(busy(true, &library).unwrap(), Some(LIBRARY_RECORDING));
        assert_eq!(busy(false, &library).unwrap(), None);
    }

    #[test]
    fn refusals_and_failures_become_codes() {
        let (_dir, mut library) = test_library();
        let meeting = library.create_meeting("it", 0).unwrap();
        assert_eq!(busy(false, &library).unwrap(), Some(LIBRARY_RECORDING));
        assert_eq!(
            error_code(library.clear_curator_knowledge().unwrap_err()),
            LIBRARY_RECORDING
        );
        library
            .set_meeting_status(
                meeting.id,
                trama_core::storage::MeetingStatus::Processing,
                Some(1_000),
            )
            .unwrap();
        library
            .enqueue_job(trama_core::storage::JobKind::Transcribe, meeting.id)
            .unwrap();
        assert_eq!(busy(false, &library).unwrap(), Some(LIBRARY_TRANSCRIBING));

        assert_eq!(
            error_code(StorageError::OtherFiles {
                first: "x".into(),
                count: 1
            }),
            LIBRARY_OTHER_FILES
        );
        let refused = |_: &Path| -> std::io::Result<Option<PathBuf>> {
            Err(std::io::Error::other("the Trash refused"))
        };
        let (_other, mut empty) = test_library();
        assert_eq!(
            error_code(empty.delete_library(&refused).unwrap_err()),
            TRASH_FAILED
        );
        let codes = [
            (
                StorageError::LibraryIsLink("/tmp/a".into(), "/tmp/b".into()),
                LIBRARY_IS_LINK,
            ),
            (
                StorageError::TrashFailed {
                    reason: String::new(),
                    reopened: false,
                },
                TRASH_FAILED_CLOSED,
            ),
            (
                StorageError::PutBack {
                    reason: String::new(),
                    reopened: true,
                },
                LIBRARY_PUT_BACK,
            ),
            // Put back but closed: it says to restart, not that all is as it was.
            (
                StorageError::PutBack {
                    reason: String::new(),
                    reopened: false,
                },
                LIBRARY_PUT_BACK_CLOSED,
            ),
            (
                StorageError::NotRecreated {
                    trashed: None,
                    reason: String::new(),
                },
                LIBRARY_NOT_RECREATED,
            ),
            // Any other failure of the disk is not taken for the Trash's.
            (StorageError::Io(std::io::Error::other("disk")), STORAGE),
        ];
        for (err, code) in codes {
            assert_eq!(error_code(err), code);
        }
    }

    /// A curator job that runs until it is told to stop.
    struct Endless {
        stopped: Arc<AtomicU32>,
    }

    impl JobHandler for Endless {
        fn kind(&self) -> JobKind {
            JobKind::Curate
        }

        fn run(&self, _job: &Job, ctx: &JobContext) -> Result<(), JobError> {
            while !ctx.should_stop() {
                std::thread::sleep(Duration::from_millis(2));
            }
            self.stopped.fetch_add(1, Ordering::SeqCst);
            Err(JobError::stopped())
        }
    }

    /// Job events, and a way to wait for one.
    fn channel_sink() -> (Arc<dyn EventSink>, Receiver<JobEvent>) {
        let (tx, rx) = channel();
        let tx = Mutex::new(tx);
        let sink = move |event: JobEvent| {
            let _ = tx.lock().unwrap().send(event);
        };
        (Arc::new(sink), rx)
    }

    #[track_caller]
    fn wait_for(events: &Receiver<JobEvent>, want: impl Fn(&JobEvent) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let event = events.recv_timeout(left).expect("event not received");
            if want(&event) {
                return;
            }
        }
    }

    /// A core on a library in a temporary folder, with `handlers`; no window.
    fn core(
        root: &Path,
        handlers: Vec<Arc<dyn JobHandler>>,
    ) -> (Core, Arc<dyn EventSink>, Receiver<JobEvent>) {
        let library = Arc::new(Mutex::new(Library::open(root).unwrap()));
        let (events, received) = channel_sink();
        let runner = Runner::start(Arc::clone(&library), handlers, Arc::clone(&events));
        (Core { library, runner }, events, received)
    }

    #[test]
    fn starting_over_stops_the_running_curation_and_says_it_ended() {
        let dir = tempfile::tempdir().unwrap();
        let stopped = Arc::new(AtomicU32::new(0));
        let (core, events, received) = core(
            &dir.path().join("Library"),
            vec![Arc::new(Endless {
                stopped: Arc::clone(&stopped),
            })],
        );
        let note = lock(&core.library).create_note("A", "Text").unwrap();
        let job = core.runner.enqueue(JobKind::Curate, note.id).unwrap();
        wait_for(&received, |e| e.job.id == job.id && e.progress == Some(0.0));

        let read = start_over(&events, &core, false, |library| {
            library.clear_curator_knowledge()
        })
        .unwrap();
        assert_eq!(read, 1);
        // The running job was told to stop, and the interface hears it ended.
        wait_for(&received, |e| {
            e.job.id == job.id && e.job.state == JobState::Cancelled && e.progress.is_none()
        });
        let deadline = Instant::now() + Duration::from_secs(10);
        while stopped.load(Ordering::SeqCst) == 0 {
            assert!(Instant::now() < deadline, "the job did not stop");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(lock(&core.library).job(job.id).is_err());
    }

    #[test]
    fn starting_over_is_refused_while_the_app_records() {
        let dir = tempfile::tempdir().unwrap();
        let (core, events, _received) = core(&dir.path().join("Library"), vec![]);
        let note = lock(&core.library).create_note("A", "Text").unwrap();
        let moved = std::cell::Cell::new(false);
        let trash = |_: &Path| {
            moved.set(true);
            Ok(None)
        };
        assert_eq!(
            delete(&events, &core, true, &trash).unwrap_err(),
            LIBRARY_RECORDING
        );
        assert_eq!(
            start_over(&events, &core, true, |library| {
                library.clear_curator_knowledge()
            })
            .unwrap_err(),
            LIBRARY_RECORDING
        );
        assert!(!moved.get());
        assert!(lock(&core.library).source(note.id).is_ok());
    }

    /// The path the interface gets: where the Trash put the library, or `None` when it
    /// did not say; never an empty one.
    #[test]
    fn deleting_gives_where_the_library_went_or_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let trash_dir = dir.path().join("Trash");
        std::fs::create_dir_all(&trash_dir).unwrap();
        let root = dir.path().join("Library");
        let (core, events, _received) = core(&root, vec![]);
        let into = trash_dir.join("first");
        let said = |path: &Path| {
            assert!(path.starts_with(dir.path()));
            std::fs::rename(path, &into)?;
            Ok(Some(into.clone()))
        };
        assert_eq!(
            delete(&events, &core, false, &said).unwrap(),
            Some(path_text(&into))
        );
        let silent = |path: &Path| {
            assert!(path.starts_with(dir.path()));
            std::fs::rename(path, trash_dir.join("second"))?;
            Ok(None)
        };
        assert_eq!(delete(&events, &core, false, &silent).unwrap(), None);
        assert!(trash_dir.join("second").join("trama.db").is_file());
        assert!(root.join("trama.db").is_file());
    }
}
