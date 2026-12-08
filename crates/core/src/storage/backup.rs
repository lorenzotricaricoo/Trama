//! Backups of the library (#345): verified copies of the database in a folder of their
//! own, outside the library, since by default the audio is deleted once it is transcribed
//! and the database then holds the only copy of a meeting.
//!
//! **How a copy is written** ([`write_verified`]): `VACUUM INTO` a temporary name in the
//! backups folder, which reads one consistent snapshot of the database, the pages still
//! in the write-ahead log included, and writes a single file that needs no `-wal` to be
//! read. The copy is then opened again, read-only, and checked: `integrity_check`, the
//! foreign keys and the schema version. Only a copy that passes is synced to disk and
//! renamed to its final name; one that fails is deleted and the error returned. A crash
//! at any point leaves the earlier backups as they were, and at most a temporary file
//! that the next backup removes: a file with a final name is always a good backup.
//!
//! **The name** ([`backup_file_name`]) carries the time it was taken (UTC, to the
//! millisecond), the schema version and why it was taken, so the files sort by time and
//! a listing needs nothing but the names:
//! `trama-backup-20261207T153012.345Z-schema13-daily.db`.
//!
//! **When**: before a migration changes the schema ([`OpenOptions::backups`]); at most
//! once a day while the app runs ([`back_up_daily`]); when the user asks ([`back_up`]);
//! and before a backup is restored over the library ([`super::restore`]). Never while a
//! meeting records: [`Library::prepare_backup`] refuses then.
//!
//! **Where the copy is read from**: the daily and the asked-for backups read through a
//! connection of their own, opened read-only on the library's database
//! ([`BackupSource::write`]). The library is locked only to prepare it, a few
//! milliseconds; the copy itself runs while the app goes on reading and writing. In WAL
//! mode a reader sees the database as it was when its read transaction began, and writers
//! do not wait for it: `VACUUM INTO` runs in one read transaction, so the copy is that
//! snapshot, every transaction committed before it and none after. The backup before a
//! migration uses the connection being opened, before any migration runs.
//!
//! **Retention** ([`backups_to_remove`]): the newest [`KEEP_DAILY`] daily or asked-for
//! copies, the newest [`KEEP_BEFORE_MIGRATION`] copies taken before a migration and the
//! newest [`KEEP_BEFORE_RESTORE`] copies taken before a restore (#404), each group counted
//! on its own; the copy just written is never removed, nor any file that is not a Trama
//! backup.
//!
//! **What a backup holds**: the database only. Not the audio, the copies of documents'
//! files (`documents/`), the provider keys (in the Keychain), nor the app's configuration
//! (`settings.json`).
//!
//! **A folder for each library** (#379): the backups folder the app passes in
//! ([`OpenOptions::backups`], [`back_up`], [`back_up_daily`]) holds one folder per
//! library, named after its identifier ([`Library::library_id`],
//! [`library_backups_dir`]): `Backups/<library id>/trama-backup-….db`. Listing, the daily
//! decision and retention each look at one library's folder, so the copies of two
//! libraries never count against each other. The copies written before #379, flat in the
//! backups folder, are moved into their library's folder by [`adopt_flat_backups`], or
//! into [`LEGACY_DIR`], which retention never touches, when their library can't be known.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, PoisonError};

use rusqlite::{Connection, OpenFlags};

use super::usage::{civil_from_days, days_from_civil};
use super::{
    BUSY_TIMEOUT, DATABASE_FILE, Id, Library, Result, SourceBusy, StorageError, Timestamp,
    migrations, portable, register_functions,
};
use crate::jobs::{SharedLibrary, lock};
use crate::storage::DAY_MS;

text_enum! {
    /// Why a backup was taken.
    BackupReason {
        /// The copy taken at most once a day while the app runs.
        Daily = "daily",
        /// The copy taken when a library is opened, before a migration changes its schema.
        BeforeMigration = "before_migration",
        /// The copy the user asked for.
        Manual = "manual",
        /// The library as it was just before the user restored a backup over it
        /// ([`super::restore`]), so the restore can be undone.
        BeforeRestore = "before_restore",
    }
}

