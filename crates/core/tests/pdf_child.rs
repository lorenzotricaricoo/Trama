//! The PDF reader with real child processes (`document::pdf`), and the import of PDFs
//! that uses it (`import`).
//!
//! This test binary is its own child: started with the reader's flag it calls
//! `run_child_if_asked`, as the app's `main` does, so the tests read files exactly as the
//! app will. A few file names make the child misbehave instead (hang, flood its output,
//! crash, eat memory), to check what the parent makes of it. It has its own small runner
//! (`harness = false` in `Cargo.toml`), because the default one would write its own lines
//! on the child's standard output.
//!
//! The pages with no text go to the system's OCR: on Windows, when a recogniser for one of
//! the user's languages is installed. Where there is none (Linux, macOS for now, a Windows
//! with no language for it) the OCR tests say so on a line of their own and check only that
//! the pages stay with no text. `tests/pdf/scanned.pdf` is a page of text and two pages that
//! are each one black-and-white image of invented text at 150 dpi, a few kilobytes, written
//! by a script with no metadata.
//!
//! The samples' scores: `TRAMA_PDF_SAMPLES=<folder> cargo test -p trama-core --test
//! pdf_child` reads every `<name>.pdf` of the folder that has a `<name>.txt` beside it (the
//! expected text, pages separated by a form feed) and prints how much of it came out.

use std::fmt::Write as _;
use std::io::Write as _;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use tempfile::TempDir;
use trama_core::document::pdf::{self, CHILD_FLAG, OcrOutcome, PdfText};
use trama_core::document::{Limits, ReadError};
use trama_core::import::{ImportReport, SkipReason, import_into};
use trama_core::storage::{Library, SourceKind};
use unicode_normalization::UnicodeNormalization;

fn main() {
    if let Some(code) = misbehave() {
        std::process::exit(code);
    }
    if let Some(code) = pdf::run_child_if_asked() {
        std::process::exit(code);
    }
    let filters: Vec<String> = std::env::args()
        .skip(1)
        .filter(|arg| !arg.starts_with('-'))
        .collect();
    let tests: &[(&str, fn())] = &[
        (
            "text_is_read_page_by_page_with_its_accents",
            text_is_read_page_by_page_with_its_accents,
        ),
        (
            "an_owner_password_alone_is_read",
            an_owner_password_alone_is_read,
        ),
        ("a_user_password_is_encrypted", a_user_password_is_encrypted),
        ("image_only_pages_are_no_text", image_only_pages_are_no_text),
        ("a_truncated_file_is_damaged", a_truncated_file_is_damaged),
        ("random_bytes_are_damaged", random_bytes_are_damaged),
        (
            "a_page_tree_that_contains_itself_is_contained",
            a_page_tree_that_contains_itself_is_contained,
        ),
        (
            "a_looping_parent_is_contained",
            a_looping_parent_is_contained,
        ),
        ("deep_nesting_is_contained", deep_nesting_is_contained),
        (
            "a_child_past_the_deadline_is_stopped",
            a_child_past_the_deadline_is_stopped,
        ),
        ("a_flood_of_output_is_cut", a_flood_of_output_is_cut),
        ("a_crash_is_unreadable", a_crash_is_unreadable),
        (
            "the_memory_limit_ends_the_child",
            the_memory_limit_ends_the_child,
        ),
        ("the_limits_are_kept", the_limits_are_kept),
        (
            "scanned_pages_are_read_with_ocr",
            scanned_pages_are_read_with_ocr,
        ),
        ("the_ocr_page_cap_is_kept", the_ocr_page_cap_is_kept),
        ("ocr_extends_the_deadline", ocr_extends_the_deadline),
        (
            "an_announcement_cannot_buy_unbounded_time",
            an_announcement_cannot_buy_unbounded_time,
        ),
        (
            "a_pdf_becomes_a_document_with_its_pages",
            a_pdf_becomes_a_document_with_its_pages,
        ),
        (
            "a_pdf_that_cannot_be_read_says_why_and_leaves_no_copy",
            a_pdf_that_cannot_be_read_says_why_and_leaves_no_copy,
        ),
        (
            "the_reader_reads_the_kept_copy",
            the_reader_reads_the_kept_copy,
        ),
        (
            "an_import_says_which_pages_were_read_from_their_image",
            an_import_says_which_pages_were_read_from_their_image,
        ),
        ("samples", samples),
    ];
    let mut failed = Vec::new();
    let mut ran = 0;
    for (name, test) in tests {
        if !filters.is_empty() && !filters.iter().any(|filter| name.contains(filter.as_str())) {
            continue;
        }
        ran += 1;
        let outcome = catch_unwind(AssertUnwindSafe(test));
        println!(
            "test {name} ... {}",
            if outcome.is_ok() { "ok" } else { "FAILED" }
        );
        if outcome.is_err() {
            failed.push(*name);
        }
    }
    println!("\n{ran} tests, {} failed {failed:?}", failed.len());
    if !failed.is_empty() {
        std::process::exit(101);
    }
}

