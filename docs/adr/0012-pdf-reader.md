# 0012. The PDF reader: pdf_oxide, in a child process

- **Status:** Accepted
- **Date:** 2026-12-08

## Context

Trama will load a PDF as a source ([#433](https://github.com/lorenzotricaricoo/Trama/issues/433)).
The maintainer decided the shape: a pure Rust reader that runs in a child process of
Trama, so a crash, a loop or a stack overflow in the parser is an error code and never a
crash of the app; PDFium only if the text is not good enough; scanned pages read with the
operating system's own OCR, in the same slice as the PDF.

[Principle P3](../principles.md#p3--a-spike-before-every-risky-technology) asks for a
spike with a measurable outcome before production code. The question this spike answers:

> Which of `pdf_oxide`, `lopdf` and `pdf-extract`, run as Trama would run it, gives the
> text of a PDF page by page, in reading order, with the right letters; and does each one
> say *encrypted*, *no text* or *damaged* when that is the case, without hanging?

The maintainer had no real PDFs at hand, so the samples were generated.

## What was measured, and how

### The samples

21 files, each with a `.txt` beside it that holds the text it should give, page by page
(pages separated by a form feed), written from the same source the PDF was made from.
The content is invented, in Italian and English.

- **Microsoft Edge** (headless, "print to PDF", the Chromium engine behind most "Save as
  PDF" files) printed HTML pages: a report of 3 pages with headings; a two-column
  article; a contract with numbered clauses, a table, `€`, `’` and `« »`; meeting minutes
  with a numbered list and a table; 3 pages with running headers and footers ("pagina 1
  di 3"); a landscape page with a table; a page of Italian typography (accents,
  apostrophes, typographic quotes, `€`, words a font joins with ligatures such as
  *fi*, *ffi*, *fl*, and three words broken with a hyphen at the end of a line); a
  document of **160 pages**.
- **LibreOffice** (no Microsoft Word on the machine) exported the contract and the
  minutes from a `.docx` written with `python-docx`: the closest available to a contract
  that comes from Word.
- **Pillow** drew two pages of text as images and saved them as a PDF: a "scanned"
  document with no text. **pypdf** joined two Edge pages and one image page into a mixed
  file, protected the minutes with a user password (AES-128), with only an owner password
  (AES-128 and RC4-128, readable by anyone), and removed the `ToUnicode` maps from the
  minutes' fonts (the case where extraction gives wrong letters).
- Damaged and hostile files: the report cut at 60% of its bytes; 40 kB of random bytes
  named `.pdf`; written by hand, a page tree whose only child is itself, a page whose
  `/Parent` chain loops, and an object of 200,000 nested arrays reachable from a page.

### The candidates

| Crate | Version | Licence | Last release | Crates it pulls (normal deps, approx.) | Text by page |
|---|---|---|---|---|---|
| `pdf_oxide` | 0.3.78 | MIT OR Apache-2.0 | 2026-09-08 | ~148 (it also brings image, font subsetting, Office readers) | `PdfDocument::extract_text(page)` |
| `lopdf` | 0.48.0 | MIT | 2026-12-04 | ~64 | `Document::extract_text(&[page])` |
| `pdf-extract` | 0.12.1 | MIT | 2026-09-16 | ~62 (on `lopdf` 0.42, an older one) | `extract_text_by_pages` |

Versions, licences and dates are from crates.io on the day of the spike; the APIs were
read from the sources of those versions. Each was used with its own text extraction and
nothing added: `lopdf` with its built-in `extract_text`, which turned out to be enough
here.

### The design measured

The one Trama would use. A small **reader** executable takes a library name and a file
path, reads the file with that one library and prints the pages as JSON on standard
output (`{"ok": true, "pages": [...]}`, or `{"ok": false, "code": "encrypted" | "damaged"}`
with exit code 2). A **runner** starts it as a child process, reads its output on a
thread, waits with a deadline (20 s; 120 s for the long file), kills it at the deadline,
and records the wall time, the child's peak working set (Windows
`GetProcessMemoryInfo`) and how it ended: `ok`, `error`, `crash` (any other exit code) or
`timeout`. The runner itself never failed, whatever the child did. Release build,
Windows 11, one run per sample and library.

### The scores

- **Text in order**: the words of the output against the words of the truth (lower
  case, Unicode NFKC, punctuation dropped), as the length of their longest common
  subsequence divided by the number of words in the truth. 1.00 is every word, in order.
- **Right page**: a page counts when its own score is at least 0.90 against the same
  page of the truth.
- **Letters**: of `à è é ì ò ù È ’ “ ” « » €` in the truth, how many came out; of the
  words with ligatures, how many came out whole.

## Results

Each cell: text in order (pages on the right page / pages), then what else was seen.

| Sample | `pdf_oxide` | `lopdf` | `pdf-extract` |
|---|---|---|---|
| report, 3 pages (Edge) | 1.00 (3/3) | 1.00 (3/3) | 0.81 (0/3) |
| two columns (Edge) | 1.00 (1/1) | 1.00 (1/1) | 0.95 (1/1) |
| contract, table (Edge) | 1.00 (2/2), letters 15/15 | 1.00 (2/2), letters 15/15 | 0.73 (0/2), letters 15/15 |
| contract (LibreOffice) | 1.00 (2/2), letters 15/15 | 0.98 (2/2), letters 12/15 | 0.98 (2/2), letters 12/15 |
| minutes, list, table (Edge) | 1.00 (1/1) | 1.00 (1/1) | 0.66 (0/1) |
| minutes (LibreOffice) | 1.00 (1/1), letters 2/2 | 0.99 (1/1), letters 1/2 | 0.99 (1/1), letters 1/2 |
| headers and footers, 3 pages | 1.00 (3/3) | 1.00 (3/3) | 0.48 (0/3) |
| landscape | 1.00 (1/1) | 1.00 (1/1) | 0.87 (0/1) |
| Italian typography | 0.97 (1/1), letters 31/31, ligatures 18/18 | 0.97 (1/1), letters 31/31, ligatures 18/18 (as `ﬁ` glyphs) | 0.52 (0/1), letters 31/31, ligatures 9/18 |
| fonts with no `ToUnicode` map | 0.93 (1/1), *ti* read as `Ɵ` | 0.00: wrong letters | 0.00: empty page |
| owner password only (AES, RC4) | 1.00 (1/1) | 1.00 (1/1) | 0.66 (0/1) |
| user password | **empty page, no error** | `encrypted` | `encrypted` |
| scanned, 2 image pages | 2 empty pages | 2 empty pages | 2 empty pages |
| mixed, page 2 an image | 0.72 (2/3), page 2 empty | 0.72 (2/3), page 2 empty | 0.35 (0/3), page 2 empty |
| truncated at 60% | **3 pages of garbage, no error** | **3 nearly empty pages, no error** | `damaged` |
| random bytes | `damaged` | `damaged` | `damaged` |
| page tree that contains itself | 1 page with an error | 0 pages | 0 pages |
| `/Parent` chain that loops | 1 empty page | 1 page with "reference cycle" | **hangs: killed at 20 s** |
| 200,000 nested arrays | **stack overflow (exit `0xC00000FD`)** | 1 empty page | 1 empty page |

Time and memory on the 160-page file (one run, child process start included):

| | `pdf_oxide` | `lopdf` | `pdf-extract` |
|---|---|---|---|
| Wall time | 249 ms | 119 ms | 180 ms |
| Peak working set | 18.8 MB | 11.9 MB | 10.7 MB |
| Text in order | 1.00, 160/160 pages | 1.00, 160/160 pages | 0.51, 0/160 pages |

On every one-page file the child took 9–20 ms and 5–10 MB.

What is behind the numbers:

- **`pdf-extract` breaks words.** On Edge's PDFs it puts spaces inside words where the
  font is kerned ("quart erly", "Pr ogetto", "Ug o"), which is why its scores are low on
  every Edge file and right on LibreOffice's. It hung on a looping `/Parent` chain.
- **`lopdf` and `pdf-extract` broke `è` in LibreOffice's files**: `lopdf` gave `e`
  and a replacement character, `pdf-extract` gave `e'` (the accent seems to be a separate
  glyph; not examined further). `pdf_oxide` read `è`.
- **`lopdf` leaves ligature glyphs as they are** (`ﬁ`, U+FB01); they are whole words only
  after a Unicode NFKC normalisation, which the scores apply. `pdf_oxide` gives `fi`.
- **A font with no `ToUnicode` map**: `pdf_oxide` recovered almost everything from the
  font itself but read Calibri's *ti* ligature as `Ɵ` ("PresenƟ", "giusƟficato");
  `lopdf` gave wrong letters; `pdf-extract` gave nothing.
- **No library joins a word broken with a hyphen at the end of a line**
  ("con-siderazione"); that is the 0.97 on the typography page. `pdf_oxide` sometimes
  joins the end of one line to the next with no space after punctuation
  ("prosegue.Questa").
- **The two-column sample does not test column order.** Edge writes the text of a
  column before the next one, so even `lopdf`, which follows the content stream, scored
  1.00. Reading order on files whose drawing order is not the reading order was not
  measured.
- **The truncated file is the worst case: two of three libraries say nothing.** Both
  rebuilt the page list from what was left and returned three pages: `pdf_oxide` with
  text that is about half non-ASCII garbage (the fonts were cut off), `lopdf` with the
  headings only (0.01–0.03 of the words). A user would see a document that was
  "imported" with nonsense in it.
- **`pdf_oxide` does not refuse a file with a user password**: it opened it and gave an
  empty page. The crate has `is_encrypted()` and `authenticate()`, which were not tried.
- **`pdf_oxide` overflowed its stack** on deeply nested arrays: in the app's process
  that is the app gone; in a child process it was one exit code.

## Decision

Decided by the maintainer on 8 December 2026, as proposed after the spike:

**`pdf_oxide`, in a child process, with checks of its own around it.** It was the only
one that read every text sample with every word in order and the right letters,
including the LibreOffice files and the font with no Unicode map, and it gives `fi`
rather than a ligature glyph. Its two failures here, a stack overflow and a silent empty
page for a password, are the kind the child process and a few checks turn into codes.

`lopdf` is the fallback, if real files show `pdf_oxide` is not good enough: as good on Edge's files, half the memory and time, fewer
dependencies, and it says `encrypted`; but it broke accents in LibreOffice's files and
gave wrong letters without a Unicode map. `pdf-extract` is not used: it broke words
on the most common producer and hung on a loop.

None of this says PDFium is not needed: the samples were too clean to tell (below).

In the app the child process is Trama's own executable started with a reading flag, as
the plan in #433 says: no second executable is added to the bundle or the installer.

What the child process and the reader must enforce, from what was seen here:

1. **Every reading in a child process, with a deadline** (the hang was real) and a
   **memory limit** (on Windows a job object, on macOS `setrlimit`; not measured here).
   Any exit other than "ok" or a known code is `unreadable`; the app never shows the
   library's message.
2. **`encrypted` checked by the reader, not left to the library**: if the trailer has
   `/Encrypt` and the empty password does not open it, the code is `encrypted`; if the
   empty password opens it (owner password only), read it.
3. **`damaged` checked by the reader too**: a file with no `%%EOF` or no valid
   cross-reference, or that the library had to rebuild, is `damaged`, even if the
   library returns pages. The truncated sample came back as pages with no error.
4. **A plausibility check on the text** of each page (for example the share of letters,
   of control and private-use characters, and of runs of letters of a normal word
   length), so a page of garbage is treated as a page with no text rather than stored.
   This also covers fonts with no Unicode map. Its thresholds need real files; this
   spike did not design them.
5. **Pages with no text are reported by number**: all pages → `no_text` (or OCR); some
   pages → imported, with those pages named (or sent to OCR).
6. **Unicode NFKC on the output** (ligatures, compatibility forms), and the hyphen at a
   line end left as it is: joining it would also join "Jean-Luc" across a line.
7. **A cap on pages and on text produced**, checked in the child, as the plan says.

## What this did not measure

- **These PDFs were generated here, with clean fonts and maps. Real files from Word,
  design tools, scanners and old printers are harder, so every number above is an upper
  bound until the maintainer's own files are tried.** The decision is to be confirmed on
  about twenty real PDFs of the maintainer's kind before the PDF import is released.
- No file from **Microsoft Word** itself (not installed); LibreOffice stood in for it.
- **Reading order** where the drawing order differs from the reading order: real
  two-column papers, text boxes, footnotes, tables drawn cell by cell. The two-column
  sample did not test it.
- **Tables** beyond the order of their cells in simple Edge and LibreOffice tables.
- **macOS and Linux**: everything ran on Windows 11. The memory limit was not set, only
  measured; time and memory are from one run each.
- **PDFium**, `hayro` and the OCR engines' quality on real scans were not measured.
  macOS's Vision and PDFKit could not be tried here.
- Hostile files were three hand-made ones; no fuzzing, no compressed-stream bombs, no
  huge images.
- The `pdf_oxide` functions for encryption (`is_encrypted`, `authenticate`) and its other
  extraction modes (reading-order strategies, tables) were not tried.

## A first look at OCR on Windows

A small Rust program with the `windows` crate at the version already in Trama's
`Cargo.lock` (0.62.2; features `Data_Pdf`, `Media_Ocr`, `Graphics_Imaging`, `Storage`,
`Storage_Streams`, `Globalization`) drew each page with `Windows.Data.Pdf`
(`RenderWithOptionsToStreamAsync`, 1654 px wide, about 200 dpi on A4), decoded it to a
`SoftwareBitmap` and read it with `Windows.Media.Ocr`. It built in 10 s on top of the
spike's other crates and needed no download.

- Languages the engine offered on this PC: `en-US` and `it-IT` (those installed with
  Windows). The largest image it accepts: 10,000 px.
- Scanned sample (one Italian page, one English page) with the `it-IT` engine: **1.00**
  on both pages, in about 0.5 s for the two pages. With `en-US`: 0.99 (`qualità` read as
  `qualitå`).
- Mixed sample with `it-IT`: 1.00 on all three pages, the image page included.

These "scans" are perfect: black Arial on white, drawn by a program, straight, with no
noise. They show the pipeline works and that the engine must be created with the
document's language; they say nothing about the quality on a real scan or a photo.
macOS (Vision, PDFKit) could not be tried here, and Linux has no system engine.
