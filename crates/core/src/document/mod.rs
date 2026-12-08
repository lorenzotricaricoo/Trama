//! Reading the text out of a document someone else wrote (#433).
//!
//! A reader turns the bytes of a file into [`DocumentText`]: the text the curator, search
//! and citations work on, and where each block of it (a paragraph, a table row) starts, so
//! a citation can say where a passage is. A reader never trusts the file: every size it
//! reads, inflates or writes is bounded by [`Limits`], and anything it cannot read is a
//! [`ReadError`], a code the interface translates. Nothing of the file's text goes into an
//! error or a log.
//!
//! This module only reads. What a document is in the library (a source of its own kind,
//! #433) is the storage's business.

use std::time::Duration;

pub mod docx;
pub mod pdf;

/// The text read from a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentText {
    /// The blocks, separated by a blank line, as a note's paragraphs are.
    pub text: String,
    /// Where each block starts in [`DocumentText::text`], in characters (as the evidence
    /// of a note counts them), in order.
    pub blocks: Vec<usize>,
}

impl DocumentText {
    fn new() -> Self {
        Self {
            text: String::new(),
            blocks: Vec::new(),
        }
    }

    /// Adds a block, unless it is only blank. Fails when the text grows past `max_chars`.
    fn push_block(&mut self, block: &str, chars: &mut usize, max_chars: usize) -> Result<()> {
        let block = block.trim();
        if block.is_empty() {
            return Ok(());
        }
        if !self.text.is_empty() {
            self.text.push_str("\n\n");
            *chars += 2;
        }
        self.blocks.push(*chars);
        self.text.push_str(block);
        *chars += block.chars().count();
        if *chars > max_chars {
            return Err(ReadError::TooLong);
        }
        Ok(())
    }
}

/// Why a document could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadError {
    /// The file is not what its format says, or is damaged.
    Damaged,
    /// The file is protected by a password.
    Encrypted,
    /// A part of the file, once inflated, is larger than [`Limits::max_part_bytes`]: a
    /// document that large is far more likely an attack (a "zip bomb") than prose.
    TooLarge,
    /// The text is longer than [`Limits::max_chars`].
    TooLong,
    /// The file holds no text (for example only images).
    NoText,
    /// The file holds no text, only pages to read from their image, and this computer has
    /// no OCR to read them with ([`pdf::OcrOutcome::Unavailable`]).
    NoOcr,
    /// The reader stopped without an answer: it crashed, ran out of memory or gave an
    /// answer it should not have. Only a reader in a child process ([`pdf`]) can say it.
    Unreadable,
    /// The reader did not finish within [`Limits::deadline`] and was stopped.
    TimedOut,
}

impl ReadError {
    /// The code the interface translates.
    pub fn as_str(self) -> &'static str {
        match self {
            ReadError::Damaged => "damaged",
            ReadError::Encrypted => "encrypted",
            ReadError::TooLarge => "too_large",
            ReadError::TooLong => "too_long",
            ReadError::NoText => "no_text",
            ReadError::NoOcr => "no_ocr",
            ReadError::Unreadable => "unreadable",
            ReadError::TimedOut => "timed_out",
        }
    }

    /// The error whose code is `code`, as [`ReadError::as_str`] writes it.
    pub fn from_code(code: &str) -> Option<Self> {
        [
            ReadError::Damaged,
            ReadError::Encrypted,
            ReadError::TooLarge,
            ReadError::TooLong,
            ReadError::NoText,
            ReadError::NoOcr,
            ReadError::Unreadable,
            ReadError::TimedOut,
        ]
        .into_iter()
        .find(|error| error.as_str() == code)
    }
}

pub type Result<T> = std::result::Result<T, ReadError>;

/// The bounds a reader keeps to, whatever the file says about itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Most bytes inflated from one part of an archive.
    pub max_part_bytes: u64,
    /// Most entries in an archive.
    pub max_entries: usize,
    /// Most characters of text produced: about 400 pages of prose.
    pub max_chars: usize,
    /// Largest file read at all (PDF).
    pub max_file_bytes: u64,
    /// Most pages read (PDF).
    pub max_pages: usize,
    /// Most memory the reader's child process may use (PDF).
    pub max_memory_bytes: u64,
    /// Longest a reader's child process may take before it is stopped (PDF), not counting
    /// the pages it reads with OCR.
    pub deadline: Duration,
    /// Most pages with no text sent to the system's OCR (PDF); past them, the pages stay
    /// with no text.
    pub max_ocr_pages: usize,
    /// How much longer the child may take for each page it sends to OCR (PDF). The pages
    /// share it: a slow page may use the time a quick one left.
    pub ocr_page_time: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_part_bytes: 64 * 1024 * 1024,
            max_entries: 10_000,
            max_chars: 1_200_000,
            max_file_bytes: 50 * 1024 * 1024,
            max_pages: 400,
            // The spike read 160 pages in a quarter of a second and under 20 MB: these
            // leave room for a slow computer and a heavy file, and still stop a loop.
            max_memory_bytes: 1024 * 1024 * 1024,
            deadline: Duration::from_secs(30),
            // The OCR spike drew and read a scanned A4 page in 0.1–0.35 s and under 200 MB
            // on Windows: three seconds a page is ten times that, and fifty pages of scans
            // add at most two and a half minutes.
            max_ocr_pages: 50,
            ocr_page_time: Duration::from_secs(3),
        }
    }
}
