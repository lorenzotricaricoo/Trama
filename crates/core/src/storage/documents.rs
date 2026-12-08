//! Documents (#433): a file someone else wrote, read into text, with the facts of its file
//! (see docs/architecture/data-model.md, Document).

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, params};

use super::sources::{insert_version, load_source};
use super::{Id, Library, Result, Source, Timestamp, VersionOrigin};

/// The folder of the library where the originals of documents are kept, one folder per
/// document named after its id.
pub const DOCUMENTS_DIR: &str = "documents";

/// A document read and ready to store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewDocument<'a> {
    /// The id the source gets: its kept original is written under it before it is stored.
    pub id: Id,
    pub title: &'a str,
    /// The text read from the file.
    pub text: &'a str,
    /// `docx` or `pdf`.
    pub format: &'a str,
    pub file_name: &'a str,
    pub file_bytes: u64,
    /// The hash of the file's bytes, in lowercase hexadecimal.
    pub sha256: &'a str,
    /// Where the copy of the file is, relative to the library, with `/`.
    pub original_path: Option<&'a str>,
    /// When the document was written, as far as it is known.
    pub occurred_at: Timestamp,
}

/// The facts of a document's file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentFile {
    pub format: String,
    pub file_name: String,
    pub file_bytes: u64,
    pub sha256: String,
    pub page_count: Option<u32>,
    pub original_path: Option<String>,
    pub imported_at: Timestamp,
}

/// The relative path, with `/`, of the kept original of the document `id` whose file is
/// of `format`. The file is named after its format, not the user's file name, so the
/// path is valid on every system the library may move to; the name is kept in
/// [`DocumentFile::file_name`].
pub fn original_path(id: Id, format: &str) -> String {
    format!("{DOCUMENTS_DIR}/{id}/original.{format}")
}

/// The page, from 1, that the character `at` of a document's text is on, given where each
/// page starts ([`Library::document_pages`]); `None` for a text without pages. A page
/// with no text starts at the blank line before the next page's text, so no passage is
/// ever put on it.
pub fn page_at(starts: &[usize], at: u32) -> Option<u32> {
    if starts.is_empty() {
        return None;
    }
    let at = usize::try_from(at).ok()?;
    u32::try_from(starts.partition_point(|&start| start <= at).max(1)).ok()
}

/// Writes where each page of the version `version_id` starts, and the document's page
/// count, replacing what was there.
fn write_pages(tx: &Connection, version_id: Id, starts: &[usize]) -> Result<()> {
    tx.execute(
        "DELETE FROM document_page WHERE version_id = ?1",
        [version_id.to_string()],
    )?;
    for (index, start) in starts.iter().enumerate() {
        tx.execute(
            "INSERT INTO document_page (version_id, page, char_start) VALUES (?1, ?2, ?3)",
            params![
                version_id.to_string(),
                i64::try_from(index + 1).unwrap_or(i64::MAX),
                i64::try_from(*start).unwrap_or(i64::MAX)
            ],
        )?;
    }
    tx.execute(
        "UPDATE document SET page_count = ?2
         WHERE source_id = (SELECT source_id FROM source_version WHERE id = ?1)",
        params![
            version_id.to_string(),
            (!starts.is_empty()).then(|| i64::try_from(starts.len()).unwrap_or(i64::MAX))
        ],
    )?;
    Ok(())
}

impl Library {
    /// The folder, relative to the library, that holds the kept original of the document
    /// `id`; deleting the document for good deletes it ([`Library::purge_trash`]).
    pub fn document_dir(id: Id) -> PathBuf {
        Path::new(DOCUMENTS_DIR).join(id.to_string())
    }

    /// Stores a document: a source of kind `document` whose one version, sealed at once,
    /// holds the text read from the file, and the facts of its file. A live document with
    /// the same hash is the same file loaded again: nothing is stored and `None` is
    /// returned.
    pub fn import_document(&mut self, document: &NewDocument) -> Result<Option<Source>> {
        self.import_document_with_pages(document, &[])
    }

    /// Stores a document as [`Library::import_document`] does, with where each page of its
    /// text starts ([`Library::set_document_pages`]), all or nothing: a document is never
    /// stored without the pages its reader found.
    pub fn import_document_with_pages(
        &mut self,
        document: &NewDocument,
        pages: &[usize],
    ) -> Result<Option<Source>> {
        let now = self.now();
        let tx = self.conn.savepoint()?;
        let existing: Option<String> = tx
            .query_row(
                "SELECT s.id FROM document d JOIN source s ON s.id = d.source_id
                 WHERE d.sha256 = ?1 AND s.deleted_at IS NULL LIMIT 1",
                [document.sha256],
                |row| row.get(0),
            )
            .optional()?;
        if existing.is_some() {
            return Ok(None);
        }
        tx.execute(
            "INSERT INTO source (id, kind, title, title_origin, occurred_at, created_at, updated_at)
             VALUES (?1, 'document', ?2, 'user', ?3, ?4, ?4)",
            params![
                document.id.to_string(),
                document.title,
                document.occurred_at,
                now
            ],
        )?;
        let version = insert_version(
            &tx,
            document.id,
            VersionOrigin::File,
            None,
            Some(document.text),
            now,
        )?;
        tx.execute(
            "UPDATE source_version SET sealed_at = ?2 WHERE id = ?1",
            params![version.id.to_string(), now],
        )?;
        tx.execute(
            "INSERT INTO document (source_id, format, file_name, file_bytes, sha256,
                                   original_path, imported_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                document.id.to_string(),
                document.format,
                document.file_name,
                i64::try_from(document.file_bytes).unwrap_or(i64::MAX),
                document.sha256,
                document.original_path,
                now
            ],
        )?;
        if !pages.is_empty() {
            write_pages(&tx, version.id, pages)?;
        }
        tx.commit()?;
        load_source(&self.conn, document.id).map(Some)
    }

    /// Records where each page of a document's text starts, in characters of the version
    /// `version_id`, page 1 first, and the document's page count. For a PDF, whose reader
    /// knows its pages; a Word document has none.
    pub fn set_document_pages(&mut self, version_id: Id, starts: &[usize]) -> Result<()> {
        let tx = self.conn.savepoint()?;
        write_pages(&tx, version_id, starts)?;
        tx.commit()?;
        Ok(())
    }

    /// Where each page of a document's version starts, in characters, page 1 first.
    pub fn document_pages(&self, version_id: Id) -> Result<Vec<usize>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT char_start FROM document_page WHERE version_id = ?1 ORDER BY page",
        )?;
        let rows = stmt.query_map([version_id.to_string()], |row| row.get::<_, i64>(0))?;
        Ok(rows
            .map(|row| row.map(|start| usize::try_from(start).unwrap_or_default()))
            .collect::<rusqlite::Result<_>>()?)
    }

    /// The facts of a document's file; `None` for a source that is not a document.
    pub fn document_file(&self, id: Id) -> Result<Option<DocumentFile>> {
        Ok(self
            .conn
            .query_row(
                "SELECT format, file_name, file_bytes, sha256, page_count, original_path,
                        imported_at
                 FROM document WHERE source_id = ?1",
                [id.to_string()],
                |row| {
                    Ok(DocumentFile {
                        format: row.get(0)?,
                        file_name: row.get(1)?,
                        file_bytes: u64::try_from(row.get::<_, i64>(2)?).unwrap_or_default(),
                        sha256: row.get(3)?,
                        page_count: row.get(4)?,
                        original_path: row.get(5)?,
                        imported_at: row.get(6)?,
                    })
                },
            )
            .optional()?)
    }
}
