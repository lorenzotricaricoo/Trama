//! Importing Markdown and text files as notes (#433).
//!
//! Each `.md` or `.txt` file becomes a note: the title is the file name without the
//! extension, the text is the file's content as it is (only a byte order mark is left
//! out), and the note happened when the file was last modified. Files of another format,
//! not text, larger than [`MAX_FILE_BYTES`] or already imported are skipped, each with a
//! [`SkipReason`] the interface can explain.
//!
//! Text is read as UTF-8, or as UTF-16 when the file starts with its byte order mark (what
//! Notepad and other Windows tools write when asked for "Unicode"). Other encodings are
//! refused rather than guessed: a wrong guess writes wrong letters into the library, and
//! nobody would notice until the curator quoted them.
//!
//! A Word file (`.docx`) becomes a **document** (#433): its text is read with
//! [`crate::document::docx`], away from the main thread, within that module's limits and
//! [`MAX_DOCUMENT_BYTES`]; a copy of the file is kept in the library under
//! [`crate::storage::DOCUMENTS_DIR`]; the same file loaded again, found by the hash of its bytes, is a
//! duplicate whatever its name.
//!
//! A PDF (`.pdf`) becomes a document too: its original is kept first, then that copy is
//! read with [`crate::document::pdf`] in a child process started from the program the
//! caller names (the app's own executable), so the text, the hash and the kept file all
//! come from the same bytes even if the user's file changes meanwhile. Where each page
//! starts is stored with the text. Scanned pages are read with the system's OCR where
//! there is one; how many were ([`Imported::ocr_pages`]) and how many stayed with no text
//! ([`Imported::empty_pages`]) is said in the import's result.
//!
//! A folder imports the Markdown, text, Word and PDF files inside it, subfolders included;
//! other files in it are left alone without a message, since a folder of notes often
//! holds images too.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use sha2::{Digest, Sha256};

use crate::document::{Limits, ReadError, docx, pdf};
use crate::jobs::{Runner, SharedLibrary, lock};
use crate::storage::{
    Id, Library, NewDocument, Source, SourceKind, StorageError, Timestamp, original_path,
    title_line,
};

/// Largest file imported, in bytes. A note this long is already far beyond what anyone
/// writes by hand; bigger files are likely exports or data, not notes.
pub const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;

/// Most files imported at once; the rest are skipped with [`SkipReason::TooMany`].
pub const MAX_FILES: usize = 1000;

/// Extensions of the files imported as notes, compared ignoring case: Markdown and plain
/// text. Both are the user's own writing and stay editable, so they become notes; the
/// formats someone else wrote (Word, PDF) become documents ([`DOCUMENT_EXTENSIONS`]).
pub const NOTE_EXTENSIONS: &[&str] = &["md", "markdown", "txt", "text"];

/// Extensions of the files imported as documents, compared ignoring case.
pub const DOCUMENT_EXTENSIONS: &[&str] = &["docx", "pdf"];

/// Largest document imported, in bytes: a Word file or a PDF with its pictures can be
/// large while its text is short. The text read is bounded on its own
/// ([`crate::document::Limits`]).
pub const MAX_DOCUMENT_BYTES: u64 = 50 * 1024 * 1024;

/// Files read and stored together: memory stays bounded however many files arrive.
const BATCH: usize = 32;

/// How deep a dropped folder is searched for files to import.
const MAX_DEPTH: usize = 16;

const UTF8_BOM: &[u8] = b"\xef\xbb\xbf";
const UTF16_LE_BOM: &[u8] = b"\xff\xfe";
const UTF16_BE_BOM: &[u8] = b"\xfe\xff";

