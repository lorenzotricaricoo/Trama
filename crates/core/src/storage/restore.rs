//! Restoring a backup (#404): the library goes back to how it was when one of its
//! backups ([`super::backup`]) was taken. The audio is never touched: only the database.
//!
//! **Nothing of the user's is lost.** Before the database is replaced it is kept: an open
//! library as an ordinary backup ([`BackupReason::BeforeRestore`]), written and checked as
//! any other; a damaged one, which can't be copied that way, as its files, copied as they
//! are into a folder next to its backups ([`SET_ASIDE_PREFIX`]). Nothing here ever
//! deletes a file of the library: the old database is replaced only once a checked copy
//! of it exists.
//!
//! **Checked before anything is touched.** The backup must be one of this library's
//! backups, by its name in the library's folder of backups; pass `integrity_check` and its
//! foreign keys; hold no other library's identifier; and have a schema this Trama reads.
//! An older one is restored and upgraded when it is opened, after the backup before a
//! migration, as any old library. Each refusal is a [`RestoreRefusal`], and nothing
//! changes. While a meeting records or a job runs it is refused too: they write into the
//! library they started on.
//!
//! **One rename.** The backup is copied to [`RESTORING_FILE`], beside the database,
//! checked again and flushed to the disk; only then does it take the database's place,
//! with a rename. A stop at any point leaves either the old database or the restored one
//! in place, never a file half written, and at most the temporary copy, which the next
//! restore replaces. SQLite's companions of the old database (`-wal`, `-shm`) belong to
//! it, and SQLite would read them as the new one's: they are copied aside with the rest,
//! and removed from the library folder only right before the rename. Until then the
//! library folder is exactly as it was.
//!
//! **An open library** ([`Library::restore_backup`]) is closed the way starting over closes
//! it (`Library::close_database`, which waits for a backup reading through its own
//! connection), keeping its lock, and opened again on the restored database. Should that
//! fail, the copy taken just before goes back in its place the same way.
//!
//! **A damaged library**, which Trama did not open ([`restore_damaged_library`]), is
//! restored under its lock before the app opens it: its identifier, read from the damaged
//! file as the check at open does, says which backups are its.

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags, params};

use super::backup::{
    Backup, BackupReason, check_copy, library_backups_dir, parse_backup_file_name, sync_dir,
    sync_file, time_text, write_verified,
};
use super::{
    BUSY_TIMEOUT, DATABASE_FILE, Id, KnowledgeKind, Library, Opened, RestoreRefusal, Result,
    SourceBusy, StorageError, Timestamp, migrations, portable, register_functions, setting_key,
};

/// The copy of the backup being restored, beside the database, until it takes its place.
pub const RESTORING_FILE: &str = "trama.db.restoring";

/// Start of the name of the folder, in the library's folder of backups, where a restore
/// puts the database files it replaced and could not keep as a backup:
/// `library-before-restore-20261207T153012.345Z`. Nothing lists, counts or removes it.
pub const SET_ASIDE_PREFIX: &str = "library-before-restore-";

/// What SQLite writes beside a database, and which belongs to that database only.
const COMPANIONS: &[&str] = &["-wal", "-shm", "-journal"];

/// What a restore did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Restored {
    /// The backup now in the library's place. It stays in the backups folder.
    pub restored: Backup,
    /// The library as it was before, kept as a backup (an open library).
    pub kept: Option<Backup>,
    /// The folder the old database files were put in: always for a damaged library; for
    /// an open one, only when SQLite left files beside the database it closed.
    pub set_aside: Option<PathBuf>,
}

impl Library {
    /// Restores the backup named `file_name`, one of this library's in the backups folder
    /// `backups` ([`library_backups_dir`]), in place of the library's database (see the
    /// module documentation), and opens the library again on it. The library as it was is
    /// kept first, as a backup ([`BackupReason::BeforeRestore`]); the audio is not
    /// touched. No backup is pruned here.
    ///
    /// Refused, with nothing changed: [`StorageError::RestoreRefused`] for a backup that is
    /// not there, fails its check, is another library's or is newer, or while a job runs;
    /// [`StorageError::LibraryBusy`] while a meeting records; and
    /// [`StorageError::BackupRunning`] while a backup is being written. Once the database
    /// is closed, a failure is [`StorageError::RestoreFailed`]: the library as it was is
    /// put back and opened again, unless that fails too.
    pub fn restore_backup(&mut self, backups: &Path, file_name: &str) -> Result<Restored> {
        self.restore_from(backups, file_name, false)?
            .ok_or(StorageError::Invalid("the restore was cut short"))
    }

