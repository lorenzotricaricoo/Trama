//! A document's page (#433): its text, the facts of its file, and its kept original opened
//! with the system's application.

use std::path::{Path, PathBuf};

use serde::Serialize;
use tauri::AppHandle;
use trama_core::knowledge::views::note_name;
use trama_core::storage::{Id, Library, SourceKind, Timestamp};

use crate::command::{CommandError, CommandResult, NOT_FOUND, parse_id, with_library};

/// The kept original of a document is missing, or the system did not open it.
pub const ORIGINAL_NOT_OPENED: &str = "original_not_opened";

/// The formats a kept original can have: the database refuses any other.
const FORMATS: &[&str] = &["docx", "pdf"];

/// A document as its page shows it: the text read from its file, and the facts of the file.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct DocumentPayload {
    pub id: String,
    pub title: String,
    /// The text read from the file; it is not edited.
    pub body: String,
    /// When the document was written, as far as it is known.
    pub occurred_at: Timestamp,
    /// When it was imported.
    pub imported_at: Timestamp,
    /// Its name as lists show it (see `trama_core::knowledge::views::note_name`).
    pub name: Option<String>,
    /// `docx` or `pdf`.
    pub format: String,
    /// The name the file had when it was imported.
    pub file_name: String,
    /// The size of the file, in bytes.
    pub file_bytes: u64,
    /// How many pages it has, when its format has pages.
    pub page_count: Option<u32>,
    /// Whether Trama keeps the file, to open it.
    pub has_original: bool,
}

/// The document `id`, not in the trash; `not_found` for any other source.
pub fn document(library: &Library, id: Id) -> CommandResult<DocumentPayload> {
    let source = library.live_source(id)?;
    if source.kind != SourceKind::Document {
        return Err(CommandError::new(NOT_FOUND));
    }
    let file = library
        .document_file(id)?
        .ok_or_else(|| CommandError::new(NOT_FOUND))?;
    let body = library
        .current_version(id)?
        .and_then(|version| version.body)
        .unwrap_or_default();
    Ok(DocumentPayload {
        id: id.to_string(),
        name: note_name(&source.title, &body),
        title: source.title,
        has_original: original_of(
            library.root(),
            id,
            &file.format,
            file.original_path.is_some(),
        )
        .is_some(),
        body,
        occurred_at: source.occurred_at,
        imported_at: file.imported_at,
        format: file.format,
        file_name: file.file_name,
        file_bytes: file.file_bytes,
        page_count: file.page_count,
    })
}

/// The kept original of the document `id` in the library at `root`, when it is on disk.
/// The path is built from the library's folder, the id and the format, never from a path
/// stored in a row or sent by the frontend: it can only name `documents/<id>/original.*`.
fn original_of(root: &Path, id: Id, format: &str, kept: bool) -> Option<PathBuf> {
    if !kept || !FORMATS.contains(&format) {
        return None;
    }
    let path = root
        .join(Library::document_dir(id))
        .join(format!("original.{format}"));
    path.is_file().then_some(path)
}

/// Hands a file to the application the system opens it with: never a shell, and only a
/// path this module built.
fn open_file(path: &Path) -> CommandResult<()> {
    #[cfg(target_os = "macos")]
    let opened = std::process::Command::new("/usr/bin/open")
        .arg("--")
        .arg(path)
        .spawn();
    // Explorer opens a file with its application; it reports failure even when it opened
    // it, so only a program that could not start counts as a failure.
    #[cfg(windows)]
    let opened = std::process::Command::new("explorer.exe").arg(path).spawn();
    #[cfg(not(any(target_os = "macos", windows)))]
    let opened: std::io::Result<std::process::Child> = {
        let _ = path;
        Err(std::io::Error::from(std::io::ErrorKind::Unsupported))
    };
    opened.map(drop).map_err(|_| {
        trama_core::diagnostic!("WARN", "cannot open a document's original");
        CommandError::new(ORIGINAL_NOT_OPENED)
    })
}

/// A document with its text and the facts of its file; `not_found` when it is unknown, in
/// the trash or not a document.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn get_document(app: AppHandle, id: String) -> CommandResult<DocumentPayload> {
    let id = parse_id(&id)?;
    with_library(app, move |library| document(library, id)).await
}

/// Opens the kept original of a document with the system's application for its format.
/// `original_not_opened` when Trama keeps no copy of it or the system did not open it.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn open_document_original(app: AppHandle, id: String) -> CommandResult<()> {
    let id = parse_id(&id)?;
    let path = with_library(app, move |library| {
        let source = library.live_source(id)?;
        if source.kind != SourceKind::Document {
            return Err(CommandError::new(NOT_FOUND));
        }
        let file = library
            .document_file(id)?
            .ok_or_else(|| CommandError::new(NOT_FOUND))?;
        Ok(original_of(
            library.root(),
            id,
            &file.format,
            file.original_path.is_some(),
        ))
    })
    .await?;
    open_file(&path.ok_or_else(|| CommandError::new(ORIGINAL_NOT_OPENED))?)
}

#[cfg(test)]
mod tests {
    use trama_core::storage::{NewDocument, original_path};

    use super::*;
    use crate::test_support::test_library;

    fn import(library: &mut Library, original: Option<&str>, id: Id) {
        library
            .import_document(&NewDocument {
                id,
                title: "Offerta",
                text: "Il preventivo arriva venerdì.",
                format: "docx",
                file_name: "Offerta fornitori.docx",
                file_bytes: 2_048,
                sha256: &"d".repeat(64),
                original_path: original,
                occurred_at: 7,
            })
            .unwrap()
            .unwrap();
    }

    #[test]
    fn a_document_has_its_text_its_file_and_its_original() {
        let (_dir, mut library) = test_library();
        let id = Id::now_v7();
        let original = original_path(id, "docx");
        import(&mut library, Some(&original), id);

        let page = document(&library, id).unwrap();
        assert_eq!(page.body, "Il preventivo arriva venerdì.");
        assert_eq!(page.format, "docx");
        assert_eq!(page.file_name, "Offerta fornitori.docx");
        assert_eq!(page.file_bytes, 2_048);
        assert_eq!(page.occurred_at, 7);
        // The row says it is kept, but the file is not on disk.
        assert!(!page.has_original);

        std::fs::create_dir_all(library.root().join(Library::document_dir(id))).unwrap();
        std::fs::write(library.root().join(&original), b"PK").unwrap();
        assert!(document(&library, id).unwrap().has_original);
        assert_eq!(
            original_of(library.root(), id, "docx", true),
            Some(library.root().join(&original))
        );
        // Never a format the database does not know, nor a document kept nowhere.
        assert_eq!(original_of(library.root(), id, "../x", true), None);
        assert_eq!(original_of(library.root(), id, "docx", false), None);
    }

    #[test]
    fn a_note_or_a_trashed_document_is_not_found() {
        let (_dir, mut library) = test_library();
        let note = library.create_note("Appunti", "Testo").unwrap();
        assert_eq!(document(&library, note.id).unwrap_err().code(), NOT_FOUND);
        let id = Id::now_v7();
        import(&mut library, None, id);
        library.trash(id).unwrap();
        assert_eq!(document(&library, id).unwrap_err().code(), NOT_FOUND);
    }
}
