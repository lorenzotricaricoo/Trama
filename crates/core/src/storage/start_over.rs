//! Starting over (#153): clearing what the curator knows, or deleting the whole library.
//!
//! - [`Library::clear_curator_knowledge`] keeps the sources, their audio and summaries,
//!   and removes everything the curator made: projects, people (the user's profile
//!   excepted), items, evidence, doubts, the history, notes to the curator, pages, the
//!   runs and their kept replies, the maintenance checks, and the curator's jobs. Every
//!   source then becomes the curator's backlog again ([`super::backlog`]): it is read
//!   once more, one source at a time, with the progress, the budget pause and the wait
//!   for a model the backlog already has. Unlike the first backlog, no pass reads sources
//!   again once it is over (#117): a source recorded after the clear is read by its own
//!   job only, so every source is read, and paid for, once. One transaction: it is all
//!   done or not at all.
//! - [`Library::delete_library`] moves the library folder to the Trash (the Recycle Bin
//!   on Windows), where it can still be recovered from the Finder (or the Explorer), and
//!   creates a new empty library in its place.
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
    AUDIO_DIR, DATABASE_FILE, Id, KnowledgeKind, LOCK_FILE, Library, Opened, Result, SourceBusy,
    StorageError, setting_key,
};

/// How long [`Library::clear_curator_knowledge`] waits, at most, for the clock to pass the
/// moment the backlog ends.
const CLOCK_WAIT: std::time::Duration = std::time::Duration::from_millis(20);

/// What may be in a library folder besides Trama's own files: what the Finder adds.
const FINDER_FILES: &[&str] = &[".DS_Store", ".localized"];

/// The library settings that go to the new library when the library is deleted. Not its
/// identifier (#379): the new library is another one, with an identifier and a folder of
/// backups of its own, and the old one's backups stay in theirs. Nor the last opener,
/// written again for the new library.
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

/// Moves a folder to the Trash and returns where it went, when the Trash says so.
/// Starting over takes it as a parameter, so that tests use a folder of their own.
pub type MoveToTrash<'a> = &'a dyn Fn(&Path) -> std::io::Result<Option<PathBuf>>;

/// Moves `path` to the macOS Trash with the Finder's own call, so it can be put back from
/// there, and returns where it went (`None` when the Trash does not say).
#[cfg(target_os = "macos")]
pub fn move_to_system_trash(path: &Path) -> std::io::Result<Option<PathBuf>> {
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
        .filter(|path| !path.as_os_str().is_empty()))
}

/// Moves `path` to the Windows Recycle Bin with the shell's own operation, so it can be
/// restored from there. The shell does not say where the item went: always `None`.
///
/// Never deleted for good: the `trash` crate asks the shell to warn before it destroys
/// an item instead of recycling it, with no interface to show the warning, so an item
/// the Recycle Bin can't take (a drive without one, a folder too large for it) is
/// skipped and reported, and stays where it is. A folder that is still there afterwards
/// is a failure too.
#[cfg(windows)]
pub fn move_to_system_trash(path: &Path) -> std::io::Result<Option<PathBuf>> {
    // On a thread of its own: the shell's operation sets COM up for its thread, and
    // fails (the crate panics) on a thread a pool set up otherwise before.
    let item = path.to_path_buf();
    std::thread::spawn(move || trash::delete(&item))
        .join()
        .map_err(|_| std::io::Error::other("the Recycle Bin operation stopped"))?
        .map_err(|err| std::io::Error::other(err.to_string()))?;
    if path.symlink_metadata().is_ok() {
        return Err(std::io::Error::other(
            "the folder is still there after the Recycle Bin operation",
        ));
    }
    Ok(None)
}

/// The Trash is a macOS and Windows feature; elsewhere the library is never deleted.
#[cfg(not(any(target_os = "macos", windows)))]
pub fn move_to_system_trash(_path: &Path) -> std::io::Result<Option<PathBuf>> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "moving to the Trash is only available on macOS and Windows",
    ))
}

/// Whether the library's lock stays held while its folder moves to the Trash. Windows
/// refuses to move a folder that holds an open file, and the lock is one: there it is
/// released right before the move (see [`Library::delete_library`]).
const LOCK_HELD_THROUGH_MOVE: bool = !cfg!(windows);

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

