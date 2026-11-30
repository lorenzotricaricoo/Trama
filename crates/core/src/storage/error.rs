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

    /// The meeting's audio is in use, so it can't go to the trash now.
    #[error("the meeting is busy: {0}")]
    SourceBusy(SourceBusy),

    /// A meeting records or is transcribed, so the library can't start over now.
    #[error("the library is busy: a meeting {0}")]
    LibraryBusy(SourceBusy),

    /// The library folder holds a file or folder that is not the library's (the first
    /// one found): moving the folder to the Trash would take it too.
    #[error("the library folder also holds {0:?}")]
    OtherFiles(String),

    /// The library went to the Trash, but no new one could be created in its place: the
    /// library is closed until the app opens one again.
    #[error("the library was moved to the Trash ({}), but no new one could be created: {reason}", trashed.display())]
    NotRecreated { trashed: PathBuf, reason: String },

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
    pub(crate) fn not_found(kind: &'static str, id: impl ToString) -> Self {
        Self::NotFound {
            kind,
            id: id.to_string(),
        }
    }
}