/// A backup in the backups folder, as its name and the file system describe it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Backup {
    pub path: PathBuf,
    /// When it was taken (UTC milliseconds), to the millisecond of its name.
    pub taken_at: Timestamp,
    /// The schema version of the database it holds.
    pub schema_version: u32,
    pub reason: BackupReason,
    /// Size of the file, in bytes.
    pub size: u64,
}

/// Folder in the backups folder for the copies written before #379 whose library can't
/// be known ([`adopt_flat_backups`]): nothing lists, counts or removes them there.
pub const LEGACY_DIR: &str = "legacy";

/// The folder of the backups of the library `library_id` in the backups folder `root`.
pub fn library_backups_dir(root: &Path, library_id: Id) -> PathBuf {
    root.join(library_id.to_string())
}

/// Daily and asked-for copies kept by [`backups_to_remove`].
pub const KEEP_DAILY: usize = 7;
/// Copies taken before a migration kept by [`backups_to_remove`].
pub const KEEP_BEFORE_MIGRATION: usize = 3;
/// Copies taken before a restore kept by [`backups_to_remove`]: a group of their own, so
/// restoring never pushes a daily copy out.
pub const KEEP_BEFORE_RESTORE: usize = 3;

/// Start of every backup's name.
const PREFIX: &str = "trama-backup-";
/// End of every backup's name.
const EXTENSION: &str = ".db";
/// Added to a backup's name while it is written and checked.
const PARTIAL: &str = ".partial";
/// Length of the time in a name: `20261207T153012.345Z`.
const TIME_LEN: usize = 20;

/// The name of a backup taken at `taken_at` of a database at `schema_version`:
/// `trama-backup-20261207T153012.345Z-schema13-daily.db`. Fixed-width digits, so names
/// sort as their times do; no `:` nor any other character Windows or macOS refuse.
pub fn backup_file_name(taken_at: Timestamp, schema_version: u32, reason: BackupReason) -> String {
    format!(
        "{PREFIX}{}-schema{schema_version}-{}{EXTENSION}",
        time_text(taken_at),
        reason.as_str()
    )
}

/// A time as the names of the backups write it: `20261207T153012.345Z` (UTC).
pub(super) fn time_text(at: Timestamp) -> String {
    let (year, month, day) = civil_from_days(at.div_euclid(DAY_MS));
    let in_day = at.rem_euclid(DAY_MS);
    let (hour, minute) = (in_day / 3_600_000, in_day / 60_000 % 60);
    let (second, milli) = (in_day / 1000 % 60, in_day % 1000);
    format!("{year:04}{month:02}{day:02}T{hour:02}{minute:02}{second:02}.{milli:03}Z")
}

/// The time, schema version and reason of a backup's name; `None` for any other name,
/// a temporary one included. Only a name [`backup_file_name`] writes, exactly, is one.
pub fn parse_backup_file_name(name: &str) -> Option<(Timestamp, u32, BackupReason)> {
    let rest = name.strip_prefix(PREFIX)?.strip_suffix(EXTENSION)?;
    let time = rest.get(..TIME_LEN)?;
    let (schema, reason) = rest
        .get(TIME_LEN..)?
        .strip_prefix("-schema")?
        .split_once('-')?;
    let number = |range: std::ops::Range<usize>| -> Option<i64> {
        let digits = time.get(range)?;
        digits
            .bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| digits.parse().ok())?
    };
    let (year, month, day) = (number(0..4)?, number(4..6)?, number(6..8)?);
    let (hour, minute, second, milli) = (
        number(9..11)?,
        number(11..13)?,
        number(13..15)?,
        number(16..19)?,
    );
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let days = days_from_civil(year, month as u32, day as u32);
    let taken_at = days * DAY_MS + ((hour * 60 + minute) * 60 + second) * 1000 + milli;
    let schema_version: u32 = schema
        .bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| schema.parse().ok())??;
    let reason: BackupReason = reason.parse().ok()?;
    // A day 31 in a short month, an hour 25, a leading zero in the version: not a name
    // this module wrote, so not one of its backups.
    (backup_file_name(taken_at, schema_version, reason) == name).then_some((
        taken_at,
        schema_version,
        reason,
    ))
}

