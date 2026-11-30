//! Starting over (#153), from Settings › Data and privacy › Library: *Clear what the
//! curator knows* and *Delete the library*. Neither is offered from ⌘K.
//!
//! The core does the work and refuses it while a meeting records or is transcribed
//! (`trama_core::storage::Library::clear_curator_knowledge` and `delete_library`). This
//! module adds what only the app knows: a recording still starting or stopping, the job
//! running outside the library lock (the curator, the maintenance pass, a summary), which
//! is told to stop once its row is gone, and the frontend, which hears that those jobs
//! ended.

use serde::Serialize;
use tauri::{AppHandle, Manager, Runtime, State};
use trama_core::jobs::{JobEvent, lock};
use trama_core::storage::{
    Job, JobState, Library, LibraryContents, SourceBusy, StorageError, move_to_system_trash,
};

use crate::jobs::{Core, core_state};
use crate::recording::Recorder;
use crate::settings::{STORAGE_ERROR, blocking, path_text};

/// A meeting is being recorded: its audio is still being written.
pub const LIBRARY_RECORDING: &str = "library_recording";
/// A meeting is being transcribed: its audio is being read.
pub const LIBRARY_TRANSCRIBING: &str = "library_transcribing";
/// The library folder holds files that are not the library's.
pub const LIBRARY_OTHER_FILES: &str = "library_other_files";
/// The library could not be moved to the Trash: nothing changed.
pub const TRASH_FAILED: &str = "trash_failed";
/// The library is in the Trash, but no new one could be created: restart Trama.
pub const LIBRARY_NOT_RECREATED: &str = "library_not_recreated";

/// What starting over would remove, and whether it can be done now.
#[derive(Debug, Clone, Serialize, PartialEq)]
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

/// A core error as a code the interface translates; the detail goes to the log.
fn error_code(err: StorageError) -> String {
    eprintln!("trama: cannot start the library over: {err}");
    match err {
        StorageError::LibraryBusy(busy) => busy_code(busy).to_owned(),
        StorageError::OtherFiles(_) => LIBRARY_OTHER_FILES.to_owned(),
        StorageError::Io(_) => TRASH_FAILED.to_owned(),
        StorageError::NotRecreated { .. } => LIBRARY_NOT_RECREATED.to_owned(),
        _ => STORAGE_ERROR.to_owned(),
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
fn busy(recording: bool, library: &Library) -> Result<Option<&'static str>, String> {
    if recording {
        return Ok(Some(LIBRARY_RECORDING));
    }
    let busy = library.start_over_busy().map_err(error_code)?;
    Ok(busy.map(busy_code))
}

/// Runs one way of starting over with the library locked. Afterwards the jobs whose rows
/// went with it are told to stop (one may be running outside the lock) and announced as
/// cancelled, and the runner looks at the queue again.
fn start_over<R: Runtime, T>(
    app: &AppHandle<R>,
    core: &Core,
    recording: bool,
    work: impl FnOnce(&mut Library) -> Result<T, StorageError>,
) -> Result<T, String> {
    let (value, gone) = {
        let mut library = lock(&core.library);
        if let Some(code) = busy(recording, &library)? {
            return Err(code.to_owned());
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
    let events = crate::jobs::event_sink(app.clone());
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

fn is_recording<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.try_state::<Recorder>()
        .is_some_and(|recorder| !recorder.is_idle())
}

/// What starting over would remove, and why it can't be done now, if so.
#[tauri::command]
pub async fn start_over_state(app: AppHandle) -> Result<StartOverState, String> {
    blocking(app, |app| {
        let core = core_state(app)?;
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
pub async fn clear_curator_knowledge(app: AppHandle) -> Result<u32, String> {
    blocking(app, |app| {
        let core: State<'_, Core> = core_state(app)?;
        start_over(app, &core, is_recording(app), |library| {
            library.clear_curator_knowledge()
        })
    })
    .await
}

/// Moves the library folder to the Trash and creates a new empty library in its place.
/// Returns where the old library went.
#[tauri::command]
pub async fn delete_library(app: AppHandle) -> Result<String, String> {
    blocking(app, |app| {
        let core: State<'_, Core> = core_state(app)?;
        let trashed = start_over(app, &core, is_recording(app), |library| {
            library.delete_library(&move_to_system_trash)
        })?;
        eprintln!(
            "trama: the library went to the Trash: {}",
            trashed.display()
        );
        Ok(path_text(&trashed))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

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
        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(dir.path()).unwrap();
        assert_eq!(busy(true, &library).unwrap(), Some(LIBRARY_RECORDING));
        assert_eq!(busy(false, &library).unwrap(), None);
    }

    #[test]
    fn refusals_and_failures_become_codes() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(dir.path()).unwrap();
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
            error_code(StorageError::OtherFiles("x".into())),
            LIBRARY_OTHER_FILES
        );
        let refused = |_: &Path| -> std::io::Result<PathBuf> {
            Err(std::io::Error::other("the Trash refused"))
        };
        let other = tempfile::tempdir().unwrap();
        let mut empty = Library::open(other.path()).unwrap();
        assert_eq!(
            error_code(empty.delete_library(&refused).unwrap_err()),
            TRASH_FAILED
        );
        assert_eq!(
            error_code(StorageError::NotRecreated {
                trashed: PathBuf::from("/tmp/x"),
                reason: String::new(),
            }),
            LIBRARY_NOT_RECREATED
        );
    }
}
