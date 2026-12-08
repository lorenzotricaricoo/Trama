//! Why a library does not open (#368): each reason is told apart, so the app can say what
//! to do, and a damaged database is found by a quick check before anything writes to it.

use std::path::Path;

use tempfile::TempDir;
use trama_core::storage::backup::{library_backups_dir, list_backups};
use trama_core::storage::*;

/// A library with some notes in it, closed: everything is in the database file, none of
/// it in a write-ahead log.
fn closed_library() -> TempDir {
    let dir = TempDir::new().unwrap();
    let mut library = Library::open(dir.path()).unwrap();
    for n in 0..200 {
        library
            .create_note(&format!("Nota {n}"), &format!("riunione {n} ").repeat(80))
            .unwrap();
    }
    drop(library);
    dir
}

fn set_schema_version(dir: &Path, version: u32) {
    let conn = rusqlite::Connection::open(dir.join(DATABASE_FILE)).unwrap();
    conn.pragma_update(None, "user_version", version).unwrap();
}

/// Overwrites the pages `pages` (1-based) of the database in `dir` with a pattern, as a
/// disk or a sync tool that wrote the wrong blocks would: the same bytes at every run.
fn overwrite_pages(dir: &Path, pages: std::ops::Range<usize>) {
    let path = dir.join(DATABASE_FILE);
    let mut bytes = std::fs::read(&path).unwrap();
    let page_size = match u16::from_be_bytes([bytes[16], bytes[17]]) {
        1 => 65_536,
        size => usize::from(size),
    };
    let count = bytes.len() / page_size;
    assert!(pages.end <= count, "the database has only {count} pages");
    for page in pages {
        let start = (page - 1) * page_size;
        for (i, byte) in bytes[start..start + page_size].iter_mut().enumerate() {
            *byte = (i % 251) as u8 ^ 0xA5;
        }
    }
    std::fs::write(&path, bytes).unwrap();
}

fn page_count(dir: &Path) -> usize {
    let bytes = std::fs::read(dir.join(DATABASE_FILE)).unwrap();
    let page_size = usize::from(u16::from_be_bytes([bytes[16], bytes[17]]));
    bytes.len() / page_size
}

#[test]
fn a_library_written_by_a_newer_trama_says_both_versions() {
    let dir = closed_library();
    set_schema_version(dir.path(), SCHEMA_VERSION + 2);

    let err = Library::open(dir.path()).unwrap_err();
    assert_eq!(
        err.open_failure(),
        OpenFailure::NewerSchema {
            found: SCHEMA_VERSION + 2,
            supported: SCHEMA_VERSION,
        }
    );
}

#[test]
fn a_library_another_trama_holds_is_locked() {
    let dir = closed_library();
    let first = Library::open(dir.path()).unwrap();

    let err = Library::open(dir.path()).unwrap_err();
    assert_eq!(err.open_failure(), OpenFailure::Locked);
    drop(first);
    Library::open(dir.path()).unwrap();
}

#[test]
fn a_folder_that_is_not_there_is_unavailable() {
    let dir = TempDir::new().unwrap();
    // A file where the library's folder should be: like a disk that is gone.
    let gone = dir.path().join("Gone");
    std::fs::write(&gone, b"not a folder").unwrap();

    let err = Library::open(&gone).unwrap_err();
    assert_eq!(err.open_failure(), OpenFailure::Unavailable);
}

#[test]
fn a_backup_that_cannot_be_written_before_a_migration_is_told_apart() {
    let dir = closed_library();
    set_schema_version(dir.path(), SCHEMA_VERSION - 1);
    let other = TempDir::new().unwrap();
    // The backups "folder" is a file: no backup can be written there.
    let backups = other.path().join("Backups");
    std::fs::write(&backups, b"not a folder").unwrap();

    let err = Library::open_with(dir.path(), OpenOptions::new().backups(&backups)).unwrap_err();
    assert_eq!(err.open_failure(), OpenFailure::MigrationBackupFailed);
}