/// Why a file was not imported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    /// Not one of the [`NOTE_EXTENSIONS`] nor [`DOCUMENT_EXTENSIONS`] (or not a file).
    Unsupported,
    /// Not text: not UTF-8, nor UTF-16 with a byte order mark, or holding NUL.
    NotText,
    /// Larger than [`MAX_FILE_BYTES`].
    TooLarge,
    /// A document larger than [`MAX_DOCUMENT_BYTES`].
    DocumentTooLarge,
    /// A document with more text than Trama reads at once.
    TooLong,
    /// A document protected by a password.
    Encrypted,
    /// A document with no text in it.
    NoText,
    /// A Word document that is damaged, or is not what its extension says.
    Damaged,
    /// A PDF that is damaged, or is not a PDF.
    PdfDamaged,
    /// A PDF with no text in it, only images of pages (a scan).
    PdfNoText,
    /// A PDF made only of scanned pages, on a computer with no OCR to read them.
    PdfNoOcr,
    /// The PDF reader stopped without an answer: it crashed or ran out of memory.
    PdfReaderFailed,
    /// The PDF reader took longer than it may and was stopped.
    PdfTimedOut,
    /// The file could not be read (missing, no permission).
    Unreadable,
    /// A note with the same title and text already exists.
    Duplicate,
    /// More than [`MAX_FILES`] files at once.
    TooMany,
}

impl SkipReason {
    /// The code the interface translates.
    pub fn as_str(self) -> &'static str {
        match self {
            SkipReason::Unsupported => "unsupported",
            SkipReason::NotText => "not_text",
            SkipReason::TooLarge => "too_large",
            SkipReason::DocumentTooLarge => "document_too_large",
            SkipReason::TooLong => "too_long",
            SkipReason::Encrypted => "encrypted",
            SkipReason::NoText => "no_text",
            SkipReason::Damaged => "damaged",
            SkipReason::PdfDamaged => "pdf_damaged",
            SkipReason::PdfNoText => "pdf_no_text",
            SkipReason::PdfNoOcr => "pdf_no_ocr",
            SkipReason::PdfReaderFailed => "pdf_reader_failed",
            SkipReason::PdfTimedOut => "pdf_timed_out",
            SkipReason::Unreadable => "unreadable",
            SkipReason::Duplicate => "duplicate",
            SkipReason::TooMany => "too_many",
        }
    }
}

/// A Markdown or text file read and ready to store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteFile {
    pub title: String,
    pub body: String,
    /// When the file was last modified; the note's `occurred_at`.
    pub modified_at: Timestamp,
}

/// A Word file or a PDF read and ready to store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentFile {
    pub title: String,
    pub text: String,
    /// Where each page starts in `text`, in characters, page 1 first; empty for a format
    /// without pages (Word).
    pub pages: Vec<usize>,
    /// How many pages stayed with no text in them (a PDF's scans OCR could not read).
    pub empty_pages: usize,
    /// How many pages had their text read with OCR from an image of the page (a PDF's).
    pub ocr_pages: usize,
    pub format: &'static str,
    pub file_name: String,
    pub file_bytes: u64,
    /// The hash of the bytes read, in lowercase hexadecimal.
    pub sha256: String,
    /// When the document was last saved, as its properties say, else when the file was
    /// last modified; the document's `occurred_at`.
    pub modified_at: Timestamp,
}

/// A document whose original is already kept in the library, under the id its source
/// gets once stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptDocument {
    pub id: Id,
    /// Where the copy is, relative to the library, with `/` ([`original_path`]).
    pub original: String,
    pub file: DocumentFile,
}

/// A file read and ready to store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadFile {
    Note(NoteFile),
    Document(KeptDocument),
}

/// A file that was imported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Imported {
    pub path: PathBuf,
    pub id: Id,
    pub title: String,
    /// A note, or a document.
    pub kind: SourceKind,
    /// How many pages of a PDF stayed with no text in them: the rest was imported.
    pub empty_pages: usize,
    /// How many pages of a PDF were read with OCR from their image, and may have mistakes.
    pub ocr_pages: usize,
}

/// A file that was skipped, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    pub path: PathBuf,
    pub reason: SkipReason,
}

/// What an import did, in the order the files were given.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub imported: Vec<Imported>,
    pub skipped: Vec<Skipped>,
}

fn has_extension(path: &Path, extensions: &[&str]) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            extensions
                .iter()
                .any(|known| ext.eq_ignore_ascii_case(known))
        })
}

/// Whether the path has one of the [`NOTE_EXTENSIONS`].
pub fn is_note_file(path: &Path) -> bool {
    has_extension(path, NOTE_EXTENSIONS)
}

