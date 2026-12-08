//! Backups of the library (#345): a verified copy, written through a connection of its
//! own, before a migration, once a day, and pruned; in a folder for each library (#379).

mod common;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use common::{DAY, MINUTE, ManualClock, library};
use tempfile::TempDir;
use trama_core::jobs::{SharedLibrary, lock};
use trama_core::storage::backup::{
    Adopted, LEGACY_DIR, UnknownCopies, adopt_flat_backups, back_up, back_up_daily,
    backup_file_name, library_backups_dir, list_backups, parse_backup_file_name,
};
use trama_core::storage::*;

/// The schema version the old library of these tests was written with: the one its
/// migrations reach, whatever this build's is, so a new migration does not move it.
const OLD_SCHEMA: u32 = OLD_MIGRATIONS.len() as u32;
// The old library must need a migration.
const _: () = assert!(OLD_SCHEMA < SCHEMA_VERSION);

/// The migration scripts of the old schema, as the earlier release ran them.
const OLD_MIGRATIONS: &[&str] = &[
    include_str!("../src/storage/migrations/0001_initial.sql"),
    include_str!("../src/storage/migrations/0002_jobs.sql"),
    include_str!("../src/storage/migrations/0003_providers.sql"),
    include_str!("../src/storage/migrations/0004_model_usage.sql"),
    include_str!("../src/storage/migrations/0005_audio_retention.sql"),
    include_str!("../src/storage/migrations/0006_knowledge.sql"),
    include_str!("../src/storage/migrations/0007_knowledge_search.sql"),
    include_str!("../src/storage/migrations/0008_change_source.sql"),
    include_str!("../src/storage/migrations/0009_maintenance.sql"),
    include_str!("../src/storage/migrations/0010_page_sections.sql"),
    include_str!("../src/storage/migrations/0011_curation_replies.sql"),
    include_str!("../src/storage/migrations/0012_retired_doubts.sql"),
];

/// A library folder whose database an earlier release wrote, at [`OLD_SCHEMA`], with one
/// setting in it.
fn old_library() -> TempDir {
    let dir = TempDir::new().unwrap();
    let conn = rusqlite::Connection::open(dir.path().join(DATABASE_FILE)).unwrap();
    conn.pragma_update(None, "journal_mode", "WAL").unwrap();
    for (index, script) in OLD_MIGRATIONS.iter().enumerate() {
        conn.execute_batch(script).unwrap();
        conn.pragma_update(None, "user_version", index as u32 + 1)
            .unwrap();
    }
    conn.execute(
        "INSERT INTO setting (key, value) VALUES ('meeting.language', 'it')",
        [],
    )
    .unwrap();
    dir
}

fn shared(library: Library) -> SharedLibrary {
    Arc::new(Mutex::new(library))
}

/// The folder of `library`'s backups in the backups folder `root`.
fn folder_of(root: &Path, library: &Library) -> PathBuf {
    library_backups_dir(root, library.library_id().unwrap())
}

/// The folder of a shared library's backups in the backups folder `root`.
fn shared_folder(root: &Path, library: &SharedLibrary) -> PathBuf {
    folder_of(root, &lock(library))
}

/// The names of the files in `dir`, sorted.
fn files(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = match std::fs::read_dir(dir) {
        Ok(entries) => entries
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect(),
        Err(_) => Vec::new(),
    };
    names.sort();
    names
}

fn schema_of(path: &Path) -> u32 {
    let conn =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    conn.pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap()
}

