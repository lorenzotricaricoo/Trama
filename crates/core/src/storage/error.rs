//! Errors raised by the storage layer.

use std::path::PathBuf;

/// Result type of the storage layer.
pub type Result<T, E = StorageError> = std::result::Result<T, E>;

/// What can go wrong while opening or using a library.
#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    /// Another process already owns the library (principle A2).
    #[error("the library at {0} is already open in another process")]
    Locked(PathBuf),

    /// The library was written by a newer version of Trama.
    #[error("the library uses schema version {found}, newer than the supported {supported}")]
    NewerSchema { found: u32, supported: u32 },

    /// No record with this id, or it is in the trash when the operation needs it not to be.
    #[error("{kind} {id} not found")]
    NotFound { kind: &'static str, id: String },

    /// The operation does not apply to this record in its current state.
    #[error("invalid operation: {0}")]
    Invalid(&'static str),

    /// The meeting's audio was deleted (audio retention), so it can't be transcribed again;
    /// its transcript stays as it is.
    #[error("the meeting's audio was deleted")]
    MeetingAudioDeleted,

    /// The meeting's audio is in use, so it can't go to the trash now.
    #[error("the meeting is busy: {0}")]
    SourceBusy(SourceBusy),

    /// A meeting records or is transcribed, so the library can't start over now.
    #[error("the library is busy: a meeting {0}")]
    LibraryBusy(SourceBusy),

    /// The library folder holds a file or folder that is not the library's (the first
    /// one found, and how many there are): moving the folder to the Trash would take
    /// them too.
    #[error("the library folder also holds {first:?} ({count} files that are not the library's)")]
    OtherFiles { first: String, count: usize },

    /// The library path is a symbolic link: moving it to the Trash would move only the
    /// link, and the library would stay where the link points.
    #[error("the library path {} is a link to {}", .0.display(), .1.display())]
    LibraryIsLink(PathBuf, PathBuf),

    /// The library could not be moved to the Trash: nothing was deleted. `reopened` says
    /// whether the library is open again; if not, every later call fails until the app
    /// opens a library again.
    #[error("the library could not be moved to the Trash ({reason}); {}", if *.reopened { "it is open again" } else { "it could not be opened again" })]
    TrashFailed { reason: String, reopened: bool },

    /// The library went to the Trash, but no new one could be created in its place, so
    /// the old one was put back where it was: nothing was deleted. `reopened` says whether
    /// it is open again.
    #[error("no new library could be created ({reason}), so the old one was put back; {}", if *.reopened { "it is open again" } else { "it could not be opened again" })]
    PutBack { reason: String, reopened: bool },

    /// The library went to the Trash, but no new one could be created in its place, and
    /// the old one could not be put back: it is still in the Trash, at `trashed` when the
    /// Trash said where. The library is closed until the app opens one again.
    #[error("the library was moved to the Trash ({}), but no new one could be created: {reason}", trashed.as_deref().map_or_else(|| "the Trash did not say where".into(), |path| path.display().to_string()))]
    NotRecreated {
        trashed: Option<PathBuf>,
        reason: String,
    },

    /// Another backup of the library is being written ([`crate::storage::backup`]).
    #[error("another backup of the library is being written")]
    BackupRunning,

    /// The copy of the database failed the check that makes it a backup, and was deleted.
    #[error("the backup copy did not pass its check: {0}")]
    BackupDamaged(String),

    /// No backup could be written before a migration, so the library was not upgraded
    /// and is not open.
    #[error(
        "no backup could be written before upgrading the library, which was left as it was: {0}"
    )]
    MigrationBackupFailed(#[source] Box<StorageError>),

    /// A backup was not restored (#404), and nothing changed: the library is as it was.
    #[error("the backup was not restored: {0}")]
    RestoreRefused(RestoreRefusal),

    /// Restoring a backup failed once the database was closed. Nothing of the user's was
    /// lost: the library as it was is in place, or in the copy taken before the restore.
    /// `reopened` says whether the library is open again; if not, every later call fails
    /// until the app opens a library again.
    #[error("the backup could not be restored ({reason}); {}", if *.reopened { "the library is open again" } else { "the library could not be opened again" })]
    RestoreFailed { reason: String, reopened: bool },

    /// The database failed the quick check run when the library is opened (`problem` is
    /// the first thing SQLite found), so nothing was migrated nor written. `newest_backup`
    /// is the newest backup in the backups folder given to [`crate::storage::OpenOptions`],
    /// if any.
    #[error("the library's database is damaged: {problem}")]
    Damaged {
        problem: String,
        newest_backup: Option<PathBuf>,
    },

    /// A stored value does not match the schema (a bug or a damaged database).
    #[error("corrupt value in the library: {0}")]
    Corrupt(String),

    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),

    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// Why a meeting can't go to the trash ([`crate::storage::Library::trash`]), and why the
/// library can't start over ([`StorageError::LibraryBusy`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SourceBusy {
    /// It is being recorded: its audio is still being written.
    #[error("it is recording")]
    Recording,
    /// A transcription job for it is queued or running: its audio is being read.
    #[error("it is being transcribed")]
    Transcribing,
}

