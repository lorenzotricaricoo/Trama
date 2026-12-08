//! The trash's clock: sources go for good after 30 days, with their audio on disk.

mod common;

use std::path::PathBuf;

use common::{DAY, library};
use trama_core::storage::*;

/// A meeting with one track whose audio and timing files exist on disk.
fn meeting_with_audio(library: &mut Library, at: Timestamp) -> Source {
    let meeting = library.create_meeting("it", at).unwrap();
    let dir = Library::meeting_audio_dir(meeting.id);
    let track = NewTrack {
        role: Role::Me,
        audio_path: dir.join("me.wav"),
        timing_path: Some(dir.join("me.timing")),
        device: None,
    };
    library.add_track(meeting.id, &track).unwrap();
    std::fs::create_dir_all(library.root().join(&dir)).unwrap();
    std::fs::write(library.root().join(&track.audio_path), b"RIFF").unwrap();
    std::fs::write(
        library.root().join(track.timing_path.as_ref().unwrap()),
        b"0",
    )
    .unwrap();
    library
        .set_meeting_status(meeting.id, MeetingStatus::Failed, Some(1_000))
        .unwrap();
    meeting
}

#[test]
fn a_source_expires_thirty_days_after_it_was_trashed() {
    assert_eq!(trash_expires_at(0), TRASH_RETENTION_DAYS * DAY);
    assert_eq!(trash_expires_at(5 * DAY), 35 * DAY);
}

/// The purge tells the screens (#197); a purge that finds nothing tells nothing.
#[test]
fn the_purge_tells_the_screens_when_something_went() {
    let (_dir, clock, mut library) = library();
    let note = library
        .create_note("Old", "Gone after thirty days")
        .unwrap();
    library.trash(note.id).unwrap();
    let seen: std::sync::Arc<std::sync::Mutex<Vec<Vec<KnowledgeKind>>>> = std::sync::Arc::default();
    let sink = std::sync::Arc::clone(&seen);
    library
        .observe_knowledge(move |_, kinds| sink.lock().unwrap().push(kinds))
        .unwrap();

    assert!(library.purge_expired_trash().unwrap().sources.is_empty());
    assert!(seen.lock().unwrap().is_empty());

    clock.advance(TRASH_RETENTION_DAYS * DAY);
    assert_eq!(library.purge_expired_trash().unwrap().sources, [note.id]);
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert!(seen[0].contains(&KnowledgeKind::Trash));
}

#[test]
fn the_daily_purge_removes_what_has_been_in_the_trash_for_thirty_days() {
    let (_dir, clock, mut library) = library();
    let old = library
        .create_note("Old", "Gone after thirty days")
        .unwrap();
    let recent = library.create_note("Recent", "Still in the trash").unwrap();
    let live = library.create_note("Live", "Never trashed").unwrap();

    library.trash(old.id).unwrap();
    clock.advance(DAY);
    library.trash(recent.id).unwrap();

    // One millisecond short of thirty days: nothing goes.
    clock.advance(29 * DAY - 1);
    assert!(library.purge_expired_trash().unwrap().sources.is_empty());

    // Exactly thirty days after it was trashed.
    clock.advance(1);
    let purged = library.purge_expired_trash().unwrap();
    assert_eq!(purged.sources, [old.id]);
    assert!(library.source(old.id).is_err());
    let trash: Vec<Id> = library.list_trash().unwrap().iter().map(|s| s.id).collect();
    assert_eq!(trash, [recent.id]);
    assert!(library.source(live.id).unwrap().deleted_at.is_none());

    // Running again the same day finds nothing more.
    assert!(library.purge_expired_trash().unwrap().sources.is_empty());
}

#[test]
fn the_audio_of_a_purged_meeting_is_deleted_from_disk() {
    let (_dir, clock, mut library) = library();
    let meeting = meeting_with_audio(&mut library, clock.now());
    let audio_dir = library.root().join(Library::meeting_audio_dir(meeting.id));
    assert!(audio_dir.join("me.wav").is_file());

    library.trash(meeting.id).unwrap();
    clock.advance(TRASH_RETENTION_DAYS * DAY);
    let purged = library.purge_expired_trash().unwrap();
    assert_eq!(purged.sources, [meeting.id]);
    assert!(library.delete_pending_audio().unwrap().is_empty());
    assert!(!audio_dir.exists());

    // Deleting again is harmless: nothing is pending any more.
    assert!(library.delete_pending_audio().unwrap().is_empty());
}

