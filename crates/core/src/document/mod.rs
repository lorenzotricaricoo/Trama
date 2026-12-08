//! Reading the text out of a document someone else wrote (#433).
//!
//! A reader turns the bytes of a file into [`DocumentText`]: the text the curator, search
//! and citations work on, and where each block of it (a paragraph, a table row) starts, so
//! a citation can say where a passage is. A reader never trusts the file: every size it
//! reads, inflates or writes is bounded by [`Limits`], and anything it cannot read is a
//! [`ReadError`], a code the interface translates. Nothing of the file's text goes into an
//! error or a log.
//!
//! What a document becomes in the library (a note, or a source of its own) is still to be
//! decided by the maintainer; this module only reads, so every answer can use it.

pub mod docx;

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
        }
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
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_part_bytes: 64 * 1024 * 1024,
            max_entries: 10_000,
            max_chars: 1_200_000,
        }
    }
}