/// Started as a child for one of the misbehaving file names: does what the name says.
fn misbehave() -> Option<i32> {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) != Some(CHILD_FLAG) {
        return None;
    }
    let name = Path::new(args.last()?).file_name()?.to_str()?.to_owned();
    match name.as_str() {
        "hang.pdf" => {
            std::thread::sleep(Duration::from_secs(600));
            Some(0)
        }
        "flood.pdf" => {
            let line = vec![b'x'; 1 << 20];
            let mut out = std::io::stdout().lock();
            for _ in 0..64 {
                if out.write_all(&line).is_err() {
                    return Some(1);
                }
            }
            Some(0)
        }
        "crash.pdf" => std::process::abort(),
        "hog.pdf" => {
            pdf::limit_own_memory(64 * 1024 * 1024);
            // A gigabyte, touched page by page so that it is really committed.
            let mut hog: Vec<u8> = Vec::new();
            for _ in 0..1024 {
                hog.extend(std::iter::repeat_n(1u8, 1 << 20));
            }
            println!(
                r#"{{"read":{{"pages":["Ancora viva dopo {} byte"],"ocr_pages":[],"ocr":"not_needed"}}}}"#,
                hog.len()
            );
            Some(0)
        }
        "slow-ocr.pdf" => {
            // Announces one page of OCR, takes longer than the deadline alone, answers.
            println!(r#"{{"ocr":1}}"#);
            std::thread::sleep(Duration::from_millis(1500));
            println!(r#"{{"read":{{"pages":["Pagina letta"],"ocr_pages":[1],"ocr":"done"}}}}"#);
            Some(0)
        }
        "greedy-ocr.pdf" => {
            println!(r#"{{"ocr":1000000}}"#);
            std::thread::sleep(Duration::from_secs(600));
            Some(0)
        }
        _ => None,
    }
}

// ---- building small PDFs --------------------------------------------------------------

/// A PDF made of `objects`, numbered from 1, the first the catalog, with a correct
/// cross-reference table.
fn pdf(objects: &[Vec<u8>]) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
        out.extend_from_slice(object);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    let mut table = format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for offset in offsets {
        let _ = writeln!(table, "{offset:010} 00000 n ");
    }
    let _ = writeln!(
        table,
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF",
        objects.len() + 1
    );
    out.extend_from_slice(table.as_bytes());
    out
}

fn stream(dict: &str, data: &[u8]) -> Vec<u8> {
    let mut out = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
    out.extend_from_slice(data);
    out.extend_from_slice(b"\nendstream");
    out
}

/// One page of the document: lines of text in Helvetica (WinAnsi bytes), or an image.
enum Page<'a> {
    Text(&'a [&'a [u8]]),
    Image,
}

