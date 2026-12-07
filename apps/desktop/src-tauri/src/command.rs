//! What every command shares: the one error it returns ([`CommandError`], a code the
//! frontend translates), the reading of an id, and the helpers that run the work away
//! from the main thread ([`blocking`], [`with_core`], [`with_library`]).
//!
//! A command that touches the library never locks it on the main thread: a job, an
//! import or a purge may hold it for a while, and the windows would stop answering. And
//! when no library could be opened at start, every such command answers `storage`
//! instead of failing in Tauri's state extraction.

use std::borrow::Cow;

use serde::{Serialize, Serializer};
use tauri::{AppHandle, Manager, Runtime};
use trama_core::jobs::lock;
use trama_core::knowledge::doubts::DoubtError;
use trama_core::knowledge::edits::EditError;
use trama_core::knowledge::views::ViewError;
use trama_core::storage::{Id, Library, SourceBusy, StorageError};

use crate::jobs::Core;

/// What a command refused or failed with: a code, which crosses to the frontend as a
/// plain string (`not_found`, `storage`, `project_not_found`, …) for it to translate.
/// Never a sentence, a path or a stored value: the detail goes to the diagnostic log.
/// The TypeScript bindings name every code it can be, as a union (`bindings.rs`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(test, derive(specta::Type))]
#[cfg_attr(test, specta(type = crate::bindings::unions::ErrorCode))]
pub struct CommandError(Cow<'static, str>);

/// What a command returns.
pub type CommandResult<T> = Result<T, CommandError>;

/// No library could be opened at start, or reading or writing it failed.
pub const STORAGE: &str = "storage";
/// The record is unknown, or in the trash when the command needs it not to be.
pub const NOT_FOUND: &str = "not_found";
/// An id sent by the frontend is not one.
pub const INVALID_ID: &str = "invalid_id";
/// The record is not in a state the operation applies to.
pub const INVALID_OPERATION: &str = "invalid_operation";
/// The work did not finish (a panic): a bug.
pub const INTERNAL: &str = "internal";
/// The meeting's audio was deleted, so it can't be transcribed again.
pub const AUDIO_MISSING: &str = trama_core::transcription::error_code::AUDIO_MISSING;
/// A meeting can't go to the trash while it records.
pub const SOURCE_RECORDING: &str = "source_recording";
/// A meeting can't go to the trash while it is transcribed.
pub const SOURCE_TRANSCRIBING: &str = "source_transcribing";

impl CommandError {
    /// An error with a code known when the app is built.
    pub const fn new(code: &'static str) -> Self {
        Self(Cow::Borrowed(code))
    }

    /// An error with a code made at run time, such as a core error's own code.
    pub fn code_of(code: impl Into<String>) -> Self {
        Self(Cow::Owned(code.into()))
    }

    /// The code the frontend reads.
    pub fn code(&self) -> &str {
        &self.0
    }

    /// The library could not be read or written; its kind goes to the log first.
    pub fn storage(err: &StorageError) -> Self {
        trama_core::diagnostic!("WARN", "a command failed in the library: {}", err.code());
        Self::new(STORAGE)
    }
}

impl std::fmt::Display for CommandError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for CommandError {}

impl Serialize for CommandError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

/// An error is its code: `err == "not_found"`.
impl PartialEq<&str> for CommandError {
    fn eq(&self, code: &&str) -> bool {
        self.0 == *code
    }
}

impl From<&'static str> for CommandError {
    fn from(code: &'static str) -> Self {
        Self::new(code)
    }
}

/// The codes the frontend tells apart: a record that is gone (`not_found`), deleted
/// audio, a meeting that is busy. Anything else is `storage`, its kind logged.
impl From<StorageError> for CommandError {
    fn from(err: StorageError) -> Self {
        match err {
            StorageError::NotFound { .. } => Self::new(NOT_FOUND),
            StorageError::MeetingAudioDeleted => Self::new(AUDIO_MISSING),
            StorageError::SourceBusy(SourceBusy::Recording) => Self::new(SOURCE_RECORDING),
            StorageError::SourceBusy(SourceBusy::Transcribing) => Self::new(SOURCE_TRANSCRIBING),
            StorageError::Invalid(_) => Self::new(INVALID_OPERATION),
            other => Self::storage(&other),
        }
    }
}

/// A read model the core could not give: its own code (`project_not_found`, …), or
/// `storage`.
impl From<ViewError> for CommandError {
    fn from(err: ViewError) -> Self {
        match err {
            ViewError::Storage(err) => err.into(),
            ViewError::Page(err) => Self::storage(&err),
            other => Self::code_of(other.to_string()),
        }
    }
}

