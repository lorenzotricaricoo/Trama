//! Starting over (#153): clearing what the curator knows, or deleting the whole library.
//!
//! - [`Library::clear_curator_knowledge`] keeps the sources, their audio and summaries,
//!   and removes everything the curator made: projects, people (the user's profile
//!   excepted), items, evidence, doubts, the history, notes to the curator, pages, the
//!   runs and their kept replies, the maintenance checks, and the curator's jobs. Every
//!   source then becomes the curator's backlog again ([`super::backlog`]): it is read
//!   once more, one source at a time, with the progress, the budget pause and the wait
//!   for a model the backlog already has. One transaction: it is all done or not at all.
//! - [`Library::delete_library`] moves the library folder to the Trash, where it can
//!   still be recovered from the Finder, and creates a new empty library in its place.
//!   The library settings, the providers and their models, the models chosen for each
//!   task, the record of what models cost (so the month's spend, and the budget, stay
//!   right) and the user's profile go to the new library. What lives outside the folder
//!   (the app configuration, the Keychain keys, the downloaded models) is not touched.
//!
//! Both refuse while a meeting records or is transcribed ([`StorageError::LibraryBusy`]):
//! its audio is in use. Stopping the running job of the curator is the caller's part
//! (its handler runs outside the library lock): the rows it would write to are gone,
//! and [`crate::jobs::JobContext::still_running`] keeps it from writing anything.

use std::path::{Path, PathBuf};

use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, params};

use super::{
    AUDIO_DIR, DATABASE_FILE, LOCK_FILE, Library, Result, SourceBusy, StorageError, setting_key,
};

/// What may be in a library folder besides Trama's own files: what the Finder adds.
const FINDER_FILES: &[&str] = &[".DS_Store", ".localized"];

/// The library settings that go to the new library when the library is deleted.
const CARRIED_SETTINGS: &[&str] = &[
    setting_key::MEETING_LANGUAGE,
    setting_key::AUDIO_RETENTION,
    setting_key::USAGE_CURRENCY,
    setting_key::BUDGET_MONTHLY_MICROS,
    setting_key::BUDGET_WARN_PERCENT,
    setting_key::BUDGET_ENFORCE,
];

/// The tables copied as they are to the new library, parents first: the providers and
/// their models, the model of each task, and what models cost (the month's spend).
const CARRIED_TABLES: &[&str] = &["provider", "provider_model", "task_model", "model_usage"];

/// What the curator made, removed by [`Library::clear_curator_knowledge`]. In an order the
/// foreign keys accept: what points to a row goes before it.
const CLEAR_KNOWLEDGE: &str = "
    DELETE FROM page_citation;
    DELETE FROM page_version;
    DELETE FROM page;
    DELETE FROM evidence;
    DELETE FROM change;
    DELETE FROM doubt;
    DELETE FROM curation_reply;
    DELETE FROM curation;
    DELETE FROM assignment;
    DELETE FROM item;
    DELETE FROM curator_note;
    DELETE FROM person_alias WHERE person_id NOT IN (SELECT id FROM person WHERE is_me = 1);
    DELETE FROM person WHERE is_me = 0;
    DELETE FROM project_alias;
    DELETE FROM project;
    DELETE FROM maintenance_check;
    DELETE FROM job WHERE kind IN ('curate', 'write_page', 'maintain');
";

/// What starting over would remove, for the confirmations.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LibraryContents {
    /// Sources not in the trash: those the curator reads again after
    /// [`Library::clear_curator_knowledge`].
    pub sources: u32,
    /// Sources in the trash.
    pub sources_in_trash: u32,
    /// Projects, neither removed nor merged into another.
    pub projects: u32,
    /// People, neither removed nor merged, the user left out.
    pub people: u32,
    /// Decisions, actions, requirements and open questions, neither removed nor merged.
    pub items: u32,
    /// Doubts waiting for an answer.
    pub doubts: u32,
}

/// Moves a folder to the Trash and returns where it went. Starting over takes it as a
/// parameter, so that tests use a folder of their own.
pub type MoveToTrash<'a> = &'a dyn Fn(&Path) -> std::io::Result<PathBuf>;

/// Moves `path` to the macOS Trash with the Finder's own call, so it can be put back from
/// there, and returns where it went.
#[cfg(target_os = "macos")]
pub fn move_to_system_trash(path: &Path) -> std::io::Result<PathBuf> {
    use objc2_foundation::{NSFileManager, NSString, NSURL};

    let text = path
        .to_str()
        .ok_or_else(|| std::io::Error::other("the path is not valid UTF-8"))?;
    let url = NSURL::fileURLWithPath(&NSString::from_str(text));
    let mut moved = None;
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&url, Some(&mut moved))
        .map_err(|err| std::io::Error::other(err.localizedDescription().to_string()))?;
    Ok(moved
        .and_then(|url| url.path())
        .map(|path| PathBuf::from(path.to_string()))
        .unwrap_or_default())
}

/// The Trash is a macOS feature; elsewhere the library is never deleted.
#[cfg(not(target_os = "macos"))]
pub fn move_to_system_trash(_path: &Path) -> std::io::Result<PathBuf> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "moving to the Trash is only available on macOS",
    ))
}

