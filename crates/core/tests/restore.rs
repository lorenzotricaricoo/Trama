//! Restoring a backup (#404): the library goes back to how it was when the backup was
//! taken, the library as it was is kept first, and nothing changes when the backup is
//! refused or the restore stops half way.

mod common;

use std::path::{Path, PathBuf};

use common::{MINUTE, ManualClock};
use tempfile::TempDir;
use trama_core::storage::backup::{backup_file_name, library_backups_dir, list_backups};
use trama_core::storage::restore::{
    RESTORING_FILE, SET_ASIDE_PREFIX, restore_damaged_library, restore_damaged_library_cut_short,
};
use trama_core::storage::*;

/// A library and a backups folder, each in a temporary folder, on a manual clock.
struct Setup {
    dir: TempDir,
    backups: TempDir,
    clock: ManualClock,
}

impl Setup {
    fn new() -> Self {
        Self {
            dir: TempDir::new().unwrap(),
            backups: TempDir::new().unwrap(),
            clock: ManualClock::new(),
        }
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }

    fn backups(&self) -> &Path {
        self.backups.path()
    }

    fn open(&self) -> Result<Library> {
        Library::open_with(
            self.root(),
            OpenOptions::new()
                .clock(Box::new(self.clock.clone()))
                .backups(self.backups()),
        )
    }

    /// The folder of the library's backups.
    fn mine(&self, library: &Library) -> PathBuf {
        library_backups_dir(self.backups(), library.library_id().unwrap())
    }

    /// An audio file in the library, as a recording leaves it.
    fn write_audio(&self) -> PathBuf {
        let path = self.root().join(AUDIO_DIR).join("meeting").join("me.wav");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"RIFF audio of the test").unwrap();
        path
    }
}

/// A library with notes that fill some pages, a backup of it, and a note written after
/// the backup: the one a restore takes away.
struct Before {
    setup: Setup,
    library: Library,
    backup: Backup,
    kept_note: Id,
    later_note: Id,
}

fn library_with_a_backup() -> Before {
    let setup = Setup::new();
    let mut library = setup.open().unwrap();
    let kept_note = library
        .create_note("Kickoff", "Il budget del progetto Atlas")
        .unwrap()
        .id;
    // Enough of them that they fill the second half of the file, after the settings.
    for n in 0..200 {
        library
            .create_note(&format!("Nota {n}"), &format!("riunione {n} ").repeat(80))
            .unwrap();
    }
    let backup = library
        .prepare_backup(BackupReason::Manual)
        .unwrap()
        .write(setup.backups())
        .unwrap();
    setup.clock.advance(MINUTE);
    let later_note = library
        .create_note("Dopo", "Scritta dopo il backup")
        .unwrap()
        .id;
    Before {
        setup,
        library,
        backup,
        kept_note,
        later_note,
    }
}

