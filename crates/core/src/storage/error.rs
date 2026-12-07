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
}