/// The backups in `dir`, newest first; none when the folder does not exist yet. Files
/// whose names are not those of a backup are left out.
pub fn list_backups(dir: &Path) -> Result<Vec<Backup>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err.into()),
    };
    let mut backups = Vec::new();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let Some((taken_at, schema_version, reason)) =
            name.to_str().and_then(parse_backup_file_name)
        else {
            continue;
        };
        let metadata = entry.metadata()?;
        if !metadata.is_file() {
            continue;
        }
        backups.push(Backup {
            path: entry.path(),
            taken_at,
            schema_version,
            reason,
            size: metadata.len(),
        });
    }
    backups.sort_by(newest_first);
    Ok(backups)
}

/// Newest first; two taken in the same millisecond by their names.
fn newest_first(a: &Backup, b: &Backup) -> std::cmp::Ordering {
    b.taken_at
        .cmp(&a.taken_at)
        .then_with(|| b.path.cmp(&a.path))
}

/// The backups the retention rule removes: all but the newest [`KEEP_DAILY`] daily or
/// asked-for copies, the newest [`KEEP_BEFORE_MIGRATION`] copies taken before a
/// migration and the newest [`KEEP_BEFORE_RESTORE`] taken before a restore. `just_written` is never among them, even when the clock was set back and
/// it is not the newest. Only `backups` are looked at, so only Trama's backups can go.
pub fn backups_to_remove<'a>(backups: &'a [Backup], just_written: &Path) -> Vec<&'a Backup> {
    let mut sorted: Vec<&Backup> = backups.iter().collect();
    sorted.sort_by(|a, b| newest_first(a, b));
    let (mut daily, mut before_migration, mut before_restore) = (0, 0, 0);
    sorted
        .into_iter()
        .filter(|backup| {
            let (seen, keep) = match backup.reason {
                BackupReason::Daily | BackupReason::Manual => (&mut daily, KEEP_DAILY),
                BackupReason::BeforeMigration => (&mut before_migration, KEEP_BEFORE_MIGRATION),
                BackupReason::BeforeRestore => (&mut before_restore, KEEP_BEFORE_RESTORE),
            };
            *seen += 1;
            *seen > keep && backup.path != just_written
        })
        .collect()
}

/// Removes the backups in `dir` that the retention rule ([`backups_to_remove`]) no longer
/// keeps, and returns them. One that can't be removed is logged and left for the next
/// time.
pub fn prune_backups(dir: &Path, just_written: &Path) -> Result<Vec<Backup>> {
    let backups = list_backups(dir)?;
    let mut removed = Vec::new();
    for backup in backups_to_remove(&backups, just_written) {
        match std::fs::remove_file(&backup.path) {
            Ok(()) => removed.push(backup.clone()),
            Err(err) => {
                crate::diagnostic!("WARN", "cannot remove an old backup: io:{:?}", err.kind())
            }
        }
    }
    Ok(removed)
}

/// Whether the daily backup is due at `now`: unless a daily copy in `backups` was taken
/// less than a day before or after it. Decided from the files, so it holds across a
/// restart; a copy dated after `now` (the clock was set back) counts only within a day,
/// so a clock set far back does not stop the daily copies until it catches up.
pub fn daily_backup_due(backups: &[Backup], now: Timestamp) -> bool {
    !backups.iter().any(|backup| {
        backup.reason == BackupReason::Daily && backup.taken_at.abs_diff(now) < DAY_MS as u64
    })
}

/// Whether a backup is being written, so the library's database is not closed under it.
#[derive(Debug, Default)]
pub(super) struct BackupGate {
    running: Mutex<bool>,
    done: Condvar,
}

impl BackupGate {
    /// Marks a backup as running, or [`StorageError::BackupRunning`] if one already is.
    pub(super) fn enter(self: &Arc<Self>) -> Result<RunningBackup> {
        let mut running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        if *running {
            return Err(StorageError::BackupRunning);
        }
        *running = true;
        Ok(RunningBackup(Arc::clone(self)))
    }

