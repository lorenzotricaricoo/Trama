//! The trash: moving a meeting or a note there, restoring it, deleting it for good, and
//! the purge of what has been there for `TRASH_RETENTION_DAYS`, at start and once a day.
//! The core keeps the knowledge in step (`trama_core::storage::source_changes`); this
//! module adds the rules of the interface and deletes the audio of purged meetings from
//! disk.
//!
//! A meeting that is recording or being transcribed can't be moved to the trash: its
//! audio is still being written or read. The core refuses it (`SourceBusy`) and the
//! command answers `source_recording` or `source_transcribing` (see `command.rs`);
//! stopping the recording, or cancelling the transcription, makes it possible.

use tauri::{AppHandle, Runtime};
use trama_core::jobs::{SharedLibrary, lock};
use trama_core::knowledge::views::trash::{self, TrashedSource};
use trama_core::storage::{Id, Library, StorageError, TRASH_RETENTION_DAYS};

use crate::command::{CommandResult, parse_id, with_core, with_library};

/// Moves a source to the trash. The core refuses a meeting that is recording, or being
/// transcribed by a job, with a typed error; it becomes `source_recording` or
/// `source_transcribing`. A source already in the trash stays there.
pub fn move_to_trash(library: &mut Library, id: Id) -> CommandResult<()> {
    Ok(library.trash(id)?)
}

/// Deletes the audio of purged meetings that is still on disk, and keeps what could not
/// be deleted for the next pass. The library is locked only to read and to write the list
/// of pending paths, not while the files are deleted.
pub fn delete_pending_audio(library: &SharedLibrary) {
    let (root, pending) = {
        let library = lock(library);
        match library.pending_audio_deletions() {
            Ok(pending) => (library.root().to_path_buf(), pending),
            Err(err) => {
                trama_core::diagnostic!(
                    "WARN",
                    "cannot read the audio waiting to be deleted: {}",
                    err.code()
                );
                return;
            }
        }
    };
    if pending.is_empty() {
        return;
    }
    let failed = Library::delete_audio_files(&root, &pending);
    if !failed.is_empty() {
        trama_core::diagnostic!(
            "WARN",
            "cannot delete {} purged audio entries; will retry",
            failed.len()
        );
    }
    if let Err(err) = lock(library).settle_audio_deletions(&pending, &failed) {
        trama_core::diagnostic!(
            "WARN",
            "cannot record the audio left to delete: {}",
            err.code()
        );
    }
}

/// Deletes a source in the trash for good, now. Its audio is queued for deletion with the
/// rows; [`delete_pending_audio`] removes it.
pub fn delete_for_good(library: &mut Library, id: Id) -> CommandResult<()> {
    library.delete_for_good(id)?;
    Ok(())
}

/// Removes for good what has been in the trash for [`TRASH_RETENTION_DAYS`]. Returns how
/// many sources went; their audio is deleted by [`delete_pending_audio`].
/// The core's error, whose code goes to the log (#195).
pub fn purge_expired(library: &mut Library) -> Result<usize, StorageError> {
    let purged = library.purge_expired_trash()?;
    Ok(purged.sources.len())
}

/// The sources in the trash, most recently trashed first: the core's read model
/// (`trama_core::knowledge::views::trash`).
pub fn trash_list(library: &Library) -> CommandResult<Vec<TrashedSource>> {
    Ok(trash::trash_list(library)?)
}

/// Tells the menu bar item, which lists the latest meetings, that the sources changed,
/// and the frontend that the jobs waiting with them in the trash may have changed.
fn sources_changed<R: Runtime>(app: &AppHandle<R>) {
    crate::tray::refresh(app);
    crate::jobs::jobs_changed(app);
}

/// Moves a meeting or a note to the trash. Refused with `source_recording` or
/// `source_transcribing` for a meeting that is not done.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn trash_source(app: AppHandle, id: String) -> CommandResult<()> {
    let id = parse_id(&id)?;
    with_core(app, move |app, core| {
        move_to_trash(&mut lock(&core.library), id)?;
        sources_changed(app);
        Ok(())
    })
    .await
}

/// Takes a source out of the trash; what trashing it hid comes back.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn restore_source(app: AppHandle, id: String) -> CommandResult<()> {
    let id = parse_id(&id)?;
    with_core(app, move |app, core| {
        lock(&core.library).restore(id)?;
        // Jobs on the source waited while it was in the trash.
        core.runner.notify();
        sources_changed(app);
        Ok(())
    })
    .await
}