    /// Test support, not used by the app: as [`Library::restore_backup`], stopped as if the
    /// app quit once the old database is set aside and closed, right before the rename.
    /// The library is then closed; drop it and open it again.
    #[doc(hidden)]
    pub fn restore_backup_cut_short(&mut self, backups: &Path, file_name: &str) -> Result<()> {
        self.restore_from(backups, file_name, true).map(|_| ())
    }

    /// Why a backup can't be restored now: a meeting recording, or a job running. A
    /// queued job is no reason: the runner takes it from the restored library's queue.
    fn restore_busy(&self) -> Result<Option<StorageError>> {
        let busy: i64 = self.conn.query_row(
            "SELECT CASE
                 WHEN EXISTS (SELECT 1 FROM meeting WHERE status = 'recording') THEN 1
                 WHEN EXISTS (SELECT 1 FROM job WHERE state = 'running') THEN 2
                 ELSE 0 END",
            [],
            |row| row.get(0),
        )?;
        Ok(match busy {
            1 => Some(StorageError::LibraryBusy(SourceBusy::Recording)),
            2 => Some(StorageError::RestoreRefused(RestoreRefusal::JobRunning)),
            _ => None,
        })
    }

    fn restore_from(
        &mut self,
        backups: &Path,
        file_name: &str,
        cut_short: bool,
    ) -> Result<Option<Restored>> {
        if let Some(busy) = self.restore_busy()? {
            return Err(busy);
        }
        // A backup reading through its own connection would be cut off when the database
        // closes. None starts while this runs: preparing one needs the library.
        drop(self.backup_gate.enter()?);
        let id = self.library_id()?;
        let backup = backup_to_restore(backups, id, file_name)?;
        let schema = check_backup(&backup, id)?;
        let root = self.root.clone();

        // The library as it is now, kept first: written and checked as any backup.
        let kept = write_verified(
            &self.conn,
            &library_backups_dir(backups, id),
            BackupReason::BeforeRestore,
            self.now(),
            self.schema_version()?,
            None,
        )?;
        let temp = copy_to_temp(&backup, &root, id, schema)?;
        if let Err(err) = self.close_database() {
            remove_temp(&root);
            return Err(err);
        }

        // Closed: from here a failure opens the library again.
        let set_aside = match SetAside::companions(&root, backups, id, self.now()) {
            Ok(set_aside) => set_aside,
            Err(err) => {
                remove_temp(&root);
                return Err(self.reopen_after(backups, err));
            }
        };
        if cut_short {
            return Ok(None);
        }
        if let Err(err) = swap(&root, &temp, set_aside.as_ref()) {
            return Err(self.reopen_after(backups, err));
        }
        // Whatever comes of it, the screens now read another database: they all read again.
        let opened = self.reopen_restored(backups);
        self.knowledge_changed(&KnowledgeKind::ALL);
        if let Err(err) = opened {
            crate::diagnostic!(
                "ERROR",
                "the restored backup could not be opened: {}",
                err.code()
            );
            return Err(self.put_back(backups, id, &kept, err));
        }
        crate::diagnostic!(
            "INFO",
            "restored a backup at schema {} ({} bytes)",
            backup.schema_version,
            backup.size
        );
        Ok(Some(Restored {
            restored: backup,
            kept: Some(kept),
            set_aside: set_aside.map(|set_aside| set_aside.dir),
        }))
    }

    /// Opens the library again, under its lock, on the database now in its folder. Its
    /// jobs left running in the backup are queued again (none runs now: a restore is
    /// refused while one does), and a restored library at an older schema is backed up
    /// into `backups` and upgraded, as at a start.
    fn reopen_restored(&mut self, backups: &Path) -> Result<()> {
        let held = match &self.lock {
            Some(lock) => lock.try_clone()?,
            None => Opened::lock(&self.root)?,
        };
        let now = self.now();
        let opened = Opened::open(&self.root, now, true, Some(held), Some(backups))?;
        if let Some(opener) = &self.opener {
            portable::record_opener(&opened.conn, opener, now)?;
        }
        self.conn = opened.conn;
        self.lock = Some(opened.lock);
        self.recovery = opened.recovery;
        self.observe_new_connection();
        Ok(())
    }