#[test]
fn a_backup_has_every_committed_row_still_in_the_write_ahead_log() {
    let (dir, _clock, mut library) = library();
    let mut notes = Vec::new();
    for n in 0..50 {
        notes.push(
            library
                .create_note(&format!("Nota {n}"), "Il budget del progetto Atlas")
                .unwrap()
                .id,
        );
    }
    // Nothing has been checkpointed yet: the rows are in the log, not in the database.
    let wal = dir.path().join(format!("{DATABASE_FILE}-wal"));
    assert!(std::fs::metadata(&wal).unwrap().len() > 0);
    let library = shared(library);
    let backups = TempDir::new().unwrap();
    let mine = shared_folder(backups.path(), &library);

    let backup = back_up(&library, backups.path(), BackupReason::Manual).unwrap();
    // The app went on writing meanwhile; the copy is the snapshot it read.
    lock(&library)
        .create_note("Dopo", "Non nel backup")
        .unwrap();

    assert_eq!(backup.reason, BackupReason::Manual);
    assert_eq!(backup.schema_version, SCHEMA_VERSION);
    assert_eq!(backup.size, std::fs::metadata(&backup.path).unwrap().len());
    assert_eq!(
        parse_backup_file_name(&backup.path.file_name().unwrap().to_string_lossy()),
        Some((ManualClock::START, SCHEMA_VERSION, BackupReason::Manual))
    );
    // One file, which needs no log beside it: its header says rollback journal, not WAL.
    let header = std::fs::read(&backup.path).unwrap();
    assert_eq!(header[18..20], [1, 1]);
    // In the folder of this library, named after its identifier.
    assert_eq!(backup.path.parent(), Some(mine.as_path()));
    assert_eq!(
        files(backups.path()),
        [mine.file_name().unwrap().to_string_lossy()]
    );
    assert_eq!(
        files(&mine),
        [backup.path.file_name().unwrap().to_string_lossy()]
    );
    assert_eq!(list_backups(&mine).unwrap(), std::slice::from_ref(&backup));

    // It opens as a library in a new folder, with every row and the search index.
    let restored_dir = TempDir::new().unwrap();
    std::fs::copy(&backup.path, restored_dir.path().join(DATABASE_FILE)).unwrap();
    let restored = Library::open(restored_dir.path()).unwrap();
    for id in &notes {
        assert!(restored.source(*id).is_ok());
    }
    assert_eq!(restored.search("Atlas", 100).unwrap().len(), notes.len());
    assert!(restored.search("Dopo", 10).unwrap().is_empty());
}

#[test]
fn a_copy_that_fails_the_check_is_deleted_and_reported() {
    let (_dir, _clock, mut library) = library();
    for n in 0..20 {
        library
            .create_note(&format!("Nota {n}"), &"testo ".repeat(200))
            .unwrap();
    }
    let backups = TempDir::new().unwrap();
    let mine = folder_of(backups.path(), &library);
    let truncate = |path: &Path| {
        let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        let len = file.metadata().unwrap().len();
        file.set_len(len / 2).unwrap();
    };

    let err = library
        .prepare_backup(BackupReason::Manual)
        .unwrap()
        .write_damaged(backups.path(), &truncate)
        .unwrap_err();
    assert!(matches!(err, StorageError::BackupDamaged(_)), "{err:?}");
    assert_eq!(err.code(), "backup_damaged");
    assert!(files(&mine).is_empty(), "{:?}", files(&mine));

    // An empty file is a valid database, but not the library's: also refused.
    let empty = |path: &Path| {
        std::fs::OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_len(0)
            .unwrap();
    };
    let err = library
        .prepare_backup(BackupReason::Manual)
        .unwrap()
        .write_damaged(backups.path(), &empty)
        .unwrap_err();
    assert!(matches!(err, StorageError::BackupDamaged(_)), "{err:?}");
    assert!(files(&mine).is_empty());

    // The next backup works.
    library
        .prepare_backup(BackupReason::Manual)
        .unwrap()
        .write(backups.path())
        .unwrap();
    assert_eq!(list_backups(&mine).unwrap().len(), 1);
}

