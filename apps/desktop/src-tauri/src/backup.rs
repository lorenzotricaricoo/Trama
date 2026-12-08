//! Backups of the library (#345): the folder they go to, the daily backup the job runner
//! takes when it is idle, the commands that take one now and list them, and those that
//! restore one (#404): over the open library, or over a damaged one Trama did not open.
//! The core writes, checks and prunes them
//! (`trama_core::storage::backup`); the backup before a migration is taken when the
//! library is opened (`start_core` in `lib.rs`).
//!
//! The folder is `Backups` in the app data folder, next to `Library`, `Models` and
//! `settings.json`, never inside the library: deleting the library (#153) moves its folder
//! to the Trash, and its backups must not go with it. It holds a folder for each library,
//! named after the library's identifier (#379); the copies written flat in it before are
//! moved into theirs when the library opens ([`adopt`]).

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use serde::Serialize;
use tauri::{AppHandle, Manager, Runtime};
use trama_core::config::config_notice;
use trama_core::jobs::SharedLibrary;
use trama_core::storage::backup::{self, Backup, BackupReason, UnknownCopies};
use trama_core::storage::restore::{self, Restored};
use trama_core::storage::{Clock, Library, RestoreRefusal, SourceBusy, StorageError, SystemClock};

use crate::command::{CommandError, CommandResult, INVALID_OPERATION, blocking, core};
use crate::jobs::Core;
use crate::settings::{Settings, path_text};
use crate::start_over::{LIBRARY_RECORDING, is_recording};

/// Another backup is being written: the daily one, most likely.
pub const BACKUP_RUNNING: &str = "backup_running";
/// The copy did not pass its check, and was deleted: the earlier backups are as they were.
pub const BACKUP_DAMAGED: &str = "backup_damaged";
/// The backup could not be written or listed (a full disk, a folder without permission).
pub const BACKUP_FAILED: &str = "backup_failed";
/// The backup to restore is not among the library's backups any more.
pub const RESTORE_NOT_FOUND: &str = "restore_not_found";
/// The backup to restore did not pass its check: nothing changed.
pub const RESTORE_DAMAGED: &str = "restore_damaged";
/// The backup to restore is another library's.
pub const RESTORE_OTHER_LIBRARY: &str = "restore_other_library";
/// The backup to restore was written by a newer Trama.
pub const RESTORE_NEWER: &str = "restore_newer";
/// A job (a transcription, a summary, the curator) is running: wait for it.
pub const RESTORE_JOB_RUNNING: &str = "restore_job_running";
/// The damaged library's identifier can't be read, so no backup is known to be its.
pub const RESTORE_UNKNOWN_LIBRARY: &str = "restore_unknown_library";
/// The backup could not be restored, and the library is as it was.
pub const RESTORE_FAILED: &str = "restore_failed";
/// The library could not be opened again: restart Trama. Nothing was lost.
pub const RESTORE_FAILED_CLOSED: &str = "restore_failed_closed";

/// Overrides the backups folder, for example to keep the backups of a library chosen with
/// `TRAMA_LIBRARY` apart from the real ones: `TRAMA_BACKUPS=/tmp/trama-backups`.
const BACKUPS_OVERRIDE_ENV: &str = "TRAMA_BACKUPS";

/// Name of the backups folder inside the app data folder, next to the library.
const BACKUPS_DIR: &str = "Backups";

/// The backups folder: the override if set, otherwise inside the app data folder
/// (`~/Library/Application Support/<identifier>/Backups` on macOS). The development
/// build has an app data folder of its own, so its backups stay apart too.
pub fn backups_dir<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<PathBuf> {
    match std::env::var_os(BACKUPS_OVERRIDE_ENV) {
        Some(dir) if !dir.is_empty() => Ok(PathBuf::from(dir)),
        _ => Ok(app.path().app_data_dir()?.join(BACKUPS_DIR)),
    }
}

/// A backup as the frontend sees it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct BackupPayload {
    /// The file's name, which says when and why it was taken.
    pub file_name: String,
    /// Where the file is, to show it in the Finder.
    pub path: String,
    /// When it was taken (UTC milliseconds).
    pub taken_at: i64,
    /// The schema version of the database it holds.
    pub schema_version: u32,
    /// `daily`, `before_migration`, `manual` or `before_restore`.
    #[cfg_attr(test, specta(type = crate::bindings::unions::BackupReason))]
    pub reason: &'static str,
    /// Size of the file, in bytes.
    pub size: u64,
}