/// Whether the path has one of the [`DOCUMENT_EXTENSIONS`].
pub fn is_document_file(path: &Path) -> bool {
    has_extension(path, DOCUMENT_EXTENSIONS)
}

fn is_pdf_file(path: &Path) -> bool {
    has_extension(path, &["pdf"])
}

fn is_importable(path: &Path) -> bool {
    is_note_file(path) || is_document_file(path)
}

fn is_hidden(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with('.'))
}

/// The files to import from what was dropped or chosen: files as they are, folders
/// replaced by the Markdown and text files inside them (sorted by path, hidden ones left
/// out). Paths given twice count once. Given files of another format are skipped here.
pub fn collect_files(paths: &[PathBuf]) -> (Vec<PathBuf>, Vec<Skipped>) {
    let mut files = Vec::new();
    let mut skipped = Vec::new();
    for path in paths {
        if path.is_dir() {
            let mut found = Vec::new();
            walk(path, 0, &mut found, &mut skipped);
            found.sort();
            files.extend(found);
        } else if is_importable(path) {
            files.push(path.clone());
        } else {
            skipped.push(Skipped {
                path: path.clone(),
                reason: SkipReason::Unsupported,
            });
        }
    }
    let mut seen = std::collections::HashSet::new();
    files.retain(|path| seen.insert(path.clone()));
    if files.len() > MAX_FILES {
        skipped.extend(files.split_off(MAX_FILES).into_iter().map(|path| Skipped {
            path,
            reason: SkipReason::TooMany,
        }));
    }
    (files, skipped)
}

/// Adds the Markdown and text files under `dir` to `found`. Symbolic links are left out: a
/// link named `.md` inside a dropped folder could point anywhere, and a link to a folder could
/// trap the walk in a loop. Files the user picks or drops themselves are read as given.
fn walk(dir: &Path, depth: usize, found: &mut Vec<PathBuf>, skipped: &mut Vec<Skipped>) {
    let Some(entries) = (depth <= MAX_DEPTH)
        .then(|| fs::read_dir(dir).ok())
        .flatten()
    else {
        skipped.push(Skipped {
            path: dir.to_owned(),
            reason: SkipReason::Unreadable,
        });
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if is_hidden(&path) {
            continue;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            walk(&path, depth + 1, found, skipped);
        } else if is_importable(&path) {
            found.push(path);
        }
    }
}

/// The title of a note imported from `path`: the file name without its extension, as a
/// [`title_line`].
pub fn title_of(path: &Path) -> String {
    let stem = path
        .file_stem()
        .map(|stem| stem.to_string_lossy())
        .unwrap_or_default();
    title_line(&stem)
}

/// Reads a Markdown or text file to import.
pub fn read_note_file(path: &Path) -> Result<NoteFile, SkipReason> {
    if !is_note_file(path) {
        return Err(SkipReason::Unsupported);
    }
    let file = fs::File::open(path).map_err(|_| SkipReason::Unreadable)?;
    let metadata = file.metadata().map_err(|_| SkipReason::Unreadable)?;
    if !metadata.is_file() {
        return Err(SkipReason::Unsupported);
    }
    if metadata.len() > MAX_FILE_BYTES {
        return Err(SkipReason::TooLarge);
    }
    // The size may change while reading: never read more than the limit allows.
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| SkipReason::Unreadable)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(SkipReason::TooLarge);
    }
    let body = decode_text(bytes)?;
    Ok(NoteFile {
        title: title_of(path),
        body,
        modified_at: modified_at(&metadata),
    })
}

fn modified_at(metadata: &fs::Metadata) -> Timestamp {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .and_then(|since| Timestamp::try_from(since.as_millis()).ok())
        .unwrap_or_else(now)
}