/// Deletes a source in the trash for good, now. It can't be undone. Its audio folders, or
/// a document's kept original, are deleted after the library is unlocked.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn delete_source_for_good(app: AppHandle, id: String) -> CommandResult<()> {
    let id = parse_id(&id)?;
    with_core(app, move |app, core| {
        delete_for_good(&mut lock(&core.library), id)?;
        delete_pending_audio(&core.library);
        sources_changed(app);
        Ok(())
    })
    .await
}

/// The sources in the trash, for the Trash filter of Sources.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn list_trash(app: AppHandle) -> CommandResult<Vec<TrashedSource>> {
    with_library(app, |library| trash_list(library)).await
}

/// The daily purge, run by the job runner when it is idle: at its first idle moment and
/// then once a day of library time, which goes on while the Mac sleeps (TA-18). The rows
/// go under the library lock; the audio folders after it is released. The `knowledge`
/// event follows the commit, as for any other write. Returns whether the purge went
/// through; when it did not (logged), the runner tries again 30 seconds later, then once
/// an hour until it does.
pub fn run_purge<R: Runtime>(app: &AppHandle<R>, library: &SharedLibrary) -> bool {
    let purged = purge_expired(&mut lock(library));
    // Also retries the audio a previous pass could not delete.
    delete_pending_audio(library);
    match purged {
        Ok(0) => true,
        Ok(count) => {
            trama_core::diagnostic!(
                "INFO",
                "removed {count} sources from the trash for good ({TRASH_RETENTION_DAYS} days)"
            );
            sources_changed(app);
            true
        }
        Err(err) => {
            trama_core::diagnostic!("WARN", "cannot purge the trash: {}", err.code());
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::CommandError;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicI64, Ordering};

    use trama_core::storage::{Clock, DAY_MS, MeetingStatus, TRASH_RETENTION_DAYS, Timestamp};

    /// A clock the test moves by hand.
    #[derive(Clone)]
    struct TestClock(Arc<AtomicI64>);

    impl Clock for TestClock {
        fn now(&self) -> Timestamp {
            self.0.load(Ordering::SeqCst)
        }
    }

    fn open() -> (tempfile::TempDir, TestClock, Library) {
        let dir = tempfile::tempdir().unwrap();
        let clock = TestClock(Arc::new(AtomicI64::new(1_800_000_000_000)));
        let library = Library::open_with_clock(dir.path(), Box::new(clock.clone())).unwrap();
        (dir, clock, library)
    }

    #[test]
    fn a_note_goes_to_the_trash_and_comes_back() {
        let (_dir, clock, mut library) = open();
        let note = library
            .create_note("Kickoff", "Anna reviews the contract")
            .unwrap();

        move_to_trash(&mut library, note.id).unwrap();
        let trash = trash_list(&library).unwrap();
        assert_eq!(trash.len(), 1);
        assert_eq!(trash[0].deleted_at, clock.now());
        assert_eq!(
            trash[0].expires_at,
            clock.now() + TRASH_RETENTION_DAYS * DAY_MS
        );
        let json = serde_json::to_value(&trash[0]).unwrap();
        assert_eq!(json["id"], note.id.to_string());
        assert_eq!(json["kind"], "note");
        assert_eq!(json["title"], "Kickoff");
        assert_eq!(json["preview"], "Anna reviews the contract");
        assert!(json["deletedAt"].is_i64() && json["expiresAt"].is_i64());

        // Twice is harmless.
        move_to_trash(&mut library, note.id).unwrap();
        library.restore(note.id).unwrap();
        assert!(trash_list(&library).unwrap().is_empty());
        assert!(library.source(note.id).unwrap().deleted_at.is_none());
    }

    #[test]
    fn the_core_refusals_keep_the_codes_the_interface_knows() {
        // The rule itself is tested in the core; here, only the two codes.
        let (_dir, _clock, mut library) = open();
        let meeting = library.create_meeting("it", 1_000).unwrap();
        assert_eq!(
            move_to_trash(&mut library, meeting.id),
            Err(CommandError::new("source_recording"))
        );
        library
            .set_meeting_status(meeting.id, MeetingStatus::Processing, Some(60_000))
            .unwrap();
        let job = library
            .enqueue_job(trama_core::storage::JobKind::Transcribe, meeting.id)
            .unwrap();
        assert_eq!(
            move_to_trash(&mut library, meeting.id),
            Err(CommandError::new("source_transcribing"))
        );
        assert!(library.list_trash().unwrap().is_empty());

        library
            .set_meeting_status(meeting.id, MeetingStatus::Failed, Some(60_000))
            .unwrap();
        library.cancel_job(job.id).unwrap();
        move_to_trash(&mut library, meeting.id).unwrap();
        let trash = trash_list(&library).unwrap();
        assert_eq!(trash[0].source.kind, "meeting");
        assert_eq!(trash[0].source.status, Some("failed"));
        assert_eq!(trash[0].source.duration_ms, Some(60_000));
    }

    #[test]
    fn only_a_source_in_the_trash_is_deleted_for_good() {
        let (_dir, _clock, mut library) = open();
        let note = library.create_note("Draft", "To delete").unwrap();
        assert_eq!(
            delete_for_good(&mut library, note.id),
            Err(CommandError::new("invalid_operation"))
        );
        assert!(library.source(note.id).is_ok());

        move_to_trash(&mut library, note.id).unwrap();
        delete_for_good(&mut library, note.id).unwrap();
        assert!(library.source(note.id).is_err());
        assert!(trash_list(&library).unwrap().is_empty());
    }

    /// The shell's own pass (read under the lock, delete outside it, settle under it):
    /// audio that cannot be deleted stays on disk and in the pending list, and the next
    /// pass, once it can, deletes it and empties the list.
    #[cfg(unix)]
    #[test]
    fn audio_that_cannot_be_deleted_stays_pending_for_the_next_pass() {
        use std::os::unix::fs::PermissionsExt;
        use std::sync::Mutex;
        use trama_core::storage::{NewTrack, Role};

        let (_dir, _clock, mut library) = open();
        let meeting = library.create_meeting("it", 1_000).unwrap();
        let audio = Library::meeting_audio_dir(meeting.id);
        let track = NewTrack {
            role: Role::Me,
            audio_path: audio.join("me.wav"),
            timing_path: None,
            device: None,
        };
        library.add_track(meeting.id, &track).unwrap();
        let audio_dir = library.root().join(&audio);
        std::fs::create_dir_all(&audio_dir).unwrap();
        std::fs::write(library.root().join(&track.audio_path), b"RIFF").unwrap();
        library
            .set_meeting_status(meeting.id, MeetingStatus::Failed, Some(1_000))
            .unwrap();
        move_to_trash(&mut library, meeting.id).unwrap();
        delete_for_good(&mut library, meeting.id).unwrap();
        let pending = library.pending_audio_deletions().unwrap();
        assert!(pending.contains(&audio), "{pending:?}");
        let library: SharedLibrary = Arc::new(Mutex::new(library));

        // The audio folder is read-only: its file can't be unlinked.
        std::fs::set_permissions(&audio_dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        delete_pending_audio(&library);
        let stuck = audio_dir.join("me.wav").exists();
        std::fs::set_permissions(&audio_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        // Root ignores the permissions, and deletes the file anyway: only then is there
        // nothing to test. The folder was made by this process, so its owner is the
        // effective user.
        let root =
            std::os::unix::fs::MetadataExt::uid(&std::fs::metadata(&audio_dir).unwrap()) == 0;
        if !root {
            assert!(stuck, "a read-only folder keeps its file");
            assert_eq!(
                lock(&library).pending_audio_deletions().unwrap(),
                pending,
                "what failed is kept for the next pass"
            );
        }

        delete_pending_audio(&library);
        assert!(!audio_dir.exists());
        assert!(lock(&library).pending_audio_deletions().unwrap().is_empty());
    }

    #[test]
    fn the_purge_removes_what_has_been_in_the_trash_for_thirty_days() {
        let (_dir, clock, mut library) = open();
        let old = library.create_note("Old", "x").unwrap();
        let recent = library.create_note("Recent", "y").unwrap();
        move_to_trash(&mut library, old.id).unwrap();
        clock.0.fetch_add(DAY_MS, Ordering::SeqCst);
        move_to_trash(&mut library, recent.id).unwrap();

        clock
            .0
            .fetch_add((TRASH_RETENTION_DAYS - 1) * DAY_MS, Ordering::SeqCst);
        assert_eq!(purge_expired(&mut library).unwrap(), 1);
        let left: Vec<String> = trash_list(&library)
            .unwrap()
            .into_iter()
            .map(|row| row.source.id)
            .collect();
        assert_eq!(left, [recent.id.to_string()]);
        assert_eq!(purge_expired(&mut library).unwrap(), 0);
    }
}
