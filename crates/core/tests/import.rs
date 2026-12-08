mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

use common::{MINUTE, library};
use sha2::Digest;
use tempfile::TempDir;
use trama_core::import::{
    MAX_FILE_BYTES, SkipReason, collect_files, import_files, import_into, queue_curations,
    read_note_file, title_of,
};
use trama_core::storage::*;

/// Writes a file modified at `modified_ms` (milliseconds since the epoch).
fn write(dir: &Path, name: &str, bytes: &[u8], modified_ms: u64) -> PathBuf {
    let path = dir.join(name);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(&path, bytes).unwrap();
    let file = fs::File::options().write(true).open(&path).unwrap();
    file.set_modified(UNIX_EPOCH + Duration::from_millis(modified_ms))
        .unwrap();
    path
}

const MAY_2025: u64 = 1_746_000_000_000;

/// No program reads PDFs here: a test harness cannot be its own reader, so importing PDFs
/// is tested in `pdf_child.rs`.
fn no_pdf_reader() -> &'static Path {
    Path::new("no-pdf-reader")
}

fn reasons(report: &trama_core::import::ImportReport) -> Vec<(String, SkipReason)> {
    report
        .skipped
        .iter()
        .map(|s| {
            (
                s.path.file_name().unwrap().to_string_lossy().into_owned(),
                s.reason,
            )
        })
        .collect()
}

#[test]
fn each_markdown_file_becomes_a_note_with_its_name_text_and_date() {
    let files = TempDir::new().unwrap();
    let text = "---\ntags: [q3]\n---\n# Piano Q3\r\n\r\n- budget *fermo*\n";
    let path = write(files.path(), "Piano Q3.md", text.as_bytes(), MAY_2025);
    let (_dir, clock, mut library) = library();

    let report = import_into(&mut library, &[path], no_pdf_reader()).unwrap();
    assert!(report.skipped.is_empty());
    let note = library.source(report.imported[0].id).unwrap();
    assert_eq!(note.kind, SourceKind::Note);
    assert_eq!(note.title, "Piano Q3");
    assert_eq!(note.title_origin, TitleOrigin::User);
    assert_eq!(note.occurred_at, MAY_2025 as i64);
    assert_eq!(note.created_at, clock.now());
    // The text exactly as in the file: front matter and line endings included.
    let version = library.current_version(note.id).unwrap().unwrap();
    assert_eq!(version.body.as_deref(), Some(text));
    assert_eq!(version.origin, VersionOrigin::Editor);
    assert!(
        version.is_sealed(),
        "the imported text stays in the history"
    );

    // Editing the note starts a new version over the imported one.
    clock.advance(MINUTE);
    let edited = library.save_note(note.id, "# Piano Q3, rivisto").unwrap();
    assert_eq!(edited.number, 2);
    assert_eq!(
        library.versions(note.id).unwrap()[0].body.as_deref(),
        Some(text)
    );
}

#[test]
fn imported_notes_are_listed_by_date_and_found_by_search() {
    let files = TempDir::new().unwrap();
    let old = write(
        files.path(),
        "vecchia.md",
        b"retrospettiva di aprile",
        MAY_2025,
    );
    let new = write(
        files.path(),
        "nuova.markdown",
        b"Revisione del budget",
        MAY_2025 + 86_400_000,
    );
    let (_dir, _clock, mut library) = library();
    let report = import_into(&mut library, &[old, new], no_pdf_reader()).unwrap();
    assert_eq!(report.imported.len(), 2);

    let listed: Vec<String> = library
        .list_sources(Some(SourceKind::Note), None, 10)
        .unwrap()
        .into_iter()
        .map(|source| source.title)
        .collect();
    assert_eq!(listed, ["nuova", "vecchia"]);
    let found = library.search_sources("retrospett", None, 10).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].item.source.title, "vecchia");
    assert_eq!(library.source_counts().unwrap().notes, 2);
}

