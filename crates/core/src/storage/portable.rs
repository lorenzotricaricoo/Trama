//! What lets one library move between computers (#379): paths stored the same way on
//! every platform, an identifier for the library, and a record of the computer that
//! opened it last. See `docs/architecture/data-model.md` (The library folder).
//!
//! **Paths.** A path inside the library (a track's audio and timing, the audio waiting to
//! be deleted) is stored relative to the library folder with `/` between its parts on
//! every platform ([`library_relative`]), and read back with [`library_path`], which takes
//! `/` or `\`: a library written by Windows before #379 stored `audio\<id>\me.wav`, which
//! macOS would read as one file name. No part of a library path ever holds a `\`.
//!
//! **The library's identifier.** A UUID made once, when a library is created or first
//! opened by a build that has it, and kept in the `setting` table
//! ([`setting_key::LIBRARY_ID`]): its backups live in a folder named after it
//! (`storage::backup`). A library made by *Delete the library* is another library, with
//! another identifier.
//!
//! **The last opener.** When the app opens a library for work it records which computer
//! did ([`LastOpener`]): the computer's identifier from the app's settings
//! (`config::AppConfig::computer_id`), never a name, the time, the version of Trama and the
//! platform. A read-only look at a library (the check at open, a backup) records nothing.

use std::path::{Component, Path, PathBuf};

use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::{Id, Library, Result, StorageError, Timestamp, new_id, setting_key};

/// Checks that a path stored in the library is relative and stays inside it, and returns
/// it as stored: its parts joined by `/`, whatever the platform.
pub(super) fn library_relative(path: &Path) -> Result<String> {
    let mut parts = Vec::new();
    for component in path.components() {
        let Component::Normal(part) = component else {
            return Err(StorageError::Invalid(
                "audio paths must be relative to the library",
            ));
        };
        let part = part
            .to_str()
            .ok_or(StorageError::Invalid("audio paths must be valid UTF-8"))?;
        // On macOS and Linux `\` may be part of a name; read back, it would split it.
        if part.contains('\\') {
            return Err(StorageError::Invalid(
                "audio paths must not hold a backslash",
            ));
        }
        parts.push(part);
    }
    if parts.is_empty() {
        return Err(StorageError::Invalid(
            "audio paths must be relative to the library",
        ));
    }
    Ok(parts.join("/"))
}

/// A path stored in the library, relative to it, as a path of this platform: its parts
/// split at `/` or `\`, whichever it was written with. A stored path that is not a plain
/// relative one (absolute, a drive, an empty part) is returned as it is, so that the
/// check of [`library_relative`] still refuses it.
pub fn library_path(stored: &str) -> PathBuf {
    let parts: Vec<&str> = stored.split(['/', '\\']).collect();
    let plain = parts
        .iter()
        .all(|part| !part.is_empty() && *part != "." && *part != ".." && !part.contains(':'));
    if !plain {
        return PathBuf::from(stored);
    }
    parts.into_iter().collect()
}

/// Gives the library in `conn` its identifier if it has none yet, and returns it. Called
/// when a library is opened, after its migrations, and before the backup that precedes
/// them, so that copy already carries it (see `backup::back_up_before_migration`).
pub(super) fn ensure_library_id(conn: &Connection) -> Result<Id> {
    conn.execute(
        "INSERT INTO setting (key, value) VALUES (?1, ?2) ON CONFLICT (key) DO NOTHING",
        params![setting_key::LIBRARY_ID, new_id().to_string()],
    )?;
    let text: String = conn.query_row(
        "SELECT value FROM setting WHERE key = ?1",
        [setting_key::LIBRARY_ID],
        |row| row.get(0),
    )?;
    super::parse_id(&text)
}

/// The identifier stored in the database at `path`, read through a read-only connection
/// of its own: `None` when it has none (a copy taken before #379), or can't be read (a
/// damaged file, not a database).
pub(super) fn read_library_id(path: &Path) -> Option<Id> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok()?;
    let text: String = conn
        .query_row(
            "SELECT value FROM setting WHERE key = ?1",
            [setting_key::LIBRARY_ID],
            |row| row.get(0),
        )
        .optional()
        .ok()??;
    Id::parse_str(&text).ok()
}

/// The computer that opens a library for work, as the app knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opener {
    /// The computer's identifier, from the app's settings (`config::AppConfig`).
    pub computer_id: Id,
    /// The version of Trama that opens it.
    pub app_version: String,
}

impl Opener {
    pub fn new(computer_id: Id, app_version: impl Into<String>) -> Self {
        Self {
            computer_id,
            app_version: app_version.into(),
        }
    }
}

/// The computer that opened the library for work last ([`Library::last_opener`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastOpener {
    pub computer_id: Id,
    /// When (UTC milliseconds).
    pub opened_at: Timestamp,
    /// The version of Trama.
    pub app_version: String,
    /// `macos`, `windows` or `linux` ([`platform`]).
    pub platform: String,
}

