//! Word documents (`.docx`).
//!
//! A DOCX file is a zip archive of XML parts; the body is `word/document.xml`, where each
//! paragraph is a `<w:p>` whose runs hold their text in `<w:t>`. The body is streamed, never
//! held as a tree, and read as the document prints with its tracked changes accepted:
//! inserted text is kept, deleted and moved-away text left out. Each paragraph is a block;
//! a table row is one block with its cells joined by ` | `, so a row of a table reads as a
//! line. Text boxes are read where they stand, once (Word also writes a copy of each one
//! for older readers, in `mc:Fallback`, which is skipped).
//!
//! Left out, on purpose: footnotes, endnotes, comments, headers and footers, which live in
//! other parts. Comments are talk about the text, headers repeat on every page; footnotes
//! could be added at the end later if real documents need them.
//!
//! Untrusted input: the archive's entries are counted, the body's declared size is checked
//! and its inflated bytes are counted too (the declared size can lie), and the XML reader
//! never expands entities other than the five XML ones and character references, so a
//! "billion laughs" file has nothing to expand.

use std::io::{BufReader, Cursor, Read};

use quick_xml::Reader;
use quick_xml::escape::resolve_predefined_entity;
use quick_xml::events::Event;
use zip::ZipArchive;

use super::{DocumentText, Limits, ReadError, Result};

/// The part that holds the body of the document.
const BODY: &str = "word/document.xml";

/// The part that holds the document's properties: its author, its dates.
const CORE: &str = "docProps/core.xml";

/// Most bytes read of [`CORE`]: a few hundred in a real file.
const MAX_CORE_BYTES: u64 = 64 * 1024;

/// How a file in the old binary Office format starts. A `.docx` that starts like this is
/// an encrypted one: Word stores a document with a password in that container.
const OLE_SIGNATURE: &[u8] = &[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1];

/// How a zip archive starts.
const ZIP_SIGNATURE: &[u8] = b"PK";

/// Elements whose content is never text of the document: properties, the copy of text
/// boxes for older readers, and tracked deletions and moves away.
const SKIPPED: &[&str] = &[
    "pPr", "rPr", "tblPr", "trPr", "tcPr", "sectPr", "Fallback", "del", "moveFrom",
];

/// Reads the text of a DOCX file within the default [`Limits`].
pub fn read(bytes: &[u8]) -> Result<DocumentText> {
    read_with(bytes, Limits::default())
}

/// Reads the text of a DOCX file within `limits`.
pub fn read_with(bytes: &[u8], limits: Limits) -> Result<DocumentText> {
    if bytes.starts_with(OLE_SIGNATURE) {
        return Err(ReadError::Encrypted);
    }
    if !bytes.starts_with(ZIP_SIGNATURE) {
        return Err(ReadError::Damaged);
    }
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|_| ReadError::Damaged)?;
    if archive.len() > limits.max_entries {
        return Err(ReadError::TooLarge);
    }
    let body = archive.by_name(BODY).map_err(|_| ReadError::Damaged)?;
    if body.encrypted() {
        return Err(ReadError::Encrypted);
    }
    if body.size() > limits.max_part_bytes {
        return Err(ReadError::TooLarge);
    }
    let bounded = Bounded {
        inner: body,
        left: limits.max_part_bytes,
        exceeded: false,
    };
    let mut reader = Reader::from_reader(BufReader::new(bounded));
    let walked = Walker::new(limits.max_chars).walk(&mut reader);
    // A body cut at the limit reads as broken XML: say why it was cut instead.
    if reader.get_ref().get_ref().exceeded {
        return Err(ReadError::TooLarge);
    }
    let text = walked?;
    if text.text.is_empty() {
        return Err(ReadError::NoText);
    }
    Ok(text)
}