/// The bytes of a document file, at most [`MAX_DOCUMENT_BYTES`], and its metadata.
fn read_document_bytes(path: &Path) -> Result<(Vec<u8>, fs::Metadata), SkipReason> {
    let file = fs::File::open(path).map_err(|_| SkipReason::Unreadable)?;
    let metadata = file.metadata().map_err(|_| SkipReason::Unreadable)?;
    if !metadata.is_file() {
        return Err(SkipReason::Unsupported);
    }
    if metadata.len() > MAX_DOCUMENT_BYTES {
        return Err(SkipReason::DocumentTooLarge);
    }
    let mut bytes = Vec::new();
    file.take(MAX_DOCUMENT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| SkipReason::Unreadable)?;
    if bytes.len() as u64 > MAX_DOCUMENT_BYTES {
        return Err(SkipReason::DocumentTooLarge);
    }
    Ok((bytes, metadata))
}

/// The facts of a document file read as `bytes`, with no text yet.
fn document_file(
    path: &Path,
    format: &'static str,
    bytes: &[u8],
    modified_at: Timestamp,
) -> DocumentFile {
    DocumentFile {
        title: title_of(path),
        text: String::new(),
        pages: Vec::new(),
        empty_pages: 0,
        ocr_pages: 0,
        format,
        file_name: path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        file_bytes: bytes.len() as u64,
        sha256: Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect(),
        modified_at,
    }
}

/// Reads a Word file to import: its text, its size and the hash of its bytes, with the
/// bytes themselves, which become the kept original ([`keep_original`]).
pub fn read_document_file(path: &Path) -> Result<(DocumentFile, Vec<u8>), SkipReason> {
    if !is_document_file(path) || is_pdf_file(path) {
        return Err(SkipReason::Unsupported);
    }
    let (bytes, metadata) = read_document_bytes(path)?;
    let read = docx::read(&bytes).map_err(|err| match err {
        ReadError::Damaged => SkipReason::Damaged,
        ReadError::Encrypted => SkipReason::Encrypted,
        // A part that inflates past its bound is a document too big to read.
        ReadError::TooLarge | ReadError::TooLong => SkipReason::TooLong,
        ReadError::NoText => SkipReason::NoText,
        // Only the PDF reader says these; the Word reader never does.
        ReadError::Unreadable | ReadError::TimedOut | ReadError::NoOcr => SkipReason::Unreadable,
    })?;
    // The date the document's properties give, else the file's.
    let written_at = docx::written_at(&bytes).unwrap_or_else(|| modified_at(&metadata));
    let mut file = document_file(path, "docx", &bytes, written_at);
    file.text = read.text;
    Ok((file, bytes))
}

/// Why a PDF the reader refused is skipped.
fn pdf_skip_reason(err: ReadError) -> SkipReason {
    match err {
        ReadError::Damaged => SkipReason::PdfDamaged,
        ReadError::Encrypted => SkipReason::Encrypted,
        ReadError::TooLarge => SkipReason::DocumentTooLarge,
        ReadError::TooLong => SkipReason::TooLong,
        ReadError::NoText => SkipReason::PdfNoText,
        ReadError::NoOcr => SkipReason::PdfNoOcr,
        ReadError::Unreadable => SkipReason::PdfReaderFailed,
        ReadError::TimedOut => SkipReason::PdfTimedOut,
    }
}

/// Reads a PDF to import. Its bytes are hashed and kept in the library at `root` first;
/// then the reader started from `pdf_reader` reads that kept copy, so the text comes from
/// the very bytes whose hash is stored, whatever happens to the user's file meanwhile. A
/// PDF the reader refuses takes its copy away.
fn read_pdf_file(
    root: &Path,
    path: &Path,
    pdf_reader: &Path,
) -> Result<Result<ReadFile, SkipReason>, StorageError> {
    let (bytes, metadata) = match read_document_bytes(path) {
        Ok(read) => read,
        Err(reason) => return Ok(Err(reason)),
    };
    let file = document_file(path, "pdf", &bytes, modified_at(&metadata));
    let mut kept = keep_original(root, file, &bytes)?;
    drop(bytes);
    let limits = Limits {
        max_file_bytes: MAX_DOCUMENT_BYTES,
        ..Limits::default()
    };
    match pdf::read_file(pdf_reader, &root.join(&kept.original), limits) {
        Ok(read) => {
            kept.file.text = read.text.text;
            kept.file.pages = read.pages;
            kept.file.empty_pages = read.empty_pages.len();
            kept.file.ocr_pages = read.ocr_pages.len();
            Ok(Ok(ReadFile::Document(kept)))
        }
        Err(err) => {
            discard(root, &ReadFile::Document(kept));
            Ok(Err(pdf_skip_reason(err)))
        }
    }
}