/// Whether `name`, in a library folder, is one of the files Trama makes there: the audio
/// folder, the documents' originals, the lock, the database and SQLite's companions of it.
fn is_trama_file(name: &str) -> bool {
    name == AUDIO_DIR
        || name == super::DOCUMENTS_DIR
        || name == LOCK_FILE
        // The local API's file, and the one it is written through: a crash can leave
        // either (`crate::api::API_FILE`).
        || name == crate::api::API_FILE
        || name == crate::api::API_FILE_TEMPORARY
        || name == DATABASE_FILE
        || name
            .strip_prefix(DATABASE_FILE)
            .is_some_and(|rest| matches!(rest, "-wal" | "-shm" | "-journal"))
        // The backup being restored over the database, left by a restore cut short
        // (`super::restore`), with what SQLite writes beside it.
        || name.strip_prefix(super::restore::RESTORING_FILE).is_some_and(|rest| {
            matches!(rest, "" | "-wal" | "-shm" | "-journal")
        })
}

/// Refuses a folder that holds anything besides a library: moving it to the Trash would
/// take the user's other files with it.
///
/// Besides Trama's own files, it lets through what the Finder adds ([`FINDER_FILES`]) and
/// the `._` files macOS writes beside each file on disks that can't keep its metadata
/// (exFAT, FAT, some network shares). Such a file only describes its sibling; a sibling
/// that is not the library's is refused on its own.
fn check_only_library(root: &Path) -> Result<()> {
    let mut first = None;
    let mut count = 0;
    for entry in std::fs::read_dir(root)? {
        let name = entry?.file_name();
        let name = name.to_string_lossy();
        if !(is_trama_file(&name) || FINDER_FILES.contains(&&*name) || name.starts_with("._")) {
            first.get_or_insert_with(|| name.into_owned());
            count += 1;
        }
    }
    match first {
        // The count goes to the log, the names do not (#195).
        Some(first) => Err(StorageError::OtherFiles { first, count }),
        None => Ok(()),
    }
}

/// Removes what opening a library made in `root` when the new library could not be
/// created there after the move: Trama's own files and the empty audio folder, then the
/// folder. Anything else stops it, and is left where it is with the folder.
///
/// The caller holds the lock of that library, so the lock file goes last: while it is
/// there, no other Trama gets past it to create a library in the folder. One that comes
/// after makes a new lock file, and the folder, no longer empty, is not removed.
fn remove_half_made(root: &Path) -> std::io::Result<()> {
    for entry in std::fs::read_dir(root)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name == LOCK_FILE {
            continue;
        } else if name == AUDIO_DIR || name == super::DOCUMENTS_DIR {
            // Fails unless it is empty: a new library has no audio nor documents yet.
            std::fs::remove_dir(entry.path())?;
        } else if is_trama_file(&name) {
            std::fs::remove_file(entry.path())?;
        } else {
            return Err(std::io::Error::other(format!(
                "{name:?} is not one of the files Trama makes"
            )));
        }
    }
    match std::fs::remove_file(root.join(LOCK_FILE)) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => return Err(err),
        _ => {}
    }
    std::fs::remove_dir(root)
}

/// Puts the library at `trashed` back at `root`. Something at `root` is removed first
/// only when `made_here`: this call made the folder, and no one else took it since.
/// Anything else there is left alone, and the library is not put back.
fn put_back(root: &Path, trashed: &Path, made_here: bool) -> std::io::Result<()> {
    if root.symlink_metadata().is_ok() {
        if !made_here {
            return Err(std::io::Error::other(format!(
                "{} is no longer free",
                root.display()
            )));
        }
        remove_half_made(root)?;
    }
    std::fs::rename(trashed, root)
}

