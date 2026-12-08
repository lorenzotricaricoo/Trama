//! Storage: the user's library on disk.
//!
//! A library is a folder with one SQLite database and the meetings' audio. One process
//! owns it at a time (principle A2): [`Library::open`] takes an exclusive lock, and every
//! other client goes through the owner's API. The data model is described in
//! `docs/architecture/data-model.md`.

// First, so its `text_enum!` macro is visible to the modules below.
#[macro_use]
mod model;
mod names;

mod backlog;
pub mod backup;
mod changes;
mod conversations;
mod documents;
mod doubts;
mod error;
mod history;
mod jobs;
mod knowledge;
mod knowledge_events;
mod maintenance;
mod meetings;
mod migrations;
mod pages;
mod placement;
mod portable;
mod providers;
mod reads;
mod replies;
pub mod restore;
mod retention;
mod search;
mod settings;
mod source_changes;
mod sources;
mod sqlite_vec;
mod start_over;
mod trash;
pub(crate) mod usage;
mod vectors;

use std::fs::{File, TryLockError};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};

use portable::library_relative;

pub use backlog::{BacklogPause, CuratorBacklog};
pub use backup::{Backup, BackupReason, BackupSource};
pub use changes::Fields;
pub use conversations::*;
pub use documents::{DOCUMENTS_DIR, DocumentFile, NewDocument, original_path, page_at};
pub use error::{OpenFailure, RestoreRefusal, Result, SourceBusy, StorageError};
pub use jobs::*;
pub use knowledge::*;
pub use knowledge_events::KnowledgeKind;
pub use maintenance::*;
pub use migrations::SCHEMA_VERSION;
pub use model::*;
pub use names::compare_names;
pub use pages::*;
pub use placement::{ItemsToPlace, placement_subject};
pub use portable::{LastOpener, Opener, library_path, platform};
pub use providers::*;
pub use reads::AssignedSource;
pub use replies::KeptReply;
pub use retention::*;
pub use search::{HITS_PER_SOURCE, KnowledgeMatch, KnowledgeResults, MatchedField};
pub use settings::*;
pub use start_over::{LibraryContents, MoveToTrash, move_to_system_trash};
pub use trash::*;
pub use usage::*;
pub use vectors::*;

/// Database file inside the library folder.
pub const DATABASE_FILE: &str = "trama.db";
/// Lock file held by the process that owns the library.
pub const LOCK_FILE: &str = "trama.lock";
/// Folder with the meetings' audio, one subfolder per meeting.
pub const AUDIO_DIR: &str = "audio";

/// Longest title a source keeps, in characters (Unicode scalars): typed by the user,
/// taken from an imported file's name or written by a summary.
pub const MAX_TITLE_CHARS: usize = 200;

/// A title on one line (whitespace collapsed to single spaces), at most
/// [`MAX_TITLE_CHARS`] long, with no space left at the ends.
pub fn title_line(title: &str) -> String {
    let line = title.split_whitespace().collect::<Vec<_>>().join(" ");
    let cut: String = line.chars().take(MAX_TITLE_CHARS).collect();
    cut.trim_end().to_owned()
}

/// Days a source stays in the trash before it is removed for good.
pub const TRASH_RETENTION_DAYS: i64 = 30;

/// Characters of a note's text returned with each source by [`Library::list_source_items`].
pub const LIST_TEXT_CHARS: u32 = 400;

/// Pause after which a new edit to a note starts a new version.
pub const NOTE_VERSION_PAUSE_MS: i64 = 10 * 60 * 1000;

/// Setting with the meeting language (BCP 47, for example `it`), chosen in Settings: one
/// language, never detected automatically. See [`Library::meeting_language`].
pub const MEETING_LANGUAGE_SETTING: &str = "meeting.language";

/// Meeting language until the user chooses one.
pub const DEFAULT_MEETING_LANGUAGE: &str = "en";

/// How far a chain of merges (of projects, people or items) is followed: a cycle is not
/// possible, but a damaged library must not hang a walk along it.
pub(crate) const MAX_MERGE_DEPTH: usize = 64;

/// How long to wait for a busy database before failing.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// The size the write-ahead log is cut back to once its content is in the database. Left
/// alone, the file stays as large as the largest burst of writes ever made it.
const JOURNAL_SIZE_LIMIT: i64 = 32 * 1024 * 1024;

