//! Reading the pages that have no text (scans) with the operating system's own OCR.
//!
//! Only the child process calls this: drawing a page means parsing the file a second time,
//! with the system's PDF renderer, and that file may be hostile. The child's memory limit
//! and the parent's deadline hold around it as around the text reader.
//!
//! - **Windows:** `Windows.Data.Pdf` draws the page to a bitmap, `Windows.Media.Ocr` reads
//!   it, with the first of the user's Windows languages it has a recogniser for. With none
//!   installed, or on an edition without the engine, there is no OCR and the pages stay
//!   with no text. All of it through safe calls of the `windows` crate: no `unsafe` here.
//! - **macOS:** Vision and PDFKit will do it; not written yet, because it cannot be built
//!   or tried where this was written. Until then macOS has no OCR, as Linux, which has no
//!   engine of its own.
//!
//! The text of a page comes back as lines, a blank line between paragraphs; the child
//! cleans it as it cleans the text reader's.

/// The OCR engine of this computer, when it has one.
pub(super) fn engine() -> Option<Engine> {
    imp::engine().map(Engine)
}

/// An engine ready to read, in the language it was created with.
pub(super) struct Engine(imp::Engine);

impl Engine {
    /// Opens the document from its bytes for drawing its pages; `None` when the system's
    /// renderer refuses the file.
    pub(super) fn open(&self, bytes: &[u8]) -> Option<Document<'_>> {
        self.0.open(bytes).map(|document| Document {
            engine: &self.0,
            document,
        })
    }
}

/// A document opened by the system's renderer.
pub(super) struct Document<'a> {
    engine: &'a imp::Engine,
    document: imp::Document,
}

impl Document<'_> {
    /// The text of the page at `index` (from 0), as lines and paragraphs; `None` when the
    /// page could not be drawn or read.
    pub(super) fn read_page(&self, index: usize) -> Option<String> {
        self.engine.read_page(&self.document, index)
    }
}

/// A line starts a new paragraph when it is this many times further from the line above
/// than lines usually are from each other on the page.
#[cfg_attr(not(windows), allow(dead_code))]
const PARAGRAPH_GAP: f32 = 1.4;

/// Puts lines together as the text reader gives them: a line break between the lines of a
/// paragraph, a blank line between paragraphs. Each line is its text and the top of its
/// box. A paragraph ends where the next line is much further below than usual, or above
/// (a new column).
#[cfg_attr(not(windows), allow(dead_code))]
fn paragraphs(lines: &[(String, f32)]) -> String {
    let mut pitches: Vec<f32> = lines
        .windows(2)
        .map(|pair| pair[1].1 - pair[0].1)
        .filter(|pitch| *pitch > 0.0)
        .collect();
    pitches.sort_by(f32::total_cmp);
    let usual = pitches.get(pitches.len() / 2).copied();
    let mut text = String::new();
    for (index, (line, top)) in lines.iter().enumerate() {
        if index > 0 {
            let pitch = top - lines[index - 1].1;
            let new_paragraph = match usual {
                Some(usual) => pitch <= 0.0 || pitch > usual * PARAGRAPH_GAP,
                None => false,
            };
            text.push_str(if new_paragraph { "\n\n" } else { "\n" });
        }
        text.push_str(line);
    }
    text
}