    /// Waits until no backup is being written. The caller holds the library, so none can
    /// start meanwhile ([`Library::prepare_backup`] needs it).
    pub(super) fn wait_idle(&self) {
        let mut running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        while *running {
            running = self
                .done
                .wait(running)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// A backup being written; the gate opens again when it is dropped.
#[derive(Debug)]
pub(super) struct RunningBackup(Arc<BackupGate>);

impl Drop for RunningBackup {
    fn drop(&mut self) {
        *self
            .0
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = false;
        self.0.done.notify_all();
    }
}

/// What [`Library::prepare_backup`] read under the library lock to write a backup
/// without it ([`BackupSource::write`]).
#[derive(Debug)]
pub struct BackupSource {
    database: PathBuf,
    library_id: Id,
    schema_version: u32,
    taken_at: Timestamp,
    reason: BackupReason,
    // Held until the copy is written: starting over waits for it before it closes the
    // database (`Library::close_database`).
    _running: RunningBackup,
}

impl Library {
    /// Prepares a backup of the library, to write with [`BackupSource::write`] once the
    /// library is unlocked. Refused while a meeting records
    /// ([`StorageError::LibraryBusy`]), and while another backup is being written
    /// ([`StorageError::BackupRunning`]).
    pub fn prepare_backup(&self, reason: BackupReason) -> Result<BackupSource> {
        let recording: bool = self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM meeting WHERE status = 'recording')",
            [],
            |row| row.get(0),
        )?;
        if recording {
            return Err(StorageError::LibraryBusy(SourceBusy::Recording));
        }
        let running = self.backup_gate.enter()?;
        Ok(BackupSource {
            database: self.root.join(DATABASE_FILE),
            library_id: self.library_id()?,
            schema_version: self.schema_version()?,
            taken_at: self.now(),
            reason,
            _running: running,
        })
    }
}

impl BackupSource {
    /// Writes the backup into the library's folder in the backups folder `root`
    /// ([`library_backups_dir`]), creating it if needed, through a read-only connection of
    /// its own (see the module documentation), and returns it. The old backups are not
    /// pruned here ([`prune_backups`]).
    pub fn write(self, root: &Path) -> Result<Backup> {
        self.write_checked(root, None)
    }

    /// The folder of the library's backups in the backups folder `root`.
    pub fn dir(&self, root: &Path) -> PathBuf {
        library_backups_dir(root, self.library_id)
    }

    /// Test support, not used by the app: as [`BackupSource::write`], with `damage`
    /// called on the copy before it is checked, to see a copy that fails the check.
    #[doc(hidden)]
    pub fn write_damaged(self, root: &Path, damage: &dyn Fn(&Path)) -> Result<Backup> {
        self.write_checked(root, Some(damage))
    }