/// What the header of a library's database says the file is: `TRAM`, as a number. A tool
/// that looks at the file, or a later import, can tell it from any other SQLite database.
pub const APPLICATION_ID: i32 = 0x5452_414D;

/// Source of the current time, replaceable in tests.
pub trait Clock: Send {
    /// UTC milliseconds since the Unix epoch.
    fn now(&self) -> Timestamp;
}

/// The system clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Timestamp {
        let since_epoch = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        i64::try_from(since_epoch.as_millis()).unwrap_or(i64::MAX)
    }
}

/// An open library, owned by this process until dropped.
pub struct Library {
    root: PathBuf,
    conn: Connection,
    clock: Box<dyn Clock>,
    recovery: Recovery,
    knowledge_tracking: Option<knowledge_events::KnowledgeTracking>,
    /// Whether a backup reads the database through a connection of its own.
    backup_gate: Arc<backup::BackupGate>,
    // Held for the lifetime of the library; the OS releases it when the file is closed.
    // `None` only while *Delete the library* moves the folder on Windows, and once it
    // failed and closed the library (see `start_over`).
    lock: Option<File>,
    /// The computer that opened it, recorded again in a library made by starting over.
    opener: Option<Opener>,
}

impl std::fmt::Debug for Library {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Library")
            .field("root", &self.root)
            .finish_non_exhaustive()
    }
}

impl Library {
    /// Opens the library in `root`, creating it if needed, and brings its schema up to date.
    pub fn open(root: impl AsRef<Path>) -> Result<Self> {
        Self::open_with(root, OpenOptions::new())
    }

    /// Like [`Library::open`], with the given clock.
    pub fn open_with_clock(root: impl AsRef<Path>, clock: Box<dyn Clock>) -> Result<Self> {
        Self::open_with(root, OpenOptions::new().clock(clock))
    }

    /// Like [`Library::open`], with the given options: the clock, and the folder of the
    /// backup taken before a migration.
    pub fn open_with(root: impl AsRef<Path>, options: OpenOptions) -> Result<Self> {
        let root = root.as_ref().to_path_buf();
        let clock = options.clock.unwrap_or_else(|| Box::new(SystemClock));
        let now = clock.now();
        let opened = Opened::open(&root, now, true, None, options.backups.as_deref())?;
        if let Some(opener) = &options.opener {
            portable::record_opener(&opened.conn, opener, now)?;
        }
        Ok(Self {
            root,
            conn: opened.conn,
            clock,
            recovery: opened.recovery,
            knowledge_tracking: None,
            backup_gate: Arc::default(),
            lock: Some(opened.lock),
            opener: options.opener,
        })
    }
}

/// How [`Library::open_with`] opens a library.
#[derive(Default)]
pub struct OpenOptions {
    clock: Option<Box<dyn Clock>>,
    backups: Option<PathBuf>,
    opener: Option<Opener>,
}

impl OpenOptions {
    /// The system clock, and no backup before a migration.
    pub fn new() -> Self {
        Self::default()
    }

    /// The clock of the library, instead of the system's.
    pub fn clock(mut self, clock: Box<dyn Clock>) -> Self {
        self.clock = Some(clock);
        self
    }

    /// The backups folder ([`backup`]), which holds a folder for each library: when the
    /// library's schema is older than this build's, a backup is written into the
    /// library's folder there before the first migration runs, and when it
    /// can't be, the library is not upgraded and opening fails with
    /// [`StorageError::MigrationBackupFailed`]. A new library, or one already up to date,
    /// takes none. Without it, no backup is taken.
    pub fn backups(mut self, dir: impl Into<PathBuf>) -> Self {
        self.backups = Some(dir.into());
        self
    }

    /// The computer that opens the library for work: recorded as its last opener
    /// ([`Library::last_opener`]). Without it, nothing is recorded.
    pub fn opener(mut self, opener: Opener) -> Self {
        self.opener = Some(opener);
        self
    }
}

/// The database, the lock and the repairs of a library just opened, without the clock,
/// so that starting over (#153) can open a library again and keep its own.
struct Opened {
    conn: Connection,
    recovery: Recovery,
    lock: File,
}

