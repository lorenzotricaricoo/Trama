//! The diagnostic log (#195): one text file a day, `trama-YYYY-MM-DD.log` (UTC dates),
//! kept for [`KEPT_DAYS`] dates: older files are removed at start and whenever the date
//! of the line written changes. The bundled app shows stderr nowhere, so what it did and
//! what went wrong is written here to be read after the fact.
//!
//! Where it goes:
//! - [`LOGS_ENV`] (`TRAMA_LOGS`), when set, wins: tests and scripted runs point it at a
//!   scratch folder.
//! - Otherwise the app calls [`initialize`] first thing: `~/Library/Logs/Trama` on macOS,
//!   `%LOCALAPPDATA%\Trama\logs` on Windows, and `Trama Dev` in place of `Trama` for the
//!   development build ([`default_directory`]), so a development run never writes into
//!   the installed app's log.
//! - Without either (the core's tests, the evaluation tools) nothing is written to disk:
//!   lines go to stderr, as before.
//!
//! A debug build also echoes every line to stderr, for `tauri dev`. A panic in the app
//! logs where it happened in Trama's source code (file and line), never its message.
//!
//! What a line may hold: operation names, ids, kinds, counts and error codes. Never the
//! text of a source, a quote, a key, a provider's reply body or a file path: raw errors
//! (`{err}`) can carry any of them, so call sites log a code instead
//! ([`crate::storage::StorageError::code`], `ProviderError::code`…). The one exception is
//! the path of the old library in the Trash after a failed *Delete the library* that
//! could not put it back: it is how the user finds it again.
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use crate::storage::{Clock, DAY_MS, SystemClock, Timestamp, date_of};

/// Overrides the folder of the log.
pub const LOGS_ENV: &str = "TRAMA_LOGS";
/// How many UTC dates of log are kept: today and the six before it.
pub const KEPT_DAYS: i64 = 7;

/// The folder chosen by [`initialize`]; unset until the app calls it.
static APP_DIRECTORY: OnceLock<Option<PathBuf>> = OnceLock::new();
/// [`LOGS_ENV`], read once per process.
static OVERRIDE: OnceLock<Option<PathBuf>> = OnceLock::new();
/// One line at a time, so lines from different threads do not mix; with the UTC date of
/// the last line written ([`append_keeping`]).
static WRITER: Mutex<Option<String>> = Mutex::new(None);

/// The log folder the app uses when [`LOGS_ENV`] is not set; `dev` for the development
/// build. `None` without a home folder.
///
/// On macOS, `~/Library/Logs/Trama` (or `Trama Dev`). On Windows, `%LOCALAPPDATA%\Trama\logs`
/// (or `Trama Dev\logs`), with `~\AppData\Local` when the variable is not set. Elsewhere,
/// where the app is not shipped but the core builds, `$XDG_STATE_HOME/Trama/logs` (or
/// `~/.local/state/…`).
pub fn default_directory(dev: bool) -> Option<PathBuf> {
    let name = if dev { "Trama Dev" } else { "Trama" };
    #[cfg(target_os = "macos")]
    {
        std::env::home_dir().map(|home| home.join("Library/Logs").join(name))
    }
    #[cfg(windows)]
    {
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .filter(|local| local.is_absolute())
            .or_else(|| std::env::home_dir().map(|home| home.join("AppData").join("Local")))
            .map(|local| local.join(name).join("logs"))
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .filter(|state| state.is_absolute())
            .or_else(|| std::env::home_dir().map(|home| home.join(".local/state")))
            .map(|state| state.join(name).join("logs"))
    }
}

fn override_directory() -> Option<&'static Path> {
    OVERRIDE
        .get_or_init(|| {
            let dir = PathBuf::from(std::env::var_os(LOGS_ENV).filter(|dir| !dir.is_empty())?);
            let _ = prune(&dir, SystemClock.now());
            Some(dir)
        })
        .as_deref()
}

/// Chooses the app's log folder ([`LOGS_ENV`], or [`default_directory`]) and removes the
/// files older than [`KEPT_DAYS`] from it; [`write`] removes them again whenever the date
/// changes. Called once, before anything is logged; later calls return the folder chosen
/// by the first. `None` when there is nowhere to write.
pub fn initialize(dev: bool) -> Option<&'static Path> {
    APP_DIRECTORY
        .get_or_init(|| {
            if let Some(dir) = override_directory() {
                return Some(dir.to_path_buf());
            }
            let dir = default_directory(dev)?;
            let _ = prune(&dir, SystemClock.now());
            Some(dir)
        })
        .as_deref()
}

/// Where lines are written: the folder [`initialize`] chose, or [`LOGS_ENV`]. `None`
/// when neither applies, and lines go to stderr.
pub fn directory() -> Option<&'static Path> {
    match APP_DIRECTORY.get() {
        Some(dir) => dir.as_deref(),
        None => override_directory(),
    }
}