    fn write_checked(self, root: &Path, damage: Option<&dyn Fn(&Path)>) -> Result<Backup> {
        let dir = self.dir(root);
        let conn = Connection::open_with_flags(
            &self.database,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(BUSY_TIMEOUT)?;
        register_functions(&conn)?;
        let backup = write_verified(
            &conn,
            &dir,
            self.reason,
            self.taken_at,
            self.schema_version,
            damage,
        );
        drop(conn);
        backup
    }
}

/// Takes a backup of `library` into its folder in the backups folder `root` and prunes
/// its old ones: the library is locked only to prepare it ([`Library::prepare_backup`],
/// whose refusals it returns).
pub fn back_up(library: &SharedLibrary, root: &Path, reason: BackupReason) -> Result<Backup> {
    let source = lock(library).prepare_backup(reason)?;
    let dir = source.dir(root);
    let backup = source.write(root)?;
    prune_after(&dir, &backup);
    Ok(backup)
}

/// The daily backup: taken into the library's folder in the backups folder `root` when
/// [`daily_backup_due`] by that library's copies, and not while a meeting records.
/// Returns the backup taken, `None` when none was due or a meeting records.
pub fn back_up_daily(library: &SharedLibrary, root: &Path) -> Result<Option<Backup>> {
    let (now, id) = {
        let library = lock(library);
        (library.now(), library.library_id()?)
    };
    if !daily_backup_due(&list_backups(&library_backups_dir(root, id))?, now) {
        return Ok(None);
    }
    match back_up(library, root, BackupReason::Daily) {
        Ok(backup) => Ok(Some(backup)),
        Err(StorageError::LibraryBusy(SourceBusy::Recording)) => Ok(None),
        Err(err) => Err(err),
    }
}

/// When a library at an older schema is opened, a backup before the first migration runs,
/// into the library's folder in the backups folder `root`: none for a new library
/// (version 0) nor for one already up to date, or newer (which the migrations refuse).
/// When it fails, [`StorageError::MigrationBackupFailed`], and the caller does not
/// migrate.
///
/// A library from before #379 has no identifier yet: it is given one here, before the
/// copy is taken (one row in the `setting` table, which every schema has and older builds
/// ignore), so the copy lands in the folder of its own library and carries the
/// identifier itself. The migrations that follow keep it.
pub(super) fn back_up_before_migration(
    conn: &Connection,
    root: &Path,
    now: Timestamp,
) -> Result<()> {
    let found = migrations::schema_version(conn)?;
    if found == 0 || found >= migrations::SCHEMA_VERSION {
        return Ok(());
    }
    let dir = portable::ensure_library_id(conn)
        .map(|id| library_backups_dir(root, id))
        .map_err(|err| StorageError::MigrationBackupFailed(Box::new(err)))?;
    let backup = write_verified(conn, &dir, BackupReason::BeforeMigration, now, found, None)
        .map_err(|err| StorageError::MigrationBackupFailed(Box::new(err)))?;
    crate::diagnostic!(
        "INFO",
        "backed up the library before upgrading it from schema {found} to {}",
        migrations::SCHEMA_VERSION
    );
    prune_after(&dir, &backup);
    Ok(())
}

/// Where [`adopt_flat_backups`] moves a flat copy whose library can't be known (a copy of
/// a schema before #379, which holds no identifier).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnknownCopies {
    /// Into the folder of the library being opened: the app has only ever had this one
    /// (the default library, no other location chosen nor forced).
    ThisLibrary,
    /// Into [`LEGACY_DIR`]: they may be another library's.
    Legacy,
}

/// What [`adopt_flat_backups`] moved, counted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Adopted {
    /// Into the folder of the library being opened.
    pub this_library: usize,
    /// Into the folder of another library, named by the copy itself.
    pub other_libraries: usize,
    /// Into [`LEGACY_DIR`].
    pub legacy: usize,
    /// Left where they were: a copy of the same name is already in the folder they would
    /// go to, or the move failed (logged). Tried again at the next start.
    pub left: usize,
}

/// Moves the backups written flat in the backups folder `root` before #379 into the
/// folder of the library each belongs to: the identifier the copy holds, when it holds
/// one; otherwise `unknown` decides, for the library `library_id` being opened. Only
/// files whose names are those of a backup move; nothing else in `root` is touched (a
/// copy cut short, `.partial`, stays where it is), and nothing is ever deleted. A move is
/// a rename inside `root`: safe to repeat, and a copy whose name is already taken where
/// it would go stays where it is. Each copy is opened read-only to read its identifier.
pub fn adopt_flat_backups(root: &Path, library_id: Id, unknown: UnknownCopies) -> Result<Adopted> {
    let entries = match std::fs::read_dir(root) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Adopted::default()),
        Err(err) => return Err(err.into()),
    };
    let mut adopted = Adopted::default();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let is_backup = name.to_str().and_then(parse_backup_file_name).is_some();
        if !is_backup || !entry.file_type()?.is_file() {
            continue;
        }
        let path = entry.path();
        let (dir, count) = match portable::read_library_id(&path) {
            Some(id) if id == library_id => {
                (library_backups_dir(root, id), &mut adopted.this_library)
            }
            Some(id) => (library_backups_dir(root, id), &mut adopted.other_libraries),
            None => match unknown {
                UnknownCopies::ThisLibrary => (
                    library_backups_dir(root, library_id),
                    &mut adopted.this_library,
                ),
                UnknownCopies::Legacy => (root.join(LEGACY_DIR), &mut adopted.legacy),
            },
        };
        let target = dir.join(&name);
        if target.exists() {
            adopted.left += 1;
            continue;
        }
        match std::fs::create_dir_all(&dir).and_then(|()| std::fs::rename(&path, &target)) {
            Ok(()) => *count += 1,
            Err(err) => {
                crate::diagnostic!("WARN", "cannot move an old backup: io:{:?}", err.kind());
                adopted.left += 1;
            }
        }
    }
    if adopted != Adopted::default() {
        sync_dir(root);
        crate::diagnostic!(
            "INFO",
            "moved the backups of the shared folder: {} to this library's folder, {} to other \
             libraries' folders, {} to the legacy folder; {} left in place",
            adopted.this_library,
            adopted.other_libraries,
            adopted.legacy,
            adopted.left
        );
    }
    Ok(adopted)
}