/// This platform as the last opener records it: `macos`, `windows` or `linux`.
pub fn platform() -> &'static str {
    std::env::consts::OS
}

/// Records `opener` as the last opener of the library in `conn`, at `now`. When the one
/// before was another computer, says so in the log, with identifiers only.
pub(super) fn record_opener(conn: &Connection, opener: &Opener, now: Timestamp) -> Result<()> {
    if let Some(before) = read_last_opener(conn)?
        && before.computer_id != opener.computer_id
    {
        crate::diagnostic!(
            "INFO",
            "the library was last opened by computer {} ({}, Trama {}); this is computer {}",
            before.computer_id,
            before.platform,
            before.app_version,
            opener.computer_id
        );
    }
    let record = LastOpener {
        computer_id: opener.computer_id,
        opened_at: now,
        app_version: opener.app_version.clone(),
        platform: platform().to_owned(),
    };
    let value =
        serde_json::to_string(&record).map_err(|err| StorageError::Corrupt(err.to_string()))?;
    conn.execute(
        "INSERT INTO setting (key, value) VALUES (?1, ?2)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        params![setting_key::LAST_OPENER, value],
    )?;
    Ok(())
}

/// The stored last opener; `None` when none was recorded, or the value can't be read.
fn read_last_opener(conn: &Connection) -> Result<Option<LastOpener>> {
    let value: Option<String> = conn
        .query_row(
            "SELECT value FROM setting WHERE key = ?1",
            [setting_key::LAST_OPENER],
            |row| row.get(0),
        )
        .optional()?;
    Ok(value.and_then(|value| serde_json::from_str(&value).ok()))
}

impl Library {
    /// The library's identifier, made once (see the module documentation).
    pub fn library_id(&self) -> Result<Id> {
        let text = self
            .setting(setting_key::LIBRARY_ID)?
            .ok_or_else(|| StorageError::Corrupt("the library has no identifier".into()))?;
        super::parse_id(&text)
    }

    /// The computer that opened the library for work last, if any did since #379.
    pub fn last_opener(&self) -> Result<Option<LastOpener>> {
        read_last_opener(&self.conn)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_paths_stay_inside() {
        assert!(library_relative(Path::new("audio/x/me.wav")).is_ok());
        assert!(library_relative(Path::new("/tmp/me.wav")).is_err());
        assert!(library_relative(Path::new("audio/../../me.wav")).is_err());
        assert!(library_relative(Path::new("./me.wav")).is_err());
        assert!(library_relative(Path::new("")).is_err());
    }

    #[test]
    fn library_paths_are_stored_with_slashes() {
        let path = Path::new("audio").join("0195").join("me.wav");
        assert_eq!(library_relative(&path).unwrap(), "audio/0195/me.wav");
        assert_eq!(library_relative(Path::new("audio")).unwrap(), "audio");
        // A name holding `\` (possible on macOS and Linux) would not read back as written.
        #[cfg(unix)]
        assert!(library_relative(Path::new("audio/a\\b.wav")).is_err());
    }

    /// Whichever separator a path was stored with, and on whichever platform this runs,
    /// it reads as the same path: the stored text of Windows is read on macOS, and the
    /// other way round.
    #[test]
    fn stored_paths_read_with_either_separator() {
        let expected = Path::new("audio").join("0195").join("me.wav");
        for stored in [
            "audio/0195/me.wav",
            "audio\\0195\\me.wav",
            "audio/0195\\me.wav",
        ] {
            let path = library_path(stored);
            assert_eq!(path, expected, "{stored}");
            assert_eq!(
                path.components().count(),
                3,
                "{stored} must read as three parts"
            );
            assert_eq!(library_relative(&path).unwrap(), "audio/0195/me.wav");
        }
        assert_eq!(library_path("audio"), Path::new("audio"));
    }

    #[test]
    fn stored_paths_that_are_not_relative_are_left_to_be_refused() {
        for stored in [
            "/tmp/me.wav",
            "\\\\server\\share\\me.wav",
            "C:\\Users\\me.wav",
            "audio/../../me.wav",
            "audio\\..\\me.wav",
            "./me.wav",
            "",
        ] {
            let path = library_path(stored);
            assert_eq!(path, PathBuf::from(stored), "{stored}");
        }
        assert!(library_relative(&library_path("/tmp/me.wav")).is_err());
        assert!(library_relative(&library_path("audio/../../me.wav")).is_err());
    }

    #[test]
    fn the_platform_is_one_of_three_names() {
        #[cfg(target_os = "macos")]
        assert_eq!(platform(), "macos");
        #[cfg(windows)]
        assert_eq!(platform(), "windows");
        #[cfg(target_os = "linux")]
        assert_eq!(platform(), "linux");
    }
}