/// A document of `pages`. Objects: 1 catalog, 2 pages, 3 font, 4 image, then a page and its
/// content for each page.
fn document(pages: &[Page]) -> Vec<u8> {
    let kids: Vec<String> = (0..pages.len())
        .map(|i| format!("{} 0 R", 5 + 2 * i))
        .collect();
    let mut objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.join(" "),
            pages.len()
        )
        .into_bytes(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"
            .to_vec(),
        stream(
            "/Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceGray /BitsPerComponent 8",
            &[0, 255, 255, 0],
        ),
    ];
    for (index, page) in pages.iter().enumerate() {
        let content_id = 6 + 2 * index;
        objects.push(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents {content_id} 0 R \
                 /Resources << /Font << /F1 3 0 R >> /XObject << /Im1 4 0 R >> >> >>"
            )
            .into_bytes(),
        );
        let content = match page {
            Page::Text(lines) => {
                let mut content = b"BT /F1 12 Tf 72 720 Td 16 TL\n".to_vec();
                for line in *lines {
                    content.push(b'(');
                    content.extend_from_slice(line);
                    content.extend_from_slice(b") Tj T*\n");
                }
                content.extend_from_slice(b"ET");
                content
            }
            Page::Image => b"q 300 0 0 300 72 400 cm /Im1 Do Q".to_vec(),
        };
        objects.push(stream("", &content));
    }
    pdf(&objects)
}

/// The three pages most tests use: Italian text, an image, text with the euro sign.
fn minutes() -> Vec<u8> {
    document(&[
        Page::Text(&[
            b"Verbale della riunione",
            b"Perch\xe9 la citt\xe0 \xe8 cos\xec vicina, l'offerta arriva.",
        ]),
        Page::Image,
        Page::Text(&[b"Azioni decise: preventivo di \x80 48.500 entro venerd\xec."]),
    ])
}

fn write(dir: &TempDir, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.path().join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

fn read(path: &Path, limits: Limits) -> Result<PdfText, ReadError> {
    let program = std::env::current_exe().unwrap();
    pdf::read_file(&program, path, limits)
}

fn read_bytes(name: &str, bytes: &[u8]) -> Result<PdfText, ReadError> {
    let dir = TempDir::new().unwrap();
    read(&write(&dir, name, bytes), Limits::default())
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/pdf")
        .join(name)
}

// ---- the tests ------------------------------------------------------------------------

fn text_is_read_page_by_page_with_its_accents() {
    let read = read_bytes("verbale.pdf", &minutes()).unwrap();
    assert_eq!(read.page_count(), 3);
    // The image of page 2 is four pixels: OCR, where there is one, finds nothing in it.
    assert_eq!(read.empty_pages, [2]);
    assert!(read.ocr_pages.is_empty());
    let text = &read.text.text;
    assert!(text.contains("Verbale della riunione"), "{text}");
    assert!(
        text.contains("Perché la città è così vicina, l'offerta arriva."),
        "{text}"
    );
    assert!(text.contains("€ 48.500 entro venerdì"), "{text}");
    let at = |start: usize| -> String { text.chars().skip(start).take(7).collect() };
    assert_eq!(at(read.pages[0]), "Verbale");
    assert_eq!(at(read.pages[2]), "Azioni ");
}

fn an_owner_password_alone_is_read() {
    for name in ["owner-password-rc4.pdf", "owner-password-aes.pdf"] {
        let read = read(&fixture(name), Limits::default()).unwrap();
        assert!(
            read.text
                .text
                .contains("Verbale protetto: perché la città è pronta"),
            "{name}: {}",
            read.text.text
        );
    }
}

fn a_user_password_is_encrypted() {
    assert_eq!(
        read(&fixture("user-password.pdf"), Limits::default()),
        Err(ReadError::Encrypted)
    );
}

fn image_only_pages_are_no_text() {
    let scanned = document(&[Page::Image, Page::Image]);
    // Blank images: OCR finds nothing on them, and where the computer has no OCR (Linux,
    // macOS, a Windows with no recogniser) the reader says that instead.
    let outcome = read_bytes("scansione.pdf", &scanned);
    if cfg!(windows) {
        assert!(
            matches!(outcome, Err(ReadError::NoText | ReadError::NoOcr)),
            "{outcome:?}"
        );
    } else {
        assert_eq!(outcome, Err(ReadError::NoOcr));
    }
}

fn a_truncated_file_is_damaged() {
    let whole = minutes();
    let cut = &whole[..whole.len() * 6 / 10];
    assert_eq!(read_bytes("troncato.pdf", cut), Err(ReadError::Damaged));
}

fn random_bytes_are_damaged() {
    // A fixed pseudo-random sequence, so a failure can be repeated.
    let mut state: u64 = 433;
    let bytes: Vec<u8> = (0..40_000)
        .map(|_| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            (state >> 33) as u8
        })
        .collect();
    assert_eq!(read_bytes("casuale.pdf", &bytes), Err(ReadError::Damaged));
}

