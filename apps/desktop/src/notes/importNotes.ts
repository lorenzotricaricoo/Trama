import { isTauri } from '@tauri-apps/api/core';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import { useCallback, useEffect, useRef, useState } from 'react';
import { commands, type ImportPayload, type SkipReason } from '../bindings';
import type { Translate } from '../i18n/catalogs';
import { allValues } from '../lib/values';

/**
 * Largest file imported, in megabytes, and most files at once: the same limits as
 * `crates/core/src/import.rs` (a test in `src-tauri/src/notes.rs` checks they match).
 */
const MAX_FILE_MB = 2;
const MAX_DOCUMENT_MB = 50;
const MAX_FILES = 1000;

/** Why a file was not imported (see `SkipReason` in the core). */
export type { SkipReason } from '../bindings';

/** What an import did (see `import_notes` in `src-tauri/src/notes.rs`). */
export type ImportResult = ImportPayload;

/** Imports Markdown and text files as notes and Word files and PDFs as documents, folders too. */
const importNotes = (paths: string[]) => commands.importNotes(paths);

/** Asks for files to import in the system's open panel; empty when cancelled. */
const chooseNotesToImport = (title: string, filter: string) =>
  commands.chooseNotesToImport(title, filter);

/** Reasons in the order the message lists them: what the user can act on first. */
export const REASONS = allValues<SkipReason>()([
  'encrypted',
  'no_text',
  'pdf_no_text',
  'pdf_no_ocr',
  'not_text',
  'too_large',
  'document_too_large',
  'too_long',
  'damaged',
  'pdf_damaged',
  'pdf_reader_failed',
  'pdf_timed_out',
  'unsupported',
  'unreadable',
  'duplicate',
  'too_many',
]);

/** File names shown for each reason; the others are counted. */
const NAMES_SHOWN = 2;

/** The names of some files, the rest counted: “a.md, b.md and 3 more”. */
function fileList(t: Translate, names: string[]): string {
  const shown = names.slice(0, NAMES_SHOWN).join(', ');
  const more = names.length - NAMES_SHOWN;
  return more > 0 ? t('import-files-more', { names: shown, count: more }) : shown;
}

/** What arrived, counted: “2 notes”, “1 document”, “1 note and 2 documents”. */
function importedList(t: Translate, result: ImportResult): string {
  const documents = result.imported.filter((source) => source.kind === 'document').length;
  const notes = result.imported.length - documents;
  const counted = {
    notes: t('import-count-notes', { count: notes }),
    documents: t('import-count-documents', { count: documents }),
  };
  if (notes === 0) return counted.documents;
  if (documents === 0) return counted.notes;
  return t('import-count-both', counted);
}

/** The notice after an import: what arrived and why any file was left out. */
export function importMessage(t: Translate, result: ImportResult): string {
  const parts: string[] = [];
  const [first, ...others] = result.imported;
  const documents = result.imported.filter((source) => source.kind === 'document').length;
  if (!first) parts.push(t('import-none'));
  else if (others.length === 0)
    parts.push(t('import-done-one', { title: first.title, kind: first.kind }));
  else parts.push(t('import-done', { list: importedList(t, result), documents }));
  // A PDF with scanned pages: how many were read from their image, and how many have no text.
  for (const source of result.imported) {
    if (source.ocrPages > 0)
      parts.push(t('import-ocr-pages', { title: source.title, count: source.ocrPages }));
    if (source.emptyPages > 0)
      parts.push(t('import-empty-pages', { title: source.title, count: source.emptyPages }));
  }
  for (const reason of REASONS) {
    const names = result.skipped.filter((file) => file.reason === reason).map((file) => file.name);
    if (names.length === 0) continue;
    parts.push(
      t(`import-skip-${reason}`, {
        files: fileList(t, names),
        count: names.length,
        limit: `${reason === 'document_too_large' ? MAX_DOCUMENT_MB : MAX_FILE_MB} MB`,
        max: MAX_FILES,
      }),
    );
  }
  return parts.join(' ');
}

interface NoteImportOptions {
  t: Translate;
  /** Called after every import that ran, with what it did. */
  onImported: (result: ImportResult) => void;
  /** Called when the import itself failed (the library could not be written). */
  onFailed: (error: unknown) => void;
}

/**
 * Importing Markdown and text files as notes (#57, #433): files dropped on the window, or chosen with
 * ⌘O. `dragging` is true while files are held over the window. One import runs at a time.
 */
export function useNoteImport({ t, onImported, onFailed }: NoteImportOptions) {
  const [dragging, setDragging] = useState(false);
  const [importing, setImporting] = useState(false);
  const busy = useRef(false);
  // The latest callbacks, so the drop listener is added once.
  const latest = useRef({ onImported, onFailed });
  useEffect(() => {
    latest.current = { onImported, onFailed };
  });

  const importPaths = useCallback((paths: string[]) => {
    if (paths.length === 0 || busy.current) return;
    busy.current = true;
    setImporting(true);
    importNotes(paths)
      .then((result) => latest.current.onImported(result))
      .catch((error: unknown) => latest.current.onFailed(error))
      .finally(() => {
        busy.current = false;
        setImporting(false);
      });
  }, []);

  const choose = useCallback(() => {
    if (!isTauri() || busy.current) return;
    chooseNotesToImport(t('import-dialog-title'), t('import-dialog-filter'))
      .then(importPaths)
      .catch((error: unknown) => latest.current.onFailed(error));
  }, [t, importPaths]);

  useEffect(() => {
    if (!isTauri()) return;
    const unlisten = getCurrentWebview().onDragDropEvent((event) => {
      const drag = event.payload;
      if (drag.type === 'enter') setDragging(drag.paths.length > 0);
      else if (drag.type === 'leave') setDragging(false);
      else if (drag.type === 'drop') {
        setDragging(false);
        importPaths(drag.paths);
      }
    });
    return () => {
      void unlisten.then((stop) => stop());
    };
  }, [importPaths]);

  return { dragging, importing, choose, importPaths };
}