impl Opened {
    /// Opens the lock file of the library in `root` and locks it, or
    /// [`StorageError::Locked`] when another Trama holds it.
    fn lock(root: &Path) -> Result<File> {
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(root.join(LOCK_FILE))?;
        match lock.try_lock() {
            Ok(()) => Ok(lock),
            Err(TryLockError::WouldBlock) => Err(StorageError::Locked(root.to_path_buf())),
            Err(TryLockError::Error(err)) => Err(err.into()),
        }
    }

    /// Opens the library in `root`; `recover` repairs what a run that did not stop
    /// cleanly left (jobs left running, recordings cut short), which only a start may do.
    /// `held` is the lock of this library already held by the caller, which goes on
    /// holding it; otherwise the lock file is opened and locked here. With `backups`, a
    /// library at an older schema is backed up there before it is migrated.
    fn open(
        root: &Path,
        now: Timestamp,
        recover: bool,
        held: Option<File>,
        backups: Option<&Path>,
    ) -> Result<Self> {
        std::fs::create_dir_all(root.join(AUDIO_DIR))?;

        let lock = match held {
            Some(lock) => lock,
            None => Self::lock(root)?,
        };

        // Before anything writes to the database: a damaged one is left exactly as it
        // was, for the user to restore a backup (or try a repair) on what is there.
        check_database(&root.join(DATABASE_FILE), backups)?;

        let mut conn = Connection::open(root.join(DATABASE_FILE))?;
        conn.busy_timeout(BUSY_TIMEOUT)?;
        register_functions(&conn)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        // A commit is on the disk when it returns: what was saved before a power cut or a
        // crash of the system is still there. `NORMAL` kept the database whole but could
        // lose the last commits, those the system had not written out yet. The price is
        // one sync for each commit; Trama writes little, in short bursts.
        conn.pragma_update(None, "synchronous", "FULL")?;
        // On macOS an ordinary sync leaves the data in the drive's own cache; this asks
        // for the real one when the log is folded into the database, which is rare. (At
        // every commit, `fullfsync`, it would cost far more: not set.) Elsewhere it does
        // nothing.
        conn.pragma_update(None, "checkpoint_fullfsync", true)?;
        // What is deleted is overwritten with zeros, not left in the file's free pages
        // for whoever reads the file. A setting of the connection, so it is set at each
        // open. The words of the search index are not covered: SQLite keeps them until
        // it merges that part of the index.
        conn.pragma_update(None, "secure_delete", true)?;
        conn.pragma_update(None, "journal_size_limit", JOURNAL_SIZE_LIMIT)?;
        // Migrations check foreign keys themselves once they are done, so a migration
        // can rebuild a table; normal operation enforces them on every statement.
        conn.pragma_update(None, "foreign_keys", false)?;
        if let Some(dir) = backups {
            backup::back_up_before_migration(&conn, dir, now)?;
        }
        migrations::migrate(&mut conn, migrations::MIGRATIONS)?;
        conn.pragma_update(None, "foreign_keys", true)?;
        // Written once: a library made before this had none.
        let application: i32 = conn.pragma_query_value(None, "application_id", |row| row.get(0))?;
        if application == 0 {
            conn.pragma_update(None, "application_id", APPLICATION_ID)?;
        }
        portable::ensure_library_id(&conn)?;
        let recovery = if recover {
            jobs::recover(&mut conn, now)?
        } else {
            Recovery::default()
        };
        knowledge::ensure_me(&conn, now)?;
        backlog::ensure_curator_since(&conn, now)?;

        Ok(Self {
            conn,
            recovery,
            lock,
        })
    }
}

