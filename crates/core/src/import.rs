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
//! [`DOCUMENTS_DIR`]; the same file loaded again, found by the hash of its bytes, is a
//! duplicate whatever its name.
//!
//! A folder imports the Markdown, text and Word files inside it, subfolders included;
//! other files in it are left alone without a message, since a folder of notes often
//! holds images too.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use sha2::{Digest, Sha256};

use crate::document::{ReadError, docx};
use crate::jobs::{Runner, SharedLibrary, lock};
use crate::storage::{
    DOCUMENTS_DIR, Id, Library, NewDocument, Source, SourceKind, StorageError, Timestamp,
    original_path, title_line,
};

/// Largest file imported, in bytes. A note this long is already far beyond what anyone
/// writes by hand; bigger files are likely exports or data, not notes.
pub const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;

/// Most files imported at once; the rest are skipped with [`SkipReason::TooMany`].
pub const MAX_FILES: usize = 1000;

/// Extensions of the files imported as notes, compared ignoring case: Markdown and plain
/// text. Both are the user's own writing and stay editable, so they become notes; the
/// formats someone else wrote (PDF, Word) wait for documents (#433).
pub const NOTE_EXTENSIONS: &[&str] = &["md", "markdown", "txt", "text"];

/// Extensions of the files imported as documents, compared ignoring case.
pub const DOCUMENT_EXTENSIONS: &[&str] = &["docx"];

/// Largest document imported, in bytes: a Word file with its pictures can be large while
/// its text is short. The text read is bounded on its own ([`crate::document::Limits`]).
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
    /// A document that is damaged, or is not what its extension says.
    Damaged,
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

/// A Word file read and ready to store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentFile {
    /// Where it was read from: its copy is taken from there when it is stored.
    pub path: PathBuf,
    pub title: String,
    pub text: String,
    pub format: &'static str,
    pub file_name: String,
    pub file_bytes: u64,
    /// The hash of the bytes read, in lowercase hexadecimal.
    pub sha256: String,
    /// When the file was last modified; the document's `occurred_at`.
    pub modified_at: Timestamp,
}

/// A file read and ready to store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadFile {
    Note(NoteFile),
    Document(DocumentFile),
}

/// A file that was imported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Imported {
    pub path: PathBuf,
    pub id: Id,
    pub title: String,
    /// A note, or a document.
    pub kind: SourceKind,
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

/// Whether the path has one of the [`NOTE_EXTENSIONS`].
pub fn is_note_file(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            NOTE_EXTENSIONS
                .iter()
                .any(|known| ext.eq_ignore_ascii_case(known))
        })
}

/// Whether the path has one of the [`DOCUMENT_EXTENSIONS`].
pub fn is_document_file(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            DOCUMENT_EXTENSIONS
                .iter()
                .any(|known| ext.eq_ignore_ascii_case(known))
        })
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

/// Reads a Word file to import: its text, its size and the hash of its bytes.
pub fn read_document_file(path: &Path) -> Result<DocumentFile, SkipReason> {
    if !is_document_file(path) {
        return Err(SkipReason::Unsupported);
    }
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
    let read = docx::read(&bytes).map_err(|err| match err {
        ReadError::Damaged => SkipReason::Damaged,
        ReadError::Encrypted => SkipReason::Encrypted,
        // A part that inflates past its bound is a document too big to read.
        ReadError::TooLarge | ReadError::TooLong => SkipReason::TooLong,
        ReadError::NoText => SkipReason::NoText,
    })?;
    let sha256 = Sha256::digest(&bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    Ok(DocumentFile {
        path: path.to_owned(),
        title: title_of(path),
        text: read.text,
        format: "docx",
        file_name: path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        file_bytes: bytes.len() as u64,
        sha256,
        modified_at: modified_at(&metadata),
    })
}

fn read_file(path: &Path) -> Result<ReadFile, SkipReason> {
    if is_document_file(path) {
        read_document_file(path).map(ReadFile::Document)
    } else {
        read_note_file(path).map(ReadFile::Note)
    }
}

/// Stores a file read into `library`, whose folder is `root`. A document's file is copied
/// into the library first, and the copy removed again if the document is not stored (a
/// duplicate, or a failure).
fn store_file(
    library: &mut Library,
    root: &Path,
    file: &ReadFile,
) -> Result<Option<Source>, StorageError> {
    let document = match file {
        ReadFile::Note(note) => {
            return library.import_note(&note.title, &note.body, note.modified_at);
        }
        ReadFile::Document(document) => document,
    };
    let id = crate::storage::new_id();
    let original = original_path(id, document.format);
    let folder = root.join(DOCUMENTS_DIR).join(id.to_string());
    fs::create_dir_all(&folder)?;
    let stored = fs::copy(&document.path, root.join(&original))
        .map_err(StorageError::from)
        .and_then(|_| {
            library.import_document(&NewDocument {
                id,
                title: &document.title,
                text: &document.text,
                format: document.format,
                file_name: &document.file_name,
                file_bytes: document.file_bytes,
                sha256: &document.sha256,
                original_path: Some(&original),
                occurred_at: document.modified_at,
            })
        });
    if !matches!(stored, Ok(Some(_))) {
        // Best effort: a copy left behind holds nothing the library points to.
        let _ = fs::remove_dir_all(&folder);
    }
    stored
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

/// Imports the files and folders in `paths` as notes into the shared library.
///
/// Files are read without holding the library, a batch at a time, and each batch is
/// stored while holding it, so other work on the library goes on during a long import.
/// Fails only if the library itself fails; problems with single files are reported in
/// [`ImportReport::skipped`].
pub fn import_files(
    paths: &[PathBuf],
    library: &SharedLibrary,
) -> Result<ImportReport, StorageError> {
    let root = lock(library).root().to_owned();
    import_with(paths, |files| {
        let mut library = lock(library);
        files
            .iter()
            .map(|file| store_file(&mut library, &root, file))
            .collect()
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
pub fn import_into(library: &mut Library, paths: &[PathBuf]) -> Result<ImportReport, StorageError> {
    let root = library.root().to_owned();
    import_with(paths, |files| {
        files
            .iter()
            .map(|file| store_file(library, &root, file))
            .collect()
    })
}

fn import_with(
    paths: &[PathBuf],
    mut store: impl FnMut(&[ReadFile]) -> Result<Vec<Option<Source>>, StorageError>,
) -> Result<ImportReport, StorageError> {
    let (files, mut skipped) = collect_files(paths);
    let mut report = ImportReport::default();
    for chunk in files.chunks(BATCH) {
        let mut read = Vec::with_capacity(chunk.len());
        let mut read_paths = Vec::with_capacity(chunk.len());
        for path in chunk {
            match read_file(path) {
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
        for (path, stored) in read_paths.into_iter().zip(store(&read)?) {
            match stored {
                Some(source) => report.imported.push(Imported {
                    path,
                    id: source.id,
                    title: source.title,
                    kind: source.kind,
                }),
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