/// Why no new library was made after the move.
struct NotMade {
    reason: String,
    /// The kind of the failure, for the diagnostic log: never a path (#195).
    code: String,
    /// What is at the library path now is only what this call made, so it may go.
    made_here: bool,
    /// The lock of the library that failed, held until what was made is removed.
    lock: Option<std::fs::File>,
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
        // The backlog is the sources created before `since` (`created_at < since`).
        // Every source there is now, also one created in this very millisecond, is
        // before it, so the backlog reads them all again, oldest first.
        let since = self.now().saturating_add(1);
        let sources = self.transaction(|library| {
            if let Some(busy) = library.start_over_busy()? {
                return Err(StorageError::LibraryBusy(busy));
            }
            library.conn.execute_batch(CLEAR_KNOWLEDGE)?;
            // Every screen reads again, with the commit. The update hook sees these
            // deletes today only because the tables have foreign keys: a `DELETE`
            // without `WHERE` on a table without them takes SQLite's truncate path,
            // which it does not see.
            library.knowledge_changed(&KnowledgeKind::ALL);
            library.set_setting(setting_key::CURATOR_SINCE, &since.to_string())?;
            library.set_curator_backlog_ready()?;
            // No pass reads sources again after this backlog (#117): each source is read
            // once, by the backlog or by its own job, and none is paid for twice. A pass
            // recorded as started before any curation (the nil id sorts before every id)
            // has nothing to read again, and is never started anew.
            library.set_setting(setting_key::CURATOR_BACKLOG_REREAD, &Id::nil().to_string())?;
            Ok(library.library_contents()?.sources)
        })?;
        // A source created from now on is read by its own job, as any new source, so it
        // must not be in the backlog too, or it would be read twice. Sources are created
        // only through this library, which the caller holds: waiting until the clock has
        // passed `since` puts every later one after it. A clock that does not move (a
        // test's) is not waited for long.
        let waited = std::time::Instant::now();
        while self.now() < since && waited.elapsed() < CLOCK_WAIT {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        Ok(sources)
    }

    /// Moves the library folder to the Trash with `trash` and creates a new empty library
    /// in its place, with the library settings, the providers, the models of each task,
    /// the record of what models cost and the user's profile (see the module
    /// documentation). Returns where the old library went, when the Trash says so.
    ///
    /// Nothing changes when it is refused: [`StorageError::LibraryBusy`],
    /// [`StorageError::LibraryIsLink`] for a library path that is a link, or
    /// [`StorageError::OtherFiles`] for a folder that holds more than a library. When the
    /// move fails, [`StorageError::TrashFailed`]: nothing was deleted, and the library is
    /// open again unless that failed too.
    ///
    /// No other Trama opens the library while it moves. On macOS and Linux the lock is
    /// held from start to end. Windows can't move a folder that holds an open file, the
    /// lock's included, so there the lock is released right before the move, with the
    /// database already closed: the move is then all or nothing, and Windows refuses it
    /// while another Trama has the library open (that Trama keeps it, whole, and this
    /// library is [`StorageError::TrashFailed`] and closed). One that comes after the
    /// move finds no library there, as on macOS.
    ///
    /// If the new library can't be created after the move, what this call made in its
    /// place (only Trama's own files) is removed and the old library is put back and
    /// opened again ([`StorageError::PutBack`]). When something else took the folder's
    /// place since the move, or putting it back fails, nothing there is touched:
    /// [`StorageError::NotRecreated`] says where the old library is in the Trash, and this
    /// library is closed, its lock released: every later call fails until the app opens a
    /// library again.
    pub fn delete_library(&mut self, trash: MoveToTrash<'_>) -> Result<Option<PathBuf>> {
        if let Some(busy) = self.start_over_busy()? {
            return Err(StorageError::LibraryBusy(busy));
        }
        let root = self.root.clone();
        // A link would go to the Trash alone, and the library would stay where it points.
        if root.symlink_metadata()?.file_type().is_symlink() {
            let target = std::fs::read_link(&root)?;
            return Err(StorageError::LibraryIsLink(root, target));
        }
        check_only_library(&root)?;
        let carried = Carried::read(&self.conn)?;

        // The database is closed before the folder moves. SQLite deletes the write-ahead
        // log by its path when the last connection closes: closed after the move, it
        // would delete the log of the new library created at the same path. The lock
        // stays held through the move, so no other Trama opens the library meanwhile;
        // on Windows it goes right before the move (see `replace_closed`).
        self.close_database()?;
        let replaced = self.replace_closed(&root, &carried, trash);
        // Whatever came of it, the screens now read another database, the same one
        // opened again, or none: they all read again.
        self.knowledge_changed(&KnowledgeKind::ALL);
        replaced
    }