/// When the document was last saved, in milliseconds since 1970 (UTC), as its properties
/// say (`dcterms:modified`, else `dcterms:created`): a copy of the file, downloaded or
/// sent, has a new modified time, its properties keep the document's own. `None` when the
/// file has no such date, or one that can't be right (before 1980, the first date a zip
/// archive can hold). Reads at most [`MAX_CORE_BYTES`] of the part.
pub fn written_at(bytes: &[u8]) -> Option<i64> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).ok()?;
    let core = archive.by_name(CORE).ok()?;
    if core.encrypted() || core.size() > MAX_CORE_BYTES {
        return None;
    }
    let bounded = Bounded {
        inner: core,
        left: MAX_CORE_BYTES,
        exceeded: false,
    };
    let mut reader = Reader::from_reader(BufReader::new(bounded));
    let (mut modified, mut created) = (None, None);
    let mut inside: Option<bool> = None;
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf).ok()? {
            Event::Start(element) => {
                inside = match element.local_name().as_ref() {
                    "modified" => Some(true),
                    "created" => Some(false),
                    _ => None,
                };
            }
            Event::Text(text) => {
                if let Some(is_modified) = inside {
                    let at = w3c_date(&text.xml10_content());
                    if is_modified {
                        modified = modified.or(at);
                    } else {
                        created = created.or(at);
                    }
                }
            }
            Event::End(_) => inside = None,
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    if reader.get_ref().get_ref().exceeded {
        return None;
    }
    modified.or(created)
}

/// A date of the W3C profile of ISO 8601 that documents use (`2025-05-01T09:30:00Z`,
/// `2025-05-01T11:30:00+02:00`, `2025-05-01`), in milliseconds since 1970 (UTC).
fn w3c_date(text: &str) -> Option<i64> {
    let text = text.trim();
    let number = |from: usize, len: usize| -> Option<i64> {
        let part = text.get(from..from + len)?;
        part.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| part.parse().ok())?
    };
    let (year, month, day) = (number(0, 4)?, number(5, 2)?, number(8, 2)?);
    if text.get(4..5) != Some("-") || text.get(7..8) != Some("-") {
        return None;
    }
    if year < 1980 || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let days = crate::storage::usage::days_from_civil(year, month as u32, day as u32);
    let mut seconds = days * 86_400;
    if text.len() > 10 {
        if text.get(10..11) != Some("T") || text.get(13..14) != Some(":") {
            return None;
        }
        let (hour, minute) = (number(11, 2)?, number(14, 2)?);
        let mut at = 16;
        let second = if text.get(16..17) == Some(":") {
            at = 19;
            number(17, 2)?
        } else {
            0
        };
        // A fraction of a second is left out.
        if text.get(at..at + 1) == Some(".") {
            at += 1;
            while text.as_bytes().get(at).is_some_and(u8::is_ascii_digit) {
                at += 1;
            }
        }
        if hour > 23 || minute > 59 || second > 60 {
            return None;
        }
        seconds += hour * 3_600 + minute * 60 + second;
        match text.get(at..)? {
            "Z" | "" => {}
            zone => {
                let sign = match zone.get(..1)? {
                    "+" => 1,
                    "-" => -1,
                    _ => return None,
                };
                let zone_number = |from: usize| -> Option<i64> {
                    let part = zone.get(from..from + 2)?;
                    part.bytes()
                        .all(|b| b.is_ascii_digit())
                        .then(|| part.parse().ok())?
                };
                if zone.len() != 6 || zone.get(3..4) != Some(":") {
                    return None;
                }
                seconds -= sign * (zone_number(1)? * 3_600 + zone_number(4)? * 60);
            }
        }
    }
    Some(seconds * 1_000)
}

/// A reader that ends after `left` bytes, and remembers whether there was more.
struct Bounded<R> {
    inner: R,
    left: u64,
    exceeded: bool,
}

impl<R: Read> Read for Bounded<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.left == 0 {
            let mut probe = [0u8; 1];
            if self.inner.read(&mut probe)? > 0 {
                self.exceeded = true;
            }
            return Ok(0);
        }
        let most = usize::try_from(self.left).map_or(buf.len(), |left| left.min(buf.len()));
        let read = self.inner.read(&mut buf[..most])?;
        self.left -= read as u64;
        Ok(read)
    }
}

/// A table row being read: its cells so far.
struct Row {
    cells: Vec<String>,
}

/// Walks the body's XML and writes its blocks.
struct Walker {
    out: DocumentText,
    chars: usize,
    max_chars: usize,
    /// The paragraphs being read; more than one when a text box sits inside a paragraph.
    paragraphs: Vec<String>,
    /// The table rows being read; more than one inside a nested table.
    rows: Vec<Row>,
    /// Inside `<w:t>`.
    in_text: bool,
    /// How deep inside a [`SKIPPED`] element; 0 outside.
    skip: usize,
}