/// Runs SQLite's `quick_check` on the database at `path`, if there is one, through a
/// read-only connection of its own: it can't write to the file, nor fold the write-ahead
/// log into it when it closes, as the last read-write connection would. When the check
/// finds a problem, [`StorageError::Damaged`], naming the newest backup of this library
/// in `backups`: none when its identifier can't be read, never another library's.
///
/// `quick_check` reads every page and checks each table and index on its own, but not
/// that the indexes match their tables, which `integrity_check` also does at a cost that
/// grows faster than the rows. It still finds the damage a disk or a sync tool leaves,
/// pages that are not what they should be. On a library of 120 MB, mostly text and its
/// search index, both took about half a second (`the_check_at_open_on_a_large_library`);
/// a library of ordinary size, a few megabytes, is checked in milliseconds.
fn check_database(path: &Path, backups: Option<&Path>) -> Result<()> {
    if !path.exists() {
        return Ok(());
    }
    let problem = match quick_check(path) {
        Ok(None) => return Ok(()),
        Ok(Some(problem)) => problem,
        Err(err) => match StorageError::from(err) {
            // A file that is not a database at all, or whose first pages are unreadable.
            err @ StorageError::Sqlite(_)
                if matches!(err.open_failure(), OpenFailure::Damaged { .. }) =>
            {
                err.to_string()
            }
            // Anything else (a read-only connection refused): the read-write connection
            // that follows meets the same problem, and reports it as it is.
            err => {
                crate::diagnostic!(
                    "WARN",
                    "cannot run the quick check of the library: {}",
                    err.code()
                );
                return Ok(());
            }
        },
    };
    crate::diagnostic!("WARN", "the library's database failed its quick check");
    let library_backups = backups.and_then(|root| {
        portable::read_library_id(path).map(|id| backup::library_backups_dir(root, id))
    });
    let newest_backup = match library_backups.as_deref().map(backup::list_backups) {
        Some(Ok(list)) => list.into_iter().next().map(|backup| backup.path),
        Some(Err(err)) => {
            crate::diagnostic!("WARN", "cannot list the backups: {}", err.code());
            None
        }
        None => None,
    };
    Err(StorageError::Damaged {
        problem,
        newest_backup,
    })
}

/// The first problem `PRAGMA quick_check` finds in the database at `path`, or `None`.
fn quick_check(path: &Path) -> rusqlite::Result<Option<String>> {
    let conn = Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    // Its indexes sort names with Trama's collation: the check needs it to read them.
    register_functions(&conn)?;
    let first: String = conn.query_row("PRAGMA quick_check(1)", [], |row| row.get(0))?;
    Ok((first != "ok").then_some(first))
}

impl Library {
    /// The library folder.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Folder for the audio of one meeting, relative to the library root.
    pub fn meeting_audio_dir(meeting_id: Id) -> PathBuf {
        Path::new(AUDIO_DIR).join(meeting_id.to_string())
    }

    /// Schema version of the open database.
    pub fn schema_version(&self) -> Result<u32> {
        migrations::schema_version(&self.conn)
    }