fn a_page_tree_that_contains_itself_is_contained() {
    let looping = pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [2 0 R] /Count 1 >>".to_vec(),
    ]);
    assert_eq!(read_bytes("albero.pdf", &looping), Err(ReadError::Damaged));
}

fn a_looping_parent_is_contained() {
    let looping = pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 /Parent 3 0 R >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /Contents 4 0 R /MediaBox [0 0 612 792] >>".to_vec(),
        stream("", b"BT /F1 12 Tf 72 700 Td (Ciclo) Tj ET"),
    ]);
    let outcome = read_bytes("genitore.pdf", &looping);
    // `pdf_oxide` finds no text (the font is not defined); the system's renderer draws the
    // word with a font of its own, and its OCR, where there is one, reads it.
    let read_by_ocr = |read: &PdfText| read.ocr_pages == [1] && read.text.text == "Ciclo";
    assert!(
        matches!(
            &outcome,
            Err(ReadError::NoText | ReadError::NoOcr | ReadError::Damaged)
        ) || outcome.as_ref().is_ok_and(read_by_ocr),
        "{outcome:?}"
    );
}

fn deep_nesting_is_contained() {
    // Arrays nested 200,000 deep, reachable from the page: `pdf_oxide` 0.3.78 overflows its
    // stack on it (measured in the spike). Here it must be a code, and this process alive.
    let mut deep = vec![b'['; 200_000];
    deep.extend(vec![b']'; 200_000]);
    let nested = pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots 4 0 R >>".to_vec(),
        deep,
    ]);
    let outcome = read_bytes("annidato.pdf", &nested);
    println!("  deep nesting: {outcome:?}");
    assert!(
        matches!(
            outcome,
            Err(ReadError::Unreadable | ReadError::Damaged | ReadError::NoText | ReadError::NoOcr)
        ),
        "{outcome:?}"
    );
}

fn a_child_past_the_deadline_is_stopped() {
    let dir = TempDir::new().unwrap();
    let path = write(&dir, "hang.pdf", &minutes());
    let limits = Limits {
        deadline: Duration::from_millis(500),
        ..Limits::default()
    };
    let started = Instant::now();
    assert_eq!(read(&path, limits), Err(ReadError::TimedOut));
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
}

fn a_flood_of_output_is_cut() {
    let started = Instant::now();
    assert_eq!(
        read_bytes("flood.pdf", &minutes()),
        Err(ReadError::Unreadable)
    );
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
}

fn a_crash_is_unreadable() {
    assert_eq!(
        read_bytes("crash.pdf", &minutes()),
        Err(ReadError::Unreadable)
    );
}

fn the_memory_limit_ends_the_child() {
    let outcome = read_bytes("hog.pdf", &minutes());
    // A child that survives answers with a page, so a limit that was not enforced fails
    // here. macOS may not enforce the limit on the address space (see `pdf::memory`).
    if cfg!(target_os = "macos") {
        println!("  memory limit on macOS: {outcome:?}");
    } else {
        assert_eq!(outcome, Err(ReadError::Unreadable));
    }
}

fn the_limits_are_kept() {
    let dir = TempDir::new().unwrap();
    let path = write(&dir, "verbale.pdf", &minutes());
    let pages = Limits {
        max_pages: 2,
        ..Limits::default()
    };
    assert_eq!(read(&path, pages), Err(ReadError::TooLong));
    let chars = Limits {
        max_chars: 30,
        ..Limits::default()
    };
    assert_eq!(read(&path, chars), Err(ReadError::TooLong));
    let bytes = Limits {
        max_file_bytes: 200,
        ..Limits::default()
    };
    assert_eq!(read(&path, bytes), Err(ReadError::TooLarge));
    assert_eq!(
        read(&dir.path().join("assente.pdf"), Limits::default()),
        Err(ReadError::Unreadable)
    );
}