impl Walker {
    fn new(max_chars: usize) -> Self {
        Self {
            out: DocumentText::new(),
            chars: 0,
            max_chars,
            paragraphs: Vec::new(),
            rows: Vec::new(),
            in_text: false,
            skip: 0,
        }
    }

    fn walk<R: std::io::BufRead>(mut self, reader: &mut Reader<R>) -> Result<DocumentText> {
        let mut buf = Vec::new();
        loop {
            match reader
                .read_event_into(&mut buf)
                .map_err(|_| ReadError::Damaged)?
            {
                Event::Start(element) => self.start(element.local_name().as_ref())?,
                Event::Empty(element) => self.empty(element.local_name().as_ref()),
                Event::End(element) => self.end(element.local_name().as_ref())?,
                Event::Text(text) if self.reading() => {
                    self.push_text(&text.xml10_content())?;
                }
                Event::GeneralRef(reference) if self.reading() => {
                    let resolved = match reference.resolve_char_ref() {
                        Ok(Some(c)) => Some(c.to_string()),
                        Ok(None) => {
                            resolve_predefined_entity(&reference.xml10_content()).map(str::to_owned)
                        }
                        Err(_) => return Err(ReadError::Damaged),
                    };
                    if let Some(text) = resolved {
                        self.push_text(&text)?;
                    }
                }
                Event::Eof => break,
                _ => {}
            }
            buf.clear();
        }
        Ok(self.out)
    }

    fn reading(&self) -> bool {
        self.in_text && self.skip == 0
    }