#[test]
fn a_damaged_database_is_found_before_anything_writes_to_it() {
    let dir = closed_library();
    let backups = TempDir::new().unwrap();
    // A good backup, taken while the library was whole.
    let library =
        Library::open_with(dir.path(), OpenOptions::new().backups(backups.path())).unwrap();
    let id = library.library_id().unwrap();
    let backup = library
        .prepare_backup(BackupReason::Manual)
        .unwrap()
        .write(backups.path())
        .unwrap();
    drop(library);
    // A newer backup of another library in the same backups folder: never named for
    // this one (#379).
    let other_backup = {
        // Taken a little later than this library's.
        std::thread::sleep(std::time::Duration::from_millis(5));
        let other = TempDir::new().unwrap();
        let library = Library::open(other.path()).unwrap();
        library
            .prepare_backup(BackupReason::Manual)
            .unwrap()
            .write(backups.path())
            .unwrap()
    };
    assert!(other_backup.taken_at > backup.taken_at);

    // At an older schema too, so a migration (and its backup) would run if it got that far.
    set_schema_version(dir.path(), SCHEMA_VERSION - 1);
    // The notes, in the second half of the file: the setting with the library's
    // identifier, made with the first tables, is still readable.
    let pages = page_count(dir.path());
    overwrite_pages(dir.path(), pages / 2..pages - 1);
    let before = std::fs::read(dir.path().join(DATABASE_FILE)).unwrap();

    let err =
        Library::open_with(dir.path(), OpenOptions::new().backups(backups.path())).unwrap_err();
    assert!(matches!(err, StorageError::Damaged { .. }), "{err:?}");
    assert_eq!(err.code(), "damaged");
    assert_eq!(
        err.open_failure(),
        OpenFailure::Damaged {
            newest_backup: Some(backup.path.clone()),
        }
    );
    // Nothing was written: no migration, no backup before it, the file as it was.
    assert_eq!(
        std::fs::read(dir.path().join(DATABASE_FILE)).unwrap(),
        before
    );
    assert_eq!(
        list_backups(&library_backups_dir(backups.path(), id)).unwrap(),
        [backup]
    );
    // And the library is not held: it can be opened again, and is still damaged.
    let err = Library::open(dir.path()).unwrap_err();
    assert_eq!(
        err.open_failure(),
        OpenFailure::Damaged {
            newest_backup: None,
        }
    );
}

/// When the library's identifier can't be read from the damaged database, no backup is
/// named: it could be another library's.
#[test]
fn a_damaged_database_whose_identifier_is_lost_names_no_backup() {
    let dir = closed_library();
    let backups = TempDir::new().unwrap();
    let library =
        Library::open_with(dir.path(), OpenOptions::new().backups(backups.path())).unwrap();
    library
        .prepare_backup(BackupReason::Manual)
        .unwrap()
        .write(backups.path())
        .unwrap();
    drop(library);
    // Every page but the first, which describes the tables.
    let pages = page_count(dir.path());
    overwrite_pages(dir.path(), 2..pages);

    let err =
        Library::open_with(dir.path(), OpenOptions::new().backups(backups.path())).unwrap_err();
    assert_eq!(
        err.open_failure(),
        OpenFailure::Damaged {
            newest_backup: None,
        }
    );
}

#[test]
fn a_file_that_is_not_a_database_is_damaged() {
    let dir = closed_library();
    overwrite_pages(dir.path(), 1..2);
    let before = std::fs::read(dir.path().join(DATABASE_FILE)).unwrap();
    let backups = TempDir::new().unwrap();

    let err =
        Library::open_with(dir.path(), OpenOptions::new().backups(backups.path())).unwrap_err();
    // No backup in the folder: none to name.
    assert_eq!(
        err.open_failure(),
        OpenFailure::Damaged {
            newest_backup: None,
        }
    );
    assert_eq!(
        std::fs::read(dir.path().join(DATABASE_FILE)).unwrap(),
        before
    );
}

#[test]
fn a_whole_library_passes_the_check() {
    let dir = closed_library();
    let library = Library::open(dir.path()).unwrap();
    assert_eq!(library.schema_version().unwrap(), SCHEMA_VERSION);
}