#[test]
fn a_backup_cut_short_is_removed_by_the_next_one() {
    let (_dir, clock, library) = library();
    let library = shared(library);
    let backups = TempDir::new().unwrap();
    let mine = shared_folder(backups.path(), &library);
    std::fs::create_dir_all(&mine).unwrap();
    // What a crash during the copy leaves, and files that are not Trama's backups.
    let name = backup_file_name(clock.now() - DAY, SCHEMA_VERSION, BackupReason::Daily);
    let partial = format!("{name}.partial");
    std::fs::write(mine.join(&partial), b"half a copy").unwrap();
    std::fs::write(mine.join("notes.txt"), b"mine").unwrap();
    std::fs::write(mine.join("other.partial"), b"mine too").unwrap();
    assert!(list_backups(&mine).unwrap().is_empty());

    let backup = back_up(&library, backups.path(), BackupReason::Manual).unwrap();
    let mut expected = vec![
        backup
            .path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned(),
        "notes.txt".to_owned(),
        "other.partial".to_owned(),
    ];
    expected.sort();
    assert_eq!(files(&mine), expected);
}

#[test]
fn old_backups_are_pruned_and_other_files_are_left() {
    let (_dir, clock, library) = library();
    let library = shared(library);
    let backups = TempDir::new().unwrap();
    let mine = shared_folder(backups.path(), &library);
    std::fs::create_dir_all(&mine).unwrap();
    std::fs::write(mine.join("notes.txt"), b"mine").unwrap();
    let mut taken = Vec::new();
    for _ in 0..9 {
        taken.push(back_up_daily(&library, backups.path()).unwrap().unwrap());
        clock.advance(DAY);
    }

    let kept = list_backups(&mine).unwrap();
    assert_eq!(kept.len(), 7);
    // The newest seven, newest first.
    let expected: Vec<_> = taken.iter().rev().take(7).cloned().collect();
    assert_eq!(kept, expected);
    assert!(mine.join("notes.txt").exists());
}

