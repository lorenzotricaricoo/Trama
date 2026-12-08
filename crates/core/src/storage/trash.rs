//! The trash's clock: when a source in it goes for good, and the purge of the sources
//! whose time is up, with their audio on disk. Moving to the trash, restoring and the
//! purge itself are in `sources.rs`.
//!
//! The audio of purged meetings is deleted from a persisted list of pending paths: the
//! purge adds them in the transaction that removes the rows, and a path leaves the list
//! only once it is gone from disk, so a failure is retried by the next pass.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, params};

use super::{
    DAY_MS, Library, Purged, Result, StorageError, TRASH_RETENTION_DAYS, Timestamp, library_path,
    library_relative, setting_key,
};

/// When a source moved to the trash at `deleted_at` is removed for good, unless it is
/// restored first.
pub const fn trash_expires_at(deleted_at: Timestamp) -> Timestamp {
    deleted_at + TRASH_RETENTION_DAYS * DAY_MS
}

impl Library {
    /// Removes for good the sources that have been in the trash for
    /// [`TRASH_RETENTION_DAYS`] or more (see [`Library::purge_trash`]). The desktop app
    /// calls it at start and once a day; the audio is deleted afterwards
    /// ([`Library::delete_pending_audio`]).
    pub fn purge_expired_trash(&mut self) -> Result<Purged> {
        // `purge_trash` keeps what was trashed at the cutoff or later: a source trashed
        // exactly 30 days ago goes too.
        let cutoff = self.now() - TRASH_RETENTION_DAYS * DAY_MS + 1;
        self.purge_trash(cutoff)
    }

    /// The audio paths of purged meetings not deleted from disk yet, relative to the
    /// library. [`Library::purge_trash`] and [`Library::delete_for_good`] add them in the
    /// same transaction that removes the rows, so a failure to delete is never forgotten.
    pub fn pending_audio_deletions(&self) -> Result<Vec<PathBuf>> {
        Ok(read_pending(
            self.setting(setting_key::TRASH_PENDING_AUDIO)?,
        ))
    }

    /// Records that `attempted` paths (from [`Library::pending_audio_deletions`]) were
    /// tried and that `failed` ones are still on disk: the other attempted paths leave
    /// the list, and what was added meanwhile stays. A failed path outside the library is
    /// dropped too: it is never touched, so retrying it is pointless.
    pub fn settle_audio_deletions(
        &mut self,
        attempted: &[PathBuf],
        failed: &[PathBuf],
    ) -> Result<()> {
        let mut pending = self.pending_audio_deletions()?;
        pending
            .retain(|path| !attempted.contains(path) || failed.contains(path) && is_inside(path));
        let value = write_pending(&pending)?;
        self.set_setting(setting_key::TRASH_PENDING_AUDIO, &value)
    }

    /// Deletes from disk the audio files and folders at `paths`, relative to the library
    /// at `root`. Files already gone are not an error, and paths outside the library are
    /// never touched. Returns the paths that could not be deleted. It does not need the
    /// library, so callers run it without holding the lock.
    pub fn delete_audio_files(root: &Path, paths: &[PathBuf]) -> Vec<PathBuf> {
        let mut failed = Vec::new();
        for path in paths {
            if !is_inside(path) {
                failed.push(path.clone());
                continue;
            }
            let full = root.join(path);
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

    /// Deletes the pending audio ([`Library::pending_audio_deletions`]) and forgets what
    /// went; returns the paths that stay for the next pass. It holds the library all the
    /// time: the desktop app runs the three steps apart instead, so as not to block it.
    pub fn delete_pending_audio(&mut self) -> Result<Vec<PathBuf>> {
        let pending = self.pending_audio_deletions()?;
        let failed = Self::delete_audio_files(self.root(), &pending);
        self.settle_audio_deletions(&pending, &failed)?;
        Ok(failed)
    }
}

fn is_inside(path: &Path) -> bool {
    library_relative(path).is_ok()
}

/// The stored list of pending paths, each read with either separator
/// ([`super::library_path`]): a library written by Windows before #379 stored `\`.
fn read_pending(value: Option<String>) -> Vec<PathBuf> {
    value
        .and_then(|value| serde_json::from_str::<Vec<String>>(&value).ok())
        .unwrap_or_default()
        .iter()
        .map(|stored| library_path(stored))
        .collect()
}

/// The list of pending paths as stored: JSON, each path inside the library written with
/// `/` ([`library_relative`]); one outside it (never queued, but kept if found) as it is.
fn write_pending(pending: &[PathBuf]) -> Result<String> {
    let stored: Vec<String> = pending
        .iter()
        .map(|path| library_relative(path).unwrap_or_else(|_| path.to_string_lossy().into_owned()))
        .collect();
    serde_json::to_string(&stored).map_err(|err| StorageError::Corrupt(err.to_string()))
}

/// Adds `paths` to the pending audio deletions, inside the caller's transaction.
pub(super) fn queue_audio_deletions(tx: &Connection, paths: &[PathBuf]) -> Result<()> {
    if paths.is_empty() {
        return Ok(());
    }
    let current: Option<String> = tx
        .query_row(
            "SELECT value FROM setting WHERE key = ?1",
            [setting_key::TRASH_PENDING_AUDIO],
            |row| row.get(0),
        )
        .optional()?;
    let mut pending = read_pending(current);
    for path in paths {
        if !pending.contains(path) {
            pending.push(path.clone());
        }
    }
    let value = write_pending(&pending)?;
    tx.execute(
        "INSERT INTO setting (key, value) VALUES (?1, ?2)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        params![setting_key::TRASH_PENDING_AUDIO, value],
    )?;
    Ok(())
}