fn name(backup: &Backup) -> String {
    backup
        .path
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

/// The names in `dir`, sorted.
fn files(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// A copy of `backup` in the same folder under the name of a backup taken at `at`, changed
/// by `change` through a connection of its own.
fn altered_copy(backup: &Backup, at: Timestamp, change: &str) -> String {
    let name = backup_file_name(at, SCHEMA_VERSION, BackupReason::Manual);
    let path = backup.path.with_file_name(&name);
    std::fs::copy(&backup.path, &path).unwrap();
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(change).unwrap();
    drop(conn);
    name
}

/// Overwrites the pages `pages` (1-based) of the database at `path` with a pattern, as a
/// disk that wrote the wrong blocks would.
fn overwrite_pages(path: &Path, pages: std::ops::Range<usize>) {
    let mut bytes = std::fs::read(path).unwrap();
    let page_size = usize::from(u16::from_be_bytes([bytes[16], bytes[17]]));
    let count = bytes.len() / page_size;
    assert!(pages.end <= count, "the database has only {count} pages");
    for page in pages {
        let start = (page - 1) * page_size;
        for (i, byte) in bytes[start..start + page_size].iter_mut().enumerate() {
            *byte = (i % 251) as u8 ^ 0xA5;
        }
    }
    std::fs::write(path, bytes).unwrap();
}

fn page_count(path: &Path) -> usize {
    let bytes = std::fs::read(path).unwrap();
    bytes.len() / usize::from(u16::from_be_bytes([bytes[16], bytes[17]]))
}

#[test]
fn a_backup_is_restored_and_the_library_before_it_is_kept() {
    let Before {
        setup,
        mut library,
        backup,
        kept_note,
        later_note,
    } = library_with_a_backup();
    let id = library.library_id().unwrap();
    let mine = setup.mine(&library);
    let audio = setup.write_audio();
    let audio_bytes = std::fs::read(&audio).unwrap();

    let restored = library
        .restore_backup(setup.backups(), &name(&backup))
        .unwrap();

    // The library of that moment, open: the note written later is gone.
    assert!(library.source(kept_note).is_ok());
    assert!(matches!(
        library.source(later_note),
        Err(StorageError::NotFound { .. })
    ));
    assert_eq!(library.library_id().unwrap(), id);
    assert_eq!(restored.restored, backup);
    // The library as it was, kept as a backup of its own reason, taken now.
    let kept = restored.kept.clone().unwrap();
    assert_eq!(kept.reason, BackupReason::BeforeRestore);
    assert_eq!(kept.taken_at, setup.clock.now());
    assert_eq!(kept.schema_version, SCHEMA_VERSION);
    // SQLite closed the database cleanly: nothing was left beside it to set aside.
    assert_eq!(restored.set_aside, None);
    // Nothing pruned, the backup restored included.
    assert_eq!(list_backups(&mine).unwrap(), [kept.clone(), backup.clone()]);
    assert_eq!(files(&mine).len(), 2);
    // The audio as it was, and no copy left beside the database.
    assert_eq!(std::fs::read(&audio).unwrap(), audio_bytes);
    assert!(!setup.root().join(RESTORING_FILE).exists());

    // The library goes on: written, and still the restored one after a restart.
    let after = library
        .create_note("Ancora", "Dopo il ripristino")
        .unwrap()
        .id;
    drop(library);
    let library = setup.open().unwrap();
    assert!(library.source(after).is_ok());
    assert!(library.source(later_note).is_err());
    drop(library);

    // And the kept copy is the library before the restore, with the later note.
    let undo = TempDir::new().unwrap();
    std::fs::copy(&kept.path, undo.path().join(DATABASE_FILE)).unwrap();
    let before = Library::open(undo.path()).unwrap();
    assert!(before.source(later_note).is_ok());
    assert_eq!(before.library_id().unwrap(), id);
}

/// Asserts that a refused restore changed nothing: the library open as it was, the same
/// backups, and no copy beside the database.
#[track_caller]
fn assert_unchanged(setup: &Setup, library: &Library, later_note: Id, backups: usize) {
    assert!(library.source(later_note).is_ok());
    assert_eq!(list_backups(&setup.mine(library)).unwrap().len(), backups);
    assert!(!setup.root().join(RESTORING_FILE).exists());
}

#[test]
fn a_backup_that_fails_its_check_is_refused_and_nothing_changes() {
    let Before {
        setup,
        mut library,
        backup,
        later_note,
        ..
    } = library_with_a_backup();
    let damaged = backup_file_name(backup.taken_at + 1, SCHEMA_VERSION, BackupReason::Daily);
    let path = backup.path.with_file_name(&damaged);
    std::fs::copy(&backup.path, &path).unwrap();
    let pages = page_count(&path);
    overwrite_pages(&path, pages / 2..pages);

    let err = library
        .restore_backup(setup.backups(), &damaged)
        .unwrap_err();
    assert!(
        matches!(err, StorageError::RestoreRefused(RestoreRefusal::Damaged)),
        "{err:?}"
    );
    assert_eq!(err.code(), "restore_refused:damaged");
    assert_unchanged(&setup, &library, later_note, 2);

    // An empty file passes SQLite's checks, but holds no library.
    let empty = backup_file_name(backup.taken_at + 2, SCHEMA_VERSION, BackupReason::Daily);
    std::fs::write(backup.path.with_file_name(&empty), b"").unwrap();
    let err = library.restore_backup(setup.backups(), &empty).unwrap_err();
    assert!(
        matches!(err, StorageError::RestoreRefused(RestoreRefusal::Damaged)),
        "{err:?}"
    );
    assert_unchanged(&setup, &library, later_note, 3);

    // A name that is not a backup's, or one that is not there: nothing outside the
    // library's folder of backups can be named.
    for name in [
        "../trama.db",
        "trama.db",
        &backup_file_name(backup.taken_at - 1, SCHEMA_VERSION, BackupReason::Daily),
    ] {
        let err = library.restore_backup(setup.backups(), name).unwrap_err();
        assert!(
            matches!(err, StorageError::RestoreRefused(RestoreRefusal::NotFound)),
            "{name}: {err:?}"
        );
    }
    assert_unchanged(&setup, &library, later_note, 3);
}

#[test]
fn a_backup_of_another_library_or_a_newer_trama_is_refused() {
    let Before {
        setup,
        mut library,
        backup,
        later_note,
        ..
    } = library_with_a_backup();

    // Another library's backup, put among this one's under a name of its own.
    let other = TempDir::new().unwrap();
    let theirs = Library::open(other.path())
        .unwrap()
        .prepare_backup(BackupReason::Manual)
        .unwrap()
        .write(other.path())
        .unwrap();
    let in_mine = backup_file_name(backup.taken_at + 1, SCHEMA_VERSION, BackupReason::Manual);
    std::fs::copy(&theirs.path, backup.path.with_file_name(&in_mine)).unwrap();
    let err = library
        .restore_backup(setup.backups(), &in_mine)
        .unwrap_err();
    assert!(
        matches!(
            err,
            StorageError::RestoreRefused(RestoreRefusal::OtherLibrary)
        ),
        "{err:?}"
    );
    assert_unchanged(&setup, &library, later_note, 2);

    // One a newer Trama wrote.
    let newer = altered_copy(
        &backup,
        backup.taken_at + 2,
        &format!("PRAGMA user_version = {}", SCHEMA_VERSION + 1),
    );
    let err = library.restore_backup(setup.backups(), &newer).unwrap_err();
    assert!(
        matches!(
            err,
            StorageError::RestoreRefused(RestoreRefusal::NewerSchema { found, supported })
                if found == SCHEMA_VERSION + 1 && supported == SCHEMA_VERSION
        ),
        "{err:?}"
    );
    assert_unchanged(&setup, &library, later_note, 3);
}

/// A copy written before #379 holds no identifier: in this library's folder it is this
/// library's, and the restored library keeps its identifier, so its backups stay found.
#[test]
fn a_backup_without_an_identifier_keeps_the_librarys() {
    let Before {
        setup,
        mut library,
        backup,
        later_note,
        ..
    } = library_with_a_backup();
    let id = library.library_id().unwrap();
    let old = altered_copy(
        &backup,
        backup.taken_at + 1,
        "DELETE FROM setting WHERE key = 'library.id'",
    );

    library.restore_backup(setup.backups(), &old).unwrap();
    assert_eq!(library.library_id().unwrap(), id);
    assert!(library.source(later_note).is_err());
    drop(library);
    assert_eq!(setup.open().unwrap().library_id().unwrap(), id);
}

#[test]
fn no_restore_while_a_meeting_records_a_job_runs_or_a_backup_is_written() {
    let Before {
        setup,
        mut library,
        backup,
        later_note,
        ..
    } = library_with_a_backup();
    let name = name(&backup);

    let meeting = library.create_meeting("it", setup.clock.now()).unwrap();
    let err = library.restore_backup(setup.backups(), &name).unwrap_err();
    assert!(
        matches!(err, StorageError::LibraryBusy(SourceBusy::Recording)),
        "{err:?}"
    );
    assert_unchanged(&setup, &library, later_note, 1);
    library
        .set_meeting_status(meeting.id, MeetingStatus::Processing, Some(MINUTE))
        .unwrap();

    // A job the runner is running, outside the library lock.
    library.enqueue_job(JobKind::Curate, later_note).unwrap();
    let job = library.claim_job(&[JobKind::Curate]).unwrap().unwrap();
    let err = library.restore_backup(setup.backups(), &name).unwrap_err();
    assert!(
        matches!(
            err,
            StorageError::RestoreRefused(RestoreRefusal::JobRunning)
        ),
        "{err:?}"
    );
    assert_eq!(err.code(), "restore_refused:job_running");
    assert_unchanged(&setup, &library, later_note, 1);
    library.release_job(job.id).unwrap();

    // A backup reading the library through its own connection.
    let writing = library.prepare_backup(BackupReason::Daily).unwrap();
    let err = library.restore_backup(setup.backups(), &name).unwrap_err();
    assert!(matches!(err, StorageError::BackupRunning), "{err:?}");
    assert_unchanged(&setup, &library, later_note, 1);
    drop(writing);

    // A job only queued is no reason: the restored library has its own queue.
    library.restore_backup(setup.backups(), &name).unwrap();
    assert!(library.source(later_note).is_err());
}

/// The app stops after the library was kept, closed and the backup copied beside it, right
/// before the rename: the old database is in place, and the next restore goes through.
#[test]
fn a_restore_cut_short_leaves_the_library_as_it_was() {
    let Before {
        setup,
        mut library,
        backup,
        later_note,
        ..
    } = library_with_a_backup();
    let audio = setup.write_audio();

    library
        .restore_backup_cut_short(setup.backups(), &name(&backup))
        .unwrap();
    drop(library);
    // The copy of the backup is beside the database, which is the old one.
    assert!(setup.root().join(RESTORING_FILE).is_file());
    let mut library = setup.open().unwrap();
    assert!(library.source(later_note).is_ok());
    assert!(audio.is_file());
    // The library was kept before: two backups now.
    assert_eq!(list_backups(&setup.mine(&library)).unwrap().len(), 2);
    // The copy left is one of Trama's own files: *Delete the library* does not take it
    // for the user's (it gets as far as the Trash, which refuses here).
    let refuse = |_: &Path| -> std::io::Result<Option<PathBuf>> {
        Err(std::io::Error::other("the test's Trash refuses"))
    };
    assert!(matches!(
        library.delete_library(&refuse),
        Err(StorageError::TrashFailed { reopened: true, .. })
    ));

    library
        .restore_backup(setup.backups(), &name(&backup))
        .unwrap();
    assert!(library.source(later_note).is_err());
    assert!(!setup.root().join(RESTORING_FILE).exists());
}

/// The restored database does not open (here a migration fails on it): the library as it
/// was goes back in its place, and is open again.
#[test]
fn a_restored_database_that_does_not_open_is_replaced_by_the_library_as_it_was() {
    let Before {
        setup,
        mut library,
        backup,
        later_note,
        ..
    } = library_with_a_backup();
    // Whole, but it says it is at schema 1: the second migration finds its tables there.
    let broken = altered_copy(&backup, backup.taken_at + 1, "PRAGMA user_version = 1");

    let err = library
        .restore_backup(setup.backups(), &broken)
        .unwrap_err();
    assert!(
        matches!(err, StorageError::RestoreFailed { reopened: true, .. }),
        "{err:?}"
    );
    assert!(library.source(later_note).is_ok());
    assert!(!setup.root().join(RESTORING_FILE).exists());
    library
        .create_note("Ancora", "La libreria funziona")
        .unwrap();
}

/// A library the test damages after it was backed up, as a crash leaves it: its database
/// with the write-ahead log and the shared memory beside it. Returns it with the backup
/// and the note written after the backup.
fn damaged_library() -> (Setup, Backup, Id, Id) {
    let Before {
        setup,
        library,
        backup,
        kept_note,
        later_note,
    } = library_with_a_backup();
    drop(library);
    // A connection that writes to the log and is still open: its files are copied as a
    // crash would leave them.
    let crashed = Setup {
        dir: TempDir::new().unwrap(),
        backups: setup.backups,
        clock: setup.clock,
    };
    {
        let conn = rusqlite::Connection::open(setup.dir.path().join(DATABASE_FILE)).unwrap();
        conn.pragma_update(None, "journal_mode", "WAL").unwrap();
        conn.execute(
            "INSERT INTO setting (key, value) VALUES ('test.crash', 'in the log')",
            [],
        )
        .unwrap();
        for suffix in ["", "-wal", "-shm"] {
            let file = format!("{DATABASE_FILE}{suffix}");
            std::fs::copy(setup.dir.path().join(&file), crashed.root().join(&file)).unwrap();
        }
    }
    let database = crashed.root().join(DATABASE_FILE);
    let pages = page_count(&database);
    overwrite_pages(&database, pages / 2..pages - 1);
    let err = crashed.open().unwrap_err();
    assert_eq!(
        err.open_failure(),
        OpenFailure::Damaged {
            newest_backup: Some(backup.path.clone()),
        }
    );
    (crashed, backup, kept_note, later_note)
}

/// The bytes of the database files in `dir`, by name.
fn database_files(dir: &Path) -> Vec<(String, Vec<u8>)> {
    ["", "-wal", "-shm"]
        .iter()
        .map(|suffix| format!("{DATABASE_FILE}{suffix}"))
        .filter(|name| dir.join(name).exists())
        .map(|name| {
            let bytes = std::fs::read(dir.join(&name)).unwrap();
            (name, bytes)
        })
        .collect()
}

#[test]
fn a_damaged_library_is_restored_and_its_files_kept_as_they_were() {
    let (setup, backup, kept_note, later_note) = damaged_library();
    let audio = setup.write_audio();
    let damaged = database_files(setup.root());
    assert_eq!(
        damaged.len(),
        3,
        "the database, its log and its shared memory"
    );
    let mine = backup.path.parent().unwrap().to_path_buf();

    let restored = restore_damaged_library(
        setup.root(),
        setup.backups(),
        &name(&backup),
        setup.clock.now(),
    )
    .unwrap();
    assert_eq!(restored.restored, backup);
    assert_eq!(restored.kept, None);
    // The damaged files, as they were, in a folder of their own next to the backups.
    let set_aside = restored.set_aside.unwrap();
    assert_eq!(set_aside.parent(), Some(mine.as_path()));
    assert!(
        set_aside
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with(SET_ASIDE_PREFIX)
    );
    assert_eq!(database_files(&set_aside), damaged);
    // In the library folder: the backup, alone, and the audio as it was.
    assert_eq!(
        std::fs::read(setup.root().join(DATABASE_FILE)).unwrap(),
        std::fs::read(&backup.path).unwrap()
    );
    assert!(!setup.root().join(format!("{DATABASE_FILE}-wal")).exists());
    assert!(!setup.root().join(RESTORING_FILE).exists());
    assert_eq!(
        std::fs::read(&audio).unwrap(),
        b"RIFF audio of the test".to_vec()
    );
    // The folder set aside is not a backup: the list is as it was.
    assert_eq!(list_backups(&mine).unwrap(), [backup]);

    let library = setup.open().unwrap();
    assert!(library.source(kept_note).is_ok());
    assert!(library.source(later_note).is_err());
}

#[test]
fn a_damaged_library_whose_restore_is_cut_short_is_as_it_was() {
    let (setup, backup, _, later_note) = damaged_library();
    let damaged = database_files(setup.root());

    restore_damaged_library_cut_short(
        setup.root(),
        setup.backups(),
        &name(&backup),
        setup.clock.now(),
    )
    .unwrap();
    // Every file of the damaged database where and as it was; the copy of the backup
    // beside it.
    assert_eq!(database_files(setup.root()), damaged);
    assert!(setup.root().join(RESTORING_FILE).is_file());
    assert!(matches!(
        setup.open().unwrap_err().open_failure(),
        OpenFailure::Damaged { .. }
    ));

    // Tried again, it goes through.
    let restored = restore_damaged_library(
        setup.root(),
        setup.backups(),
        &name(&backup),
        setup.clock.now(),
    )
    .unwrap();
    assert_eq!(database_files(&restored.set_aside.unwrap()), damaged);
    let library = setup.open().unwrap();
    assert!(library.source(later_note).is_err());
}

#[test]
fn a_damaged_library_refuses_a_backup_that_is_not_its_own() {
    let (setup, backup, ..) = damaged_library();
    let damaged = database_files(setup.root());
    let mine = backup.path.parent().unwrap().to_path_buf();

    let other = TempDir::new().unwrap();
    let theirs = Library::open(other.path())
        .unwrap()
        .prepare_backup(BackupReason::Manual)
        .unwrap()
        .write(other.path())
        .unwrap();
    let in_mine = backup_file_name(backup.taken_at + 1, SCHEMA_VERSION, BackupReason::Manual);
    std::fs::copy(&theirs.path, mine.join(&in_mine)).unwrap();

    let err = restore_damaged_library(setup.root(), setup.backups(), &in_mine, 0).unwrap_err();
    assert!(
        matches!(
            err,
            StorageError::RestoreRefused(RestoreRefusal::OtherLibrary)
        ),
        "{err:?}"
    );
    assert_eq!(database_files(setup.root()), damaged);
    assert!(!setup.root().join(RESTORING_FILE).exists());
    // Nothing set aside either.
    assert_eq!(files(&mine), {
        let mut expected = vec![name(&backup), in_mine];
        expected.sort();
        expected
    });

    // Another Trama has it open: nothing is done.
    let held = std::fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(setup.root().join(LOCK_FILE))
        .unwrap();
    held.try_lock().unwrap();
    let err =
        restore_damaged_library(setup.root(), setup.backups(), &name(&backup), 0).unwrap_err();
    assert!(matches!(err, StorageError::Locked(_)), "{err:?}");
    assert_eq!(database_files(setup.root()), damaged);
}

/// When the damaged database's identifier can't be read, no backup is known to be its.
#[test]
fn a_damaged_library_without_an_identifier_restores_nothing() {
    let (setup, backup, ..) = damaged_library();
    let database = setup.root().join(DATABASE_FILE);
    let pages = page_count(&database);
    overwrite_pages(&database, 2..pages);
    let damaged = database_files(setup.root());

    let err =
        restore_damaged_library(setup.root(), setup.backups(), &name(&backup), 0).unwrap_err();
    assert!(
        matches!(
            err,
            StorageError::RestoreRefused(RestoreRefusal::UnknownLibrary)
        ),
        "{err:?}"
    );
    assert_eq!(database_files(setup.root()), damaged);
}