    /// The part of [`Library::delete_library`] after the database is closed: moves the
    /// folder to the Trash and creates the new library, or puts the old one back.
    fn replace_closed(
        &mut self,
        root: &Path,
        carried: &Carried,
        trash: MoveToTrash<'_>,
    ) -> Result<Option<PathBuf>> {
        if !LOCK_HELD_THROUGH_MOVE {
            // Closed, not only unlocked: Windows refuses to move a folder holding an open
            // file. From here a Trama that opens the library first keeps it: the move
            // fails while it has it open, and taking the lock again fails too.
            self.lock = None;
        }
        let trashed = match trash(root) {
            Ok(path) => path,
            Err(err) => {
                crate::diagnostic!(
                    "WARN",
                    "the library could not be moved to the Trash: io:{:?}",
                    err.kind()
                );
                let reopened = self
                    .reopen()
                    .inspect_err(|reopen| {
                        crate::diagnostic!(
                            "ERROR",
                            "the library could not be opened again: {}",
                            reopen.code()
                        );
                    })
                    .is_ok();
                return Err(StorageError::TrashFailed {
                    reason: err.to_string(),
                    reopened,
                });
            }
        };
        let NotMade {
            reason,
            code,
            made_here,
            lock: half_made_lock,
        } = match self.create_in_place(carried) {
            Ok(()) => return Ok(trashed),
            Err(not_made) => not_made,
        };
        crate::diagnostic!(
            "ERROR",
            "the library went to the Trash, but no new one could be created: {code}"
        );
        // The old library goes back where it was, in place of what this call made there;
        // never over something else that took the folder's place since the move.
        let put = match &trashed {
            Some(trashed) => put_back(root, trashed, made_here),
            None => Err(std::io::Error::other("the Trash did not say where it is")),
        };
        // Held until here, through the removal of what was made.
        drop(half_made_lock);
        if let Err(err) = put {
            // The one path the log holds (#195): where the old library is in the Trash,
            // which is how the user finds it again now that it could not be put back.
            crate::diagnostic!(
                "ERROR",
                "the library could not be put back from the Trash ({}): io:{:?}",
                trashed.as_deref().map_or_else(
                    || "the Trash did not say where".into(),
                    |path| path.display().to_string()
                ),
                err.kind()
            );
            // Closed for good: its lock goes too, so it can be opened from wherever the
            // user puts it back (on Windows it went before the move).
            if let Some(Err(err)) = self.lock.as_ref().map(std::fs::File::unlock) {
                crate::diagnostic!(
                    "WARN",
                    "cannot release the library lock: io:{:?}",
                    err.kind()
                );
            }
            return Err(StorageError::NotRecreated { trashed, reason });
        }
        let reopened = self
            .reopen()
            .inspect_err(|reopen| {
                crate::diagnostic!(
                    "ERROR",
                    "the library could not be opened again: {}",
                    reopen.code()
                );
            })
            .is_ok();
        Err(StorageError::PutBack { reason, reopened })
    }

    /// Closes the database, leaving an empty in-memory one in its place until
    /// [`Library::reopen`] or [`Library::create_in_place`]. The lock stays held (but see
    /// [`LOCK_HELD_THROUGH_MOVE`]).
    pub(super) fn close_database(&mut self) -> Result<()> {
        // A backup may be reading the database through a connection of its own. Closed
        // after the folder moved, that connection would delete the write-ahead log of the
        // new library at the same path; so it is waited for. None starts meanwhile: it
        // needs the library, which the caller holds.
        self.backup_gate.wait_idle();
        let conn = std::mem::replace(&mut self.conn, Connection::open_in_memory()?);
        if let Err((conn, err)) = conn.close() {
            self.conn = conn;
            return Err(err.into());
        }
        Ok(())
    }

    /// Opens the library in its folder again after [`Library::close_database`], under
    /// the lock still held and without the repairs of a start: jobs may be running.
    /// When the lock went before the move (Windows), it is taken again first: if another
    /// Trama took it meanwhile, the library is its own, and this one stays closed.
    fn reopen(&mut self) -> Result<()> {
        let held = match &self.lock {
            Some(lock) => lock.try_clone()?,
            None => Opened::lock(&self.root)?,
        };
        let opened = Opened::open(&self.root, self.now(), false, Some(held), None)?;
        self.conn = opened.conn;
        self.lock = Some(opened.lock);
        self.observe_new_connection();
        Ok(())
    }