    /// A library setting, if set.
    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT value FROM setting WHERE key = ?1", [key], |row| {
                row.get(0)
            })
            .optional()?)
    }

    /// Sets a library setting. Never use it for secrets: they belong in the Keychain.
    pub fn set_setting(&mut self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO setting (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// The language new meetings are recorded in, and their summaries written in (BCP 47,
    /// setting [`MEETING_LANGUAGE_SETTING`]); [`DEFAULT_MEETING_LANGUAGE`] until the user
    /// chooses one, or when the stored value is not a language tag. The one getter:
    /// [`Library::library_settings`] reads it here too.
    pub fn meeting_language(&self) -> Result<String> {
        Ok(self
            .setting(MEETING_LANGUAGE_SETTING)?
            .map(|tag| tag.trim().to_owned())
            .filter(|tag| is_language_tag(tag))
            .unwrap_or_else(|| DEFAULT_MEETING_LANGUAGE.to_owned()))
    }

    /// The current time, from the library's clock.
    pub fn now(&self) -> Timestamp {
        self.clock.now()
    }

    /// Runs `work` as one transaction: what it writes is kept when it returns `Ok`, and
    /// undone when it returns `Err` or panics (the panic then goes on). The library's own
    /// transactions are savepoints, and so is a call of this method inside another one:
    /// they nest, so nothing is committed before the outermost call returns `Ok`, and a
    /// nested call that fails undoes only its own writes.
    ///
    /// Don't call a model inside it: the library stays locked while `work` runs.
    pub fn transaction<T, E>(
        &mut self,
        work: impl FnOnce(&mut Self) -> std::result::Result<T, E>,
    ) -> std::result::Result<T, E>
    where
        E: From<StorageError>,
    {
        let outermost = self.conn.is_autocommit();
        let knowledge_snapshot = self
            .knowledge_tracking
            .as_ref()
            .map(knowledge_events::KnowledgeTracking::snapshot);
        self.conn
            .execute_batch(&format!("SAVEPOINT {TRANSACTION_SAVEPOINT}"))
            .map_err(StorageError::from)?;
        let outcome = catch_unwind(AssertUnwindSafe(|| work(self)));
        let closed = match &outcome {
            Ok(Ok(_)) => {
                let released = self
                    .conn
                    .execute_batch(&format!("RELEASE {TRANSACTION_SAVEPOINT}"));
                if released.is_err() {
                    self.roll_back_transaction(knowledge_snapshot);
                }
                released.map_err(StorageError::from)
            }
            _ => {
                self.roll_back_transaction(knowledge_snapshot);
                Ok(())
            }
        };
        // The outermost call never leaves a transaction open, whatever failed: every
        // later write would land in it, the library's own included (they are savepoints
        // and only release), and be lost when the app quits. Undo it all instead.
        let left_open = outermost && !self.conn.is_autocommit();
        if left_open {
            let roll_back = || {
                if let Err(err) = self.conn.execute_batch("ROLLBACK") {
                    crate::diagnostic!(
                        "WARN",
                        "cannot roll back a transaction left open: {}",
                        StorageError::from(err).code()
                    );
                }
            };
            match &self.knowledge_tracking {
                Some(tracking) => tracking.rollback(knowledge_snapshot.unwrap_or(0), roll_back),
                None => roll_back(),
            }
        }
        debug_assert!(!outermost || self.conn.is_autocommit());
        match outcome {
            Err(panic) => resume_unwind(panic),
            Ok(Err(err)) => Err(err),
            Ok(Ok(value)) => {
                closed?;
                if left_open {
                    return Err(StorageError::Invalid(
                        "a transaction was left open and has been undone",
                    )
                    .into());
                }
                Ok(value)
            }
        }
    }

    /// Undoes the innermost [`Library::transaction`] and closes it.
    fn roll_back_transaction(&self, knowledge_snapshot: Option<u16>) {
        let rollback = || {
            self.conn.execute_batch(&format!(
                "ROLLBACK TO {TRANSACTION_SAVEPOINT}; RELEASE {TRANSACTION_SAVEPOINT}"
            ))
        };
        let rolled_back = if let (Some(tracking), Some(snapshot)) =
            (&self.knowledge_tracking, knowledge_snapshot)
        {
            let mut result = Ok(());
            tracking.rollback(snapshot, || result = rollback());
            result
        } else {
            rollback()
        };
        if let Err(err) = rolled_back {
            // SQLite undoes the whole transaction on its own after some errors (a full
            // disk, an I/O error), and then the savepoint is gone: nothing is left to undo.
            crate::diagnostic!(
                "WARN",
                "cannot roll back a transaction: {}",
                StorageError::from(err).code()
            );
        }
    }
}

/// Name of the savepoint of [`Library::transaction`]. Nested calls reuse it: SQLite rolls
/// back to, and releases, the innermost savepoint of that name.
const TRANSACTION_SAVEPOINT: &str = "library_transaction";

/// Makes known to `conn`, a connection that reads the library, what its schema needs
/// beyond SQLite: the order of names its indexes sort by ([`names`]) and the tables of
/// vectors ([`sqlite_vec`]). Every connection that opens the library's file, or a copy of
/// it, goes through here.
fn register_functions(conn: &Connection) -> rusqlite::Result<()> {
    names::register(conn)?;
    sqlite_vec::register(conn)
}

/// Reads a UUID stored as text.
fn parse_id(text: &str) -> Result<Id> {
    Id::parse_str(text).map_err(|_| StorageError::Corrupt(format!("invalid id {text:?}")))
}

/// Reads a text column as a UUID inside a row mapper.
fn id_column(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<Id> {
    let text: String = row.get(index)?;
    Id::parse_str(&text).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(index, rusqlite::types::Type::Text, err.into())
    })
}

/// Reads a text column that may be NULL as a UUID inside a row mapper.
fn opt_id_column(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<Option<Id>> {
    let text: Option<String> = row.get(index)?;
    text.map(|text| {
        Id::parse_str(&text).map_err(|err| {
            rusqlite::Error::FromSqlConversionFailure(
                index,
                rusqlite::types::Type::Text,
                err.into(),
            )
        })
    })
    .transpose()
}

/// Reads a text column as one of the stored enums inside a row mapper.
fn enum_column<T>(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<T>
where
    T: std::str::FromStr<Err = StorageError>,
{
    let text: String = row.get(index)?;
    text.parse().map_err(|err: StorageError| {
        rusqlite::Error::FromSqlConversionFailure(index, rusqlite::types::Type::Text, err.into())
    })
}

/// A new identifier.
pub(crate) fn new_id() -> Id {
    Id::now_v7()
}

/// Ids as a JSON list, for `IN (SELECT value FROM json_each(?n))`: one statement reads
/// many records (#230).
pub(super) fn id_list<'a>(ids: impl IntoIterator<Item = &'a Id>) -> String {
    let mut out = String::from("[");
    for (i, id) in ids.into_iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push('"');
        out.push_str(&id.to_string());
        out.push('"');
    }
    out.push(']');
    out
}