/// Prunes after a backup; a failure is logged: the backup itself was written.
fn prune_after(dir: &Path, backup: &Backup) {
    if let Err(err) = prune_backups(dir, &backup.path) {
        crate::diagnostic!("WARN", "cannot prune the old backups: {}", err.code());
    }
}

/// Writes a checked copy of the database `conn` reads into `dir` (see the module
/// documentation). `damage`, in tests only, changes the copy before it is checked.
pub(super) fn write_verified(
    conn: &Connection,
    dir: &Path,
    reason: BackupReason,
    taken_at: Timestamp,
    schema_version: u32,
    damage: Option<&dyn Fn(&Path)>,
) -> Result<Backup> {
    std::fs::create_dir_all(dir)?;
    remove_partial_files(dir);

    // Two backups in the same millisecond (a clock that does not move) get the next one.
    let mut taken_at = taken_at;
    let name = loop {
        let name = backup_file_name(taken_at, schema_version, reason);
        if !dir.join(&name).exists() {
            break name;
        }
        taken_at += 1;
    };
    let path = dir.join(&name);
    let partial = dir.join(format!("{name}{PARTIAL}"));
    let partial_text = partial
        .to_str()
        .ok_or(StorageError::Invalid("backup path is not valid UTF-8"))?;

    let written = conn
        .execute("VACUUM INTO ?1", [partial_text])
        .map_err(StorageError::from)
        .and_then(|_| {
            if let Some(damage) = damage {
                damage(&partial);
            }
            check_copy(&partial, schema_version)
        })
        .and_then(|()| sync_file(&partial));
    if let Err(err) = written {
        if let Err(remove) = std::fs::remove_file(&partial)
            && remove.kind() != std::io::ErrorKind::NotFound
        {
            crate::diagnostic!(
                "WARN",
                "cannot remove a backup that failed: io:{:?}",
                remove.kind()
            );
        }
        return Err(err);
    }
    let size = std::fs::metadata(&partial)?.len();
    std::fs::rename(&partial, &path)?;
    sync_dir(dir);
    Ok(Backup {
        path,
        taken_at,
        schema_version,
        reason,
        size,
    })
}