/// Whether this computer read the scans; when not, says so on a line of its own. Only
/// Windows has OCR here, so elsewhere it must be unavailable.
fn ocr_here(read: &PdfText) -> bool {
    if read.ocr == OcrOutcome::Unavailable {
        println!("  (no OCR on this computer: the scanned pages' text is not checked)");
        return false;
    }
    if cfg!(not(windows)) {
        panic!("OCR on a platform that has none: {:?}", read.ocr);
    }
    true
}

/// The share of the words of `truth` found in `text`, in the same order.
fn score(truth: &str, text: &str) -> f64 {
    let truth = words(truth);
    lcs(&truth, &words(text)) as f64 / truth.len() as f64
}

/// The text of the scanned pages of `scanned.pdf`.
const SCANS: [&str; 2] = [
    "Verbale della riunione. La consegna del progetto è prevista entro la fine del mese. \
     Perché il preventivo sia approvato, la città chiede due copie firmate.",
    "Minutes of the meeting. The steering group agreed to move the review to the second \
     week. Each team will report its open risks with an owner and a date.",
];

fn scanned_pages_are_read_with_ocr() {
    let read = read(&fixture("scanned.pdf"), Limits::default()).unwrap();
    assert_eq!(read.page_count(), 3);
    let pages = page_texts(&read);
    assert_eq!(pages[0].trim(), "Allegati scansionati alla pratica");
    if !ocr_here(&read) {
        assert_eq!(read.empty_pages, [2, 3]);
        assert!(read.ocr_pages.is_empty());
        return;
    }
    assert_eq!(read.ocr, OcrOutcome::Done);
    assert_eq!(read.ocr_pages, [2, 3]);
    assert!(read.empty_pages.is_empty());
    for (truth, page) in SCANS.iter().zip(&pages[1..]) {
        let score = score(truth, page);
        println!("  OCR, words in order: {score:.2}");
        assert!(score >= 0.9, "{score}: {page}");
    }
    // The heading is a paragraph of its own: a block of the text.
    let heading = read.text.blocks.iter().any(|&start| {
        let block: String = read.text.text.chars().skip(start).take(23).collect();
        block == "Verbale della riunione\n"
    });
    assert!(heading, "{}", read.text.text);
}

fn the_ocr_page_cap_is_kept() {
    let limits = Limits {
        max_ocr_pages: 1,
        ..Limits::default()
    };
    let read = read(&fixture("scanned.pdf"), limits).unwrap();
    if !ocr_here(&read) {
        return;
    }
    assert_eq!(read.ocr, OcrOutcome::Partial);
    assert_eq!(read.ocr_pages, [2]);
    assert_eq!(read.empty_pages, [3]);
}

fn ocr_extends_the_deadline() {
    let dir = TempDir::new().unwrap();
    let path = write(&dir, "slow-ocr.pdf", &minutes());
    let limits = Limits {
        deadline: Duration::from_millis(500),
        ocr_page_time: Duration::from_secs(5),
        ..Limits::default()
    };
    let read = read(&path, limits).unwrap();
    assert_eq!(read.ocr_pages, [1]);
    assert_eq!(read.ocr, OcrOutcome::Done);
}

fn an_announcement_cannot_buy_unbounded_time() {
    let dir = TempDir::new().unwrap();
    let path = write(&dir, "greedy-ocr.pdf", &minutes());
    let limits = Limits {
        deadline: Duration::from_millis(300),
        max_ocr_pages: 2,
        ocr_page_time: Duration::from_millis(500),
        ..Limits::default()
    };
    let started = Instant::now();
    assert_eq!(read(&path, limits), Err(ReadError::TimedOut));
    // Two pages of half a second and one to answer, not a million pages.
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
}

// ---- importing PDFs ---------------------------------------------------------------------

fn import(library: &mut Library, paths: &[PathBuf]) -> ImportReport {
    let program = std::env::current_exe().unwrap();
    import_into(library, paths, &program).unwrap()
}

fn kept_folders(library: &Library) -> usize {
    std::fs::read_dir(library.root().join("documents"))
        .map(|entries| entries.count())
        .unwrap_or(0)
}