/// The date of a log file named by this sink, `trama-YYYY-MM-DD.log`.
fn file_date(name: &str) -> Option<&str> {
    let date = name.strip_prefix("trama-")?.strip_suffix(".log")?;
    let valid = date.len() == 10
        && date.bytes().enumerate().all(|(i, b)| {
            if i == 4 || i == 7 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        });
    valid.then_some(date)
}

/// Removes the log files dated before the [`KEPT_DAYS`] kept at `now`. Only files named by
/// this sink go.
fn prune(dir: &Path, now: Timestamp) -> io::Result<()> {
    let oldest = date_of(now - (KEPT_DAYS - 1) * DAY_MS, 0);
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let old = name
            .to_str()
            .and_then(file_date)
            .is_some_and(|date| date < oldest.as_str());
        if old && entry.file_type()?.is_file() {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

/// `YYYY-MM-DDTHH:MM:SS.mmmZ`.
fn timestamp(at: Timestamp) -> String {
    let ms = at.rem_euclid(DAY_MS);
    format!(
        "{}T{:02}:{:02}:{:02}.{:03}Z",
        date_of(at, 0),
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1_000 % 60,
        ms % 1_000
    )
}

/// One line: time, level, module, message. Line breaks in the message become spaces, so
/// one event is always one line.
fn line(at: Timestamp, level: &str, module: &str, message: std::fmt::Arguments<'_>) -> String {
    let message = message.to_string().replace(['\n', '\r'], " ");
    format!("{} {level} {module}: {message}", timestamp(at))
}

fn append(dir: &Path, at: Timestamp, line: &str) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let mut options = OpenOptions::new();
    options.append(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(dir.join(format!("trama-{}.log", date_of(at, 0))))?;
    // The line and its newline in one write: lines of two processes never mix.
    file.write_all(format!("{line}\n").as_bytes())
}

/// Appends `line` to the file of its date in `dir`. When that date is not the one of the
/// last line written (`last_date`), the files older than [`KEPT_DAYS`] are removed first:
/// an app that runs for days keeps seven dates, not only one that restarts.
fn append_keeping(
    dir: &Path,
    at: Timestamp,
    line: &str,
    last_date: &mut Option<String>,
) -> io::Result<()> {
    let date = date_of(at, 0);
    if last_date.as_deref() != Some(date.as_str()) {
        let _ = prune(dir, at);
        *last_date = Some(date);
    }
    append(dir, at, line)
}

/// The only place that writes to stderr: when there is no log file, and in the app's
/// debug builds (`tauri dev`). In the app, and while panicking, a stderr that can't be
/// written to is ignored: logging never panics. Elsewhere (tests, tools) the line goes
/// through `eprint!`, so the test harness captures it.
fn to_stderr(line: &str) {
    let text = format!("trama: {line}\n");
    if APP_DIRECTORY.get().is_some() || std::thread::panicking() {
        let _ = io::stderr().write_all(text.as_bytes());
    } else {
        eprint!("{text}");
    }
}

/// Writes one line; see [`diagnostic!`](crate::diagnostic).
#[doc(hidden)]
pub fn write(level: &'static str, module: &'static str, message: std::fmt::Arguments<'_>) {
    let now = SystemClock.now();
    let line = line(now, level, module, message);
    let written = directory().is_some_and(|dir| {
        let mut last_date = WRITER
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        append_keeping(dir, now, &line, &mut last_date).is_ok()
    });
    if !written || cfg!(debug_assertions) {
        to_stderr(&line);
    }
}

/// Also logs where a panic happened (the file and line of the code, the thread), not
/// its message: that can hold anything the code was handling. The panic is still
/// reported as before.
pub fn log_panics() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let at = info
            .location()
            .map_or_else(|| "unknown".to_owned(), ToString::to_string);
        write(
            "ERROR",
            module_path!(),
            format_args!(
                "panic at {at} in thread {}",
                thread.name().unwrap_or("unnamed")
            ),
        );
        previous(info);
    }));
}

