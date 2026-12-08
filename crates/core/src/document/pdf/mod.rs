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
//!
//! The pages left with no text (scans, or text that did not read as text) are then drawn
//! and read with the operating system's OCR, in the same child ([`ocr`]): on Windows only,
//! for now. Before it starts, the child says how many pages it will read, and the deadline
//! grows by [`Limits::ocr_page_time`] for each, up to [`Limits::max_ocr_pages`] pages.

mod checks;
mod child;
mod memory;
mod ocr;

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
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
    /// The numbers of the pages with no text (from 1): scanned pages that OCR could not
    /// read or did not get to, or pages with nothing written on them.
    pub empty_pages: Vec<usize>,
    /// The numbers of the pages (from 1) whose text was read with OCR, from an image of the
    /// page: it may have mistakes a text page does not.
    pub ocr_pages: Vec<usize>,
    /// What became of the pages the text reader found with no text.
    pub ocr: OcrOutcome,
}

/// What became of the pages with no text: whether OCR read them, and if not why.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OcrOutcome {
    /// Every page had text: there was nothing to read.
    NotNeeded,
    /// Every page with no text was read with OCR. Those where it found no text either are
    /// still in [`PdfText::empty_pages`].
    Done,
    /// Some pages with no text were not read: past [`Limits::max_ocr_pages`], out of time,
    /// or the text would have been longer than [`Limits::max_chars`].
    Partial,
    /// This computer has no OCR: the platform has none here (macOS and Linux for now), or
    /// Windows has no recogniser for any of the user's languages.
    Unavailable,
    /// The system's PDF renderer could not open the file, which the text reader could.
    Failed,
}

impl PdfText {
    /// How many pages the file has.
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }
}

/// What the child writes on its standard output, last: one JSON object.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Answer {
    /// The pages read.
    Read(Pages),
    /// A [`ReadError`] code.
    Error(String),
}

/// The pages a child read.
#[derive(Debug, Serialize, Deserialize)]
struct Pages {
    /// The text of each page, empty for a page with no text.
    pages: Vec<String>,
    /// The pages (from 1) whose text came from OCR.
    ocr_pages: Vec<usize>,
    /// What became of the pages with no text.
    ocr: OcrOutcome,
}

/// What the child writes on a line of its own before it starts OCR, so the parent gives it
/// the time: how many pages it is about to read.
#[derive(Debug, Serialize, Deserialize)]
struct Announce {
    ocr: usize,
}

/// The longest line an [`Announce`] takes; a longer first line is not one.
const ANNOUNCE_MAX: usize = 64;

/// Time for the child to answer after its last page of OCR.
const ANSWER_GRACE: Duration = Duration::from_secs(1);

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