/// Checks a copy before it counts as a backup: it opens read-only, `integrity_check`
/// says `ok`, no foreign key is broken, and its schema version is the one copied. Any
/// failure is [`StorageError::BackupDamaged`].
pub(super) fn check_copy(path: &Path, schema_version: u32) -> Result<()> {
    let damaged = |what: String| StorageError::BackupDamaged(what);
    let sqlite = |err: rusqlite::Error| damaged(format!("cannot read the copy: {err}"));
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(sqlite)?;
    // Its indexes sort names with Trama's collation, and its vectors are sqlite-vec's:
    // the check needs both to read them.
    register_functions(&conn).map_err(sqlite)?;
    let problems: Vec<String> = conn
        .prepare("PRAGMA integrity_check")
        .and_then(|mut stmt| {
            stmt.query_map([], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()
        })
        .map_err(sqlite)?;
    if problems != ["ok"] {
        return Err(damaged(format!(
            "integrity check: {}",
            problems.first().map_or("no answer", String::as_str)
        )));
    }
    let broken: Option<String> = conn
        .prepare("SELECT \"table\" FROM pragma_foreign_key_check LIMIT 1")
        .and_then(|mut stmt| stmt.query_map([], |row| row.get(0))?.next().transpose())
        .map_err(sqlite)?;
    if let Some(table) = broken {
        return Err(damaged(format!("broken foreign keys in {table}")));
    }
    let found = migrations::schema_version(&conn).map_err(|err| damaged(err.to_string()))?;
    if found != schema_version {
        return Err(damaged(format!(
            "schema version {found} instead of {schema_version}"
        )));
    }
    Ok(())
}

/// Flushes a written copy to the disk before it is renamed, so a crash just after the
/// rename can't leave a backup whose pages never reached it.
pub(super) fn sync_file(path: &Path) -> Result<()> {
    // Opened for writing: Windows flushes a file only through a handle that may write.
    std::fs::OpenOptions::new()
        .write(true)
        .open(path)?
        .sync_all()?;
    Ok(())
}

/// Flushes the rename itself, where the file system allows a folder to be opened.
pub(super) fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    if let Err(err) = std::fs::File::open(dir).and_then(|dir| dir.sync_all()) {
        crate::diagnostic!(
            "WARN",
            "cannot flush the backups folder: io:{:?}",
            err.kind()
        );
    }
    #[cfg(not(unix))]
    let _ = dir;
}