/// Writes one line to the diagnostic log, with the level (`"INFO"`, `"WARN"`, `"ERROR"`)
/// and the calling module. Only ids, kinds, counts and error codes: see the
/// [module documentation](crate::diagnostics).
#[macro_export]
macro_rules! diagnostic {
    ($level:literal, $format:literal $(, $($args:tt)*)?) => {
        $crate::diagnostics::write($level, module_path!(), format_args!($format $(, $($args)*)?))
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    /// Runs the test `name` of this module again in a child process with `home` as its
    /// home folder (on Windows also its profile, with `AppData\Local` in it) and no
    /// [`LOGS_ENV`]: the log folder is resolved once per process.
    fn in_child(name: &str, home: &Path) {
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &format!("diagnostics::tests::{name}")])
            .env("TRAMA_TEST_DIAGNOSTICS_CHILD", "1")
            .env("HOME", home)
            .env("USERPROFILE", home)
            .env("LOCALAPPDATA", home.join("AppData").join("Local"))
            .env_remove(LOGS_ENV)
            .env_remove("XDG_STATE_HOME")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{stdout}");
        assert!(stdout.contains("1 passed"), "{stdout}");
    }

    fn is_child() -> bool {
        std::env::var_os("TRAMA_TEST_DIAGNOSTICS_CHILD").is_some()
    }

    #[test]
    fn files_rotate_at_utc_midnight_and_startup_prunes_only_old_logs() {
        let dir = tempfile::tempdir().unwrap();
        for day in 0..=7 {
            let at = day * DAY_MS + 1_234;
            append(
                dir.path(),
                at,
                &line(at, "INFO", "test", format_args!("day {day}")),
            )
            .unwrap();
        }
        fs::write(dir.path().join("notes.log"), "keep").unwrap();
        fs::write(dir.path().join("trama-1970-1-1.log"), "keep").unwrap();
        prune(dir.path(), 7 * DAY_MS).unwrap();
        assert!(!dir.path().join("trama-1970-01-01.log").exists());
        for day in 2..=8 {
            let name = format!("trama-1970-01-{day:02}.log");
            assert!(dir.path().join(name).exists());
        }
        assert!(dir.path().join("notes.log").exists());
        assert!(dir.path().join("trama-1970-1-1.log").exists());
        assert_eq!(
            fs::read_to_string(dir.path().join("trama-1970-01-02.log")).unwrap(),
            "1970-01-02T00:00:01.234Z INFO test: day 1\n"
        );
    }

    #[test]
    fn a_running_app_removes_old_files_when_the_date_changes() {
        let dir = tempfile::tempdir().unwrap();
        let mut last_date = None;
        let mut write_at = |at: Timestamp| {
            let text = line(at, "INFO", "test", format_args!("at {at}"));
            append_keeping(dir.path(), at, &text, &mut last_date).unwrap();
        };
        // One process, never restarted: ten days of lines, a few a day.
        for day in 0..10 {
            for hour in [1, 12, 23] {
                write_at(day * DAY_MS + hour * 3_600_000);
            }
        }
        let mut names: Vec<String> = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        // Days 3 to 9 (dates 01-04 to 01-10): the last seven, without a restart.
        let kept: Vec<String> = (4..=10)
            .map(|day| format!("trama-1970-01-{day:02}.log"))
            .collect();
        assert_eq!(names, kept);
        let today = fs::read_to_string(dir.path().join("trama-1970-01-10.log")).unwrap();
        assert_eq!(today.lines().count(), 3);
    }

    #[test]
    fn a_line_never_spans_two() {
        let at = 20_000 * DAY_MS + 13 * 3_600_000 + 5 * 60_000 + 9_007;
        assert_eq!(
            line(at, "WARN", "m", format_args!("a\nb\r\nc")),
            "2024-10-04T13:05:09.007Z WARN m: a b  c"
        );
    }

    #[test]
    fn the_development_build_writes_to_its_own_folder_and_prunes_it_at_start() {
        if is_child() {
            let dev = default_directory(true).unwrap();
            let installed = default_directory(false).unwrap();
            assert_ne!(dev, installed);
            assert!(dev.starts_with(std::env::home_dir().unwrap()));
            #[cfg(target_os = "macos")]
            assert!(dev.ends_with("Library/Logs/Trama Dev"));
            #[cfg(windows)]
            {
                let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap());
                assert_eq!(dev, local.join("Trama Dev").join("logs"));
                assert_eq!(installed, local.join("Trama").join("logs"));
            }
            fs::create_dir_all(&dev).unwrap();
            let today = date_of(SystemClock.now(), 0);
            fs::write(dev.join("trama-2000-01-01.log"), "old").unwrap();
            fs::write(dev.join(format!("trama-{today}.log")), "").unwrap();

            assert_eq!(initialize(true), Some(dev.as_path()));
            assert_eq!(directory(), Some(dev.as_path()));
            // Later calls keep the first choice.
            assert_eq!(initialize(false), Some(dev.as_path()));
            assert!(!dev.join("trama-2000-01-01.log").exists());
            crate::diagnostic!("INFO", "job {} done", 42);
            let written = fs::read_to_string(dev.join(format!("trama-{today}.log"))).unwrap();
            assert!(written.ends_with(" INFO trama_core::diagnostics::tests: job 42 done\n"));
            assert!(!installed.exists());
            return;
        }
        let home = tempfile::tempdir().unwrap();
        in_child(
            "the_development_build_writes_to_its_own_folder_and_prunes_it_at_start",
            home.path(),
        );
    }

    #[test]
    fn without_the_app_nor_the_override_nothing_is_written_to_disk() {
        if is_child() {
            assert_eq!(directory(), None);
            crate::diagnostic!("WARN", "nowhere to go");
            return;
        }
        let home = tempfile::tempdir().unwrap();
        in_child(
            "without_the_app_nor_the_override_nothing_is_written_to_disk",
            home.path(),
        );
        assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
    }
}