/// The rows of one of [`CARRIED_TABLES`], with its column names.
struct CarriedTable {
    name: &'static str,
    columns: Vec<String>,
    rows: Vec<Vec<Value>>,
}

/// What goes from the old library to the new one, read before the old one is closed.
struct Carried {
    settings: Vec<(String, String)>,
    tables: Vec<CarriedTable>,
    name: String,
    role: String,
    aliases: Vec<String>,
}

impl Carried {
    fn read(conn: &Connection) -> Result<Self> {
        let mut settings = Vec::new();
        for key in CARRIED_SETTINGS {
            let value: Option<String> = conn
                .query_row("SELECT value FROM setting WHERE key = ?1", [key], |row| {
                    row.get(0)
                })
                .optional()?;
            if let Some(value) = value {
                settings.push(((*key).to_owned(), value));
            }
        }
        let mut tables = Vec::new();
        for table in CARRIED_TABLES {
            let mut stmt = conn.prepare(&format!("SELECT * FROM {table}"))?;
            let columns: Vec<String> = stmt.column_names().map(str::to_owned).collect();
            let width = columns.len();
            let rows = stmt
                .query_map([], |row| {
                    (0..width)
                        .map(|index| row.get::<_, Value>(index))
                        .collect::<rusqlite::Result<Vec<_>>>()
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            tables.push(CarriedTable {
                name: table,
                columns,
                rows,
            });
        }
        let (me, name, role): (String, String, String) = conn.query_row(
            "SELECT id, name, role FROM person WHERE is_me = 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        let mut stmt =
            conn.prepare("SELECT alias FROM person_alias WHERE person_id = ?1 ORDER BY rowid")?;
        let aliases = stmt
            .query_map([me], |row| row.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        Ok(Self {
            settings,
            tables,
            name,
            role,
            aliases,
        })
    }

    /// Writes into a new library, in the caller's transaction.
    fn write(&self, conn: &Connection) -> Result<()> {
        for (key, value) in &self.settings {
            conn.execute(
                "INSERT INTO setting (key, value) VALUES (?1, ?2)
                 ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                params![key, value],
            )?;
        }
        for table in &self.tables {
            let marks = vec!["?"; table.columns.len()].join(", ");
            let mut stmt = conn.prepare(&format!(
                "INSERT INTO {} ({}) VALUES ({marks})",
                table.name,
                table.columns.join(", ")
            ))?;
            for row in &table.rows {
                stmt.execute(rusqlite::params_from_iter(row))?;
            }
        }
        let me: String = conn.query_row("SELECT id FROM person WHERE is_me = 1", [], |row| {
            row.get(0)
        })?;
        conn.execute(
            "UPDATE person SET name = ?2, role = ?3 WHERE id = ?1",
            params![me, self.name, self.role],
        )?;
        for alias in &self.aliases {
            conn.execute(
                "INSERT OR IGNORE INTO person_alias (person_id, alias) VALUES (?1, ?2)",
                params![me, alias],
            )?;
        }
        Ok(())
    }
}

/// Refuses a folder that holds anything besides a library: moving it to the Trash would
/// take the user's other files with it.
fn check_only_library(root: &Path) -> Result<()> {
    let own = |name: &str| {
        name == AUDIO_DIR
            || name == LOCK_FILE
            || name == DATABASE_FILE
            || name
                .strip_prefix(DATABASE_FILE)
                .is_some_and(|rest| matches!(rest, "-wal" | "-shm" | "-journal"))
            || FINDER_FILES.contains(&name)
    };
    for entry in std::fs::read_dir(root)? {
        let name = entry?.file_name();
        let name = name.to_string_lossy();
        if !own(&name) {
            return Err(StorageError::OtherFiles(name.into_owned()));
        }
    }
    Ok(())
}

impl Library {
    /// Whether a meeting is recording, or a transcription job is queued or running: the
    /// library can't start over then, since its audio is in use.
    pub fn start_over_busy(&self) -> Result<Option<SourceBusy>> {
        let busy: i64 = self.conn.query_row(
            "SELECT CASE
                 WHEN EXISTS (SELECT 1 FROM meeting WHERE status = 'recording') THEN 1
                 WHEN EXISTS (SELECT 1 FROM job WHERE kind = 'transcribe'
                              AND state IN ('queued', 'running')) THEN 2
                 ELSE 0 END",
            [],
            |row| row.get(0),
        )?;
        Ok(match busy {
            1 => Some(SourceBusy::Recording),
            2 => Some(SourceBusy::Transcribing),
            _ => None,
        })
    }

    /// What starting over would remove, for the confirmations.
    pub fn library_contents(&self) -> Result<LibraryContents> {
        Ok(self.conn.query_row(
            "SELECT
                 (SELECT COUNT(*) FROM source WHERE deleted_at IS NULL),
                 (SELECT COUNT(*) FROM source WHERE deleted_at IS NOT NULL),
                 (SELECT COUNT(*) FROM project WHERE removed_at IS NULL AND merged_into_id IS NULL),
                 (SELECT COUNT(*) FROM person
                  WHERE is_me = 0 AND removed_at IS NULL AND merged_into_id IS NULL),
                 (SELECT COUNT(*) FROM item WHERE removed_at IS NULL AND merged_into_id IS NULL),
                 (SELECT COUNT(*) FROM doubt WHERE state = 'open')",
            [],
            |row| {
                Ok(LibraryContents {
                    sources: row.get(0)?,
                    sources_in_trash: row.get(1)?,
                    projects: row.get(2)?,
                    people: row.get(3)?,
                    items: row.get(4)?,
                    doubts: row.get(5)?,
                })
            },
        )?)
    }

    /// Removes everything the curator made and queues every source not in the trash for
    /// it again (see the module documentation). Returns how many sources it will read.
    ///
    /// The user's profile stays: their name, role and other names. Refused with
    /// [`StorageError::LibraryBusy`] while a meeting records or is transcribed.
    pub fn clear_curator_knowledge(&mut self) -> Result<u32> {
        let now = self.now();
        self.transaction(|library| {
            if let Some(busy) = library.start_over_busy()? {
                return Err(StorageError::LibraryBusy(busy));
            }
            library.conn.execute_batch(CLEAR_KNOWLEDGE)?;
            // Every source is now from before the curator: the backlog reads them all
            // again, oldest first, and the pass that follows it starts afresh. One
            // millisecond on, so a source created at this very moment is one of them.
            library.set_setting(
                setting_key::CURATOR_SINCE,
                &now.saturating_add(1).to_string(),
            )?;
            library.set_curator_backlog_ready()?;
            library.conn.execute(
                "DELETE FROM setting WHERE key = ?1",
                [setting_key::CURATOR_BACKLOG_REREAD],
            )?;
            Ok(library.library_contents()?.sources)
        })
    }

    /// Moves the library folder to the Trash with `trash` and creates a new empty library
    /// in its place, with the library settings, the providers, the models of each task,
    /// the record of what models cost and the user's profile (see the module
    /// documentation). Returns where the old library went.
    ///
    /// Nothing changes when it is refused ([`StorageError::LibraryBusy`], or
    /// [`StorageError::OtherFiles`] for a folder that holds more than a library) or when
    /// the move fails: the library stays open as it was. If the new library can't be
    /// created after the move, the old one is put back when nothing took its place;
    /// otherwise [`StorageError::NotRecreated`] says where it is, and this library is
    /// closed: every later call fails until the app opens a library again.
    pub fn delete_library(&mut self, trash: MoveToTrash<'_>) -> Result<PathBuf> {
        if let Some(busy) = self.start_over_busy()? {
            return Err(StorageError::LibraryBusy(busy));
        }
        let root = self.root.clone();
        check_only_library(&root)?;
        let carried = Carried::read(&self.conn)?;

        // The database is closed before the folder moves. SQLite deletes the write-ahead
        // log by its path when the last connection closes: closed after the move, it
        // would delete the log of the new library created at the same path.
        self.close()?;
        let trashed = match trash(&root) {
            Ok(path) => path,
            Err(err) => {
                self.reopen()?;
                return Err(err.into());
            }
        };
        match self.create_in_place(&carried) {
            Ok(()) => Ok(trashed),
            Err(err) => {
                eprintln!(
                    "trama: the library went to the Trash ({}), but no new one could be created: {err}",
                    trashed.display()
                );
                // Put back only where nothing at all took its place.
                if root.symlink_metadata().is_err() && std::fs::rename(&trashed, &root).is_ok() {
                    self.reopen()?;
                    return Err(err);
                }
                Err(StorageError::NotRecreated {
                    trashed,
                    reason: err.to_string(),
                })
            }
        }
    }

    /// Closes the database and releases the lock, leaving an empty in-memory database in
    /// their place until [`Library::reopen`] or [`Library::create_in_place`].
    fn close(&mut self) -> Result<()> {
        let conn = std::mem::replace(&mut self.conn, Connection::open_in_memory()?);
        if let Err((conn, err)) = conn.close() {
            self.conn = conn;
            return Err(err.into());
        }
        self.lock.unlock()?;
        Ok(())
    }

    /// Opens the library in its folder again after [`Library::close`], without the
    /// repairs of a start: jobs may be running.
    fn reopen(&mut self) -> Result<()> {
        let clock = std::mem::replace(&mut self.clock, Box::new(super::SystemClock));
        let recovery = std::mem::take(&mut self.recovery);
        let mut reopened = Library::open_inner(self.root.clone(), clock, false)?;
        reopened.recovery = recovery;
        *self = reopened;
        Ok(())
    }

    /// Creates a new library in the folder after [`Library::close`] and the move, with
    /// what goes from the old one, in one transaction.
    fn create_in_place(&mut self, carried: &Carried) -> Result<()> {
        let clock = std::mem::replace(&mut self.clock, Box::new(super::SystemClock));
        let mut fresh = Library::open_inner(self.root.clone(), clock, true)?;
        fresh.transaction(|fresh| carried.write(&fresh.conn))?;
        *self = fresh;
        Ok(())
    }
}