fn a_pdf_becomes_a_document_with_its_pages() {
    let files = TempDir::new().unwrap();
    let bytes = minutes();
    let path = write(&files, "Verbale.pdf", &bytes);
    let dir = TempDir::new().unwrap();
    let mut library = Library::open(dir.path()).unwrap();

    let report = import(&mut library, std::slice::from_ref(&path));
    assert!(report.skipped.is_empty(), "{:?}", report.skipped);
    let imported = &report.imported[0];
    assert_eq!(imported.kind, SourceKind::Document);
    assert_eq!(imported.title, "Verbale");
    // Page 2 is an image: the document is imported, and the import says so.
    assert_eq!(imported.empty_pages, 1);

    let file = library.document_file(imported.id).unwrap().unwrap();
    assert_eq!(file.format, "pdf");
    assert_eq!(file.file_name, "Verbale.pdf");
    assert_eq!(file.page_count, Some(3));
    let kept = file.original_path.unwrap();
    assert_eq!(kept, format!("documents/{}/original.pdf", imported.id));
    assert_eq!(std::fs::read(library.root().join(&kept)).unwrap(), bytes);

    let version = library.current_version(imported.id).unwrap().unwrap();
    assert!(version.is_sealed());
    let text = version.body.unwrap();
    assert!(text.contains("Perché la città è così vicina"), "{text}");
    let pages = library.document_pages(version.id).unwrap();
    assert_eq!(pages.len(), 3);
    let at = |start: usize| -> String { text.chars().skip(start).take(7).collect() };
    assert_eq!(at(pages[0]), "Verbale");
    assert_eq!(at(pages[2]), "Azioni ");

    // The same file under another name is the same document; its copy is not kept twice.
    let again = write(&files, "Verbale (copia).pdf", &bytes);
    let report = import(&mut library, &[again]);
    assert_eq!(report.skipped[0].reason, SkipReason::Duplicate);
    assert_eq!(kept_folders(&library), 1);
}

fn a_pdf_that_cannot_be_read_says_why_and_leaves_no_copy() {
    let files = TempDir::new().unwrap();
    let scanned = write(
        &files,
        "Scansione.pdf",
        &document(&[Page::Image, Page::Image]),
    );
    let whole = minutes();
    let cut = write(&files, "Troncato.pdf", &whole[..whole.len() * 6 / 10]);
    let protected = files.path().join("Protetto.pdf");
    std::fs::copy(fixture("user-password.pdf"), &protected).unwrap();
    let dir = TempDir::new().unwrap();
    let mut library = Library::open(dir.path()).unwrap();

    let report = import(&mut library, &[scanned, cut, protected]);
    assert!(report.imported.is_empty());
    let reasons: Vec<SkipReason> = report.skipped.iter().map(|file| file.reason).collect();
    // Blank scans: OCR finds nothing on them, or there is no OCR to read them with.
    assert!(
        matches!(reasons[0], SkipReason::PdfNoText | SkipReason::PdfNoOcr),
        "{reasons:?}"
    );
    if cfg!(not(windows)) {
        assert_eq!(reasons[0], SkipReason::PdfNoOcr);
    }
    assert_eq!(
        reasons[1..],
        [SkipReason::PdfDamaged, SkipReason::Encrypted]
    );
    assert_eq!(kept_folders(&library), 0);
}

/// The child is given the copy kept in the library, never the user's file, so the text
/// comes from the bytes whose hash is stored even if the file changes meanwhile. A file
/// named `crash.pdf` makes this runner's child crash (`misbehave`); the copy is named
/// `original.pdf`, so it is read.
fn the_reader_reads_the_kept_copy() {
    let files = TempDir::new().unwrap();
    let path = write(&files, "crash.pdf", &minutes());
    let dir = TempDir::new().unwrap();
    let mut library = Library::open(dir.path()).unwrap();

    let report = import(&mut library, &[path]);
    assert!(report.skipped.is_empty(), "{:?}", report.skipped);
    assert_eq!(report.imported.len(), 1);
}