impl From<&Backup> for BackupPayload {
    fn from(backup: &Backup) -> Self {
        Self {
            file_name: backup
                .path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            path: path_text(&backup.path),
            taken_at: backup.taken_at,
            schema_version: backup.schema_version,
            reason: backup.reason.as_str(),
            size: backup.size,
        }
    }
}

/// Moves the backups written flat in the backups folder `root` before #379 into the
/// folder of the library each belongs to (`backup::adopt_flat_backups`), once `library`
/// is open. A copy that holds no identifier goes to this library's folder only when it is
/// the `sole_library` this app data folder has used (the default one, no other location
/// chosen nor forced); otherwise to `legacy`, where nothing counts or removes it. Nothing
/// is deleted, and a failure is logged: the library opens anyway.
pub fn adopt(root: &Path, library: &Library, sole_library: bool) {
    let unknown = if sole_library {
        UnknownCopies::ThisLibrary
    } else {
        UnknownCopies::Legacy
    };
    let adopted = library
        .library_id()
        .and_then(|id| backup::adopt_flat_backups(root, id, unknown));
    if let Err(err) = adopted {
        trama_core::diagnostic!("WARN", "cannot move the old backups: {}", err.code());
    }
}

/// What a restore did, as the frontend sees it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct RestoredPayload {
    /// When the backup now in the library's place was taken (UTC milliseconds).
    pub taken_at: i64,
    /// The folder the damaged library's files were put in, when they were.
    pub set_aside: Option<String>,
}

impl From<&Restored> for RestoredPayload {
    fn from(restored: &Restored) -> Self {
        Self {
            taken_at: restored.restored.taken_at,
            set_aside: restored.set_aside.as_deref().map(path_text),
        }
    }
}

/// A core error of a restore as a code the interface translates; its kind goes to the log.
fn restore_code(err: StorageError) -> CommandError {
    trama_core::diagnostic!("WARN", "cannot restore the backup: {}", err.code());
    match err {
        StorageError::LibraryBusy(SourceBusy::Recording) => CommandError::new(LIBRARY_RECORDING),
        StorageError::BackupRunning => CommandError::new(BACKUP_RUNNING),
        StorageError::RestoreRefused(refusal) => CommandError::new(match refusal {
            RestoreRefusal::NotFound => RESTORE_NOT_FOUND,
            RestoreRefusal::Damaged => RESTORE_DAMAGED,
            RestoreRefusal::OtherLibrary => RESTORE_OTHER_LIBRARY,
            RestoreRefusal::NewerSchema { .. } => RESTORE_NEWER,
            RestoreRefusal::JobRunning => RESTORE_JOB_RUNNING,
            RestoreRefusal::UnknownLibrary => RESTORE_UNKNOWN_LIBRARY,
        }),
        StorageError::RestoreFailed {
            reopened: false, ..
        } => CommandError::new(RESTORE_FAILED_CLOSED),
        _ => CommandError::new(RESTORE_FAILED),
    }
}

/// A core error as a code the interface translates; its kind goes to the log.
fn error_code(err: StorageError) -> CommandError {
    trama_core::diagnostic!("WARN", "cannot back up the library: {}", err.code());
    match err {
        StorageError::LibraryBusy(SourceBusy::Recording) => CommandError::new(LIBRARY_RECORDING),
        StorageError::BackupRunning => CommandError::new(BACKUP_RUNNING),
        StorageError::BackupDamaged(_) => CommandError::new(BACKUP_DAMAGED),
        _ => CommandError::new(BACKUP_FAILED),
    }
}

