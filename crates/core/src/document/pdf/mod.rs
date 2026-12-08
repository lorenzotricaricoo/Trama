//! PDF files (`.pdf`).
//!
//! A PDF is read by `pdf_oxide`, chosen by a spike on generated samples (the PDF reader
//! ADR), in a **child process**: the same executable started with [`CHILD_FLAG`], which
//! reads one file and answers on its standard output ([`child`]). A parser of hostile files
//! can crash, loop or overflow its stack; in a child that is an error code here, never the
//! end of the app. The child keeps to a memory limit it sets on itself first ([`memory`]);
//! this side waits for it with a deadline, reads at most a bounded answer, and stops it
//! when either is passed.
//!
//! The library's own judgement is not trusted where the spike found it wrong, so the child
//! decides three things itself ([`checks`]): a file with a password that the empty one does
//! not open is [`ReadError::Encrypted`] (one with an owner password alone, which anyone can
//! read, is read); a file with no end or no valid cross-reference is
//! [`ReadError::Damaged`], even when the library would have rebuilt it into pages of
//! nonsense; and a page whose text does not read as text (glyph codes from a font with no
//! map to letters) counts as a page with no text.
//!
//! The text is normalised to Unicode NFKC (a ligature "ﬁ" becomes "fi"). A word broken with
//! a hyphen at the end of a line is left as it is: joining it would also join "Jean-Luc".
//! Nothing of the file, and no message of the library, leaves this module: only codes.

mod checks;
mod child;
mod memory;

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

pub use child::{CHILD_FLAG, run_child_if_asked};
pub use memory::limit_own_memory;

use super::{DocumentText, Limits, ReadError, Result};

/// The text of a PDF, page by page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfText {
    /// The text; each paragraph of a page is a block.
    pub text: DocumentText,
    /// Where each page starts in [`DocumentText::text`], in characters, one per page in
    /// order. A page with no text starts where the text read so far ends.
    pub pages: Vec<usize>,
    /// The numbers of the pages with no text (from 1), for example scanned pages.
    pub empty_pages: Vec<usize>,
}

impl PdfText {
    /// How many pages the file has.
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }
}

/// What the child writes on its standard output: one JSON object.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Answer {
    /// The text of each page, empty for a page with no text.
    Pages(Vec<String>),
    /// A [`ReadError`] code.
    Error(String),
}

/// How often the child is looked at while it runs.
const POLL: Duration = Duration::from_millis(5);

/// Windows: start the child without a console window, even from a console build.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Reads the PDF at `path` in a child process started from `program`, the executable that
/// answers [`CHILD_FLAG`] through [`run_child_if_asked`] (the app's own, in the app).
pub fn read_file(program: &Path, path: &Path, limits: Limits) -> Result<PdfText> {
    let size = std::fs::metadata(path)
        .map_err(|_| ReadError::Unreadable)?
        .len();
    if size > limits.max_file_bytes {
        return Err(ReadError::TooLarge);
    }
    let pages = run_child(program, path, limits)?;
    assemble(pages, limits.max_chars)
}

/// Starts the child, waits for its answer and turns every ending into a page list or a
/// code.
fn run_child(program: &Path, path: &Path, limits: Limits) -> Result<Vec<String>> {
    let mut command = Command::new(program);
    command
        .arg(CHILD_FLAG)
        .arg(limits.max_file_bytes.to_string())
        .arg(limits.max_pages.to_string())
        .arg(limits.max_chars.to_string())
        .arg(limits.max_memory_bytes.to_string())
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        // The library's messages and a crash's report are not the app's to show or log.
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let started = Instant::now();
    let mut child = command.spawn().map_err(|_| ReadError::Unreadable)?;

    // The answer is read on a thread, so a child that writes more than a pipe holds is not
    // blocked, and at most `cap` bytes of it are kept.
    let cap = answer_cap(limits);
    let overflowed = Arc::new(AtomicBool::new(false));
    let Some(stdout) = child.stdout.take() else {
        stop(&mut child);
        return Err(ReadError::Unreadable);
    };
    let reader = {
        let overflowed = Arc::clone(&overflowed);
        std::thread::spawn(move || {
            let mut answer = Vec::new();
            let read = stdout.take(cap + 1).read_to_end(&mut answer);
            if answer.len() as u64 > cap {
                overflowed.store(true, Ordering::SeqCst);
            }
            read.map(|_| answer)
        })
    };

    let status = loop {
        if overflowed.load(Ordering::SeqCst) {
            stop(&mut child);
            let _ = reader.join();
            return Err(ReadError::Unreadable);
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() >= limits.deadline => {
                stop(&mut child);
                let _ = reader.join();
                return Err(ReadError::TimedOut);
            }
            Ok(None) => std::thread::sleep(POLL),
            Err(_) => {
                stop(&mut child);
                let _ = reader.join();
                return Err(ReadError::Unreadable);
            }
        }
    };
    let answer = match reader.join() {
        Ok(Ok(answer)) if !overflowed.load(Ordering::SeqCst) => answer,
        _ => return Err(ReadError::Unreadable),
    };
    // A crash, a stack overflow or the memory limit: the child ends without success.
    if !status.success() {
        return Err(ReadError::Unreadable);
    }
    match serde_json::from_slice::<Answer>(&answer) {
        Ok(Answer::Pages(pages)) => Ok(pages),
        Ok(Answer::Error(code)) => {
            Err(ReadError::from_code(&code).unwrap_or(ReadError::Unreadable))
        }
        Err(_) => Err(ReadError::Unreadable),
    }
}