#[test]
fn deleting_for_good_now_also_frees_the_audio() {
    let (_dir, clock, mut library) = library();
    let meeting = meeting_with_audio(&mut library, clock.now());
    let audio_dir = library.root().join(Library::meeting_audio_dir(meeting.id));
    library.trash(meeting.id).unwrap();

    library.delete_for_good(meeting.id).unwrap();
    assert!(library.delete_pending_audio().unwrap().is_empty());
    assert!(!audio_dir.exists());
}

/// A document whose kept original is on disk, as the import leaves it (#433).
fn document_with_original(library: &mut Library, name: &str, sha256: &str) -> Source {
    let id = uuid::Uuid::now_v7();
    let original = original_path(id, "docx");
    std::fs::create_dir_all(library.root().join(Library::document_dir(id))).unwrap();
    std::fs::write(library.root().join(&original), b"PK fake docx").unwrap();
    library
        .import_document(&NewDocument {
            id,
            title: name,
            text: "Il preventivo arriva venerdì.",
            format: "docx",
            file_name: &format!("{name}.docx"),
            file_bytes: 12,
            sha256,
            original_path: Some(&original),
            occurred_at: 0,
        })
        .unwrap()
        .unwrap()
}

/// A document in the trash keeps its original and comes back whole; deleted for good, its
/// folder goes, and only its folder (#433).
#[test]
fn a_document_deleted_for_good_leaves_no_file_behind() {
    let (_dir, clock, mut library) = library();
    let offer = document_with_original(&mut library, "Offerta", &"a".repeat(64));
    let other = document_with_original(&mut library, "Contratto", &"b".repeat(64));
    let offer_dir = library.root().join(Library::document_dir(offer.id));
    let other_dir = library.root().join(Library::document_dir(other.id));

    library.trash(offer.id).unwrap();
    assert!(library.delete_pending_audio().unwrap().is_empty());
    assert!(
        offer_dir.join("original.docx").is_file(),
        "the trash keeps it"
    );
    library.restore(offer.id).unwrap();
    assert!(offer_dir.join("original.docx").is_file());
    let file = library.document_file(offer.id).unwrap().unwrap();
    assert_eq!(file.file_name, "Offerta.docx");
    assert_eq!(
        library
            .current_version(offer.id)
            .unwrap()
            .unwrap()
            .body
            .as_deref(),
        Some("Il preventivo arriva venerdì.")
    );

    // Deleted for good now.
    library.trash(offer.id).unwrap();
    let purged = library.delete_for_good(offer.id).unwrap();
    assert_eq!(purged.audio_paths, [Library::document_dir(offer.id)]);
    assert!(library.document_file(offer.id).unwrap().is_none());
    assert!(library.delete_pending_audio().unwrap().is_empty());
    assert!(!offer_dir.exists());
    assert!(
        other_dir.join("original.docx").is_file(),
        "another document's stays"
    );
    assert!(library.root().join(DOCUMENTS_DIR).is_dir());

    // After thirty days in the trash.
    library.trash(other.id).unwrap();
    clock.advance(TRASH_RETENTION_DAYS * DAY);
    assert_eq!(library.purge_expired_trash().unwrap().sources, [other.id]);
    assert!(library.delete_pending_audio().unwrap().is_empty());
    assert!(!other_dir.exists());
}

/// The purge deletes the document's own folder, whatever path its row holds: a row that
/// pointed elsewhere never takes another file with it (#433).
#[test]
fn a_purged_document_deletes_only_its_own_folder() {
    let (_dir, _clock, mut library) = library();
    let elsewhere = library.root().join("audio").join("keep.wav");
    std::fs::write(&elsewhere, b"RIFF").unwrap();
    let id = uuid::Uuid::now_v7();
    library
        .import_document(&NewDocument {
            id,
            title: "Strano",
            text: "Testo.",
            format: "docx",
            file_name: "Strano.docx",
            file_bytes: 4,
            sha256: &"c".repeat(64),
            original_path: Some("audio/keep.wav"),
            occurred_at: 0,
        })
        .unwrap()
        .unwrap();
    library.trash(id).unwrap();
    library.delete_for_good(id).unwrap();
    assert!(library.delete_pending_audio().unwrap().is_empty());
    assert!(elsewhere.is_file());
}