    /// After a failure with the database closed and still the old one: opens it again,
    /// and says how it went.
    fn reopen_after(&mut self, backups: &Path, err: StorageError) -> StorageError {
        crate::diagnostic!("WARN", "cannot restore the backup: {}", err.code());
        let reopened = self.reopen_restored(backups).inspect_err(|reopen| {
            crate::diagnostic!(
                "ERROR",
                "the library could not be opened again: {}",
                reopen.code()
            );
        });
        StorageError::RestoreFailed {
            reason: err.to_string(),
            reopened: reopened.is_ok(),
        }
    }

    /// After the restored database failed to open: the copy of the library taken before
    /// the restore goes back in its place, the same way, and is opened.
    fn put_back(
        &mut self,
        backups: &Path,
        id: Id,
        kept: &Backup,
        err: StorageError,
    ) -> StorageError {
        let root = self.root.clone();
        let now = self.now();
        let put = (|| -> Result<()> {
            let temp = root.join(RESTORING_FILE);
            remove_temp(&root);
            std::fs::copy(&kept.path, &temp)?;
            sync_file(&temp)?;
            // What opening the restored database left beside it is that database's.
            let set_aside = SetAside::companions(&root, backups, id, now)?;
            swap(&root, &temp, set_aside.as_ref())
        })();
        let reopened = match put {
            Ok(()) => self.reopen_restored(backups),
            Err(err) => Err(err),
        }
        .inspect_err(|put| {
            crate::diagnostic!(
                "ERROR",
                "the library as it was could not be put back: {}",
                put.code()
            );
        })
        .is_ok();
        self.knowledge_changed(&KnowledgeKind::ALL);
        StorageError::RestoreFailed {
            reason: err.to_string(),
            reopened,
        }
    }
}

/// Restores the backup named `file_name` over the damaged library in `root`, which Trama
/// did not open, before the app opens it: under the library's lock, which is released
/// when it returns. The backup must be one of this library's in the backups folder
/// `backups`, by the identifier read from the damaged database. The damaged database's
/// files are copied, as they are, into a folder of their own next to those backups
/// ([`SET_ASIDE_PREFIX`]) before the backup takes their place; the audio is not touched.
/// `now` names that folder.
///
/// Refused, with nothing changed: [`StorageError::Locked`] when another Trama has the
/// library open, and [`StorageError::RestoreRefused`] for a backup that is not there,
/// fails its check, is another library's or is newer, or when the damaged library's
/// identifier can't be read.
pub fn restore_damaged_library(
    root: &Path,
    backups: &Path,
    file_name: &str,
    now: Timestamp,
) -> Result<Restored> {
    restore_damaged(root, backups, file_name, now, false)?
        .ok_or(StorageError::Invalid("the restore was cut short"))
}

/// Test support, not used by the app: as [`restore_damaged_library`], stopped as if the
/// app quit once the damaged files are set aside, right before the rename.
#[doc(hidden)]
pub fn restore_damaged_library_cut_short(
    root: &Path,
    backups: &Path,
    file_name: &str,
    now: Timestamp,
) -> Result<()> {
    restore_damaged(root, backups, file_name, now, true).map(|_| ())
}

fn restore_damaged(
    root: &Path,
    backups: &Path,
    file_name: &str,
    now: Timestamp,
    cut_short: bool,
) -> Result<Option<Restored>> {
    let lock = Opened::lock(root)?;
    let database = root.join(DATABASE_FILE);
    let id = portable::read_library_id(&database)
        .ok_or(StorageError::RestoreRefused(RestoreRefusal::UnknownLibrary))?;
    let backup = backup_to_restore(backups, id, file_name)?;
    let schema = check_backup(&backup, id)?;
    let temp = copy_to_temp(&backup, root, id, schema)?;
    let set_aside = match SetAside::damaged(root, backups, id, now) {
        Ok(set_aside) => set_aside,
        Err(err) => {
            remove_temp(root);
            return Err(err);
        }
    };
    if cut_short {
        return Ok(None);
    }
    swap(root, &temp, Some(&set_aside))?;
    drop(lock);
    crate::diagnostic!(
        "INFO",
        "restored a backup at schema {} over a damaged library ({} bytes)",
        backup.schema_version,
        backup.size
    );
    Ok(Some(Restored {
        restored: backup,
        kept: None,
        set_aside: Some(set_aside.dir),
    }))
}

