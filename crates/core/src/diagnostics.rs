//! Daily process diagnostics. Callers log operation names, stable codes, IDs and
//! counts. Raw errors can contain source material, paths or provider replies.
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use crate::storage::{Clock, DAY_MS, SystemClock, date_of};

static DIRECTORY: OnceLock<Option<PathBuf>> = OnceLock::new();
static WRITER: Mutex<()> = Mutex::new(());

fn directory_for(dev: bool) -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("TRAMA_LOGS").filter(|dir| !dir.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    std::env::home_dir().map(|home| {
        home.join("Library/Logs")
            .join(if dev { "Trama Dev" } else { "Trama" })
    })
}

/// Called before the shell starts working, using its actual bundle identity.
pub fn initialize(dev: bool) {
    DIRECTORY.get_or_init(|| {
        let dir = directory_for(dev)?;
        let _ = prune(&dir, SystemClock.now());
        Some(dir)
    });
}

pub fn directory() -> Option<&'static Path> {
    initialize(false);
    DIRECTORY.get()?.as_deref()
}

fn prune(dir: &Path, now: i64) -> io::Result<()> {
    // Keep today and the six preceding UTC dates. Only remove files named by this sink.
    let oldest = date_of(now - 6 * DAY_MS, 0);
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(date) = name
            .to_str()
            .and_then(|s| s.strip_prefix("trama-"))
            .and_then(|s| s.strip_suffix(".log"))
        else {
            continue;
        };
        let valid = date.len() == 10
            && date.bytes().enumerate().all(|(i, b)| {
                if i == 4 || i == 7 {
                    b == b'-'
                } else {
                    b.is_ascii_digit()
                }
            });
        if valid && date < oldest.as_str() && entry.file_type()?.is_file() {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

fn append(
    dir: &Path,
    now: i64,
    level: &str,
    module: &str,
    message: std::fmt::Arguments<'_>,
) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let mut options = OpenOptions::new();
    options.append(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let path = dir.join(format!("trama-{}.log", date_of(now, 0)));
    let mut file = options.open(path)?;
    writeln!(file, "{now} {level} {module} {message}")
}

#[doc(hidden)]
pub fn write(level: &'static str, module: &'static str, message: std::fmt::Arguments<'_>) {
    if let Some(dir) = directory() {
        let _guard = WRITER
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ = append(dir, SystemClock.now(), level, module, message);
    }
}

/// Writes one diagnostic event from the calling Rust module.
#[macro_export]
macro_rules! diagnostic {
    ($level:literal, $format:literal $(, $($args:tt)*)?) => {
        $crate::diagnostics::write($level, module_path!(), format_args!($format $(, $($args)*)?))
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_rotate_at_utc_midnight_and_startup_prunes_only_old_logs() {
        let dir = tempfile::tempdir().unwrap();
        for day in 0..=7 {
            append(
                dir.path(),
                day * DAY_MS,
                "INFO",
                "test",
                format_args!("day {day}"),
            )
            .unwrap();
        }
        fs::write(dir.path().join("notes.log"), "keep").unwrap();
        prune(dir.path(), 7 * DAY_MS).unwrap();
        assert!(!dir.path().join("trama-1970-01-01.log").exists());
        assert!(dir.path().join("notes.log").exists());
        assert_eq!(
            fs::read_to_string(dir.path().join("trama-1970-01-02.log")).unwrap(),
            "86400000 INFO test day 1\n"
        );
    }
}
