//! Build spike for vectors (#432, decision N1): the SQLite extension sqlite-vec, compiled
//! with Trama's bundled SQLite, registered for every connection of the process, answers a
//! nearest-neighbour query in a library Trama created, in a backup of it, and after a
//! restore. Nothing in the app uses it yet: this test is the whole of it.
//!
//! Registering an extension goes through SQLite's C API (`sqlite3_auto_extension`), so it
//! needs `unsafe`, which the workspace denies: allowed here, in a test, and nowhere else.
#![allow(unsafe_code)]

mod common;

use std::path::Path;

use common::{MINUTE, ManualClock};
use rusqlite::Connection;
use tempfile::TempDir;
use trama_core::storage::*;

/// Registers sqlite-vec for every connection opened after it, in this process.
fn register_sqlite_vec() {
    // SAFETY: `sqlite3_vec_init` is the extension's entry point, with the signature SQLite
    // expects of one (`int (*)(sqlite3*, char**, const sqlite3_api_routines*)`); the
    // registration is the one the extension documents for rusqlite.
    unsafe {
        type Entry = unsafe extern "C" fn(
            *mut rusqlite::ffi::sqlite3,
            *mut *mut std::os::raw::c_char,
            *const rusqlite::ffi::sqlite3_api_routines,
        ) -> std::os::raw::c_int;
        let entry: Entry = std::mem::transmute(sqlite_vec::sqlite3_vec_init as *const ());
        rusqlite::ffi::sqlite3_auto_extension(Some(entry));
    }
}

fn bytes(vector: &[f32]) -> Vec<u8> {
    vector.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// The pieces nearest `query`, nearest first, by cosine distance.
fn nearest(conn: &Connection, query: &[f32], k: u32) -> Vec<i64> {
    let mut stmt = conn
        .prepare(
            "SELECT piece_id FROM vec_piece WHERE embedding MATCH ?1 AND k = ?2 ORDER BY distance",
        )
        .unwrap();
    stmt.query_map(rusqlite::params![bytes(query), k], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn database(root: &Path) -> Connection {
    Connection::open(root.join(DATABASE_FILE)).unwrap()
}

#[test]
fn sqlite_vec_answers_in_a_library_its_backup_and_after_a_restore() {
    register_sqlite_vec();
    let dir = TempDir::new().unwrap();
    let backups = TempDir::new().unwrap();
    let clock = ManualClock::new();
    let mut library = Library::open_with(
        dir.path(),
        OpenOptions::new()
            .clock(Box::new(clock.clone()))
            .backups(backups.path()),
    )
    .unwrap();
    library
        .create_note("Weekly", "The launch moves to May.")
        .unwrap();

    // Vectors in the library's own file, beside Trama's tables.
    let conn = database(dir.path());
    let version: String = conn
        .query_row("SELECT vec_version()", [], |row| row.get(0))
        .unwrap();
    assert!(version.starts_with('v'), "{version}");
    conn.execute_batch(
        "CREATE VIRTUAL TABLE vec_piece USING vec0(
             piece_id INTEGER PRIMARY KEY,
             embedding FLOAT[4] distance_metric=cosine
         );",
    )
    .unwrap();
    for (id, vector) in [
        (1_i64, [1.0_f32, 0.0, 0.0, 0.0]),
        (2, [0.0, 1.0, 0.0, 0.0]),
        (3, [0.9, 0.1, 0.0, 0.0]),
    ] {
        conn.execute(
            "INSERT INTO vec_piece (piece_id, embedding) VALUES (?1, ?2)",
            rusqlite::params![id, bytes(&vector)],
        )
        .unwrap();
    }
    assert_eq!(nearest(&conn, &[1.0, 0.05, 0.0, 0.0], 2), [1, 3]);
    drop(conn);

    // A backup Trama takes holds them, and answers the same.
    let backup = library
        .prepare_backup(BackupReason::Manual)
        .unwrap()
        .write(backups.path())
        .unwrap();
    let copy = Connection::open(&backup.path).unwrap();
    assert_eq!(nearest(&copy, &[0.0, 1.0, 0.0, 0.0], 1), [2]);
    drop(copy);

    // A change after the backup, then the restore takes the library back to it.
    clock.advance(MINUTE);
    let conn = database(dir.path());
    conn.execute("DELETE FROM vec_piece WHERE piece_id = 2", [])
        .unwrap();
    assert_eq!(nearest(&conn, &[0.0, 1.0, 0.0, 0.0], 1), [3]);
    drop(conn);
    let name = backup
        .path
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    library.restore_backup(backups.path(), &name).unwrap();
    let conn = database(dir.path());
    assert_eq!(nearest(&conn, &[0.0, 1.0, 0.0, 0.0], 1), [2]);
    // Trama's own reads still work on the restored library.
    assert_eq!(library.source_items(&[]).unwrap().len(), 0);
}