/// An edit the core refused: its own code (`empty_name`, `same_project`, …), or what the
/// library said.
impl From<EditError> for CommandError {
    fn from(err: EditError) -> Self {
        match err {
            EditError::Storage(err) => err.into(),
            other => Self::code_of(other.to_string()),
        }
    }
}

/// An answer to a doubt the core refused: its own code (`doubt_changed`, `name_taken`,
/// …), or what the library said.
impl From<DoubtError> for CommandError {
    fn from(err: DoubtError) -> Self {
        match err {
            DoubtError::Storage(err) => err.into(),
            other => Self::code_of(other.to_string()),
        }
    }
}

/// An id sent by the frontend; `invalid_id` if it is not one.
pub fn parse_id(id: &str) -> CommandResult<Id> {
    Id::parse_str(id).map_err(|_| CommandError::new(INVALID_ID))
}

/// A read that may find nothing: `None` when the record is gone, the error otherwise, so
/// a read that failed is never taken for one that found nothing.
pub fn found<T>(read: trama_core::storage::Result<T>) -> trama_core::storage::Result<Option<T>> {
    match read {
        Ok(value) => Ok(Some(value)),
        Err(StorageError::NotFound { .. }) => Ok(None),
        Err(err) => Err(err),
    }
}

/// Runs `work` on a blocking thread: the library, the Keychain, the network and the
/// system dialogs must not hold up the main thread, nor the async runtime. A panic in it
/// answers `internal`.
pub async fn blocking<R: Runtime, T: Send + 'static>(
    app: AppHandle<R>,
    work: impl FnOnce(&AppHandle<R>) -> CommandResult<T> + Send + 'static,
) -> CommandResult<T> {
    tauri::async_runtime::spawn_blocking(move || work(&app))
        .await
        .map_err(|_| {
            trama_core::diagnostic!("WARN", "a command did not finish");
            CommandError::new(INTERNAL)
        })?
}

/// The library and the runner; `storage` if no library could be opened at start.
pub fn core<R: Runtime>(app: &AppHandle<R>) -> CommandResult<tauri::State<'_, Core>> {
    app.try_state::<Core>()
        .ok_or_else(|| CommandError::new(STORAGE))
}

/// Runs `work` with the library and the runner on a blocking thread (see [`blocking`]);
/// `storage` if no library could be opened at start.
pub async fn with_core<R: Runtime, T: Send + 'static>(
    app: AppHandle<R>,
    work: impl FnOnce(&AppHandle<R>, &Core) -> CommandResult<T> + Send + 'static,
) -> CommandResult<T> {
    blocking(app, move |app| {
        let core = core(app)?;
        work(app, &core)
    })
    .await
}

/// Runs `work` with the library locked, on a blocking thread (see [`with_core`]).
pub async fn with_library<R: Runtime, T: Send + 'static>(
    app: AppHandle<R>,
    work: impl FnOnce(&mut Library) -> CommandResult<T> + Send + 'static,
) -> CommandResult<T> {
    with_core(app, move |_, core| work(&mut lock(&core.library))).await
}