/// The daily backup, from the job runner when it is idle (`EventSink::idle_sweep`): taken
/// when the newest daily copy is a day old, then the old ones are pruned. Not while a
/// meeting records, nor while the app starts or stops a recording; it is then tried at
/// the next idle sweep. The library is locked only to prepare the copy.
pub fn run_daily<R: Runtime>(app: &AppHandle<R>, library: &SharedLibrary) {
    if is_recording(app) {
        return;
    }
    let dir = match backups_dir(app) {
        Ok(dir) => dir,
        Err(_) => {
            trama_core::diagnostic!("WARN", "cannot find the backups folder");
            return;
        }
    };
    match backup::back_up_daily(library, &dir) {
        Ok(Some(backup)) => {
            trama_core::diagnostic!("INFO", "backed up the library ({} bytes)", backup.size)
        }
        Ok(None) => {}
        Err(err) => trama_core::diagnostic!("WARN", "cannot take the daily backup: {}", err.code()),
    }
}

/// A backup of `library` into `dir`, asked for by the user: refused while the app
/// starts, runs or stops a recording (`recording`), then as the core refuses it.
fn back_up_now(
    library: &SharedLibrary,
    recording: bool,
    dir: &Path,
) -> CommandResult<BackupPayload> {
    if recording {
        return Err(CommandError::new(LIBRARY_RECORDING));
    }
    let backup = backup::back_up(library, dir, BackupReason::Manual).map_err(error_code)?;
    Ok(BackupPayload::from(&backup))
}

/// The backups of `library` in the backups folder `root`, newest first: those in its own
/// folder only.
fn backups_in(library: &SharedLibrary, root: &Path) -> CommandResult<Vec<BackupPayload>> {
    let id = trama_core::jobs::lock(library)
        .library_id()
        .map_err(error_code)?;
    let backups =
        backup::list_backups(&backup::library_backups_dir(root, id)).map_err(error_code)?;
    Ok(backups.iter().map(BackupPayload::from).collect())
}

/// Takes a backup now and prunes the old ones. Refused with `library_recording` while a
/// meeting records, `backup_running` while another backup is being written; a copy that
/// fails its check is deleted and answers `backup_damaged`, anything else
/// `backup_failed`.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn backup_now(app: AppHandle) -> CommandResult<BackupPayload> {
    blocking(app, |app| {
        let core = core(app)?;
        let dir = backups_dir(app).map_err(|_| CommandError::new(BACKUP_FAILED))?;
        back_up_now(&core.library, is_recording(app), &dir)
    })
    .await
}

/// The backups of the open library, newest first; `backup_failed` when the folder can't
/// be read, `storage` when no library is open.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn list_backups(app: AppHandle) -> CommandResult<Vec<BackupPayload>> {
    blocking(app, |app| {
        let core = core(app)?;
        let dir = backups_dir(app).map_err(|_| CommandError::new(BACKUP_FAILED))?;
        backups_in(&core.library, &dir)
    })
    .await
}

/// Restores the backup `file_name` over the open `library`, from the backups folder
/// `dir`: refused while the app starts, runs or stops a recording (`recording`) or exports
/// the library (`exporting`), then as the core refuses it.
fn restore_open(
    library: &SharedLibrary,
    recording: bool,
    exporting: &dyn Fn() -> bool,
    dir: &Path,
    file_name: &str,
) -> CommandResult<RestoredPayload> {
    if recording {
        return Err(CommandError::new(LIBRARY_RECORDING));
    }
    let mut library = trama_core::jobs::lock(library);
    // Asked with the library held: an export reads it in steps, each under this lock. One
    // that is between two steps is refused here; one that starts now waits, and reads the
    // restored library from its first step.
    if exporting() {
        return Err(CommandError::new(crate::export::EXPORT_RUNNING));
    }
    let restored = library
        .restore_backup(dir, file_name)
        .map_err(restore_code)?;
    Ok(RestoredPayload::from(&restored))
}

/// Restores the backup `file_name` over the open library (#404); the library as it was is
/// kept first as a backup, and the audio is not touched. Refused with `library_recording`
/// while a meeting records, `restore_job_running` while a job runs, `backup_running` while
/// a backup is being written, `export_running` while the library is exported, and `restore_not_found`, `restore_damaged`,
/// `restore_other_library` or `restore_newer` for a backup that can't be restored: in each
/// case nothing changed. `restore_failed` when it failed and the library is as it was,
/// `restore_failed_closed` when the library could not be opened again.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn restore_backup(app: AppHandle, file_name: String) -> CommandResult<RestoredPayload> {
    blocking(app, move |app| {
        let core = core(app)?;
        let dir = backups_dir(app).map_err(|_| CommandError::new(RESTORE_FAILED))?;
        let restored = restore_open(
            &core.library,
            is_recording(app),
            &|| crate::export::is_exporting(app),
            &dir,
            &file_name,
        );
        // The queue is the restored library's now.
        core.runner.request_sweep();
        restored
    })
    .await
}