/// Why a backup was not restored ([`StorageError::RestoreRefused`]): each is checked
/// before anything is touched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RestoreRefusal {
    /// No backup of that name in the library's folder of backups.
    #[error("there is no such backup")]
    NotFound,
    /// The backup fails `integrity_check` or its foreign keys, or is not a library at all.
    #[error("the backup did not pass its check")]
    Damaged,
    /// The backup holds another library's identifier.
    #[error("the backup is of another library")]
    OtherLibrary,
    /// The backup was written by a newer Trama, which this one can't read.
    #[error("the backup has schema version {found}, newer than the supported {supported}")]
    NewerSchema { found: u32, supported: u32 },
    /// A job (a transcription, a summary, the curator, …) is running: it would write its
    /// result into the library it started on.
    #[error("a job is running")]
    JobRunning,
    /// The damaged library's identifier can't be read, so no backup is known to be its.
    #[error("the library's identifier can't be read")]
    UnknownLibrary,
}

impl RestoreRefusal {
    /// The refusal as a code, for the diagnostic log and the app.
    pub fn code(self) -> &'static str {
        match self {
            Self::NotFound => "not_found",
            Self::Damaged => "damaged",
            Self::OtherLibrary => "other_library",
            Self::NewerSchema { .. } => "newer_schema",
            Self::JobRunning => "job_running",
            Self::UnknownLibrary => "unknown_library",
        }
    }
}

impl StorageError {
    /// What went wrong, for the diagnostic log ([`crate::diagnostics`]): the kind of
    /// error, with SQLite's result code or the I/O error kind. Never a path, a file name,
    /// a stored value or SQLite's message, which the [`std::fmt::Display`] text can hold.
    pub fn code(&self) -> String {
        match self {
            Self::Locked(_) => "locked".into(),
            Self::NewerSchema { .. } => "newer_schema".into(),
            Self::NotFound { kind, .. } => format!("not_found:{kind}"),
            Self::Invalid(_) => "invalid".into(),
            Self::MeetingAudioDeleted => "audio_deleted".into(),
            Self::SourceBusy(_) => "source_busy".into(),
            Self::LibraryBusy(_) => "library_busy".into(),
            Self::OtherFiles { .. } => "other_files".into(),
            Self::LibraryIsLink(..) => "library_is_link".into(),
            Self::TrashFailed { .. } => "trash_failed".into(),
            Self::PutBack { .. } => "put_back".into(),
            Self::NotRecreated { .. } => "not_recreated".into(),
            Self::BackupRunning => "backup_running".into(),
            Self::BackupDamaged(_) => "backup_damaged".into(),
            Self::MigrationBackupFailed(err) => format!("migration_backup_failed:{}", err.code()),
            Self::RestoreRefused(refusal) => format!("restore_refused:{}", refusal.code()),
            Self::RestoreFailed { .. } => "restore_failed".into(),
            Self::Damaged { .. } => "damaged".into(),
            Self::Corrupt(_) => "corrupt".into(),
            Self::Sqlite(rusqlite::Error::QueryReturnedNoRows) => "sqlite:no_rows".into(),
            Self::Sqlite(err) => err
                .sqlite_error_code()
                .map_or_else(|| "sqlite".into(), |code| format!("sqlite:{code:?}")),
            Self::Io(err) => format!("io:{:?}", err.kind()),
        }
    }

    pub(crate) fn not_found(kind: &'static str, id: impl ToString) -> Self {
        Self::NotFound {
            kind,
            id: id.to_string(),
        }
    }

    /// Why opening a library failed, for the app to tell the user what to do
    /// ([`OpenFailure`]). Decided from the kind of error and SQLite's result code, never
    /// from a message.
    pub fn open_failure(&self) -> OpenFailure {
        use rusqlite::ErrorCode;
        match self {
            Self::NewerSchema { found, supported } => OpenFailure::NewerSchema {
                found: *found,
                supported: *supported,
            },
            Self::Locked(_) => OpenFailure::Locked,
            Self::MigrationBackupFailed(_) => OpenFailure::MigrationBackupFailed,
            Self::Damaged { newest_backup, .. } => OpenFailure::Damaged {
                newest_backup: newest_backup.clone(),
            },
            // A folder that can't be made or a lock file that can't be written: the disk
            // is gone, or the folder is not the user's to write.
            Self::Io(_) => OpenFailure::Unavailable,
            Self::Sqlite(err) => match err.sqlite_error_code() {
                // Found before the quick check could run, by the first read.
                Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase) => {
                    OpenFailure::Damaged {
                        newest_backup: None,
                    }
                }
                Some(
                    ErrorCode::CannotOpen
                    | ErrorCode::PermissionDenied
                    | ErrorCode::ReadOnly
                    | ErrorCode::SystemIoFailure,
                ) => OpenFailure::Unavailable,
                _ => OpenFailure::Other,
            },
            _ => OpenFailure::Other,
        }
    }
}

/// Why a library could not be opened ([`StorageError::open_failure`]): each says what the
/// user can do about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenFailure {
    /// A newer Trama wrote it: update Trama.
    NewerSchema { found: u32, supported: u32 },
    /// Another Trama has it open: close that one.
    Locked,
    /// The folder or its disk is not there, or can't be read or written: connect the disk
    /// or check the permissions.
    Unavailable,
    /// It needed an upgrade, and the copy taken first could not be written, so it was left
    /// as it was: free some space, or check the backups folder.
    MigrationBackupFailed,
    /// The database is damaged: restore a backup, the newest one if known.
    Damaged { newest_backup: Option<PathBuf> },
    /// Anything else.
    Other,
}