/// Writes the bytes a document was read from into the library at `root`, under a new id,
/// before the library is held: the kept original is the very bytes whose text and hash
/// are stored, even if the file changes on disk meanwhile, and the library is not held
/// while up to [`MAX_DOCUMENT_BYTES`] are written. A crash before the document is stored
/// leaves a copy no source points to, never a document without its file.
fn keep_original(root: &Path, file: DocumentFile, bytes: &[u8]) -> std::io::Result<KeptDocument> {
    let id = crate::storage::new_id();
    let original = original_path(id, file.format);
    let folder = document_folder(root, id);
    fs::create_dir_all(&folder)?;
    if let Err(err) = fs::write(root.join(&original), bytes) {
        let _ = fs::remove_dir_all(&folder);
        return Err(err);
    }
    Ok(KeptDocument { id, original, file })
}

fn document_folder(root: &Path, id: Id) -> PathBuf {
    root.join(Library::document_dir(id))
}

/// Reads a file to import; a document's original is kept in the library at `root` at
/// once. A failure to write that copy fails the import, as a failure of the library does.
fn read_file(
    root: &Path,
    path: &Path,
    pdf_reader: &Path,
) -> Result<Result<ReadFile, SkipReason>, StorageError> {
    if !is_document_file(path) {
        return Ok(read_note_file(path).map(ReadFile::Note));
    }
    if is_pdf_file(path) {
        return read_pdf_file(root, path, pdf_reader);
    }
    match read_document_file(path) {
        Ok((file, bytes)) => Ok(Ok(ReadFile::Document(keep_original(root, file, &bytes)?))),
        Err(reason) => Ok(Err(reason)),
    }
}

/// Removes the kept original of a document that was not stored.
fn discard(root: &Path, file: &ReadFile) {
    if let ReadFile::Document(document) = file {
        // Best effort: a copy left behind holds nothing the library points to.
        let _ = fs::remove_dir_all(document_folder(root, document.id));
    }
}

/// Stores a file read into `library`: a document's original is already in the library
/// ([`keep_original`]), only its rows are written here, with where its pages start.
fn store_file(library: &mut Library, file: &ReadFile) -> Result<Option<Source>, StorageError> {
    let document = match file {
        ReadFile::Note(note) => {
            return library.import_note(&note.title, &note.body, note.modified_at);
        }
        ReadFile::Document(document) => document,
    };
    let stored = library.import_document(&NewDocument {
        id: document.id,
        title: &document.file.title,
        text: &document.file.text,
        format: document.file.format,
        file_name: &document.file.file_name,
        file_bytes: document.file.file_bytes,
        sha256: &document.file.sha256,
        original_path: Some(&document.original),
        occurred_at: document.file.modified_at,
    })?;
    if let Some(source) = &stored
        && !document.file.pages.is_empty()
        && let Some(version) = library.current_version(source.id)?
    {
        library.set_document_pages(version.id, &document.file.pages)?;
    }
    Ok(stored)
}

/// The text of a file's bytes, without its byte order mark: UTF-16 when it starts with a
/// UTF-16 byte order mark, UTF-8 otherwise. Fails with [`SkipReason::NotText`] when the
/// bytes are not valid in that encoding, or hold NUL: valid UTF-8 can still be binary
/// data, and text never holds NUL.
pub fn decode_text(bytes: Vec<u8>) -> Result<String, SkipReason> {
    let text = if let Some(units) = bytes.strip_prefix(UTF16_LE_BOM) {
        utf16(units, u16::from_le_bytes)?
    } else if let Some(units) = bytes.strip_prefix(UTF16_BE_BOM) {
        utf16(units, u16::from_be_bytes)?
    } else {
        let utf8 = bytes.strip_prefix(UTF8_BOM).unwrap_or(&bytes);
        String::from_utf8(utf8.to_vec()).map_err(|_| SkipReason::NotText)?
    };
    if text.contains('\0') {
        return Err(SkipReason::NotText);
    }
    Ok(text)
}