    /// Creates a new library in the folder after [`Library::close_database`] and the
    /// move, with what goes from the old one, in one transaction. Only once it is made
    /// does the lock of the old library go.
    ///
    /// The folder must be free: it is made here, or nothing is. A folder that took the
    /// library's place since the move, or another Trama that opened a library in the one
    /// made here, is someone else's, and is not filled nor removed.
    fn create_in_place(&mut self, carried: &Carried) -> std::result::Result<(), NotMade> {
        if let Err(err) = std::fs::create_dir(&self.root) {
            let reason = if err.kind() == std::io::ErrorKind::AlreadyExists {
                format!("{} is no longer free", self.root.display())
            } else {
                err.to_string()
            };
            return Err(NotMade {
                reason,
                code: format!("io:{:?}", err.kind()),
                made_here: false,
                lock: None,
            });
        }
        // The new library's lock is taken first and kept until what was made here is
        // removed, if it must be: no other Trama creates its library in the folder
        // meanwhile.
        let lock = match Opened::lock(&self.root) {
            Ok(lock) => lock,
            Err(err) => {
                return Err(NotMade {
                    made_here: !matches!(err, StorageError::Locked(_)),
                    reason: err.to_string(),
                    code: err.code(),
                    lock: None,
                });
            }
        };
        // A second handle on the same lock: it holds it when the first goes with a
        // library that failed.
        let kept = match lock.try_clone() {
            Ok(kept) => kept,
            Err(err) => {
                return Err(NotMade {
                    made_here: true,
                    reason: err.to_string(),
                    code: format!("io:{:?}", err.kind()),
                    lock: Some(lock),
                });
            }
        };
        let now = self.now();
        let made = (|| -> Result<Opened> {
            let mut opened = Opened::open(&self.root, now, true, Some(lock), None)?;
            let transaction = opened.conn.transaction()?;
            carried.write(&transaction)?;
            // Another library, with an identifier of its own (made when it was opened);
            // the computer that deleted the old one opened it.
            if let Some(opener) = &self.opener {
                super::portable::record_opener(&transaction, opener, now)?;
            }
            transaction.commit()?;
            Ok(opened)
        })();
        match made {
            Ok(opened) => {
                self.conn = opened.conn;
                self.lock = Some(opened.lock);
                self.recovery = opened.recovery;
                self.observe_new_connection();
                Ok(())
            }
            Err(err) => Err(NotMade {
                made_here: true,
                reason: err.to_string(),
                code: err.code(),
                lock: Some(kept),
            }),
        }
    }
}

/// The Recycle Bin itself (Windows). These tests never pass a library: only folders they
/// make in a temporary folder of their own.
#[cfg(all(test, windows))]
mod recycle_bin_tests {
    use super::move_to_system_trash;

    /// A folder that is not there is an error, and nothing reaches the Recycle Bin.
    #[test]
    fn a_folder_that_is_not_there_is_an_error() {
        let temp = tempfile::tempdir().unwrap();
        assert!(move_to_system_trash(&temp.path().join("Missing")).is_err());
    }

    /// Really recycles a folder of the test's own: refused while a file in it is open, as
    /// the lock would be (the move is all or nothing), then recycled once it is closed,
    /// without saying where. Afterwards it empties that one item from the Recycle Bin;
    /// should that fail, a small folder named `trama-recycle-test-…` stays there.
    /// Ignored: it touches the real Recycle Bin of the machine.
    #[test]
    #[ignore = "uses the real Recycle Bin"]
    fn a_folder_goes_to_the_recycle_bin_only_once_nothing_in_it_is_open() {
        let temp = tempfile::tempdir().unwrap();
        let name = format!("trama-recycle-test-{}", uuid::Uuid::now_v7());
        let folder = temp.path().join(&name);
        std::fs::create_dir_all(folder.join("audio")).unwrap();
        std::fs::write(folder.join("trama.db"), b"test").unwrap();

        let open = std::fs::File::open(folder.join("trama.db")).unwrap();
        assert!(move_to_system_trash(&folder).is_err());
        assert!(
            folder.join("trama.db").is_file(),
            "something went while open"
        );
        drop(open);

        assert_eq!(move_to_system_trash(&folder).unwrap(), None);
        assert!(!folder.exists());
        let ours: Vec<_> = trash::os_limited::list()
            .unwrap()
            .into_iter()
            .filter(|item| item.name.to_string_lossy() == name)
            .collect();
        assert_eq!(ours.len(), 1, "not in the Recycle Bin");
        trash::os_limited::purge_all(ours).unwrap();
    }
}