#[test]
fn files_that_are_not_markdown_text_or_too_big_are_skipped() {
    let files = TempDir::new().unwrap();
    let dir = files.path();
    let good = write(dir, "ok.md", "perché sì".as_bytes(), MAY_2025);
    let latin1 = write(dir, "latin1.md", b"perch\xe9", MAY_2025);
    let binary = write(dir, "nul.md", b"a\0b", MAY_2025);
    let image = write(dir, "foto.png", b"\x89PNG", MAY_2025);
    let big = write(
        dir,
        "big.md",
        &vec![b'x'; usize::try_from(MAX_FILE_BYTES).unwrap() + 1],
        MAY_2025,
    );
    let at_limit = write(
        dir,
        "limit.md",
        &vec![b'y'; usize::try_from(MAX_FILE_BYTES).unwrap()],
        MAY_2025,
    );
    let missing = dir.join("gone.md");
    let (_dir, _clock, mut library) = library();

    let report = import_into(
        &mut library,
        &[good, latin1, binary, image, big, at_limit, missing],
        no_pdf_reader(),
    )
    .unwrap();
    let titles: Vec<&str> = report.imported.iter().map(|i| i.title.as_str()).collect();
    assert_eq!(titles, ["ok", "limit"]);
    let mut skipped = reasons(&report);
    skipped.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        skipped,
        [
            ("big.md".into(), SkipReason::TooLarge),
            ("foto.png".into(), SkipReason::Unsupported),
            ("gone.md".into(), SkipReason::Unreadable),
            ("latin1.md".into(), SkipReason::NotText),
            ("nul.md".into(), SkipReason::NotText),
        ]
    );
}

#[test]
fn the_same_file_imported_again_is_a_duplicate() {
    let files = TempDir::new().unwrap();
    let path = write(files.path(), "Diario.md", b"oggi", MAY_2025);
    let (_dir, _clock, mut library) = library();
    let first = import_into(&mut library, std::slice::from_ref(&path), no_pdf_reader()).unwrap();
    assert_eq!(first.imported.len(), 1);

    let again = import_into(&mut library, std::slice::from_ref(&path), no_pdf_reader()).unwrap();
    assert!(again.imported.is_empty());
    assert_eq!(
        reasons(&again),
        [("Diario.md".into(), SkipReason::Duplicate)]
    );

    // Once its text changed, or the note is in the trash, it imports again.
    fs::write(&path, b"oggi e domani").unwrap();
    assert_eq!(
        import_into(&mut library, std::slice::from_ref(&path), no_pdf_reader())
            .unwrap()
            .imported
            .len(),
        1
    );
    library.trash(first.imported[0].id).unwrap();
    fs::write(&path, b"oggi").unwrap();
    assert_eq!(
        import_into(&mut library, &[path], no_pdf_reader())
            .unwrap()
            .imported
            .len(),
        1
    );
}

#[test]
fn a_folder_imports_the_markdown_files_inside_it() {
    let files = TempDir::new().unwrap();
    let root = files.path().join("Vault");
    write(&root, "b.md", b"b", MAY_2025);
    write(&root, "a.md", b"a", MAY_2025);
    write(&root, "sub/c.MD", b"c", MAY_2025);
    write(&root, "img.png", b"png", MAY_2025);
    write(&root, ".obsidian/workspace.md", b"hidden", MAY_2025);
    write(&root, ".hidden.md", b"hidden", MAY_2025);
    let a = root.join("a.md");
    // Links inside a dropped folder are not followed.
    #[cfg(unix)]
    {
        let secret = write(files.path(), "secret.txt", b"private", MAY_2025);
        std::os::unix::fs::symlink(&secret, root.join("link.md")).unwrap();
        std::os::unix::fs::symlink(&root, root.join("loop")).unwrap();
    }

    // A file given on its own and inside a dropped folder counts once.
    let (found, skipped) = collect_files(&[root.clone(), a]);
    assert!(skipped.is_empty(), "other files in a folder are left alone");
    let names: Vec<_> = found
        .iter()
        .map(|p| {
            // Joined with `/` whatever the platform's separator is.
            let parts: Vec<_> = p
                .strip_prefix(&root)
                .unwrap()
                .iter()
                .map(|part| part.to_string_lossy())
                .collect();
            parts.join("/")
        })
        .collect();
    assert_eq!(names, ["a.md", "b.md", "sub/c.MD"]);

    // The shared library is held only while storing.
    let dir = TempDir::new().unwrap();
    let shared = Arc::new(Mutex::new(Library::open(dir.path()).unwrap()));
    let report = import_files(&[root], &shared, no_pdf_reader()).unwrap();
    assert_eq!(report.imported.len(), 3);
}

