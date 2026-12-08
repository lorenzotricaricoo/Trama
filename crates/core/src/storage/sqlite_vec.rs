//! The SQLite extension sqlite-vec (#432): the tables that hold the library's vectors and
//! answer the search for the nearest ones ([`super::vectors`]). It is compiled into Trama
//! with the bundled SQLite (the `sqlite-vec` crate builds its C source), and made known to
//! every connection that reads the library, as Trama's collation is ([`super::names`]).
//!
//! The one `unsafe` of the storage (decided on 8 December 2026, with sqlite-vec): SQLite's
//! C API is the only way to hand an extension linked into the program to a connection.
//! Nothing else in this file, nor anywhere else in the storage, needs it.
#![allow(unsafe_code)]

use std::os::raw::{c_char, c_int};

use rusqlite::{Connection, ffi};

/// The entry point of a SQLite extension, as SQLite's C API defines it
/// (`sqlite3_loadext_entry`).
type ExtensionEntry = unsafe extern "C" fn(
    *mut ffi::sqlite3,
    *mut *mut c_char,
    *const ffi::sqlite3_api_routines,
) -> c_int;

/// Adds sqlite-vec's functions (`vec_version`, `vec_distance_cosine`, …) and its virtual
/// table `vec0` to `conn`. A failure is an error of SQLite, with the extension's message.
pub(super) fn register(conn: &Connection) -> rusqlite::Result<()> {
    let mut message: *mut c_char = std::ptr::null_mut();
    // SAFETY:
    // - `sqlite3_vec_init` is the extension's entry point, written in C with exactly the
    //   signature of `ExtensionEntry`; the crate declares it with no parameters, so its
    //   address is turned into a pointer of the real signature, as the crate's own test
    //   and its documentation for rusqlite do.
    // - The crate compiles the extension with `SQLITE_CORE`: it calls the SQLite linked
    //   into Trama directly and never reads the table of API routines, so none is given.
    // - `conn.handle()` is the open connection `conn`, which outlives the call. The
    //   extension only creates functions and a module on it; SQLite owns them and frees
    //   them when the connection closes.
    // - `message` is a valid place for the extension to write an error message to; one
    //   it writes was allocated by `sqlite3_mprintf` and is freed with `sqlite3_free`.
    let rc = unsafe {
        let entry = std::mem::transmute::<*const (), ExtensionEntry>(
            sqlite_vec::sqlite3_vec_init as *const (),
        );
        let rc = entry(conn.handle(), &mut message, std::ptr::null());
        let text = (!message.is_null()).then(|| {
            let text = std::ffi::CStr::from_ptr(message)
                .to_string_lossy()
                .into_owned();
            ffi::sqlite3_free(message.cast());
            text
        });
        (rc, text)
    };
    match rc {
        (ffi::SQLITE_OK, _) => Ok(()),
        (code, text) => Err(rusqlite::Error::SqliteFailure(
            ffi::Error::new(code),
            Some(text.unwrap_or_else(|| "sqlite-vec could not be registered".to_owned())),
        )),
    }
}