#[cfg(test)]
impl Library {
    /// Runs raw SQL, to break the library on purpose: a test of what a read does when
    /// the storage fails.
    pub(crate) fn execute_for_test(&self, sql: &str) {
        self.conn.execute_batch(sql).expect("the SQL runs");
    }

    /// Runs `read` and counts the statements it ran: a read model runs the same number
    /// whatever the size of the library (#230).
    pub(crate) fn count_statements<T>(&mut self, read: impl FnOnce(&Self) -> T) -> (T, usize) {
        use rusqlite::trace::{TraceEvent, TraceEventCodes};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let count = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&count);
        self.conn
            .trace_v2(
                TraceEventCodes::SQLITE_TRACE_PROFILE,
                Some(move |event: TraceEvent<'_>| {
                    // The statements full-text search runs on its own tables, one per
                    // row it ranks, are SQLite's, not the library's: they are left out.
                    if let TraceEvent::Profile(stmt, _) = &event
                        && !stmt.sql().contains("'main'.'")
                    {
                        if std::env::var_os("TRAMA_TRACE_SQL").is_some() {
                            eprintln!("SQL: {}", stmt.sql());
                        }
                        seen.fetch_add(1, Ordering::SeqCst);
                    }
                }),
            )
            .expect("tracing starts");
        let out = read(self);
        self.conn
            .trace_v2(TraceEventCodes::empty(), None::<fn(TraceEvent<'_>)>)
            .expect("tracing stops");
        (out, count.load(Ordering::SeqCst))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_are_kept_on_one_short_line() {
        assert_eq!(title_line("  Weekly\n sync\t "), "Weekly sync");
        assert_eq!(title_line("   "), "");
        assert_eq!(
            title_line(&"è".repeat(300)).chars().count(),
            MAX_TITLE_CHARS
        );
        // A cut that falls on a space leaves none at the end.
        let words = format!("{} next", "è".repeat(MAX_TITLE_CHARS - 1));
        assert_eq!(title_line(&words), "è".repeat(MAX_TITLE_CHARS - 1));
    }

    /// A setting of the library's connection, as a number.
    fn pragma(library: &Library, name: &str) -> i64 {
        library
            .conn
            .pragma_query_value(None, name, |row| row.get(0))
            .unwrap()
    }

    #[test]
    fn a_library_is_opened_to_keep_what_it_commits_and_to_erase_what_it_deletes() {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(dir.path()).unwrap();
        let mode: String = library
            .conn
            .pragma_query_value(None, "journal_mode", |row| row.get(0))
            .unwrap();
        assert_eq!(mode, "wal");
        // 2 is FULL: a commit waits for the disk.
        assert_eq!(pragma(&library, "synchronous"), 2);
        assert_eq!(pragma(&library, "checkpoint_fullfsync"), 1);
        assert_eq!(pragma(&library, "secure_delete"), 1);
        assert_eq!(pragma(&library, "journal_size_limit"), JOURNAL_SIZE_LIMIT);
    }

    #[test]
    fn the_file_says_it_is_a_library_also_when_it_was_made_before_it_did() {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(dir.path()).unwrap();
        assert_eq!(
            pragma(&library, "application_id"),
            i64::from(APPLICATION_ID)
        );
        // As an older Trama left it.
        library
            .conn
            .pragma_update(None, "application_id", 0)
            .unwrap();
        drop(library);

        let library = Library::open(dir.path()).unwrap();
        assert_eq!(
            pragma(&library, "application_id"),
            i64::from(APPLICATION_ID)
        );
    }

    #[test]
    fn what_is_deleted_is_no_longer_in_the_file() {
        const SECRET: &str = "a-sentence-nobody-should-find-again-7f3a";
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(dir.path()).unwrap();
        library.set_setting("test.secret", SECRET).unwrap();
        drop(library);
        let database = dir.path().join(DATABASE_FILE);
        let holds = |bytes: &[u8]| bytes.windows(SECRET.len()).any(|w| w == SECRET.as_bytes());
        assert!(holds(&std::fs::read(&database).unwrap()));

        let library = Library::open(dir.path()).unwrap();
        library
            .conn
            .execute("DELETE FROM setting WHERE key = 'test.secret'", [])
            .unwrap();
        // Closing the last connection folds the log into the database and removes it.
        drop(library);
        assert!(!holds(&std::fs::read(&database).unwrap()));
        assert!(!dir.path().join(format!("{DATABASE_FILE}-wal")).exists());
    }

    #[test]
    fn a_transaction_that_cannot_close_is_undone_not_left_open() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(dir.path()).unwrap();

        // The work closes the savepoint itself and opens a plain transaction in its place:
        // the RELEASE and the ROLLBACK TO that close the call both fail.
        let err = library
            .transaction(|library| {
                library.set_setting("test.lost", "yes")?;
                library.conn.execute_batch(&format!(
                    "RELEASE {TRANSACTION_SAVEPOINT}; BEGIN; \
                     INSERT INTO setting (key, value) VALUES ('test.open', 'yes')"
                ))?;
                Ok::<_, StorageError>(())
            })
            .unwrap_err();
        assert!(matches!(err, StorageError::Sqlite(_)), "{err:?}");
        assert!(library.conn.is_autocommit(), "a transaction was left open");
        assert_eq!(library.setting("test.open").unwrap(), None);

        // Later writes are kept, not lost in a transaction nobody commits.
        library.set_setting("test.after", "yes").unwrap();
        drop(library);
        let library = Library::open(dir.path()).unwrap();
        assert_eq!(
            library.setting("test.after").unwrap().as_deref(),
            Some("yes")
        );
    }

    /// What the check at open costs on a large library, against the full check: run with
    /// `cargo test -p trama-core --release --lib -- --ignored check_at_open --nocapture`.
    #[test]
    #[ignore = "a measure, not a check: writes a library of about 120 MB"]
    fn the_check_at_open_on_a_large_library() {
        use std::time::Instant;

        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(dir.path()).unwrap();
        // Notes of many different words, so the search index is as large as the text.
        let mut n = 0_u64;
        while std::fs::metadata(dir.path().join(DATABASE_FILE))
            .map(|m| m.len())
            .unwrap_or(0)
            + std::fs::metadata(dir.path().join(format!("{DATABASE_FILE}-wal")))
                .map(|m| m.len())
                .unwrap_or(0)
            < 130_000_000
        {
            library
                .transaction(|library| {
                    for _ in 0..500 {
                        n += 1;
                        let text: String = (0..400)
                            .map(|w| format!("parola{} ", (n * 7919 + w * 104_729) % 50_000))
                            .collect();
                        library.create_note(&format!("Nota {n}"), &text)?;
                    }
                    Ok::<_, StorageError>(())
                })
                .unwrap();
        }
        drop(library);
        let path = dir.path().join(DATABASE_FILE);
        let size = std::fs::metadata(&path).unwrap().len();

        // The first read pays for the disk; each check is timed after it, twice.
        let full_check = || {
            let conn =
                Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                    .unwrap();
            register_functions(&conn).unwrap();
            let started = Instant::now();
            let found: String = conn
                .query_row("PRAGMA integrity_check(1)", [], |row| row.get(0))
                .unwrap();
            assert_eq!(found, "ok");
            started.elapsed()
        };
        let quick = || {
            let started = Instant::now();
            assert_eq!(quick_check(&path).unwrap(), None);
            started.elapsed()
        };
        let first = quick();
        let (quick_1, full_1, quick_2, full_2) = (quick(), full_check(), quick(), full_check());
        println!(
            "{} MB, {n} notes: first read {first:?}; quick_check {quick_1:?} / {quick_2:?}, \
             integrity_check {full_1:?} / {full_2:?}",
            size / 1_000_000
        );
    }

    #[test]
    fn ids_round_trip() {
        let id = new_id();
        assert_eq!(parse_id(&id.to_string()).unwrap(), id);
        assert!(parse_id("nope").is_err());
    }
}
