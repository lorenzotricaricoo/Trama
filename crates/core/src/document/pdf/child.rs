//! The child process that reads one PDF and answers on its standard output.
//!
//! The app's executable becomes this child when it is started with [`CHILD_FLAG`]: its
//! `main` calls [`run_child_if_asked`] before anything else, so no window, library,
//! setting or log file is opened. The child sets its own memory limit, reads the file
//! with `pdf_oxide`, writes one JSON [`Answer`] and exits. A panic in the library is caught
//! and answered as [`ReadError::Damaged`]; what cannot be caught (a stack overflow, the
//! memory limit) ends the process, which the parent reads as [`ReadError::Unreadable`].

use std::ffi::OsString;
use std::io::{Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use pdf_oxide::PdfDocument;
use unicode_normalization::UnicodeNormalization;

use super::checks::{plausible, structure_is_whole};
use super::memory::limit_own_memory;
use super::{Answer, ReadError, Result};

/// The first argument that makes the executable a PDF reader. The arguments that follow
/// are the limits and the file: `<max_file_bytes> <max_pages> <max_chars>
/// <max_memory_bytes> <path>`.
pub const CHILD_FLAG: &str = "--trama-read-pdf";

/// Exit code of a child started with arguments it does not understand.
const USAGE: i32 = 64;

/// The limits the child keeps to, from its arguments.
struct ChildLimits {
    max_file_bytes: u64,
    max_pages: usize,
    max_chars: usize,
    max_memory_bytes: u64,
}

/// When the process was started with [`CHILD_FLAG`], reads the file, answers and returns
/// the exit code for `main` to exit with; otherwise `None`, and the caller goes on.
pub fn run_child_if_asked() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    if args.next()? != CHILD_FLAG {
        return None;
    }
    Some(child_main(args.collect()))
}

fn child_main(args: Vec<OsString>) -> i32 {
    // Nothing the library says reaches anyone: the parent drops standard error anyway.
    std::panic::set_hook(Box::new(|_| {}));
    let Some((limits, path)) = parse(args) else {
        return USAGE;
    };
    // Without the limit the deadline still holds, so a refusal is not fatal.
    let _ = limit_own_memory(limits.max_memory_bytes);
    let answer = match catch_unwind(AssertUnwindSafe(|| read(&path, &limits))) {
        Ok(Ok(pages)) => Answer::Pages(pages),
        Ok(Err(error)) => Answer::Error(error.as_str().to_owned()),
        Err(_) => Answer::Error(ReadError::Damaged.as_str().to_owned()),
    };
    let Ok(json) = serde_json::to_vec(&answer) else {
        return 1;
    };
    let mut out = std::io::stdout().lock();
    if out.write_all(&json).and_then(|()| out.flush()).is_err() {
        return 1;
    }
    0
}

fn parse(args: Vec<OsString>) -> Option<(ChildLimits, OsString)> {
    let [max_file_bytes, max_pages, max_chars, max_memory_bytes, path]: [OsString; 5] =
        args.try_into().ok()?;
    let number = |arg: OsString| arg.into_string().ok()?.parse::<u64>().ok();
    let limits = ChildLimits {
        max_file_bytes: number(max_file_bytes)?,
        max_pages: usize::try_from(number(max_pages)?).ok()?,
        max_chars: usize::try_from(number(max_chars)?).ok()?,
        max_memory_bytes: number(max_memory_bytes)?,
    };
    Some((limits, path))
}

/// Reads the text of each page, normalised; an empty string for a page with no text.
fn read(path: &OsString, limits: &ChildLimits) -> Result<Vec<String>> {
    let file = std::fs::File::open(Path::new(path)).map_err(|_| ReadError::Unreadable)?;
    let mut bytes = Vec::new();
    file.take(limits.max_file_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|_| ReadError::Unreadable)?;
    if bytes.len() as u64 > limits.max_file_bytes {
        return Err(ReadError::TooLarge);
    }
    if !structure_is_whole(&bytes) {
        return Err(ReadError::Damaged);
    }
    let document = PdfDocument::from_bytes(bytes).map_err(|_| ReadError::Damaged)?;
    // `pdf_oxide` opens a protected file whatever the password and gives empty pages: the
    // empty password must open it, or it is not readable by anyone without the password.
    if document.is_encrypted() && !matches!(document.authenticate(b""), Ok(true)) {
        return Err(ReadError::Encrypted);
    }
    let count = document.page_count().map_err(|_| ReadError::Damaged)?;
    if count == 0 {
        return Err(ReadError::Damaged);
    }
    if count > limits.max_pages {
        return Err(ReadError::TooLong);
    }
    let mut pages = Vec::with_capacity(count);
    let mut failed = 0;
    let mut chars = 0usize;
    for index in 0..count {
        let page = match document.extract_text(index) {
            Ok(raw) => clean(&raw),
            Err(_) => {
                failed += 1;
                String::new()
            }
        };
        chars += page.chars().count();
        if chars > limits.max_chars {
            return Err(ReadError::TooLong);
        }
        pages.push(page);
    }
    // Not one page could be read: the page tree itself is broken.
    if failed == count {
        return Err(ReadError::Damaged);
    }
    Ok(pages)
}

/// The text of a page as it is kept: NFKC, without control characters other than line
/// breaks and tabs, trimmed; empty when it does not read as text.
fn clean(raw: &str) -> String {
    let normalised: String = raw.nfkc().collect();
    if !plausible(&normalised) {
        return String::new();
    }
    normalised
        .chars()
        .filter(|&c| !c.is_control() || c == '\n' || c == '\t')
        .collect::<String>()
        .trim()
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    #[test]
    fn the_arguments_are_the_limits_and_the_file() {
        let (limits, path) = parse(args(&["10", "2", "300", "4096", "a.pdf"])).unwrap();
        assert_eq!(limits.max_file_bytes, 10);
        assert_eq!(limits.max_pages, 2);
        assert_eq!(limits.max_chars, 300);
        assert_eq!(limits.max_memory_bytes, 4096);
        assert_eq!(path, "a.pdf");
        assert!(parse(args(&["10", "2", "300", "a.pdf"])).is_none());
        assert!(parse(args(&["10", "two", "300", "4096", "a.pdf"])).is_none());
    }

    #[test]
    fn a_page_is_normalised_and_garbage_is_dropped() {
        assert_eq!(
            clean("  la \u{FB01}ducia è\u{00A0}cresciuta\n"),
            "la fiducia è cresciuta"
        );
        assert_eq!(
            clean("\u{8c}L\u{8c}À]Á]vÀ}]u]o\u{90}\u{9a}}v\u{89}\u{89}\u{8c}}À"),
            ""
        );
    }
}