/// The backup named `file_name` in the folder of the library `library_id`: only a name a
/// backup has, so nothing outside that folder can be named.
fn backup_to_restore(backups: &Path, library_id: Id, file_name: &str) -> Result<Backup> {
    let not_found = || StorageError::RestoreRefused(RestoreRefusal::NotFound);
    let (taken_at, schema_version, reason) =
        parse_backup_file_name(file_name).ok_or_else(not_found)?;
    let path = library_backups_dir(backups, library_id).join(file_name);
    let metadata = match std::fs::metadata(&path) {
        Ok(metadata) if metadata.is_file() => metadata,
        Ok(_) => return Err(not_found()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Err(not_found()),
        Err(err) => return Err(err.into()),
    };
    Ok(Backup {
        path,
        taken_at,
        schema_version,
        reason,
        size: metadata.len(),
    })
}

/// Checks a backup before anything is touched (see the module documentation), and returns
/// its schema version, read from the file: the name could say otherwise.
fn check_backup(backup: &Backup, library_id: Id) -> Result<u32> {
    let refused = StorageError::RestoreRefused;
    let found = read_schema_version(&backup.path).map_err(|err| {
        crate::diagnostic!("WARN", "cannot read the backup to restore: {}", err.code());
        refused(RestoreRefusal::Damaged)
    })?;
    // An empty database passes every check, but holds no library.
    if found == 0 {
        return Err(refused(RestoreRefusal::Damaged));
    }
    if let Err(err) = check_copy(&backup.path, found) {
        crate::diagnostic!(
            "WARN",
            "the backup to restore failed its check: {}",
            err.code()
        );
        return Err(refused(RestoreRefusal::Damaged));
    }
    if found > migrations::SCHEMA_VERSION {
        return Err(refused(RestoreRefusal::NewerSchema {
            found,
            supported: migrations::SCHEMA_VERSION,
        }));
    }
    // A copy taken before #379 holds no identifier: one in this library's folder was put
    // there as its own (`backup::adopt_flat_backups`), and is given its identifier when
    // it is copied in.
    match portable::read_library_id(&backup.path) {
        Some(id) if id != library_id => Err(refused(RestoreRefusal::OtherLibrary)),
        _ => Ok(found),
    }
}

fn read_schema_version(path: &Path) -> Result<u32> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    migrations::schema_version(&conn)
}

/// Copies the backup to [`RESTORING_FILE`] beside the database in `root`, gives it the
/// library's identifier if it has none, checks it again and flushes it to the disk. On a
/// failure the copy is removed and the library is as it was.
fn copy_to_temp(backup: &Backup, root: &Path, library_id: Id, schema: u32) -> Result<PathBuf> {
    let temp = root.join(RESTORING_FILE);
    // Left by a restore cut short: a copy of a backup, which is still in its folder.
    remove_temp(root);
    let copied = (|| -> Result<()> {
        std::fs::copy(&backup.path, &temp)?;
        if portable::read_library_id(&temp).is_none() {
            let conn = Connection::open_with_flags(
                &temp,
                OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )?;
            conn.busy_timeout(BUSY_TIMEOUT)?;
            register_functions(&conn)?;
            conn.execute(
                "INSERT INTO setting (key, value) VALUES (?1, ?2) ON CONFLICT (key) DO NOTHING",
                params![setting_key::LIBRARY_ID, library_id.to_string()],
            )?;
            conn.close().map_err(|(_, err)| err)?;
        }
        check_copy(&temp, schema)?;
        sync_file(&temp)
    })();
    if let Err(err) = copied {
        remove_temp(root);
        return Err(err);
    }
    Ok(temp)
}

/// Removes the copy a restore makes beside the database, and what SQLite wrote beside it.
/// It is only ever a copy of a backup that is still in the backups folder.
fn remove_temp(root: &Path) {
    let names = std::iter::once(String::new())
        .chain(COMPANIONS.iter().map(|&suffix| suffix.to_owned()))
        .map(|suffix| format!("{RESTORING_FILE}{suffix}"));
    for name in names {
        match std::fs::remove_file(root.join(name)) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => crate::diagnostic!(
                "WARN",
                "cannot remove the copy of a backup being restored: io:{:?}",
                err.kind()
            ),
            _ => {}
        }
    }
}

/// Puts the copy of the backup at `temp` in place of the database in `root`, with one
/// rename. SQLite's companions of the old database, copied into `set_aside` first, are
/// removed from the library folder right before it: they belong to the old database.
/// When it fails, the companions are put back and the copy removed: the folder is as it
/// was.
fn swap(root: &Path, temp: &Path, set_aside: Option<&SetAside>) -> Result<()> {
    let swapped = (|| -> Result<()> {
        if let Some(set_aside) = set_aside {
            set_aside.clear()?;
        }
        std::fs::rename(temp, root.join(DATABASE_FILE))?;
        Ok(())
    })();
    if let Err(err) = swapped {
        if let Some(set_aside) = set_aside {
            set_aside.undo();
        }
        remove_temp(root);
        return Err(err);
    }
    sync_dir(root);
    Ok(())
}

