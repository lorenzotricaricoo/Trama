//! The child process that reads one PDF and answers on its standard output.
//!
//! The app's executable becomes this child when it is started with [`CHILD_FLAG`]: its
//! `main` calls [`run_child_if_asked`] before anything else, so no window, library,
//! setting or log file is opened. The child sets its own memory limit, reads the file
//! with `pdf_oxide`, reads the pages left with no text with the system's OCR ([`ocr`]),
//! writes one JSON [`Answer`] and exits. Before OCR it writes an [`Announce`] line, so the
//! parent gives it the time. A panic in the library is caught
//! and answered as [`ReadError::Damaged`]; what cannot be caught (a stack overflow, the
//! memory limit) ends the process, which the parent reads as [`ReadError::Unreadable`].

use std::ffi::OsString;
use std::io::{Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::time::{Duration, Instant};

use pdf_oxide::PdfDocument;
use unicode_normalization::UnicodeNormalization;

use super::checks::{plausible, structure_is_whole};
use super::memory::limit_own_memory;
use super::ocr;
use super::{Announce, Answer, OcrOutcome, Pages, ReadError, Result};

/// The first argument that makes the executable a PDF reader. The arguments that follow
/// are the limits and the file: `<max_file_bytes> <max_pages> <max_chars>
/// <max_memory_bytes> <max_ocr_pages> <ocr_page_ms> <path>`.
pub const CHILD_FLAG: &str = "--trama-read-pdf";

/// Exit code of a child started with arguments it does not understand.
const USAGE: i32 = 64;

/// The limits the child keeps to, from its arguments.
struct ChildLimits {
    max_file_bytes: u64,
    max_pages: usize,
    max_chars: usize,
    max_memory_bytes: u64,
    max_ocr_pages: usize,
    ocr_page_time: Duration,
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
        Ok(Ok(pages)) => Answer::Read(pages),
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
    let [
        max_file_bytes,
        max_pages,
        max_chars,
        max_memory_bytes,
        max_ocr_pages,
        ocr_page_ms,
        path,
    ]: [OsString; 7] = args.try_into().ok()?;
    let number = |arg: OsString| arg.into_string().ok()?.parse::<u64>().ok();
    let limits = ChildLimits {
        max_file_bytes: number(max_file_bytes)?,
        max_pages: usize::try_from(number(max_pages)?).ok()?,
        max_chars: usize::try_from(number(max_chars)?).ok()?,
        max_memory_bytes: number(max_memory_bytes)?,
        max_ocr_pages: usize::try_from(number(max_ocr_pages)?).ok()?,
        ocr_page_time: Duration::from_millis(number(ocr_page_ms)?),
    };
    Some((limits, path))
}

/// Reads the text of each page, normalised, then the pages with no text with OCR; an empty
/// string for a page with no text still.
fn read(path: &OsString, limits: &ChildLimits) -> Result<Pages> {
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
    // The library keeps its own copy: the system's renderer, for OCR, reads these bytes.
    let document = PdfDocument::from_bytes(bytes.clone()).map_err(|_| ReadError::Damaged)?;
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
    drop(document);
    let mut ocr_pages = Vec::new();
    let ocr = read_scans(&bytes, &mut pages, &mut ocr_pages, &mut chars, limits);
    Ok(Pages {
        pages,
        ocr_pages,
        ocr,
    })
}

/// Reads with OCR the pages that have no text, in order, up to the limits: their text
/// goes in `pages`, their numbers (from 1) in `ocr_pages`.
fn read_scans(
    bytes: &[u8],
    pages: &mut [String],
    ocr_pages: &mut Vec<usize>,
    chars: &mut usize,
    limits: &ChildLimits,
) -> OcrOutcome {
    let empty: Vec<usize> = (0..pages.len()).filter(|&i| pages[i].is_empty()).collect();
    if empty.is_empty() {
        return OcrOutcome::NotNeeded;
    }
    let Some(engine) = ocr::engine() else {
        return OcrOutcome::Unavailable;
    };
    let Some(document) = engine.open(bytes) else {
        return OcrOutcome::Failed;
    };
    let count = empty.len().min(limits.max_ocr_pages);
    if count == 0 {
        return OcrOutcome::Partial;
    }
    announce(count);
    let budget = limits
        .ocr_page_time
        .saturating_mul(u32::try_from(count).unwrap_or(u32::MAX));
    let started = Instant::now();
    let mut outcome = if count < empty.len() {
        OcrOutcome::Partial
    } else {
        OcrOutcome::Done
    };
    for (done, &index) in empty[..count].iter().enumerate() {
        // No page more when less than one page's time is left (the first always has its
        // own): past its deadline the parent stops the child, and every page read so far
        // is lost with it.
        if done > 0 && started.elapsed() + limits.ocr_page_time > budget {
            outcome = OcrOutcome::Partial;
            break;
        }
        let Some(text) = document.read_page(index) else {
            continue;
        };
        let text = clean(&text);
        let length = text.chars().count();
        if length == 0 {
            continue;
        }
        if *chars + length > limits.max_chars {
            outcome = OcrOutcome::Partial;
            break;
        }
        *chars += length;
        pages[index] = text;
        ocr_pages.push(index + 1);
    }
    outcome
}

/// Tells the parent, on a line of its own, how many pages are about to be read with OCR.
/// A parent that is gone is not this child's concern: it is about to be stopped anyway.
fn announce(pages: usize) {
    let Ok(mut line) = serde_json::to_vec(&Announce { ocr: pages }) else {
        return;
    };
    line.push(b'\n');
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(&line).and_then(|()| out.flush());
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
        let (limits, path) =
            parse(args(&["10", "2", "300", "4096", "5", "1500", "a.pdf"])).unwrap();
        assert_eq!(limits.max_file_bytes, 10);
        assert_eq!(limits.max_pages, 2);
        assert_eq!(limits.max_chars, 300);
        assert_eq!(limits.max_memory_bytes, 4096);
        assert_eq!(limits.max_ocr_pages, 5);
        assert_eq!(limits.ocr_page_time, Duration::from_millis(1500));
        assert_eq!(path, "a.pdf");
        assert!(parse(args(&["10", "2", "300", "4096", "a.pdf"])).is_none());
        assert!(parse(args(&["10", "two", "300", "4096", "5", "1500", "a.pdf"])).is_none());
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