/// `scanned.pdf` is a page of text and two scans: with OCR both scans are read from their
/// image, without it they stay with no text, and either way the document is imported.
fn an_import_says_which_pages_were_read_from_their_image() {
    let ocr = ocr_here(&read(&fixture("scanned.pdf"), Limits::default()).unwrap());
    let files = TempDir::new().unwrap();
    let path = files.path().join("Allegati.pdf");
    std::fs::copy(fixture("scanned.pdf"), &path).unwrap();
    let dir = TempDir::new().unwrap();
    let mut library = Library::open(dir.path()).unwrap();

    let report = import(&mut library, &[path]);
    assert!(report.skipped.is_empty(), "{:?}", report.skipped);
    let imported = &report.imported[0];
    if ocr {
        assert_eq!((imported.ocr_pages, imported.empty_pages), (2, 0));
    } else {
        assert_eq!((imported.ocr_pages, imported.empty_pages), (0, 2));
    }
    let version = library.current_version(imported.id).unwrap().unwrap();
    assert_eq!(library.document_pages(version.id).unwrap().len(), 3);
}

// ---- the samples' scores ----------------------------------------------------------------

fn words(text: &str) -> Vec<String> {
    let text: String = text.nfkc().collect::<String>().to_lowercase();
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The length of the longest common subsequence of two lists of words.
fn lcs(a: &[String], b: &[String]) -> usize {
    let mut previous = vec![0usize; b.len() + 1];
    for x in a {
        let mut current = vec![0usize; b.len() + 1];
        for (j, y) in b.iter().enumerate() {
            current[j + 1] = if x == y {
                previous[j] + 1
            } else {
                previous[j + 1].max(current[j])
            };
        }
        previous = current;
    }
    previous[b.len()]
}

/// The text of each page of a reading, from where each page starts.
fn page_texts(read: &PdfText) -> Vec<String> {
    let chars: Vec<char> = read.text.text.chars().collect();
    (0..read.pages.len())
        .map(|index| {
            let start = read.pages[index];
            let end = read.pages.get(index + 1).copied().unwrap_or(chars.len());
            chars[start.min(end)..end].iter().collect()
        })
        .collect()
}

fn samples() {
    let Some(folder) = std::env::var_os("TRAMA_PDF_SAMPLES") else {
        println!("  (no TRAMA_PDF_SAMPLES: the samples' scores are skipped)");
        return;
    };
    let mut names: Vec<PathBuf> = std::fs::read_dir(&folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "pdf"))
        .filter(|path| path.with_extension("txt").exists())
        .collect();
    names.sort();
    println!(
        "\n| Sample | Result | Words in order | Pages right | Pages with no text | Pages read with OCR | ms |"
    );
    println!("|---|---|---|---|---|---|---|");
    for path in names {
        let truth = std::fs::read_to_string(path.with_extension("txt")).unwrap();
        let truth: Vec<Vec<String>> = truth.split('\u{c}').map(words).collect();
        let started = Instant::now();
        let outcome = read(&path, Limits::default());
        let ms = started.elapsed().as_millis();
        let name = path.file_stem().unwrap().to_string_lossy();
        match outcome {
            Err(error) => println!("| {name} | {} | | | | | {ms} |", error.as_str()),
            Ok(read) => {
                let pages: Vec<Vec<String>> = page_texts(&read).iter().map(|p| words(p)).collect();
                let all_truth: Vec<String> = truth.concat();
                let all_out: Vec<String> = pages.concat();
                let overall = if all_truth.len() * all_out.len() < 5_000_000 {
                    lcs(&all_truth, &all_out)
                } else {
                    truth.iter().zip(&pages).map(|(t, o)| lcs(t, o)).sum()
                };
                let right = truth
                    .iter()
                    .zip(&pages)
                    .filter(|(t, o)| !t.is_empty() && lcs(t, o) * 10 >= t.len() * 9)
                    .count();
                println!(
                    "| {name} | ok | {:.2} | {right}/{} | {:?} | {:?} | {ms} |",
                    overall as f64 / all_truth.len().max(1) as f64,
                    truth.len(),
                    read.empty_pages,
                    read.ocr_pages
                );
            }
        }
    }
}