#[test]
fn paths_outside_the_library_are_never_deleted() {
    let (_dir, _clock, library) = library();
    let outside = tempfile::NamedTempFile::new().unwrap();
    let paths = [
        outside.path().to_path_buf(),
        PathBuf::from("audio/../../escape.wav"),
    ];
    assert_eq!(Library::delete_audio_files(library.root(), &paths).len(), 2);
    assert!(outside.path().is_file());
}

#[cfg(unix)]
#[test]
fn audio_that_cannot_be_deleted_stays_pending_until_it_can() {
    use std::os::unix::fs::PermissionsExt;

    let (_dir, clock, mut library) = library();
    let meeting = meeting_with_audio(&mut library, clock.now());
    let audio_dir = library.root().join(Library::meeting_audio_dir(meeting.id));
    library.trash(meeting.id).unwrap();
    library.delete_for_good(meeting.id).unwrap();
    assert!(library.source(meeting.id).is_err());

    // The audio folder is read-only: its files can't be unlinked.
    std::fs::set_permissions(&audio_dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    let failing = library.delete_pending_audio().unwrap();
    // Running as root ignores permissions: nothing to test then.
    if failing.is_empty() {
        return;
    }
    assert!(audio_dir.join("me.wav").exists());
    assert!(!library.pending_audio_deletions().unwrap().is_empty());

    // The next pass, once it is deletable, finishes the job.
    std::fs::set_permissions(&audio_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(library.delete_pending_audio().unwrap().is_empty());
    assert!(!audio_dir.exists());
    assert!(library.pending_audio_deletions().unwrap().is_empty());
}

#[test]
fn a_meeting_that_records_cannot_be_trashed() {
    let (_dir, _clock, mut library) = library();
    let meeting = library.create_meeting("it", 1_000).unwrap();
    let err = library.trash(meeting.id).unwrap_err();
    assert!(matches!(
        err,
        StorageError::SourceBusy(SourceBusy::Recording)
    ));
    assert!(library.list_trash().unwrap().is_empty());
}

#[test]
fn a_meeting_processing_is_trashable_only_without_a_transcribe_job() {
    let (_dir, _clock, mut library) = library();
    let meeting = library.create_meeting("it", 1_000).unwrap();
    library
        .set_meeting_status(meeting.id, MeetingStatus::Processing, Some(60_000))
        .unwrap();

    // With a queued transcription it is busy.
    let job = library
        .enqueue_job(JobKind::Transcribe, meeting.id)
        .unwrap();
    let err = library.trash(meeting.id).unwrap_err();
    assert!(matches!(
        err,
        StorageError::SourceBusy(SourceBusy::Transcribing)
    ));
    assert!(library.list_trash().unwrap().is_empty());

    // Left `processing` with no job, it can go to the trash.
    library.cancel_job(job.id).unwrap();
    library.trash(meeting.id).unwrap();
    assert_eq!(library.list_trash().unwrap().len(), 1);
}

/// The one check of every command that takes a source id (#229): a source in the trash
/// is "not found" like a missing one, with its kind; the frontend recognises these by
/// the ending " not found".
#[test]
fn a_source_in_the_trash_is_not_found_like_a_missing_one() {
    let (_dir, _clock, mut library) = library();
    let note = library.create_note("Kickoff", "x").unwrap();
    let meeting = library.create_meeting("it", 1_000).unwrap();
    library
        .set_meeting_status(meeting.id, MeetingStatus::Failed, Some(1_000))
        .unwrap();
    assert!(library.live_source(note.id).is_ok());
    assert!(library.live_source(meeting.id).is_ok());

    library.trash(note.id).unwrap();
    library.trash(meeting.id).unwrap();
    assert_eq!(
        library.live_source(note.id).unwrap_err().to_string(),
        format!("note {} not found", note.id)
    );
    assert_eq!(
        library.live_source(meeting.id).unwrap_err().to_string(),
        format!("meeting {} not found", meeting.id)
    );
    let missing = Id::now_v7();
    assert_eq!(
        library.live_source(missing).unwrap_err().to_string(),
        format!("source {missing} not found")
    );

    library.restore(note.id).unwrap();
    assert!(library.live_source(note.id).is_ok());
}
