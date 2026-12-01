//! The trash: moving a meeting or a note there, restoring it, deleting it for good, and
//! the purge of what has been there for 30 days, at start and once a day. The core keeps
//! the knowledge in step (`trama_core::storage::source_changes`); this module adds the
//! rules of the interface and deletes the audio of purged meetings from disk.
//!
//! A meeting that is recording or being transcribed can't be moved to the trash: its
//! audio is still being written or read. The core refuses it (`SourceBusy`) and the
//! command maps that to [`SOURCE_RECORDING`] or [`SOURCE_TRANSCRIBING`]; stopping the
//! recording, or cancelling the transcription, makes it possible.

use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Runtime, State};
use trama_core::jobs::{SharedLibrary, lock};
use trama_core::storage::{
    Id, Library, MeetingBrief, SourceBusy, SourceKind, SourceListItem, StorageError, Timestamp,
    trash_expires_at,
};

use crate::jobs::Core;
use crate::knowledge::storage_error;
use crate::notes::{SourcePayload, source_payload};

/// Code of a meeting that can't go to the trash while it records.
pub const SOURCE_RECORDING: &str = "source_recording";
/// Code of a meeting that can't go to the trash while it is transcribed.
pub const SOURCE_TRANSCRIBING: &str = "source_transcribing";

/// How often the purge runs while the app is open.
const PURGE_EVERY: Duration = Duration::from_secs(24 * 60 * 60);

/// A source in the trash, as the Trash filter of Sources lists it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TrashedSourcePayload {
    #[serde(flatten)]
    pub source: SourcePayload,
    /// When it was moved to the trash.
    pub deleted_at: Timestamp,
    /// When it goes for good, unless restored first.
    pub expires_at: Timestamp,
}

fn parse_id(id: &str) -> Result<Id, String> {
    Id::parse_str(id).map_err(|_| format!("invalid source id {id:?}"))
}

/// Moves a source to the trash. The core refuses a meeting that is recording, or being
/// transcribed by a job, with a typed error; it becomes [`SOURCE_RECORDING`] or
/// [`SOURCE_TRANSCRIBING`]. A source already in the trash stays there.
pub fn move_to_trash(library: &mut Library, id: Id) -> Result<(), String> {
    library.trash(id).map_err(|err| match err {
        StorageError::SourceBusy(SourceBusy::Recording) => SOURCE_RECORDING.to_owned(),
        StorageError::SourceBusy(SourceBusy::Transcribing) => SOURCE_TRANSCRIBING.to_owned(),
        other => storage_error(other),
    })
}