/// The most bytes of answer a child may write for these limits: every character in four
/// bytes of UTF-8, which also covers the two bytes of an escaped newline, and room for the
/// JSON around the pages.
fn answer_cap(limits: Limits) -> u64 {
    let pages = u64::try_from(limits.max_pages).unwrap_or(u64::MAX);
    let chars = u64::try_from(limits.max_chars).unwrap_or(u64::MAX);
    chars
        .saturating_mul(4)
        .saturating_add(pages.saturating_mul(8))
        .saturating_add(1024)
}

/// Stops the child and waits for it, so it does not outlive the reading.
fn stop(child: &mut std::process::Child) {
    let _ = child.kill();
    let _ = child.wait();
}

/// Puts the pages together: each paragraph of a page a block, and where each page starts.
fn assemble(pages: Vec<String>, max_chars: usize) -> Result<PdfText> {
    let mut text = DocumentText::new();
    let mut chars = 0;
    let mut starts = Vec::with_capacity(pages.len());
    let mut empty_pages = Vec::new();
    for (index, page) in pages.iter().enumerate() {
        let first_block = text.blocks.len();
        for paragraph in page.split("\n\n") {
            text.push_block(paragraph, &mut chars, max_chars)?;
        }
        match text.blocks.get(first_block) {
            Some(&start) => starts.push(start),
            None => {
                starts.push(chars);
                empty_pages.push(index + 1);
            }
        }
    }
    if text.text.is_empty() {
        return Err(ReadError::NoText);
    }
    Ok(PdfText {
        text,
        pages: starts,
        empty_pages,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pages(texts: &[&str]) -> Vec<String> {
        texts.iter().map(|text| text.to_string()).collect()
    }

    #[test]
    fn pages_become_blocks_and_their_starts_are_kept() {
        let read = assemble(
            pages(&["Verbale\n\nPresenti: Marta", "", "Azioni decise"]),
            1000,
        )
        .unwrap();
        assert_eq!(
            read.text.text,
            "Verbale\n\nPresenti: Marta\n\nAzioni decise"
        );
        assert_eq!(read.text.blocks.len(), 3);
        assert_eq!(read.page_count(), 3);
        assert_eq!(read.empty_pages, [2]);
        let at = |start: usize| -> String { read.text.text.chars().skip(start).take(6).collect() };
        assert_eq!(at(read.pages[0]), "Verbal");
        assert_eq!(at(read.pages[2]), "Azioni");
        // The empty page starts where the text read before it ends.
        assert_eq!(read.pages[1], "Verbale\n\nPresenti: Marta".chars().count());
    }

    #[test]
    fn no_page_with_text_is_no_text() {
        assert_eq!(assemble(pages(&["", " \n"]), 1000), Err(ReadError::NoText));
        assert_eq!(assemble(Vec::new(), 1000), Err(ReadError::NoText));
    }

    #[test]
    fn too_much_text_is_too_long() {
        assert_eq!(
            assemble(pages(&["parola ".repeat(100).as_str()]), 300),
            Err(ReadError::TooLong)
        );
    }

    #[test]
    fn the_answer_reads_back_as_it_was_written() {
        let written = serde_json::to_string(&Answer::Pages(pages(&["perché", ""]))).unwrap();
        assert_eq!(written, r#"{"pages":["perché",""]}"#);
        let written = serde_json::to_string(&Answer::Error("encrypted".into())).unwrap();
        assert_eq!(written, r#"{"error":"encrypted"}"#);
        for error in [
            ReadError::Encrypted,
            ReadError::TimedOut,
            ReadError::Unreadable,
        ] {
            assert_eq!(ReadError::from_code(error.as_str()), Some(error));
        }
        assert_eq!(ReadError::from_code("whatever"), None);
    }
}
