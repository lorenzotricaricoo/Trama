//! The trash's clock: when a source in it goes for good, and the purge of the sources
//! whose time is up, with their audio on disk. Moving to the trash, restoring and the
//! purge itself are in `sources.rs`.

use std::io::ErrorKind;
use std::path::PathBuf;

use super::{DAY_MS, Library, Purged, Result, TRASH_RETENTION_DAYS, Timestamp, library_relative};

/// When a source moved to the trash at `deleted_at` is removed for good, unless it is
/// restored first.
pub const fn trash_expires_at(deleted_at: Timestamp) -> Timestamp {
    deleted_at + TRASH_RETENTION_DAYS * DAY_MS
}

impl Library {
    /// Removes for good the sources that have been in the trash for
    /// [`TRASH_RETENTION_DAYS`] or more (see [`Library::purge_trash`]). The desktop app
    /// calls it at start and once a day; the caller deletes the audio with
    /// [`Library::delete_purged_audio`].
    pub fn purge_expired_trash(&mut self) -> Result<Purged> {
        // `purge_trash` keeps what was trashed at the cutoff or later: a source trashed
        // exactly 30 days ago goes too.
        let cutoff = self.now() - TRASH_RETENTION_DAYS * DAY_MS + 1;
        self.purge_trash(cutoff)
    }

    /// Deletes from disk the audio files and folders of purged meetings. Files already
    /// gone are not an error, and paths outside the library are never touched. Returns
    /// the paths that could not be deleted, for the caller to log; the sources are gone
    /// either way.
    pub fn delete_purged_audio(&self, purged: &Purged) -> Vec<PathBuf> {
        let mut failed = Vec::new();
        for path in &purged.audio_paths {
            if library_relative(path).is_err() {
                failed.push(path.clone());
                continue;
            }
            let full = self.root().join(path);
            let removed = if full.is_dir() {
                std::fs::remove_dir_all(&full)
            } else {
                std::fs::remove_file(&full)
            };
            match removed {
                Ok(()) => {}
                Err(err) if err.kind() == ErrorKind::NotFound => {}
                Err(_) => failed.push(path.clone()),
            }
        }
        failed
    }
}