#[test]
fn text_files_become_notes_too_in_utf8_or_utf16() {
    let files = TempDir::new().unwrap();
    let root = files.path().join("Cartella");
    // Windows line endings, kept as they are.
    let text = "Riunione fornitori\r\n\r\nMarco manda l'offerta entro venerdì.\r\n";
    write(&root, "Fornitori.txt", text.as_bytes(), MAY_2025);
    // What Notepad writes when asked for "Unicode": UTF-16, little-endian, with its mark.
    let mut utf16 = vec![0xff, 0xfe];
    utf16.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    write(&root, "sub/Offerta.TXT", &utf16, MAY_2025);
    write(&root, "Foto.png", b"PNG", MAY_2025);
    let slides = write(files.path(), "Slide.pptx", b"PK", MAY_2025);
    let (_dir, _clock, mut library) = library();

    let report = import_into(&mut library, &[root, slides], no_pdf_reader()).unwrap();
    let titles: Vec<&str> = report.imported.iter().map(|i| i.title.as_str()).collect();
    assert_eq!(titles, ["Fornitori", "Offerta"]);
    for imported in &report.imported {
        let note = library.source(imported.id).unwrap();
        assert_eq!(note.kind, SourceKind::Note);
        let version = library.current_version(note.id).unwrap().unwrap();
        assert_eq!(version.body.as_deref(), Some(text));
    }
    // An image inside a folder is left alone; a file given on its own that
    // Trama does not import is said.
    assert_eq!(
        reasons(&report),
        [("Slide.pptx".into(), SkipReason::Unsupported)]
    );
}

/// A PDF whose reader cannot be started is said, and leaves no copy in the library; the
/// files beside it import.
#[test]
fn a_pdf_with_no_reader_is_skipped_without_a_copy() {
    let files = TempDir::new().unwrap();
    let pdf = write(files.path(), "Contratto.pdf", b"%PDF-1.7", MAY_2025);
    let note = write(files.path(), "Piano.md", b"# Piano", MAY_2025);
    let (_dir, _clock, mut library) = library();

    let report = import_into(&mut library, &[pdf, note], no_pdf_reader()).unwrap();
    assert_eq!(report.imported.len(), 1);
    assert_eq!(
        reasons(&report),
        [("Contratto.pdf".into(), SkipReason::PdfReaderFailed)]
    );
    let kept = fs::read_dir(library.root().join("documents")).map_or(0, |dir| dir.count());
    assert_eq!(kept, 0);
}

/// A Word file built here: its body holds one paragraph per line of `paragraphs`.
fn docx(paragraphs: &[&str]) -> Vec<u8> {
    use std::io::Write;
    let body: String = paragraphs
        .iter()
        .map(|text| format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>"))
        .collect();
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#
    );
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zip.start_file(
        "word/document.xml",
        zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated),
    )
    .unwrap();
    zip.write_all(xml.as_bytes()).unwrap();
    zip.finish().unwrap().into_inner()
}

#[test]
fn a_word_file_becomes_a_document_with_its_original_kept() {
    let files = TempDir::new().unwrap();
    let root = files.path().join("Cartella");
    let offer = docx(&[
        "Offerta fornitori",
        "Marta manda il preventivo entro venerdì.",
    ]);
    write(&root, "Offerta.docx", &offer, MAY_2025);
    write(&root, "Vecchio.doc", b"\xd0\xcf\x11\xe0", MAY_2025);
    let mut locked = vec![0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1];
    locked.extend([0; 504]);
    let protected = write(files.path(), "Protetto.docx", &locked, MAY_2025);
    let empty = write(files.path(), "Vuoto.docx", &docx(&[]), MAY_2025);
    let broken = write(files.path(), "Rotto.docx", b"PK\x03\x04 rotto", MAY_2025);
    let (_dir, _clock, mut library) = library();

    let report = import_into(
        &mut library,
        &[root, protected, empty, broken],
        no_pdf_reader(),
    )
    .unwrap();
    let mut skipped = reasons(&report);
    skipped.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        skipped,
        [
            ("Protetto.docx".into(), SkipReason::Encrypted),
            ("Rotto.docx".into(), SkipReason::Damaged),
            ("Vuoto.docx".into(), SkipReason::NoText),
        ],
        "an old .doc inside a folder is left alone"
    );
    assert_eq!(report.imported.len(), 1);
    let id = report.imported[0].id;
    let source = library.source(id).unwrap();
    assert_eq!(source.kind, SourceKind::Document);
    assert_eq!(source.title, "Offerta");
    assert_eq!(source.occurred_at, MAY_2025 as i64);
    let version = library.current_version(id).unwrap().unwrap();
    assert_eq!(version.origin, VersionOrigin::File);
    assert!(version.is_sealed());
    assert_eq!(
        version.body.as_deref(),
        Some("Offerta fornitori\n\nMarta manda il preventivo entro venerdì.")
    );
    let file = library.document_file(id).unwrap().unwrap();
    assert_eq!(file.format, "docx");
    assert_eq!(file.file_name, "Offerta.docx");
    assert_eq!(file.file_bytes, offer.len() as u64);
    assert_eq!(file.sha256.len(), 64);
    let kept = file.original_path.unwrap();
    assert_eq!(kept, format!("documents/{id}/original.docx"));
    // The copy is the very bytes whose hash is stored: they are written from what was
    // read, not copied from the file again.
    let kept_bytes = fs::read(library.root().join(&kept)).unwrap();
    assert_eq!(kept_bytes, offer);
    let kept_hash: String = sha2::Sha256::digest(&kept_bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    assert_eq!(file.sha256, kept_hash);

    // The same file under another name is the same document; its copy is not kept twice.
    let again = write(files.path(), "Offerta (copia).docx", &offer, MAY_2025);
    let report = import_into(&mut library, &[again], no_pdf_reader()).unwrap();
    assert_eq!(
        reasons(&report),
        [("Offerta (copia).docx".into(), SkipReason::Duplicate)]
    );
    let kept_folders = fs::read_dir(library.root().join("documents"))
        .unwrap()
        .count();
    assert_eq!(kept_folders, 1);
}