/// Removes the temporary files a backup cut short left (a crash, the app quit): only one
/// backup is written at a time, so none of them is being written now.
fn remove_partial_files(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let leftover = name.to_str().is_some_and(|name| {
            name.strip_suffix(PARTIAL)
                .and_then(parse_backup_file_name)
                .is_some()
        });
        if leftover && let Err(err) = std::fs::remove_file(entry.path()) {
            crate::diagnostic!(
                "WARN",
                "cannot remove an unfinished backup: io:{:?}",
                err.kind()
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: Timestamp = 1_796_657_412_345; // 2026-12-07T15:30:12.345Z

    fn backup(taken_at: Timestamp, reason: BackupReason) -> Backup {
        Backup {
            path: PathBuf::from(backup_file_name(taken_at, 13, reason)),
            taken_at,
            schema_version: 13,
            reason,
            size: 1,
        }
    }

    #[test]
    fn a_name_carries_the_time_the_schema_and_the_reason() {
        let name = backup_file_name(T, 13, BackupReason::Daily);
        assert_eq!(name, "trama-backup-20261207T153012.345Z-schema13-daily.db");
        assert_eq!(
            parse_backup_file_name(&name),
            Some((T, 13, BackupReason::Daily))
        );
        let name = backup_file_name(0, 2, BackupReason::BeforeMigration);
        assert_eq!(
            name,
            "trama-backup-19700101T000000.000Z-schema2-before_migration.db"
        );
        assert_eq!(
            parse_backup_file_name(&name),
            Some((0, 2, BackupReason::BeforeMigration))
        );
        // Nothing Windows or macOS refuse in a file name.
        assert!(!name.contains([':', '/', '\\', '<', '>', '"', '|', '?', '*', ' ']));
    }

    #[test]
    fn names_sort_as_their_times() {
        let times = [0, 999, 1000, DAY_MS - 1, T, T + 1, T + DAY_MS * 400];
        let names: Vec<String> = times
            .iter()
            .map(|&at| backup_file_name(at, 13, BackupReason::Manual))
            .collect();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted);
    }

    #[test]
    fn only_a_backup_name_is_one() {
        for name in [
            "trama.db",
            "notes.txt",
            "trama-backup-20261207T153012.345Z-schema13-daily.db.partial",
            "trama-backup-20261207T153012.345Z-schema13-weekly.db",
            "trama-backup-20261307T153012.345Z-schema13-daily.db",
            "trama-backup-20261131T153012.345Z-schema13-daily.db",
            "trama-backup-20261207T253012.345Z-schema13-daily.db",
            "trama-backup-20261207T153012.345Z-schema013-daily.db",
            "trama-backup-20261207T153012.345Z-schema-daily.db",
            "trama-backup-2026120XT153012.345Z-schema13-daily.db",
            "trama-backup-+0261207T153012.345Z-schema13-daily.db",
            "trama-backup-20261207T153012.345Z-schema13-daily.sqlite",
        ] {
            assert_eq!(parse_backup_file_name(name), None, "{name}");
        }
    }

    #[test]
    fn retention_keeps_seven_daily_and_three_before_a_migration() {
        let mut backups = Vec::new();
        for day in 0..10 {
            backups.push(backup(T + day * DAY_MS, BackupReason::Daily));
        }
        backups.push(backup(T + 3 * DAY_MS + 1, BackupReason::Manual));
        for n in 0..5 {
            backups.push(backup(T + n * 1000, BackupReason::BeforeMigration));
        }
        let newest = backups[9].path.clone();
        let removed: Vec<(Timestamp, BackupReason)> = backups_to_remove(&backups, &newest)
            .into_iter()
            .map(|backup| (backup.taken_at, backup.reason))
            .collect();
        // Days 9 to 4 and the manual copy of day 3 are the newest seven of their group.
        assert_eq!(
            removed,
            [
                (T + 3 * DAY_MS, BackupReason::Daily),
                (T + 2 * DAY_MS, BackupReason::Daily),
                (T + DAY_MS, BackupReason::Daily),
                (T + 1000, BackupReason::BeforeMigration),
                (T, BackupReason::Daily),
                (T, BackupReason::BeforeMigration),
            ]
        );
    }

    /// The copies taken before a restore (#404) are a group of their own: they never push
    /// a daily copy out, and only the newest three of them are kept.
    #[test]
    fn retention_keeps_three_before_a_restore_apart_from_the_others() {
        let mut backups: Vec<Backup> = (0..7)
            .map(|day| backup(T + day * DAY_MS, BackupReason::Daily))
            .collect();
        for n in 0..5 {
            backups.push(backup(T + 7 * DAY_MS + n, BackupReason::BeforeRestore));
        }
        let newest = backups[11].path.clone();
        let removed: Vec<(Timestamp, BackupReason)> = backups_to_remove(&backups, &newest)
            .into_iter()
            .map(|backup| (backup.taken_at, backup.reason))
            .collect();
        assert_eq!(
            removed,
            [
                (T + 7 * DAY_MS + 1, BackupReason::BeforeRestore),
                (T + 7 * DAY_MS, BackupReason::BeforeRestore),
            ]
        );
        assert_eq!(
            parse_backup_file_name(&backup_file_name(T, 13, BackupReason::BeforeRestore)),
            Some((T, 13, BackupReason::BeforeRestore))
        );
    }

    #[test]
    fn retention_never_removes_the_copy_just_written() {
        // The clock was set back: the copy just written is the oldest.
        let mut backups: Vec<Backup> = (1..=8)
            .map(|day| backup(T + day * DAY_MS, BackupReason::Daily))
            .collect();
        backups.push(backup(T, BackupReason::Daily));
        let removed = backups_to_remove(&backups, &backups[8].path);
        assert_eq!(removed.len(), 1);
        assert_eq!(removed[0].taken_at, T + DAY_MS);

        assert!(backups_to_remove(&backups[..7], Path::new("other")).is_empty());
        assert!(backups_to_remove(&[], Path::new("other")).is_empty());
    }

    #[test]
    fn a_daily_backup_is_due_a_day_after_the_last_one() {
        assert!(daily_backup_due(&[], T));
        let daily = [backup(T, BackupReason::Daily)];
        assert!(!daily_backup_due(&daily, T));
        assert!(!daily_backup_due(&daily, T + DAY_MS - 1));
        assert!(daily_backup_due(&daily, T + DAY_MS));
        // Copies of other kinds don't count.
        let others = [
            backup(T, BackupReason::Manual),
            backup(T, BackupReason::BeforeMigration),
        ];
        assert!(daily_backup_due(&others, T + 1));
        // The clock set back by less than a day: not yet; by more: due again.
        assert!(!daily_backup_due(&daily, T - DAY_MS + 1));
        assert!(daily_backup_due(&daily, T - DAY_MS));
    }
}