#[test]
fn an_old_library_is_backed_up_at_its_old_schema_before_it_is_migrated() {
    let dir = old_library();
    let backups = TempDir::new().unwrap();
    let library = Library::open_with(
        dir.path(),
        OpenOptions::new()
            .clock(Box::new(ManualClock::new()))
            .backups(backups.path()),
    )
    .unwrap();
    assert_eq!(library.schema_version().unwrap(), SCHEMA_VERSION);
    assert_eq!(library.meeting_language().unwrap(), "it");

    // The old library had no identifier yet: it got one before the copy was taken, and
    // the copy is in that library's folder, alone there.
    let id = library.library_id().unwrap();
    let mine = library_backups_dir(backups.path(), id);
    assert_eq!(files(backups.path()), [id.to_string()]);
    let taken = list_backups(&mine).unwrap();
    assert_eq!(taken.len(), 1);
    assert_eq!(taken[0].reason, BackupReason::BeforeMigration);
    assert_eq!(taken[0].schema_version, OLD_SCHEMA);
    assert_eq!(taken[0].taken_at, ManualClock::START);
    // The copy is the library as it was, at the old schema, with its data.
    assert_eq!(schema_of(&taken[0].path), OLD_SCHEMA);
    let conn = rusqlite::Connection::open_with_flags(
        &taken[0].path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let language: String = conn
        .query_row(
            "SELECT value FROM setting WHERE key = 'meeting.language'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(language, "it");
    // It carries the library's identifier, so it is known for this library's wherever
    // it is put.
    let copy_id: String = conn
        .query_row(
            "SELECT value FROM setting WHERE key = 'library.id'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(copy_id, id.to_string());
    drop(conn);
    // And it still opens as a library, which is upgraded with the same identifier.
    let restored = TempDir::new().unwrap();
    std::fs::copy(&taken[0].path, restored.path().join(DATABASE_FILE)).unwrap();
    let reopened = Library::open(restored.path()).unwrap();
    assert_eq!(reopened.library_id().unwrap(), id);
    assert_eq!(reopened.meeting_language().unwrap(), "it");
    drop(reopened);

    // Up to date now: opening it again takes no other backup, and keeps its identifier.
    drop(library);
    let library =
        Library::open_with(dir.path(), OpenOptions::new().backups(backups.path())).unwrap();
    assert_eq!(library.library_id().unwrap(), id);
    drop(library);
    assert_eq!(list_backups(&mine).unwrap().len(), 1);
}

/// An old backup (#404) is restored at its own schema, then upgraded as the library opens
/// it again, after a backup before the migration, as any old library.
#[test]
fn an_old_backup_is_restored_and_upgraded() {
    let dir = old_library();
    let backups = TempDir::new().unwrap();
    let mut library = Library::open_with(
        dir.path(),
        OpenOptions::new()
            .clock(Box::new(ManualClock::new()))
            .backups(backups.path()),
    )
    .unwrap();
    let mine = folder_of(backups.path(), &library);
    let old = list_backups(&mine).unwrap().remove(0);
    assert_eq!(old.schema_version, OLD_SCHEMA);
    let later = library
        .create_note("Dopo", "Dopo l'aggiornamento")
        .unwrap()
        .id;

    let name = old.path.file_name().unwrap().to_string_lossy().into_owned();
    let restored = library.restore_backup(backups.path(), &name).unwrap();
    assert_eq!(restored.restored, old);
    assert_eq!(library.schema_version().unwrap(), SCHEMA_VERSION);
    assert_eq!(library.meeting_language().unwrap(), "it");
    assert!(library.source(later).is_err());
    // The copy restored, the library before the restore, and the restored library before
    // its upgrade.
    let mut taken: Vec<(BackupReason, u32)> = list_backups(&mine)
        .unwrap()
        .iter()
        .map(|backup| (backup.reason, backup.schema_version))
        .collect();
    taken.sort_by_key(|(reason, _)| reason.as_str());
    assert_eq!(
        taken,
        [
            (BackupReason::BeforeMigration, OLD_SCHEMA),
            (BackupReason::BeforeMigration, OLD_SCHEMA),
            (BackupReason::BeforeRestore, SCHEMA_VERSION),
        ]
    );
}

/// Two old libraries upgraded with the same backups folder: each copy lands in its own
/// library's folder, never counted with the other's.
#[test]
fn old_libraries_are_backed_up_each_in_its_own_folder() {
    let (first, second) = (old_library(), old_library());
    let backups = TempDir::new().unwrap();
    let open = |dir: &TempDir| {
        Library::open_with(dir.path(), OpenOptions::new().backups(backups.path())).unwrap()
    };
    let (first, second) = (open(&first), open(&second));
    let (a, b) = (first.library_id().unwrap(), second.library_id().unwrap());
    assert_ne!(a, b);
    for id in [a, b] {
        let taken = list_backups(&library_backups_dir(backups.path(), id)).unwrap();
        assert_eq!(taken.len(), 1);
        assert_eq!(taken[0].reason, BackupReason::BeforeMigration);
    }
}

#[test]
fn a_failed_backup_stops_the_migration() {
    let dir = old_library();
    let other = TempDir::new().unwrap();
    // The backups "folder" is a file: no backup can be written there.
    let backups = other.path().join("Backups");
    std::fs::write(&backups, b"not a folder").unwrap();

    let err = Library::open_with(dir.path(), OpenOptions::new().backups(&backups)).unwrap_err();
    assert!(
        matches!(err, StorageError::MigrationBackupFailed(_)),
        "{err:?}"
    );
    assert!(
        err.code().starts_with("migration_backup_failed:"),
        "{}",
        err.code()
    );
    // The library is as it was, at the old schema, and closed: it opens again.
    assert_eq!(schema_of(&dir.path().join(DATABASE_FILE)), OLD_SCHEMA);
    std::fs::remove_file(&backups).unwrap();
    let library = Library::open_with(dir.path(), OpenOptions::new().backups(&backups)).unwrap();
    assert_eq!(library.schema_version().unwrap(), SCHEMA_VERSION);
    assert_eq!(
        list_backups(&folder_of(&backups, &library)).unwrap().len(),
        1
    );
}

#[test]
fn a_new_library_takes_no_backup() {
    let dir = TempDir::new().unwrap();
    let backups = dir.path().join("Backups");
    let library = Library::open_with(
        dir.path().join("Library"),
        OpenOptions::new().backups(&backups),
    )
    .unwrap();
    assert_eq!(library.schema_version().unwrap(), SCHEMA_VERSION);
    drop(library);
    let library = Library::open_with(
        dir.path().join("Library"),
        OpenOptions::new().backups(&backups),
    )
    .unwrap();
    drop(library);
    assert!(list_backups(&backups).unwrap().is_empty());
    assert!(!backups.exists());
}

#[test]
fn the_daily_backup_is_taken_once_a_day_across_a_restart() {
    let dir = TempDir::new().unwrap();
    let backups = TempDir::new().unwrap();
    let clock = ManualClock::new();
    let open = || shared(Library::open_with_clock(dir.path(), Box::new(clock.clone())).unwrap());

    let library = open();
    let first = back_up_daily(&library, backups.path()).unwrap().unwrap();
    assert_eq!(first.reason, BackupReason::Daily);
    clock.advance(MINUTE);
    assert_eq!(back_up_daily(&library, backups.path()).unwrap(), None);
    // A backup asked for does not move the daily one.
    back_up(&library, backups.path(), BackupReason::Manual).unwrap();
    drop(library);

    // The app starts again an hour later: the copy of this morning is enough.
    clock.advance(60 * MINUTE);
    let library = open();
    assert_eq!(back_up_daily(&library, backups.path()).unwrap(), None);
    clock.advance(DAY - 61 * MINUTE - 1);
    assert_eq!(back_up_daily(&library, backups.path()).unwrap(), None);
    clock.advance(1);
    let second = back_up_daily(&library, backups.path()).unwrap().unwrap();
    assert_eq!(second.taken_at, first.taken_at + DAY);
    let mine = shared_folder(backups.path(), &library);
    assert_eq!(list_backups(&mine).unwrap().len(), 3);
}

#[test]
fn no_backup_while_a_meeting_records() {
    let (_dir, _clock, mut library) = library();
    let meeting = library.create_meeting("it", ManualClock::START).unwrap();
    let library = shared(library);
    let backups = TempDir::new().unwrap();

    assert_eq!(back_up_daily(&library, backups.path()).unwrap(), None);
    let err = back_up(&library, backups.path(), BackupReason::Manual).unwrap_err();
    assert!(
        matches!(err, StorageError::LibraryBusy(SourceBusy::Recording)),
        "{err:?}"
    );
    assert!(files(backups.path()).is_empty());

    lock(&library)
        .set_meeting_status(meeting.id, MeetingStatus::Processing, Some(60_000))
        .unwrap();
    assert!(back_up_daily(&library, backups.path()).unwrap().is_some());
}

#[test]
fn one_backup_at_a_time() {
    let (_dir, _clock, library) = library();
    let backups = TempDir::new().unwrap();
    let first = library.prepare_backup(BackupReason::Manual).unwrap();
    let err = library.prepare_backup(BackupReason::Daily).unwrap_err();
    assert!(matches!(err, StorageError::BackupRunning), "{err:?}");
    first.write(backups.path()).unwrap();
    for _ in 0..2 {
        library
            .prepare_backup(BackupReason::Daily)
            .unwrap()
            .write(backups.path())
            .unwrap();
    }
    // Two daily copies in the same millisecond of the test clock: the second takes the
    // next one, and neither replaces the other.
    let taken = list_backups(&folder_of(backups.path(), &library)).unwrap();
    assert_eq!(taken.len(), 3);
    assert_eq!(taken[0].taken_at, ManualClock::START + 1);
}

/// How long a backup of a large library takes, and how long it holds the library: run by
/// hand (`cargo test -p trama-core --test backup -- --ignored --nocapture`). The copy runs
/// on a connection of its own, so the app goes on writing meanwhile.
#[test]
#[ignore = "a measure, not a check: writes a library of about 200 MB"]
fn a_large_library_is_copied_without_holding_it() {
    use std::time::{Duration, Instant};

    let dir = TempDir::new().unwrap();
    drop(Library::open(dir.path()).unwrap());
    {
        let conn = rusqlite::Connection::open(dir.path().join(DATABASE_FILE)).unwrap();
        let text = "parola ".repeat(14_000);
        let tx = conn.unchecked_transaction().unwrap();
        for n in 0..2_000 {
            tx.execute(
                "INSERT INTO setting (key, value) VALUES (?1, ?2)",
                rusqlite::params![format!("filler.{n}"), text],
            )
            .unwrap();
        }
        tx.commit().unwrap();
    }
    let library = shared(Library::open(dir.path()).unwrap());
    let backups = TempDir::new().unwrap();

    let started = Instant::now();
    let source = lock(&library).prepare_backup(BackupReason::Manual).unwrap();
    let held = started.elapsed();
    let writer = {
        let library = Arc::clone(&library);
        std::thread::spawn(move || {
            let mut slowest = Duration::ZERO;
            for n in 0..20 {
                let at = Instant::now();
                lock(&library).create_note(&format!("N {n}"), "x").unwrap();
                slowest = slowest.max(at.elapsed());
                std::thread::sleep(Duration::from_millis(20));
            }
            slowest
        })
    };
    let backup = source.write(backups.path()).unwrap();
    let total = started.elapsed();
    let slowest_write = writer.join().unwrap();
    println!(
        "{} MB: library held {held:?} to prepare, backup written and checked in {total:?}; \
         slowest write meanwhile {slowest_write:?}",
        backup.size / 1_000_000
    );
}

/// Two libraries with the same backups folder: each lists, decides its daily copy and
/// prunes from its own copies only.
#[test]
fn the_backups_of_two_libraries_do_not_see_or_prune_each_other() {
    let clock = ManualClock::new();
    let (one, two) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let open = |dir: &TempDir| {
        shared(Library::open_with_clock(dir.path(), Box::new(clock.clone())).unwrap())
    };
    let (one, two) = (open(&one), open(&two));
    let backups = TempDir::new().unwrap();
    let (one_dir, two_dir) = (
        shared_folder(backups.path(), &one),
        shared_folder(backups.path(), &two),
    );
    assert_ne!(one_dir, two_dir);

    // The first library's daily copy does not make the second's any less due.
    let first = back_up_daily(&one, backups.path()).unwrap().unwrap();
    assert!(back_up_daily(&two, backups.path()).unwrap().is_some());
    assert_eq!(back_up_daily(&one, backups.path()).unwrap(), None);
    assert_eq!(
        list_backups(&one_dir).unwrap(),
        std::slice::from_ref(&first)
    );

    // Nine more days of the second: pruned to seven, and the first's copy stays.
    for _ in 0..9 {
        clock.advance(DAY);
        back_up_daily(&two, backups.path()).unwrap().unwrap();
    }
    assert_eq!(list_backups(&two_dir).unwrap().len(), 7);
    assert_eq!(list_backups(&one_dir).unwrap(), [first]);
}

/// A copy written flat in the backups folder before #379, at `schema`, holding the
/// identifier `id` if any (copies at schema 14 or older hold none).
fn flat_copy(root: &Path, taken_at: i64, id: Option<Id>) -> PathBuf {
    let path = root.join(backup_file_name(taken_at, OLD_SCHEMA, BackupReason::Daily));
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(OLD_MIGRATIONS[0]).unwrap();
    conn.pragma_update(None, "user_version", OLD_SCHEMA)
        .unwrap();
    if let Some(id) = id {
        conn.execute(
            "INSERT INTO setting (key, value) VALUES ('library.id', ?1)",
            [id.to_string()],
        )
        .unwrap();
    }
    path
}

#[test]
fn flat_copies_are_moved_to_the_folder_of_their_library() {
    let (_dir, _clock, library) = library();
    let id = library.library_id().unwrap();
    let other = Id::now_v7();
    let backups = TempDir::new().unwrap();
    let root = backups.path();
    let mine = flat_copy(root, ManualClock::START, Some(id));
    let theirs = flat_copy(root, ManualClock::START + 1, Some(other));
    let unknown = flat_copy(root, ManualClock::START + 2, None);
    // Not Trama's backups: never touched.
    std::fs::write(root.join("notes.txt"), b"mine").unwrap();
    let partial = format!(
        "{}.partial",
        backup_file_name(ManualClock::START + 3, OLD_SCHEMA, BackupReason::Daily)
    );
    std::fs::write(root.join(&partial), b"half").unwrap();
    let name = |path: &Path| path.file_name().unwrap().to_string_lossy().into_owned();

    // Another library may have used this folder: the copy of unknown library goes to
    // `legacy`.
    let adopted = adopt_flat_backups(root, id, UnknownCopies::Legacy).unwrap();
    assert_eq!(
        adopted,
        Adopted {
            this_library: 1,
            other_libraries: 1,
            legacy: 1,
            left: 0
        }
    );
    let mut expected = vec![
        id.to_string(),
        other.to_string(),
        LEGACY_DIR.to_owned(),
        "notes.txt".to_owned(),
        partial.clone(),
    ];
    expected.sort();
    assert_eq!(files(root), expected);
    assert_eq!(files(&library_backups_dir(root, id)), [name(&mine)]);
    assert_eq!(files(&library_backups_dir(root, other)), [name(&theirs)]);
    assert_eq!(files(&root.join(LEGACY_DIR)), [name(&unknown)]);
    // This library lists only its own.
    assert_eq!(list_backups(&folder_of(root, &library)).unwrap().len(), 1);

    // Safe to repeat: nothing left to move.
    assert_eq!(
        adopt_flat_backups(root, id, UnknownCopies::Legacy).unwrap(),
        Adopted::default()
    );
    assert_eq!(files(root), expected);
}

#[test]
fn flat_copies_of_unknown_library_go_to_the_only_library() {
    let (_dir, _clock, library) = library();
    let id = library.library_id().unwrap();
    let backups = TempDir::new().unwrap();
    let root = backups.path();
    let unknown = flat_copy(root, ManualClock::START, None);
    // A copy of the same name already in the library's folder: left where it is.
    let taken = flat_copy(root, ManualClock::START + 1, None);
    let mine = library_backups_dir(root, id);
    std::fs::create_dir_all(&mine).unwrap();
    std::fs::copy(&taken, mine.join(taken.file_name().unwrap())).unwrap();

    let adopted = adopt_flat_backups(root, id, UnknownCopies::ThisLibrary).unwrap();
    assert_eq!((adopted.this_library, adopted.left), (1, 1));
    assert!(mine.join(unknown.file_name().unwrap()).is_file());
    assert!(!unknown.exists());
    assert!(taken.is_file(), "nothing is deleted");
    assert_eq!(list_backups(&mine).unwrap().len(), 2);
}

/// Copies whose library is unknown, in `legacy`: never counted nor removed by the
/// retention of a library.
#[test]
fn retention_never_touches_the_legacy_copies() {
    let (_dir, clock, library) = library();
    let library = shared(library);
    let backups = TempDir::new().unwrap();
    let legacy = backups.path().join(LEGACY_DIR);
    std::fs::create_dir_all(&legacy).unwrap();
    for n in 0..10 {
        flat_copy(&legacy, ManualClock::START - (n + 1) * DAY, None);
    }
    for _ in 0..9 {
        back_up_daily(&library, backups.path()).unwrap().unwrap();
        clock.advance(DAY);
    }
    assert_eq!(files(&legacy).len(), 10);
    assert_eq!(
        list_backups(&shared_folder(backups.path(), &library))
            .unwrap()
            .len(),
        7
    );
}