#[test]
fn titles_come_from_the_file_name() {
    assert_eq!(title_of(Path::new("/x/Weekly  sync\t.md")), "Weekly sync");
    assert_eq!(title_of(Path::new("/x/note.v2.md")), "note.v2");
    assert_eq!(
        title_of(&PathBuf::from(format!("/x/{}.md", "è".repeat(300))))
            .chars()
            .count(),
        200
    );
}

#[test]
fn a_byte_order_mark_is_not_part_of_the_text() {
    let files = TempDir::new().unwrap();
    let path = write(
        files.path(),
        "bom.md",
        "\u{feff}# Titolo".as_bytes(),
        MAY_2025,
    );
    assert_eq!(read_note_file(&path).unwrap().body, "# Titolo");
}

struct NoEvents;

impl trama_core::jobs::EventSink for NoEvents {
    fn send(&self, _event: trama_core::jobs::JobEvent) {}
}

#[test]
fn an_import_queues_the_curation_of_each_note_it_stored() {
    let dir = TempDir::new().unwrap();
    let files = TempDir::new().unwrap();
    let plan = write(files.path(), "Plan.md", b"# Plan", MAY_2025);
    let notes = write(files.path(), "Notes.md", b"Notes", MAY_2025);
    let shared = Arc::new(Mutex::new(Library::open(dir.path()).unwrap()));
    let first = import_files(std::slice::from_ref(&plan), &shared, no_pdf_reader()).unwrap();
    // No handlers: the queued jobs wait, as in a build that cannot run them.
    let runner = trama_core::jobs::Runner::start(Arc::clone(&shared), vec![], Arc::new(NoEvents));
    queue_curations(&runner, &first);
    // The same file again is a duplicate: nothing stored, nothing queued.
    let again = import_files(&[plan, notes], &shared, no_pdf_reader()).unwrap();
    queue_curations(&runner, &again);
    runner.stop();
    let library = trama_core::jobs::lock(&shared);
    let mut curated: Vec<Id> = library
        .active_jobs()
        .unwrap()
        .into_iter()
        .filter(|job| job.kind == JobKind::Curate)
        .map(|job| job.target().unwrap())
        .collect();
    curated.sort();
    let mut imported = vec![first.imported[0].id, again.imported[0].id];
    imported.sort();
    assert_eq!(curated, imported);
    assert_eq!(again.imported.len(), 1);
}

/// A Word file carries the date it was last saved in its properties: a copy downloaded
/// today is still dated then (#433).
#[test]
fn a_word_file_is_dated_by_its_properties() {
    use std::io::{Read, Write};
    let files = TempDir::new().unwrap();
    // The body of a file built here, and properties saved on 10 March 2024 at 09:00 UTC.
    let mut body = String::new();
    zip::ZipArchive::new(std::io::Cursor::new(docx(&["Verbale del consiglio"])))
        .unwrap()
        .by_name("word/document.xml")
        .unwrap()
        .read_to_string(&mut body)
        .unwrap();
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file("word/document.xml", options).unwrap();
    zip.write_all(body.as_bytes()).unwrap();
    zip.start_file("docProps/core.xml", options).unwrap();
    zip.write_all(
        br#"<?xml version="1.0" encoding="UTF-8"?><cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dcterms="http://purl.org/dc/terms/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"><dcterms:modified xsi:type="dcterms:W3CDTF">2024-03-10T09:00:00Z</dcterms:modified></cp:coreProperties>"#,
    )
    .unwrap();
    let dated = zip.finish().unwrap().into_inner();
    let path = write(files.path(), "Verbale.docx", &dated, MAY_2025);
    let (_dir, _clock, mut library) = library();

    let report = import_into(&mut library, &[path], no_pdf_reader()).unwrap();
    let source = library.source(report.imported[0].id).unwrap();
    assert_eq!(source.occurred_at, 1_710_061_200_000);
}