/// As [`with_library`], then asks the runner for a sweep: for work that may leave a
/// source with several projects and items to place (#335), read now rather than at the
/// next periodic sweep.
pub async fn with_library_then_sweep<R: Runtime, T: Send + 'static>(
    app: AppHandle<R>,
    work: impl FnOnce(&mut Library) -> CommandResult<T> + Send + 'static,
) -> CommandResult<T> {
    with_core(app, move |_, core| {
        let result = work(&mut lock(&core.library))?;
        core.runner.request_sweep();
        Ok(result)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use trama_core::jobs::Runner;

    #[test]
    fn an_error_crosses_as_its_code() {
        let json = serde_json::to_value(CommandError::new(NOT_FOUND)).unwrap();
        assert_eq!(json, serde_json::json!("not_found"));
        let json = serde_json::to_value(CommandError::code_of("doubt_changed")).unwrap();
        assert_eq!(json, serde_json::json!("doubt_changed"));
        assert_eq!(CommandError::from(INVALID_ID).to_string(), "invalid_id");
    }

    #[test]
    fn storage_errors_become_the_codes_the_frontend_tells_apart() {
        let code = |err: StorageError| CommandError::from(err).code().to_owned();
        assert_eq!(
            code(StorageError::NotFound {
                kind: "note",
                id: "x".into()
            }),
            NOT_FOUND
        );
        assert_eq!(code(StorageError::MeetingAudioDeleted), "audio_missing");
        assert_eq!(
            code(StorageError::SourceBusy(SourceBusy::Recording)),
            SOURCE_RECORDING
        );
        assert_eq!(
            code(StorageError::SourceBusy(SourceBusy::Transcribing)),
            SOURCE_TRANSCRIBING
        );
        assert_eq!(
            code(StorageError::Invalid("not in the trash")),
            INVALID_OPERATION
        );
        // Anything else is `storage`: never the English text, which can hold a path.
        let locked = StorageError::Locked("/Users/someone/Library".into());
        assert_eq!(code(locked), STORAGE);
        assert_eq!(code(StorageError::Corrupt("value".into())), STORAGE);
    }

    #[test]
    fn core_errors_keep_their_codes() {
        assert_eq!(
            CommandError::from(ViewError::ProjectNotFound).code(),
            "project_not_found"
        );
        assert_eq!(
            CommandError::from(ViewError::Page(StorageError::Corrupt("x".into()))).code(),
            STORAGE
        );
        assert_eq!(
            CommandError::from(ViewError::Storage(StorageError::NotFound {
                kind: "project",
                id: "x".into()
            }))
            .code(),
            NOT_FOUND
        );
        assert_eq!(
            CommandError::from(EditError::EmptyName).code(),
            "empty_name"
        );
        assert_eq!(
            CommandError::from(EditError::Storage(StorageError::Corrupt("x".into()))).code(),
            STORAGE
        );
        assert_eq!(
            CommandError::from(DoubtError::Changed).code(),
            "doubt_changed"
        );
        assert_eq!(
            CommandError::from(DoubtError::Storage(StorageError::MeetingAudioDeleted)).code(),
            "audio_missing"
        );
    }

    #[test]
    fn an_id_that_is_not_one_is_invalid_id() {
        let id = Id::now_v7();
        assert_eq!(parse_id(&id.to_string()), Ok(id));
        assert_eq!(parse_id("x"), Err(CommandError::new(INVALID_ID)));
    }

    #[test]
    fn only_a_record_that_is_gone_reads_as_nothing() {
        assert_eq!(found(Ok(3)).unwrap(), Some(3));
        let gone: trama_core::storage::Result<u32> = Err(StorageError::NotFound {
            kind: "source",
            id: "x".into(),
        });
        assert_eq!(found(gone).unwrap(), None);
        let failed: trama_core::storage::Result<u32> = Err(StorageError::Corrupt("x".into()));
        assert!(found(failed).is_err());
    }

    fn mock_core(app: &tauri::App<tauri::test::MockRuntime>, dir: &std::path::Path) {
        let library = Arc::new(Mutex::new(Library::open(dir).unwrap()));
        let sink: Arc<dyn trama_core::jobs::EventSink> =
            Arc::new(|_: trama_core::jobs::JobEvent| {});
        let runner = Runner::start(Arc::clone(&library), Vec::new(), sink);
        app.manage(Core { library, runner });
    }

    #[test]
    fn without_a_library_a_command_answers_storage() {
        let app = tauri::test::mock_app();
        let result =
            tauri::async_runtime::block_on(with_library(app.handle().clone(), |_library| Ok(())));
        assert_eq!(result, Err(CommandError::new(STORAGE)));
        let result = tauri::async_runtime::block_on(with_core(app.handle().clone(), |_, _| Ok(())));
        assert_eq!(result, Err(CommandError::new(STORAGE)));
    }

    #[test]
    fn the_library_is_used_away_from_the_calling_thread() {
        let dir = tempfile::tempdir().unwrap();
        let app = tauri::test::mock_app();
        mock_core(&app, dir.path());
        let caller = std::thread::current().id();
        let (thread, notes) =
            tauri::async_runtime::block_on(with_library(app.handle().clone(), |library| {
                library.create_note("Kickoff", "text")?;
                let notes = library.list_sources(None, None, 10)?.len();
                Ok((std::thread::current().id(), notes))
            }))
            .unwrap();
        assert_ne!(thread, caller);
        assert_eq!(notes, 1);
        if let Some(core) = app.try_state::<Core>() {
            core.runner.stop();
        }
    }

    #[test]
    fn work_that_panics_answers_internal() {
        let app = tauri::test::mock_app();
        let result: CommandResult<()> =
            tauri::async_runtime::block_on(blocking(app.handle().clone(), |_| {
                panic!("a bug");
            }));
        assert_eq!(result, Err(CommandError::new(INTERNAL)));
    }
}