#[cfg(windows)]
mod imp {
    use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
    use windows::Graphics::Imaging::{
        BitmapAlphaMode, BitmapDecoder, BitmapEncoder, BitmapPixelFormat, SoftwareBitmap,
    };
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream};

    use super::paragraphs;

    /// The longer side of the image a page is drawn to, in pixels: an A4 page at 200 dpi.
    /// On generated scans (the OCR spike of #433) it read 0.97–1.00 of the words, where
    /// 1654 pixels read 0.91–0.99 and 3300 pixels gained at most a point for 1.7 times the
    /// time. It also bounds the memory of a page whatever size the page claims: about
    /// 22 MB of pixels.
    const LONG_SIDE: u32 = 2339;

    pub(super) struct Engine {
        ocr: OcrEngine,
        /// The longer side of a drawn page: [`LONG_SIDE`], or less if the engine reads only
        /// smaller images.
        side: u32,
    }

    pub(super) struct Document(PdfDocument);

    /// The first of the user's languages that has a recogniser. The engine is `None` when
    /// none has (Windows gives a null engine, which the crate turns into an error), or when
    /// the engine is missing altogether (editions without media features).
    pub(super) fn engine() -> Option<Engine> {
        let ocr = OcrEngine::TryCreateFromUserProfileLanguages().ok()?;
        let side = OcrEngine::MaxImageDimension().map_or(LONG_SIDE, |max| max.min(LONG_SIDE));
        Some(Engine { ocr, side })
    }

    impl Engine {
        /// The renderer gets the bytes the child has already read and checked, through a
        /// stream in memory: the file is not opened a second time, so it cannot change in
        /// between.
        pub(super) fn open(&self, bytes: &[u8]) -> Option<Document> {
            let load = || -> windows::core::Result<PdfDocument> {
                let stream = InMemoryRandomAccessStream::new()?;
                let writer = DataWriter::CreateDataWriter(&stream)?;
                writer.WriteBytes(bytes)?;
                writer.StoreAsync()?.join()?;
                writer.FlushAsync()?.join()?;
                writer.DetachStream()?;
                stream.Seek(0)?;
                PdfDocument::LoadFromStreamAsync(&stream)?.join()
            };
            load().ok().map(Document)
        }

        pub(super) fn read_page(&self, document: &Document, index: usize) -> Option<String> {
            self.read(document, index).ok()
        }

        fn read(&self, document: &Document, index: usize) -> windows::core::Result<String> {
            let index = u32::try_from(index).map_err(|_| windows::core::Error::empty())?;
            let page = document.0.GetPage(index)?;
            let size = page.Size()?;
            // The longer side gets `side` pixels, whatever size the page claims to have.
            let options = PdfPageRenderOptions::new()?;
            if size.Width >= size.Height {
                options.SetDestinationWidth(self.side)?;
            } else {
                options.SetDestinationHeight(self.side)?;
            }
            // A bitmap rather than the default PNG: the spike drew a page in a fifth of the
            // time, and the image is only decoded again.
            options.SetBitmapEncoderId(BitmapEncoder::BmpEncoderId()?)?;
            let image = InMemoryRandomAccessStream::new()?;
            page.RenderWithOptionsToStreamAsync(&image, &options)?
                .join()?;
            let bitmap = BitmapDecoder::CreateAsync(&image)?
                .join()?
                .GetSoftwareBitmapAsync()?
                .join()?;
            drop(image);
            let bitmap = SoftwareBitmap::ConvertWithAlpha(
                &bitmap,
                BitmapPixelFormat::Bgra8,
                BitmapAlphaMode::Premultiplied,
            )?;
            let result = self.ocr.RecognizeAsync(&bitmap)?.join()?;
            let mut lines = Vec::new();
            for line in result.Lines()? {
                let mut top = f32::MAX;
                for word in line.Words()? {
                    top = top.min(word.BoundingRect()?.Y);
                }
                lines.push((line.Text()?.to_string(), top));
            }
            Ok(paragraphs(&lines))
        }
    }
}

#[cfg(not(windows))]
mod imp {
    //! No OCR on this platform (yet): nothing can be created, so nothing is ever read.

    pub(super) enum Engine {}

    pub(super) enum Document {}

    pub(super) fn engine() -> Option<Engine> {
        None
    }

    impl Engine {
        pub(super) fn open(&self, _bytes: &[u8]) -> Option<Document> {
            match *self {}
        }

        pub(super) fn read_page(&self, _document: &Document, _index: usize) -> Option<String> {
            match *self {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(list: &[(&str, f32)]) -> Vec<(String, f32)> {
        list.iter()
            .map(|(text, top)| (text.to_string(), *top))
            .collect()
    }

    #[test]
    fn a_wider_gap_starts_a_paragraph() {
        let page = lines(&[
            ("Verbale della riunione", 100.0),
            ("La consegna del progetto", 160.0),
            ("è prevista entro il mese.", 200.0),
            ("Perché il preventivo", 240.0),
            ("Azioni decise", 330.0),
            ("Preventivo entro venerdì.", 370.0),
        ]);
        assert_eq!(
            paragraphs(&page),
            "Verbale della riunione\n\nLa consegna del progetto\nè prevista entro il mese.\n\
             Perché il preventivo\n\nAzioni decise\nPreventivo entro venerdì."
        );
    }

    #[test]
    fn a_line_above_the_last_starts_a_paragraph() {
        let page = lines(&[
            ("prima colonna", 100.0),
            ("ancora la prima", 140.0),
            ("e la sua fine", 180.0),
            ("seconda colonna", 100.0),
        ]);
        assert_eq!(
            paragraphs(&page),
            "prima colonna\nancora la prima\ne la sua fine\n\nseconda colonna"
        );
    }

    #[test]
    fn one_line_or_none_is_itself() {
        assert_eq!(paragraphs(&lines(&[("Verbale", 10.0)])), "Verbale");
        assert_eq!(paragraphs(&[]), "");
    }
}
