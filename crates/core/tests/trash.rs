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
    assert!(library.delete_purged_audio(&purged).is_empty());
    assert!(!audio_dir.exists());

    // Deleting again is harmless: the files are already gone.
    assert!(library.delete_purged_audio(&purged).is_empty());
}

#[test]
fn deleting_for_good_now_also_frees_the_audio() {
    let (_dir, clock, mut library) = library();
    let meeting = meeting_with_audio(&mut library, clock.now());
    let audio_dir = library.root().join(Library::meeting_audio_dir(meeting.id));
    library.trash(meeting.id).unwrap();

    let purged = library.delete_for_good(meeting.id).unwrap();
    assert!(library.delete_purged_audio(&purged).is_empty());
    assert!(!audio_dir.exists());
}

#[test]
fn paths_outside_the_library_are_never_deleted() {
    let (_dir, _clock, library) = library();
    let outside = tempfile::NamedTempFile::new().unwrap();
    let purged = Purged {
        sources: Vec::new(),
        audio_paths: vec![
            outside.path().to_path_buf(),
            PathBuf::from("audio/../../escape.wav"),
        ],
    };
    assert_eq!(library.delete_purged_audio(&purged).len(), 2);
    assert!(outside.path().is_file());
}