/// The old database files a restore keeps, copied as they are into a folder of their own
/// next to the library's backups.
struct SetAside {
    dir: PathBuf,
    /// SQLite's companions of the database: where each is in the library folder, and its
    /// copy in [`SetAside::dir`].
    companions: Vec<(PathBuf, PathBuf)>,
}

impl SetAside {
    /// For a damaged library: its database and SQLite's companions of it. Copied, not
    /// moved: until the rename, the library folder is exactly as it was.
    fn damaged(root: &Path, backups: &Path, id: Id, now: Timestamp) -> Result<Self> {
        let dir = make_set_aside_dir(backups, id, now)?;
        let database = root.join(DATABASE_FILE);
        if database.exists() {
            copy_checked(&database, &dir.join(DATABASE_FILE))?;
        }
        let companions = copy_companions(root, &dir)?;
        Ok(Self { dir, companions })
    }

    /// For a closed library: SQLite's companions of the database, if it left any (it
    /// removes them when the last connection closes cleanly; the database itself is in
    /// the backup just taken). `None` when there were none, and then no folder is made.
    fn companions(root: &Path, backups: &Path, id: Id, now: Timestamp) -> Result<Option<Self>> {
        if !COMPANIONS
            .iter()
            .any(|suffix| companion(root, suffix).exists())
        {
            return Ok(None);
        }
        let dir = make_set_aside_dir(backups, id, now)?;
        let companions = copy_companions(root, &dir)?;
        Ok(Some(Self { dir, companions }))
    }

    /// Removes the companions from the library folder; their copies stay.
    fn clear(&self) -> Result<()> {
        for (original, _) in &self.companions {
            match std::fs::remove_file(original) {
                Err(err) if err.kind() != std::io::ErrorKind::NotFound => return Err(err.into()),
                _ => {}
            }
        }
        Ok(())
    }

    /// Puts back the companions [`SetAside::clear`] removed, from their copies. What can't
    /// be put back stays in the folder, and is logged.
    fn undo(&self) {
        for (original, copy) in &self.companions {
            if original.exists() {
                continue;
            }
            if let Err(err) = copy_checked(copy, original) {
                crate::diagnostic!(
                    "ERROR",
                    "cannot put back a database file set aside: {}",
                    err.code()
                );
            }
        }
    }
}

/// The companion of the database in `root` that ends with `suffix`.
fn companion(root: &Path, suffix: &str) -> PathBuf {
    root.join(format!("{DATABASE_FILE}{suffix}"))
}

/// Copies SQLite's companions of the database in `root` that exist into `dir`.
fn copy_companions(root: &Path, dir: &Path) -> Result<Vec<(PathBuf, PathBuf)>> {
    let mut copied = Vec::new();
    for suffix in COMPANIONS {
        let original = companion(root, suffix);
        if !original.exists() {
            continue;
        }
        let copy = dir.join(format!("{DATABASE_FILE}{suffix}"));
        copy_checked(&original, &copy)?;
        copied.push((original, copy));
    }
    Ok(copied)
}

/// Makes a new folder for the files a restore sets aside, in the folder of the library
/// `id` in the backups folder: named after `now`, or the next millisecond free.
fn make_set_aside_dir(backups: &Path, id: Id, now: Timestamp) -> Result<PathBuf> {
    let parent = library_backups_dir(backups, id);
    std::fs::create_dir_all(&parent)?;
    let mut at = now;
    loop {
        let dir = parent.join(format!("{SET_ASIDE_PREFIX}{}", time_text(at)));
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => at += 1,
            Err(err) => return Err(err.into()),
        }
    }
}

/// Copies `from` to `to`, which must not exist yet, flushed to the disk and checked to be
/// of the same size.
fn copy_checked(from: &Path, to: &Path) -> Result<()> {
    if to.exists() {
        return Err(StorageError::Invalid(
            "the file to set aside is already there",
        ));
    }
    let copied = std::fs::copy(from, to)?;
    sync_file(to)?;
    if copied != std::fs::metadata(from)?.len() {
        return Err(StorageError::Invalid("the file set aside is not whole"));
    }
    Ok(())
}