/// One restore of a damaged library at a time: the second finds the library open.
static RESTORING_DAMAGED: Mutex<()> = Mutex::new(());

/// Restores the backup `file_name` over the library that did not open at start because
/// it is damaged (#404), then opens it as at start. Its damaged files are copied, as they
/// are, into a folder next to its backups first. Only while that library is the one that
/// did not open, damaged (`invalid_operation` otherwise); refused as [`restore_backup`]
/// is, and with `restore_unknown_library` when the damaged file does not say which
/// library it is. `restore_failed_closed` when it was restored but could not be opened:
/// restart Trama.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn restore_damaged_library(
    app: AppHandle,
    file_name: String,
) -> CommandResult<RestoredPayload> {
    blocking(app, move |app| {
        let _one = RESTORING_DAMAGED
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let settings = app.state::<Settings>();
        let damaged = settings
            .notices
            .iter()
            .any(|notice| notice.code == config_notice::LIBRARY_DAMAGED);
        if !damaged || app.try_state::<Core>().is_some() {
            return Err(CommandError::new(INVALID_OPERATION));
        }
        let dir = backups_dir(app).map_err(|_| CommandError::new(RESTORE_FAILED))?;
        let restored = restore::restore_damaged_library(
            &settings.open_library,
            &dir,
            &file_name,
            SystemClock.now(),
        )
        .map_err(restore_code)?;
        if crate::open_restored_library(app).is_err() {
            return Err(CommandError::new(RESTORE_FAILED_CLOSED));
        }
        Ok(RestoredPayload::from(&restored))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn restore_refusals_become_their_codes() {
        let code = |err: StorageError| restore_code(err).code().to_owned();
        let refused = StorageError::RestoreRefused;
        for (err, expected) in [
            (
                StorageError::LibraryBusy(SourceBusy::Recording),
                LIBRARY_RECORDING,
            ),
            (StorageError::BackupRunning, BACKUP_RUNNING),
            (refused(RestoreRefusal::NotFound), RESTORE_NOT_FOUND),
            (refused(RestoreRefusal::Damaged), RESTORE_DAMAGED),
            (refused(RestoreRefusal::OtherLibrary), RESTORE_OTHER_LIBRARY),
            (
                refused(RestoreRefusal::NewerSchema {
                    found: 20,
                    supported: 15,
                }),
                RESTORE_NEWER,
            ),
            (refused(RestoreRefusal::JobRunning), RESTORE_JOB_RUNNING),
            (
                refused(RestoreRefusal::UnknownLibrary),
                RESTORE_UNKNOWN_LIBRARY,
            ),
            (
                StorageError::RestoreFailed {
                    reason: String::new(),
                    reopened: true,
                },
                RESTORE_FAILED,
            ),
            // Not open again: it says to restart, not that all is as it was.
            (
                StorageError::RestoreFailed {
                    reason: String::new(),
                    reopened: false,
                },
                RESTORE_FAILED_CLOSED,
            ),
            (
                StorageError::Io(std::io::Error::other("disk")),
                RESTORE_FAILED,
            ),
        ] {
            assert_eq!(code(err), expected);
        }
    }

    /// The command's part, on a library and a backups folder of the test's own: refused
    /// while the app records, then restored, with when the copy was taken.
    #[test]
    fn a_backup_is_restored_over_the_open_library() {
        use std::sync::{Arc, Mutex};

        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(dir.path().join("Library")).unwrap();
        let kept = library.create_note("Kickoff", "Some words").unwrap().id;
        let library: SharedLibrary = Arc::new(Mutex::new(library));
        let backups = dir.path().join("Backups");
        let taken = back_up_now(&library, false, &backups).unwrap();
        let later = trama_core::jobs::lock(&library)
            .create_note("Later", "More words")
            .unwrap()
            .id;

        assert_eq!(
            restore_open(&library, true, &|| false, &backups, &taken.file_name),
            Err(CommandError::new(LIBRARY_RECORDING))
        );
        assert!(trama_core::jobs::lock(&library).source(later).is_ok());
        // Nor while the library is being exported.
        assert_eq!(
            restore_open(&library, false, &|| true, &backups, &taken.file_name),
            Err(CommandError::new(crate::export::EXPORT_RUNNING))
        );
        assert!(trama_core::jobs::lock(&library).source(later).is_ok());
        assert_eq!(
            restore_open(&library, false, &|| false, &backups, "not-a-backup.db"),
            Err(CommandError::new(RESTORE_NOT_FOUND))
        );

        let restored =
            restore_open(&library, false, &|| false, &backups, &taken.file_name).unwrap();
        assert_eq!(
            restored,
            RestoredPayload {
                taken_at: taken.taken_at,
                set_aside: None,
            }
        );
        assert!(trama_core::jobs::lock(&library).source(kept).is_ok());
        assert!(trama_core::jobs::lock(&library).source(later).is_err());
        // The library as it was is listed with the others, as a copy before a restore.
        let listed = backups_in(&library, &backups).unwrap();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].reason, "before_restore");
    }

    #[test]
    fn a_backup_crosses_with_the_frontend_names() {
        let backup = Backup {
            path: Path::new("Backups").join(backup::backup_file_name(
                1_796_657_412_345,
                13,
                BackupReason::BeforeMigration,
            )),
            taken_at: 1_796_657_412_345,
            schema_version: 13,
            reason: BackupReason::BeforeMigration,
            size: 4096,
        };
        let json = serde_json::to_value(BackupPayload::from(&backup)).unwrap();
        assert_eq!(
            json["fileName"],
            "trama-backup-20261207T153012.345Z-schema13-before_migration.db"
        );
        assert_eq!(json["takenAt"], 1_796_657_412_345_i64);
        assert_eq!(json["schemaVersion"], 13);
        assert_eq!(json["reason"], "before_migration");
        assert_eq!(json["size"], 4096);
        assert!(json["path"].as_str().unwrap().ends_with(".db"));
    }

    #[test]
    fn core_refusals_become_the_backup_codes() {
        let code = |err: StorageError| error_code(err).code().to_owned();
        assert_eq!(
            code(StorageError::LibraryBusy(SourceBusy::Recording)),
            LIBRARY_RECORDING
        );
        assert_eq!(code(StorageError::BackupRunning), BACKUP_RUNNING);
        assert_eq!(
            code(StorageError::BackupDamaged("integrity check".into())),
            BACKUP_DAMAGED
        );
        assert_eq!(
            code(StorageError::Io(std::io::Error::other("disk full"))),
            BACKUP_FAILED
        );
    }

    /// What the commands do, on a library and a backups folder of the test's own.
    #[test]
    fn a_backup_asked_for_is_written_and_listed() {
        use std::sync::{Arc, Mutex};
        use trama_core::storage::Library;

        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(dir.path().join("Library")).unwrap();
        library.create_note("Kickoff", "Some words").unwrap();
        let library: SharedLibrary = Arc::new(Mutex::new(library));
        let backups = dir.path().join("Backups");
        assert_eq!(backups_in(&library, &backups), Ok(Vec::new()));

        assert_eq!(
            back_up_now(&library, true, &backups),
            Err(CommandError::new(LIBRARY_RECORDING))
        );
        let taken = back_up_now(&library, false, &backups).unwrap();
        assert_eq!(taken.reason, "manual");
        assert_eq!(
            backups_in(&library, &backups).unwrap(),
            std::slice::from_ref(&taken)
        );
        // In the library's own folder.
        let id = trama_core::jobs::lock(&library).library_id().unwrap();
        assert!(Path::new(&taken.path).starts_with(backup::library_backups_dir(&backups, id)));

        // A meeting the core sees recording: the same refusal, and nothing written.
        trama_core::jobs::lock(&library)
            .create_meeting("it", 1_000)
            .unwrap();
        assert_eq!(
            back_up_now(&library, false, &backups),
            Err(CommandError::new(LIBRARY_RECORDING))
        );
        assert_eq!(backups_in(&library, &backups).unwrap().len(), 1);
    }
}