    fn start(&mut self, name: &str) -> Result<()> {
        if self.skip > 0 || SKIPPED.contains(&name) {
            self.skip += 1;
            return Ok(());
        }
        match name {
            "p" => self.paragraphs.push(String::new()),
            "t" => self.in_text = true,
            "tr" => self.rows.push(Row { cells: Vec::new() }),
            "tc" => {
                if let Some(row) = self.rows.last_mut() {
                    row.cells.push(String::new());
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn empty(&mut self, name: &str) {
        if self.skip > 0 {
            return;
        }
        let Some(paragraph) = self.paragraphs.last_mut() else {
            return;
        };
        match name {
            "tab" => paragraph.push('\t'),
            "br" | "cr" => paragraph.push('\n'),
            "noBreakHyphen" => paragraph.push('-'),
            _ => {}
        }
    }

    fn end(&mut self, name: &str) -> Result<()> {
        if self.skip > 0 {
            self.skip -= 1;
            return Ok(());
        }
        match name {
            "t" => self.in_text = false,
            "p" => {
                let paragraph = self.paragraphs.pop().unwrap_or_default();
                self.place(&paragraph)?;
            }
            "tr" => {
                if let Some(row) = self.rows.pop() {
                    let cells: Vec<&str> = row
                        .cells
                        .iter()
                        .map(|cell| cell.trim())
                        .filter(|cell| !cell.is_empty())
                        .collect();
                    self.place(&cells.join(" | "))?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Puts finished text where it belongs: inside the paragraph around it (a text box),
    /// in the cell of the row being read, or as a block of its own.
    fn place(&mut self, text: &str) -> Result<()> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(());
        }
        if let Some(outer) = self.paragraphs.last_mut() {
            append(outer, text);
        } else if let Some(cell) = self.rows.last_mut().and_then(|row| row.cells.last_mut()) {
            append(cell, text);
        } else {
            self.out.push_block(text, &mut self.chars, self.max_chars)?;
        }
        Ok(())
    }

    fn push_text(&mut self, text: &str) -> Result<()> {
        let Some(paragraph) = self.paragraphs.last_mut() else {
            return Ok(());
        };
        paragraph.push_str(text);
        // One paragraph longer than the whole limit is not waited for until it ends.
        if paragraph.len() > self.max_chars.saturating_mul(4) {
            return Err(ReadError::TooLong);
        }
        Ok(())
    }
}

/// Adds `text` to `to`, a space between them.
fn append(to: &mut String, text: &str) {
    if !to.is_empty() && !to.ends_with(char::is_whitespace) {
        to.push(' ');
    }
    to.push_str(text);
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    use super::*;

    const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006""#;

    /// A DOCX archive whose body holds `body` (the content of `<w:body>`), deflated.
    fn docx(body: &str) -> Vec<u8> {
        archive(&[(
            BODY,
            format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document {NS}><w:body>{body}</w:body></w:document>"#
            )
            .as_bytes(),
        )])
    }

    fn archive(parts: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (name, bytes) in parts {
            zip.start_file(*name, options).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn para(text: &str) -> String {
        format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>")
    }

    /// A DOCX archive with a body and a `docProps/core.xml` holding `properties`.
    fn with_properties(properties: &str) -> Vec<u8> {
        let core = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dcterms="http://purl.org/dc/terms/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">{properties}</cp:coreProperties>"#
        );
        archive(&[
            (
                BODY,
                format!(
                    r#"<w:document {NS}><w:body>{}</w:body></w:document>"#,
                    para("Testo")
                )
                .as_bytes(),
            ),
            (CORE, core.as_bytes()),
        ])
    }

    #[test]
    fn the_date_comes_from_the_properties_when_they_hold_one() {
        let created =
            r#"<dcterms:created xsi:type="dcterms:W3CDTF">2025-04-30T08:00:00Z</dcterms:created>"#;
        let modified = r#"<dcterms:modified xsi:type="dcterms:W3CDTF">2025-05-01T11:30:00+02:00</dcterms:modified>"#;
        // 2025-05-01T09:30:00Z.
        assert_eq!(
            written_at(&with_properties(&format!("{created}{modified}"))),
            Some(1_746_091_800_000)
        );
        // Without a date of last save, the date it was created.
        assert_eq!(
            written_at(&with_properties(created)),
            Some(1_746_000_000_000)
        );
        // No properties, no date, or a date that can't be right: the caller uses the file's.
        assert_eq!(written_at(&docx(&para("Testo"))), None);
        assert_eq!(
            written_at(&with_properties("<dc:title>Offerta</dc:title>")),
            None
        );
        let zero = r#"<dcterms:modified xsi:type="dcterms:W3CDTF">1601-01-01T00:00:00Z</dcterms:modified>"#;
        assert_eq!(written_at(&with_properties(zero)), None);
        assert_eq!(written_at(b"not a zip"), None);
    }

    #[test]
    fn a_w3c_date_reads_in_its_forms() {
        assert_eq!(w3c_date("1970-01-01"), None, "before 1980");
        assert_eq!(w3c_date("2025-05-01"), Some(1_746_057_600_000));
        assert_eq!(w3c_date("2025-05-01T09:30Z"), Some(1_746_091_800_000));
        assert_eq!(
            w3c_date("2025-05-01T09:30:00.123Z"),
            Some(1_746_091_800_000)
        );
        assert_eq!(
            w3c_date("2025-05-01T04:30:00-05:00"),
            Some(1_746_091_800_000)
        );
        assert_eq!(w3c_date("2025-13-01"), None);
        assert_eq!(w3c_date("2025-05-01T25:00:00Z"), None);
        assert_eq!(w3c_date("2025-05-01T09:30:00+0200"), None);
        assert_eq!(w3c_date("maggio 2025"), None);
    }

    #[test]
    fn paragraphs_become_blocks_with_their_start() {
        let body = format!(
            "{}{}<w:p/>{}",
            para("Offerta fornitori"),
            "<w:p><w:pPr><w:tabs><w:tab w:val=\"left\" w:pos=\"720\"/></w:tabs></w:pPr>\
             <w:r><w:t xml:space=\"preserve\">Marco manda </w:t></w:r>\
             <w:r><w:rPr><w:b/></w:rPr><w:t>l&apos;offerta</w:t></w:r>\
             <w:r><w:tab/><w:t>entro venerd&#236;</w:t></w:r></w:p>",
            para("Fine"),
        );
        let read = read(&docx(&body)).unwrap();
        assert_eq!(
            read.text,
            "Offerta fornitori\n\nMarco manda l'offerta\tentro venerdì\n\nFine"
        );
        let starts: Vec<String> = read
            .blocks
            .iter()
            .map(|&start| read.text.chars().skip(start).take(5).collect())
            .collect();
        assert_eq!(starts, ["Offer", "Marco", "Fine"]);
    }

    #[test]
    fn tracked_changes_read_as_accepted() {
        let body = "<w:p><w:r><w:t>Consegna a </w:t></w:r>\
             <w:del w:id=\"1\"><w:r><w:delText>marzo</w:delText></w:r></w:del>\
             <w:ins w:id=\"2\"><w:r><w:t>aprile</w:t></w:r></w:ins></w:p>\
             <w:moveFrom w:id=\"3\"><w:r><w:t>spostato via</w:t></w:r></w:moveFrom>";
        assert_eq!(read(&docx(body)).unwrap().text, "Consegna a aprile");
    }

    #[test]
    fn a_table_row_is_one_block_with_its_cells() {
        let cell = |text: &str| format!("<w:tc><w:tcPr/>{}</w:tc>", para(text));
        let body = format!(
            "{}<w:tbl><w:tblPr/><w:tr>{}{}<w:tc><w:p/></w:tc></w:tr><w:tr>{}{}</w:tr></w:tbl>",
            para("Scadenze"),
            cell("Chi"),
            cell("Cosa"),
            cell("Marco"),
            cell("Offerta"),
        );
        let read = read(&docx(&body)).unwrap();
        assert_eq!(read.text, "Scadenze\n\nChi | Cosa\n\nMarco | Offerta");
        assert_eq!(read.blocks.len(), 3);
    }

    #[test]
    fn a_text_box_is_read_once() {
        let body = format!(
            "<w:p><w:r><w:t>Prima</w:t></w:r><w:r><mc:AlternateContent>\
             <mc:Choice><w:txbxContent>{}</w:txbxContent></mc:Choice>\
             <mc:Fallback><w:txbxContent>{}</w:txbxContent></mc:Fallback>\
             </mc:AlternateContent></w:r></w:p>",
            para("Nel riquadro"),
            para("Nel riquadro"),
        );
        assert_eq!(read(&docx(&body)).unwrap().text, "Prima Nel riquadro");
    }

    #[test]
    fn a_file_that_is_not_a_docx_is_damaged() {
        assert_eq!(read(b"%PDF-1.7"), Err(ReadError::Damaged));
        assert_eq!(read(b"PK\x03\x04 broken"), Err(ReadError::Damaged));
        // A zip archive with no body.
        let other = archive(&[("word/styles.xml", b"<w:styles/>")]);
        assert_eq!(read(&other), Err(ReadError::Damaged));
        // Broken XML.
        let broken = archive(&[(BODY, b"<w:document><w:body><w:p></w:body>")]);
        assert_eq!(read(&broken), Err(ReadError::Damaged));
    }

    #[test]
    fn an_encrypted_docx_is_said() {
        let mut ole = OLE_SIGNATURE.to_vec();
        ole.extend([0; 504]);
        assert_eq!(read(&ole), Err(ReadError::Encrypted));
    }

    #[test]
    fn a_document_with_no_text_is_said() {
        let body = "<w:p><w:r><w:drawing/></w:r></w:p><w:sectPr/>";
        assert_eq!(read(&docx(body)), Err(ReadError::NoText));
    }

    #[test]
    fn a_body_that_inflates_past_the_limit_is_refused() {
        // A few kilobytes that inflate to a megabyte: a small "zip bomb".
        let body = docx(&format!(
            "<w:p><w:r><w:t>{}</w:t></w:r></w:p>",
            " ".repeat(1 << 20)
        ));
        assert!(body.len() < 64 * 1024);
        let limits = Limits {
            max_part_bytes: 512 * 1024,
            ..Limits::default()
        };
        assert_eq!(read_with(&body, limits), Err(ReadError::TooLarge));
        // The counted bytes stop it even when the declared size is not checked.
        let reader = Bounded {
            inner: Cursor::new(vec![b'x'; 10]),
            left: 4,
            exceeded: false,
        };
        let mut bounded = reader;
        let mut all = Vec::new();
        bounded.read_to_end(&mut all).unwrap();
        assert_eq!(all.len(), 4);
        assert!(bounded.exceeded);
    }

    #[test]
    fn too_many_entries_or_too_much_text_are_refused() {
        let many: Vec<(String, &[u8])> = (0..20).map(|n| (format!("x/{n}"), &b""[..])).collect();
        let parts: Vec<(&str, &[u8])> = many.iter().map(|(n, b)| (n.as_str(), *b)).collect();
        let limits = Limits {
            max_entries: 10,
            ..Limits::default()
        };
        assert_eq!(
            read_with(&archive(&parts), limits),
            Err(ReadError::TooLarge)
        );

        let long = docx(&para("parola ").repeat(100));
        let limits = Limits {
            max_chars: 300,
            ..Limits::default()
        };
        assert_eq!(read_with(&long, limits), Err(ReadError::TooLong));
    }
}
