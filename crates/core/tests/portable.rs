//! A library that moves between computers (#379): paths stored with `/`, the library's
//! identifier, and the record of the computer that opened it last.

mod common;

use common::{MINUTE, ManualClock, library};
use tempfile::TempDir;
use trama_core::config::{AppConfig, CONFIG_FILE};
use trama_core::storage::*;

/// The stored text of the paths of a meeting's tracks, as another computer reads it.
fn stored_paths(library: &Library, meeting: Id) -> Vec<(String, Option<String>)> {
    let db = rusqlite::Connection::open(library.root().join(DATABASE_FILE)).unwrap();
    db.prepare("SELECT audio_path, timing_path FROM track WHERE meeting_id = ?1 ORDER BY role")
        .unwrap()
        .query_map([meeting.to_string()], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

#[test]
fn paths_are_stored_with_slashes_on_every_platform() {
    let (_dir, _clock, mut library) = library();
    let meeting = library.create_meeting("it", ManualClock::START).unwrap().id;
    // Built with this platform's separator, as the recorder builds them.
    let folder = Library::meeting_audio_dir(meeting);
    library
        .add_track(
            meeting,
            &NewTrack {
                role: Role::Me,
                audio_path: folder.join("me.wav"),
                timing_path: Some(folder.join("me.timing")),
                device: None,
            },
        )
        .unwrap();
    assert_eq!(
        stored_paths(&library, meeting),
        [(
            format!("audio/{meeting}/me.wav"),
            Some(format!("audio/{meeting}/me.timing"))
        )]
    );
    // Read back as a path of this platform.
    let track = &library.tracks(meeting).unwrap()[0];
    assert_eq!(track.audio_path, folder.join("me.wav"));

    // The audio of a purged meeting, waiting to be deleted: stored with `/` too.
    library
        .set_meeting_status(meeting, MeetingStatus::Ready, Some(1_000))
        .unwrap();
    library.trash(meeting).unwrap();
    library.delete_for_good(meeting).unwrap();
    let pending: Vec<String> =
        serde_json::from_str(&library.setting("trash.pending_audio").unwrap().unwrap()).unwrap();
    assert_eq!(
        pending,
        [
            format!("audio/{meeting}/me.wav"),
            format!("audio/{meeting}/me.timing"),
            format!("audio/{meeting}"),
        ]
    );
    assert_eq!(
        library.pending_audio_deletions().unwrap()[0],
        folder.join("me.wav")
    );
}

#[test]
fn a_library_has_one_identifier_for_its_life() {
    let dir = TempDir::new().unwrap();
    let library = Library::open(dir.path()).unwrap();
    let id = library.library_id().unwrap();
    assert!(!id.is_nil());
    drop(library);
    assert_eq!(Library::open(dir.path()).unwrap().library_id().unwrap(), id);
    // Another library, another identifier.
    let other = TempDir::new().unwrap();
    assert_ne!(
        Library::open(other.path()).unwrap().library_id().unwrap(),
        id
    );
}

/// The computer's identifier of the app settings at `app_data`, made once there.
fn computer(app_data: &std::path::Path) -> Id {
    let path = app_data.join(CONFIG_FILE);
    let mut config = AppConfig::load(&path).config;
    let (id, made) = config.ensure_computer_id();
    if made {
        config.save(&path).unwrap();
    }
    id
}

/// Two "computers", each with its own settings file, open the same library in turn: the
/// library records the one that opened it last, when, with which Trama and on which
/// platform. Opening it without an opener (a check, a tool) or backing it up records
/// nothing.
#[test]
fn the_last_opener_is_the_computer_that_opened_the_library_for_work() {
    let (mac, pc) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let (mac_id, pc_id) = (computer(mac.path()), computer(pc.path()));
    assert_ne!(mac_id, pc_id);
    // Made once: the same identifier at the next start.
    assert_eq!(computer(mac.path()), mac_id);

    let dir = TempDir::new().unwrap();
    let clock = ManualClock::new();
    let open = |computer: Id, version: &str| {
        Library::open_with(
            dir.path(),
            OpenOptions::new()
                .clock(Box::new(clock.clone()))
                .opener(Opener::new(computer, version)),
        )
        .unwrap()
    };

    // A new library: nobody opened it before.
    let library = Library::open(dir.path()).unwrap();
    assert_eq!(library.last_opener().unwrap(), None);
    drop(library);

    let library = open(mac_id, "0.4.0");
    let first = library.last_opener().unwrap().unwrap();
    assert_eq!(
        first,
        LastOpener {
            computer_id: mac_id,
            opened_at: ManualClock::START,
            app_version: "0.4.0".into(),
            platform: platform().into(),
        }
    );
    assert!(["macos", "windows", "linux"].contains(&first.platform.as_str()));
    // A backup reads the library: it records nothing.
    let backups = TempDir::new().unwrap();
    library
        .prepare_backup(BackupReason::Manual)
        .unwrap()
        .write(backups.path())
        .unwrap();
    drop(library);

    clock.advance(MINUTE);
    let library = open(pc_id, "0.4.1");
    let second = library.last_opener().unwrap().unwrap();
    assert_eq!(
        (
            second.computer_id,
            second.opened_at,
            second.app_version.as_str()
        ),
        (pc_id, ManualClock::START + MINUTE, "0.4.1")
    );
    drop(library);

    // Opened without an opener: the record stays the other computer's.
    clock.advance(MINUTE);
    let library = Library::open(dir.path()).unwrap();
    assert_eq!(library.last_opener().unwrap(), Some(second));
}