/// Starts the child, waits for its answer and turns every ending into the pages read or a
/// code.
fn run_child(program: &Path, path: &Path, limits: Limits) -> Result<Pages> {
    let mut command = Command::new(program);
    command
        .arg(CHILD_FLAG)
        .arg(limits.max_file_bytes.to_string())
        .arg(limits.max_pages.to_string())
        .arg(limits.max_chars.to_string())
        .arg(limits.max_memory_bytes.to_string())
        .arg(limits.max_ocr_pages.to_string())
        .arg(limits.ocr_page_time.as_millis().to_string())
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
    // blocked, and at most `cap` bytes of it are kept. The thread also picks out the
    // announcement of OCR as soon as it arrives.
    let cap = answer_cap(limits);
    let overflowed = Arc::new(AtomicBool::new(false));
    let announced = Arc::new(AtomicUsize::new(NOT_ANNOUNCED));
    let Some(stdout) = child.stdout.take() else {
        stop(&mut child);
        return Err(ReadError::Unreadable);
    };
    let reader = {
        let overflowed = Arc::clone(&overflowed);
        let announced = Arc::clone(&announced);
        std::thread::spawn(move || {
            let read = read_answer(stdout.take(cap + 1), &announced);
            if read.as_ref().is_ok_and(|answer| answer.len() as u64 > cap) {
                overflowed.store(true, Ordering::SeqCst);
            }
            read
        })
    };

    let mut deadline = limits.deadline;
    let mut extended = false;
    let status = loop {
        if overflowed.load(Ordering::SeqCst) {
            stop(&mut child);
            let _ = reader.join();
            return Err(ReadError::Unreadable);
        }
        let pages = announced.load(Ordering::SeqCst);
        if !extended && pages != NOT_ANNOUNCED {
            // The time for OCR runs from the announcement, and only for the pages the
            // limits allow, whatever number the child wrote. It never shortens the deadline.
            extended = true;
            let pages = u32::try_from(pages.min(limits.max_ocr_pages)).unwrap_or(u32::MAX);
            let ocr = limits.ocr_page_time.saturating_mul(pages);
            deadline = deadline.max(started.elapsed() + ocr + ANSWER_GRACE);
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() >= deadline => {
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
        Ok(Answer::Read(pages)) => Ok(pages),
        Ok(Answer::Error(code)) => {
            Err(ReadError::from_code(&code).unwrap_or(ReadError::Unreadable))
        }
        Err(_) => Err(ReadError::Unreadable),
    }
}

/// The value of `announced` until the child has announced OCR.
const NOT_ANNOUNCED: usize = usize::MAX;

/// Reads the child's output to its end. A first line that is an [`Announce`] is stored in
/// `announced` as soon as it arrives, and is not part of the answer.
fn read_answer(mut out: impl Read, announced: &AtomicUsize) -> std::io::Result<Vec<u8>> {
    let mut answer = Vec::new();
    let mut first_line = true;
    let mut chunk = [0u8; 8192];
    loop {
        let read = out.read(&mut chunk)?;
        if read == 0 {
            return Ok(answer);
        }
        answer.extend_from_slice(&chunk[..read]);
        if first_line {
            if let Some(end) = memchr::memchr(b'\n', &answer) {
                first_line = false;
                if let Ok(announce) = serde_json::from_slice::<Announce>(&answer[..end]) {
                    announced.store(announce.ocr.min(NOT_ANNOUNCED - 1), Ordering::SeqCst);
                    answer.drain(..=end);
                }
            } else if answer.len() > ANNOUNCE_MAX {
                first_line = false;
            }
        }
    }
}

/// The most bytes of answer a child may write for these limits: every character in four
/// bytes of UTF-8, which also covers the two bytes of an escaped newline, and room for the
/// JSON around the pages, the numbers of the pages read with OCR and the announcement.
fn answer_cap(limits: Limits) -> u64 {
    let pages = u64::try_from(limits.max_pages).unwrap_or(u64::MAX);
    let chars = u64::try_from(limits.max_chars).unwrap_or(u64::MAX);
    chars
        .saturating_mul(4)
        .saturating_add(pages.saturating_mul(16))
        .saturating_add(1024)
}

/// Stops the child and waits for it, so it does not outlive the reading.
fn stop(child: &mut std::process::Child) {
    let _ = child.kill();
    let _ = child.wait();
}

/// Puts the pages together: each paragraph of a page a block, and where each page starts.
fn assemble(read: Pages, max_chars: usize) -> Result<PdfText> {
    let mut text = DocumentText::new();
    let mut chars = 0;
    let mut starts = Vec::with_capacity(read.pages.len());
    let mut empty_pages = Vec::new();
    let mut ocr_pages = Vec::new();
    for (index, page) in read.pages.iter().enumerate() {
        let first_block = text.blocks.len();
        for paragraph in page.split("\n\n") {
            text.push_block(paragraph, &mut chars, max_chars)?;
        }
        match text.blocks.get(first_block) {
            Some(&start) => {
                starts.push(start);
                if read.ocr_pages.contains(&(index + 1)) {
                    ocr_pages.push(index + 1);
                }
            }
            None => {
                starts.push(chars);
                empty_pages.push(index + 1);
            }
        }
    }
    if text.text.is_empty() {
        // Pages that could only be read from their image, and nothing to read them with:
        // the file is not empty, this computer cannot read it.
        return Err(if read.ocr == OcrOutcome::Unavailable {
            ReadError::NoOcr
        } else {
            ReadError::NoText
        });
    }
    Ok(PdfText {
        text,
        pages: starts,
        empty_pages,
        ocr_pages,
        ocr: read.ocr,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pages(texts: &[&str]) -> Pages {
        Pages {
            pages: texts.iter().map(|text| text.to_string()).collect(),
            ocr_pages: Vec::new(),
            ocr: OcrOutcome::NotNeeded,
        }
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
    fn pages_read_with_ocr_are_named_when_they_have_text() {
        let read = Pages {
            // A child that names an empty page, or one past the end, is not believed.
            ocr_pages: vec![2, 3, 9],
            ocr: OcrOutcome::Done,
            ..pages(&["Verbale", "Scansione letta", ""])
        };
        let read = assemble(read, 1000).unwrap();
        assert_eq!(read.ocr_pages, [2]);
        assert_eq!(read.empty_pages, [3]);
        assert_eq!(read.ocr, OcrOutcome::Done);
    }

    #[test]
    fn no_page_with_text_is_no_text() {
        assert_eq!(assemble(pages(&["", " \n"]), 1000), Err(ReadError::NoText));
        assert_eq!(assemble(pages(&[]), 1000), Err(ReadError::NoText));
    }

    #[test]
    fn no_text_and_no_ocr_on_this_computer_says_so() {
        let mut read = pages(&["", ""]);
        read.ocr = OcrOutcome::Unavailable;
        assert_eq!(assemble(read, 1000), Err(ReadError::NoOcr));
        // With some text read, the pages left empty do not refuse the file.
        let mut read = pages(&["Verbale", ""]);
        read.ocr = OcrOutcome::Unavailable;
        assert_eq!(assemble(read, 1000).unwrap().empty_pages, [2]);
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
        let written = serde_json::to_string(&Answer::Read(Pages {
            ocr_pages: vec![2],
            ocr: OcrOutcome::Partial,
            ..pages(&["perché", "letta"])
        }))
        .unwrap();
        assert_eq!(
            written,
            r#"{"read":{"pages":["perché","letta"],"ocr_pages":[2],"ocr":"partial"}}"#
        );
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

    #[test]
    fn the_announcement_is_picked_out_of_the_answer() {
        let announced = AtomicUsize::new(NOT_ANNOUNCED);
        let out = b"{\"ocr\":3}\n{\"error\":\"damaged\"}".as_slice();
        assert_eq!(
            read_answer(out, &announced).unwrap(),
            br#"{"error":"damaged"}"#
        );
        assert_eq!(announced.load(Ordering::SeqCst), 3);

        // An answer with no announcement is left whole, and so is a first line that is not
        // one.
        let announced = AtomicUsize::new(NOT_ANNOUNCED);
        let out = br#"{"error":"damaged"}"#.as_slice();
        assert_eq!(read_answer(out, &announced).unwrap(), out);
        let out = b"{\"pages\":1}\n{}".as_slice();
        assert_eq!(read_answer(out, &announced).unwrap(), out);
        assert_eq!(announced.load(Ordering::SeqCst), NOT_ANNOUNCED);
    }
}