/// Fails with "<kind> <id> not found" for a source in the trash, like the note commands do
/// for a note: the page of a source in the trash must not open as a live one.
pub fn ensure_not_trashed(library: &Library, id: Id) -> Result<(), String> {
    let source = library.source(id).map_err(storage_error)?;
    if source.deleted_at.is_some() {
        return Err(format!("{} {id} not found", source.kind.as_str()));
    }
    Ok(())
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
pub fn delete_for_good(library: &mut Library, id: Id) -> Result<(), String> {
    library.delete_for_good(id).map_err(storage_error)?;
    Ok(())
}

/// Removes for good what has been in the trash for 30 days. Returns how many sources went;
/// their audio is deleted by [`delete_pending_audio`].
/// The core's error, whose code goes to the log (#195).
pub fn purge_expired(library: &mut Library) -> Result<usize, StorageError> {
    let purged = library.purge_expired_trash()?;
    Ok(purged.sources.len())
}

/// The sources in the trash, most recently trashed first.
pub fn trash_list(library: &Library) -> Result<Vec<TrashedSourcePayload>, String> {
    let sources = library.list_trash().map_err(storage_error)?;
    sources
        .into_iter()
        .map(|source| {
            let (text_start, meeting) = match source.kind {
                SourceKind::Note => {
                    let version = library.current_version(source.id).map_err(storage_error)?;
                    (version.and_then(|version| version.body), None)
                }
                SourceKind::Meeting => {
                    let meeting = library.meeting(source.id).map_err(storage_error)?;
                    let brief = MeetingBrief {
                        status: meeting.status,
                        duration_ms: meeting.duration_ms,
                    };
                    (None, Some(brief))
                }
            };
            let deleted_at = source.deleted_at.unwrap_or_default();
            let item = SourceListItem {
                source,
                text_start,
                meeting,
            };
            Ok(TrashedSourcePayload {
                source: source_payload(&item),
                deleted_at,
                expires_at: trash_expires_at(deleted_at),
            })
        })
        .collect()
}

/// Tells the menu bar item, which lists the latest meetings, that the sources changed.
fn sources_changed<R: Runtime>(app: &AppHandle<R>) {
    crate::tray::refresh(app);
}

/// Moves a meeting or a note to the trash. Refused with [`SOURCE_RECORDING`] or
/// [`SOURCE_TRANSCRIBING`] for a meeting that is not done.
#[tauri::command]
pub fn trash_source(app: AppHandle, core: State<'_, Core>, id: String) -> Result<(), String> {
    move_to_trash(&mut lock(&core.library), parse_id(&id)?)?;
    sources_changed(&app);
    Ok(())
}

/// Takes a source out of the trash; what trashing it hid comes back.
#[tauri::command]
pub fn restore_source(app: AppHandle, core: State<'_, Core>, id: String) -> Result<(), String> {
    lock(&core.library)
        .restore(parse_id(&id)?)
        .map_err(storage_error)?;
    // Jobs on the source waited while it was in the trash.
    core.runner.notify();
    sources_changed(&app);
    Ok(())
}

/// Deletes a source in the trash for good, now. It can't be undone.
#[tauri::command]
pub fn delete_source_for_good(
    app: AppHandle,
    core: State<'_, Core>,
    id: String,
) -> Result<(), String> {
    delete_for_good(&mut lock(&core.library), parse_id(&id)?)?;
    delete_pending_audio(&core.library);
    sources_changed(&app);
    Ok(())
}

/// The sources in the trash, for the Trash filter of Sources.
#[tauri::command]
pub fn list_trash(core: State<'_, Core>) -> Result<Vec<TrashedSourcePayload>, String> {
    trash_list(&lock(&core.library))
}

/// Purges the trash now and then once a day, on a thread of its own, for as long as the
/// app runs.
pub fn start_purge<R: Runtime>(app: &AppHandle<R>, library: SharedLibrary) {
    let app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("trama-trash".into())
        .spawn(move || run_purge(&app, &library));
    if spawned.is_err() {
        trama_core::diagnostic!("WARN", "cannot start the purge of the trash");
    }
}

fn run_purge<R: Runtime>(app: &AppHandle<R>, library: &SharedLibrary) {
    loop {
        let purged = purge_expired(&mut lock(library));
        // Also retries the audio a previous pass could not delete.
        delete_pending_audio(library);
        match purged {
            Ok(0) => {}
            Ok(count) => {
                trama_core::diagnostic!(
                    "INFO",
                    "removed {count} sources from the trash for good (30 days)"
                );
                sources_changed(app);
            }
            Err(err) => trama_core::diagnostic!("WARN", "cannot purge the trash: {}", err.code()),
        }
        std::thread::sleep(PURGE_EVERY);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicI64, Ordering};

    use trama_core::storage::{Clock, DAY_MS, MeetingStatus, TRASH_RETENTION_DAYS};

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
            Err(SOURCE_RECORDING.to_owned())
        );
        library
            .set_meeting_status(meeting.id, MeetingStatus::Processing, Some(60_000))
            .unwrap();
        let job = library
            .enqueue_job(trama_core::storage::JobKind::Transcribe, meeting.id)
            .unwrap();
        assert_eq!(
            move_to_trash(&mut library, meeting.id),
            Err(SOURCE_TRANSCRIBING.to_owned())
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
    fn a_source_in_the_trash_is_not_found_like_a_missing_one() {
        let (_dir, _clock, mut library) = open();
        let note = library.create_note("Kickoff", "x").unwrap();
        let meeting = library.create_meeting("it", 1_000).unwrap();
        library
            .set_meeting_status(meeting.id, MeetingStatus::Failed, Some(1_000))
            .unwrap();
        assert!(ensure_not_trashed(&library, note.id).is_ok());
        assert!(ensure_not_trashed(&library, meeting.id).is_ok());

        move_to_trash(&mut library, note.id).unwrap();
        move_to_trash(&mut library, meeting.id).unwrap();
        // The frontend recognises these by the ending " not found".
        assert_eq!(
            ensure_not_trashed(&library, note.id),
            Err(format!("note {} not found", note.id))
        );
        assert_eq!(
            ensure_not_trashed(&library, meeting.id),
            Err(format!("meeting {} not found", meeting.id))
        );
    }

    #[test]
    fn only_a_source_in_the_trash_is_deleted_for_good() {
        let (_dir, _clock, mut library) = open();
        let note = library.create_note("Draft", "To delete").unwrap();
        assert!(delete_for_good(&mut library, note.id).is_err());
        assert!(library.source(note.id).is_ok());

        move_to_trash(&mut library, note.id).unwrap();
        delete_for_good(&mut library, note.id).unwrap();
        assert!(library.source(note.id).is_err());
        assert!(trash_list(&library).unwrap().is_empty());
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