/// UTF-16 in the given byte order; an odd byte at the end or a lone surrogate is not text.
fn utf16(bytes: &[u8], unit: fn([u8; 2]) -> u16) -> Result<String, SkipReason> {
    let pairs = bytes.chunks_exact(2);
    if !pairs.remainder().is_empty() {
        return Err(SkipReason::NotText);
    }
    char::decode_utf16(pairs.map(|pair| unit([pair[0], pair[1]])))
        .collect::<Result<String, _>>()
        .map_err(|_| SkipReason::NotText)
}

fn now() -> Timestamp {
    std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|since| Timestamp::try_from(since.as_millis()).ok())
        .unwrap_or_default()
}

/// Imports the files and folders in `paths` as notes and documents into the shared
/// library. A PDF is read in a child process started from `pdf_reader`, an executable
/// whose `main` calls [`pdf::run_child_if_asked`] first: in the app, its own.
///
/// Files are read without holding the library, a batch at a time, and each batch is
/// stored while holding it, so other work on the library goes on during a long import.
/// Fails only if the library itself fails; problems with single files are reported in
/// [`ImportReport::skipped`].
pub fn import_files(
    paths: &[PathBuf],
    library: &SharedLibrary,
    pdf_reader: &Path,
) -> Result<ImportReport, StorageError> {
    let root = lock(library).root().to_owned();
    import_with(&root, paths, pdf_reader, |files| {
        store_all(&mut lock(library), files)
    })
}

/// Queues the curation of every note an import stored. Imported notes are sealed, so the
/// curator reads them right away (ADR 0009). A note whose curation cannot be queued is
/// logged and left as it is: the import itself already succeeded.
pub fn queue_curations(runner: &Runner, report: &ImportReport) {
    for note in &report.imported {
        if crate::curator::job::enqueue(runner, note.id).is_err() {
            crate::diagnostic!("WARN", "cannot queue the curation of note {}", note.id);
        }
    }
}

/// Test support, not used by the app: like [`import_files`], storing the files into an
/// open library.
#[doc(hidden)]
pub fn import_into(
    library: &mut Library,
    paths: &[PathBuf],
    pdf_reader: &Path,
) -> Result<ImportReport, StorageError> {
    let root = library.root().to_owned();
    import_with(&root, paths, pdf_reader, |files| store_all(library, files))
}

/// Stores the files in order, stopping at the first failure: one result per file tried.
fn store_all(
    library: &mut Library,
    files: &[ReadFile],
) -> Vec<Result<Option<Source>, StorageError>> {
    let mut stored = Vec::with_capacity(files.len());
    for file in files {
        let result = store_file(library, file);
        let failed = result.is_err();
        stored.push(result);
        if failed {
            break;
        }
    }
    stored
}

fn import_with(
    root: &Path,
    paths: &[PathBuf],
    pdf_reader: &Path,
    mut store: impl FnMut(&[ReadFile]) -> Vec<Result<Option<Source>, StorageError>>,
) -> Result<ImportReport, StorageError> {
    let (files, mut skipped) = collect_files(paths);
    let mut report = ImportReport::default();
    for chunk in files.chunks(BATCH) {
        let mut read = Vec::with_capacity(chunk.len());
        let mut read_paths = Vec::with_capacity(chunk.len());
        for path in chunk {
            let file = match read_file(root, path, pdf_reader) {
                Ok(file) => file,
                Err(err) => {
                    read.iter().for_each(|file| discard(root, file));
                    return Err(err);
                }
            };
            match file {
                Ok(file) => {
                    read.push(file);
                    read_paths.push(path.clone());
                }
                Err(reason) => skipped.push(Skipped {
                    path: path.clone(),
                    reason,
                }),
            }
        }
        let stored = store(&read);
        // A kept original stays only with the document stored with it: a duplicate, a
        // failure and the files after a failure take theirs away.
        for (index, file) in read.iter().enumerate() {
            if !matches!(stored.get(index), Some(Ok(Some(_)))) {
                discard(root, file);
            }
        }
        for ((path, file), stored) in read_paths.into_iter().zip(&read).zip(stored) {
            match stored? {
                Some(source) => {
                    let (empty_pages, ocr_pages) = match file {
                        ReadFile::Document(document) => {
                            (document.file.empty_pages, document.file.ocr_pages)
                        }
                        ReadFile::Note(_) => (0, 0),
                    };
                    report.imported.push(Imported {
                        path,
                        id: source.id,
                        title: source.title,
                        kind: source.kind,
                        empty_pages,
                        ocr_pages,
                    });
                }
                None => skipped.push(Skipped {
                    path,
                    reason: SkipReason::Duplicate,
                }),
            }
        }
    }
    report.skipped = skipped;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::MAX_TITLE_CHARS;

    #[test]
    fn a_title_from_a_long_file_name_is_cut_without_a_space_at_the_end() {
        let name = format!("{} next.md", "è".repeat(MAX_TITLE_CHARS - 1));
        assert_eq!(title_of(Path::new(&name)), "è".repeat(MAX_TITLE_CHARS - 1));
    }

    fn utf16_bytes(bom: [u8; 2], text: &str, unit: fn(u16) -> [u8; 2]) -> Vec<u8> {
        let mut bytes = bom.to_vec();
        bytes.extend(text.encode_utf16().flat_map(unit));
        bytes
    }

    #[test]
    fn text_is_read_as_utf8_or_utf16_with_its_byte_order_mark() {
        let text = "Perché sì: 🎯 entro venerdì";
        assert_eq!(decode_text(text.into()).unwrap(), text);
        assert_eq!(
            decode_text([UTF8_BOM, text.as_bytes()].concat()).unwrap(),
            text
        );
        let le = utf16_bytes([0xff, 0xfe], text, u16::to_le_bytes);
        assert_eq!(decode_text(le).unwrap(), text);
        let be = utf16_bytes([0xfe, 0xff], text, u16::to_be_bytes);
        assert_eq!(decode_text(be).unwrap(), text);
    }

    #[test]
    fn bytes_that_are_not_text_in_their_encoding_are_refused() {
        // Latin-1 is not guessed.
        assert_eq!(decode_text(b"perch\xe9".to_vec()), Err(SkipReason::NotText));
        // NUL in UTF-8 and in UTF-16.
        assert_eq!(decode_text(b"a\0b".to_vec()), Err(SkipReason::NotText));
        let nul = utf16_bytes([0xff, 0xfe], "a\0b", u16::to_le_bytes);
        assert_eq!(decode_text(nul), Err(SkipReason::NotText));
        // An odd byte after the UTF-16 units.
        let mut odd = utf16_bytes([0xff, 0xfe], "ab", u16::to_le_bytes);
        odd.push(b'c');
        assert_eq!(decode_text(odd), Err(SkipReason::NotText));
        // A high surrogate with no low one after it.
        let lone = vec![0xff, 0xfe, 0x3d, 0xd8, b'a', 0];
        assert_eq!(decode_text(lone), Err(SkipReason::NotText));
    }

    #[test]
    fn deeply_nested_folder_is_reported() {
        let root = tempfile::tempdir().unwrap();
        let folder = (0..=MAX_DEPTH).fold(root.path().to_owned(), |dir, _| dir.join("child"));
        fs::create_dir_all(&folder).unwrap();
        let (_, skipped) = collect_files(&[root.path().to_owned()]);
        assert!(skipped.iter().any(|item| item.path == folder));
    }

    #[test]
    fn a_folder_removed_during_traversal_is_reported() {
        let root = tempfile::tempdir().unwrap();
        let vanished = root.path().join("vanished");
        let mut skipped = Vec::new();
        walk(&vanished, 1, &mut Vec::new(), &mut skipped);
        assert_eq!(
            skipped,
            [Skipped {
                path: vanished,
                reason: SkipReason::Unreadable
            }]
        );
    }
}
