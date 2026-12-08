import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { App } from '../App';
import { createBundle, createTranslate } from '../i18n/catalogs';
import { I18nProvider } from '../i18n/I18nProvider';
import { MENU_COMMAND_EVENT } from '../shell/actions';
import { webview } from '../test/webview';
import type { SourceRow } from './api';
import { importMessage, type ImportResult } from './importNotes';
import { splitFrontMatter } from './NotePreview';
import { commands, fakeCore, unexpected } from '../test/core';

/** A core in memory, behind the import commands of `src-tauri/src/notes.rs`. */
const core = {
  notes: [] as { id: string; title: string; body: string }[],
  calls: [] as { cmd: string; args: Record<string, unknown> }[],
  handlers: new Map<string, (event: { payload: unknown }) => void>(),
  /** What the open panel returns. */
  chosen: [] as string[],
  /** Files the import leaves out, by name. */
  skip: new Map<string, string>(),
  failImport: false,
};

vi.mock('@tauri-apps/api/core', () => import('../test/core').then((m) => m.coreModule));
vi.mock('@tauri-apps/api/event', () => import('../test/core').then((m) => m.eventModule));

fakeCore(
  core,
  (cmd, args) => {
    switch (cmd) {
      case 'active_jobs':
        return Promise.resolve([]);
      case 'set_menu_state':
      case 'recording_status':
        return Promise.resolve(null);
      case 'choose_notes_to_import':
        return Promise.resolve(core.chosen);
      case 'import_notes': {
        if (core.failImport) return Promise.reject('internal');
        const result: ImportResult = { imported: [], skipped: [] };
        for (const path of args.paths as string[]) {
          const name = path.split('/').at(-1) ?? path;
          const reason = core.skip.get(name);
          if (reason) {
            result.skipped.push({ name, reason: reason as ImportResult['skipped'][0]['reason'] });
            continue;
          }
          const note = {
            id: `note-${core.notes.length + 1}`,
            title: name.replace(/\.md$/, ''),
            body: `---\ntags: [q3]\n---\n# ${name}\n`,
          };
          core.notes.push(note);
          const kind = name.endsWith('.docx') ? 'document' : 'note';
          result.imported.push({
            id: note.id,
            title: note.title,
            kind,
            emptyPages: 0,
            ocrPages: 0,
          });
        }
        return Promise.resolve(result);
      }
      case 'get_note': {
        const note = core.notes.find((n) => n.id === args.id);
        return note
          ? Promise.resolve({
              ...note,
              versionNumber: 1,
              occurredAt: new Date(2025, 4, 1).getTime(),
              createdAt: 0,
              updatedAt: 0,
            })
          : Promise.reject(new Error('not found'));
      }
      case 'get_document': {
        const document = core.notes.find((n) => n.id === args.id);
        return document
          ? Promise.resolve({
              id: document.id,
              title: document.title,
              body: 'Il preventivo arriva venerdì.',
              occurredAt: 0,
              importedAt: 0,
              name: document.title,
              format: 'docx',
              fileName: `${document.title}.docx`,
              fileBytes: 2_048,
              pageCount: null,
              hasOriginal: true,
            })
          : Promise.reject(new Error('not found'));
      }
      case 'list_sources': {
        const rows: SourceRow[] = core.notes.map((note) => ({
          id: note.id,
          kind: 'note',
          title: note.title,
          occurredAt: new Date(2025, 4, 1).getTime(),
          updatedAt: 0,
          preview: null,
          status: null,
          durationMs: null,
          trashBlocked: null,
        }));
        return Promise.resolve({ sources: args.kind === 'meeting' ? [] : rows, next: null });
      }
      case 'source_counts':
        return Promise.resolve({
          meetings: 0,
          notes: core.notes.length,
          documents: 0,
          trashRetentionDays: 30,
        });
      default:
        return unexpected(cmd);
    }
  },
  { listeners: core.handlers },
);

const position = { x: 10, y: 10 } as never;

function renderApp() {
  const user = userEvent.setup();
  render(
    <I18nProvider locale="en">
      <App />
    </I18nProvider>,
  );
  return user;
}

beforeEach(() => {
  core.notes = [];
  core.calls.length = 0;
  core.handlers.clear();
  core.chosen = [];
  core.skip.clear();
  core.failImport = false;
});

describe('splitFrontMatter', () => {
  it('sets the front matter apart from the text', () => {
    expect(splitFrontMatter('---\ntags: [q3]\ndate: 2025-05-01\n---\n# Piano\n')).toEqual({
      frontMatter: 'tags: [q3]\ndate: 2025-05-01',
      body: '# Piano\n',
    });
    expect(splitFrontMatter('---\r\na: 1\r\n---\r\ntext').body).toBe('text');
    expect(splitFrontMatter('# Piano\n\n---\nnot: front matter\n---\n').frontMatter).toBeNull();
    expect(splitFrontMatter('---\nno end').frontMatter).toBeNull();
  });
});

describe('importMessage', () => {
  const t = createTranslate(createBundle('en'));
  const it_ = createTranslate(createBundle('it'));

  it('says how many notes arrived', () => {
    expect(
      importMessage(t, {
        imported: [{ id: 'a', title: 'Piano Q3', kind: 'note', emptyPages: 0, ocrPages: 0 }],
        skipped: [],
      }),
    ).toBe('Imported “Piano Q3”.');
    const two: ImportResult = {
      imported: [
        { id: 'a', title: 'a', kind: 'note', emptyPages: 0, ocrPages: 0 },
        { id: 'b', title: 'b', kind: 'document', emptyPages: 0, ocrPages: 0 },
      ],
      skipped: [],
    };
    expect(importMessage(t, two)).toBe('Imported 1 note and 1 document.');
    expect(importMessage(it_, two)).toBe('Importati 1 nota e 1 documento.');
    const notes: ImportResult = {
      imported: [
        { id: 'a', title: 'a', kind: 'note', emptyPages: 0, ocrPages: 0 },
        { id: 'b', title: 'b', kind: 'note', emptyPages: 0, ocrPages: 0 },
      ],
      skipped: [],
    };
    expect(importMessage(t, notes)).toBe('Imported 2 notes.');
    expect(importMessage(it_, notes)).toBe('Importate 2 note.');
    const three: ImportResult = {
      imported: [
        { id: 'a', title: 'a', kind: 'note', emptyPages: 0, ocrPages: 0 },
        { id: 'b', title: 'b', kind: 'document', emptyPages: 0, ocrPages: 0 },
        { id: 'c', title: 'c', kind: 'document', emptyPages: 0, ocrPages: 0 },
      ],
      skipped: [],
    };
    expect(importMessage(t, three)).toBe('Imported 1 note and 2 documents.');
    expect(importMessage(it_, three)).toBe('Importati 1 nota e 2 documenti.');
    const offer: ImportResult = {
      imported: [{ id: 'd', title: 'Offerta', kind: 'document', emptyPages: 0, ocrPages: 0 }],
      skipped: [],
    };
    expect(importMessage(it_, offer)).toBe('Importato “Offerta”.');
  });

  it('explains every file left out, grouped by reason', () => {
    const result: ImportResult = {
      imported: [],
      skipped: [
        { name: 'a.md', reason: 'duplicate' },
        { name: 'foto.png', reason: 'unsupported' },
        { name: 'b.md', reason: 'too_large' },
        { name: 'c.md', reason: 'too_large' },
        { name: 'd.md', reason: 'too_large' },
        { name: 'latin1.md', reason: 'not_text' },
      ],
    };
    expect(importMessage(t, result)).toBe(
      "No notes imported. latin1.md isn't text Trama can read (UTF-8 or UTF-16). " +
        'b.md, c.md and 1 more are larger than 2 MB. ' +
        "foto.png can't be imported: Trama imports Markdown, text, Word (.docx) and PDF files. " +
        'a.md is already in Trama.',
    );
    expect(importMessage(it_, result)).toContain('b.md, c.md e altri 1 superano 2 MB.');
  });

  it('says why a Word file was left out, with the limit of documents (#433)', () => {
    const result: ImportResult = {
      imported: [],
      skipped: [
        { name: 'Rotto.docx', reason: 'damaged' },
        { name: 'Grande.docx', reason: 'document_too_large' },
        { name: 'Protetto.docx', reason: 'encrypted' },
        { name: 'Vuoto.docx', reason: 'no_text' },
        { name: 'Manuale.docx', reason: 'too_long' },
      ],
    };
    expect(importMessage(t, result)).toBe(
      'No notes imported. ' +
        'Protetto.docx is protected by a password: save a copy without it, and import that. ' +
        'Vuoto.docx has no text in it. ' +
        'Grande.docx is larger than 50 MB. ' +
        'Manuale.docx has more text than Trama reads at once. ' +
        "Rotto.docx is damaged, or isn't really a Word document.",
    );
    expect(importMessage(it_, result)).toContain('Grande.docx supera 50 MB.');
  });

  it('says why a PDF was left out, and which pages were read from their image or have no text (#433)', () => {
    const result: ImportResult = {
      imported: [
        { id: 'a', title: 'Bilancio', kind: 'document', emptyPages: 2, ocrPages: 0 },
        { id: 'b', title: 'Verbale', kind: 'document', emptyPages: 1, ocrPages: 3 },
      ],
      skipped: [
        { name: 'Scansione.pdf', reason: 'pdf_no_text' },
        { name: 'Foto.pdf', reason: 'pdf_no_ocr' },
        { name: 'Rotto.pdf', reason: 'pdf_damaged' },
        { name: 'Strano.pdf', reason: 'pdf_reader_failed' },
        { name: 'Lento.pdf', reason: 'pdf_timed_out' },
      ],
    };
    // After the sentence of what arrived.
    expect(importMessage(t, result)).toContain(
      '2 pages of “Bilancio” have no text that could be read: the rest was imported. ' +
        '3 pages of “Verbale” were read from their image, so their text may have mistakes. ' +
        'One page of “Verbale” has no text that could be read: the rest was imported. ' +
        'Scansione.pdf has no text in it that could be read, only images of pages. ' +
        'Foto.pdf is made of scanned pages, and this computer has no text recognition to read them. ' +
        "Rotto.pdf is damaged, or isn't really a PDF. " +
        "Strano.pdf can't be read: reading it stopped halfway, so the file may be damaged. " +
        'Lento.pdf took too long to read and was left out.',
    );
    expect(importMessage(it_, result)).toContain(
      'Scansione.pdf non contiene testo leggibile, solo immagini di pagine.',
    );
  });
});

describe('Importing Markdown and text files (#57, #433)', () => {
  it('shows where to drop while files are held over the window', async () => {
    renderApp();
    await waitFor(() => expect(webview.handler).toBeDefined());
    act(() => webview.drag({ type: 'enter', paths: ['/tmp/a.md'], position }));
    expect(await screen.findByText('Drop to import as notes')).toBeInTheDocument();
    act(() => webview.drag({ type: 'leave' }));
    await waitFor(() => expect(screen.queryByText('Drop to import as notes')).toBeNull());
    expect(commands('import_notes')).toHaveLength(0);
  });

  it('turns dropped files into notes listed in Sources, saying what was skipped', async () => {
    core.skip.set('foto.png', 'unsupported');
    renderApp();
    await waitFor(() => expect(webview.handler).toBeDefined());
    act(() => webview.drag({ type: 'enter', paths: ['/n/Piano.md'], position }));
    act(() =>
      webview.drag({
        type: 'drop',
        paths: ['/n/Piano.md', '/n/Diario.md', '/n/foto.png'],
        position,
      }),
    );
    await waitFor(() =>
      expect(commands('import_notes')[0]?.args.paths).toEqual([
        '/n/Piano.md',
        '/n/Diario.md',
        '/n/foto.png',
      ]),
    );
    const list = await screen.findByRole('grid', { name: 'Sources' });
    expect(await within(list).findByText('Piano')).toBeInTheDocument();
    expect(within(list).getByText('Diario')).toBeInTheDocument();
    expect(
      screen.getByText(
        "Imported 2 notes. foto.png can't be imported: Trama imports Markdown, text, Word (.docx) and PDF files.",
      ),
    ).toBeInTheDocument();
    expect(screen.queryByText('Drop to import as notes')).toBeNull();
  });

  it('opens a single imported note', async () => {
    renderApp();
    await waitFor(() => expect(webview.handler).toBeDefined());
    act(() => webview.drag({ type: 'drop', paths: ['/n/Piano Q3.md'], position }));
    await waitFor(() => expect(commands('get_note')[0]?.args.id).toBe('note-1'));
    expect(await screen.findByText('Imported “Piano Q3”.')).toBeInTheDocument();
    // The note happened when its file was last modified.
    expect(await screen.findByText(/May 1, 2025/)).toBeInTheDocument();
  });

  it('opens a single imported document on its page (#433)', async () => {
    renderApp();
    await waitFor(() => expect(webview.handler).toBeDefined());
    act(() => webview.drag({ type: 'drop', paths: ['/n/Offerta.docx'], position }));
    await waitFor(() => expect(commands('get_document')[0]?.args.id).toBe('note-1'));
    expect(commands('get_note')).toHaveLength(0);
    expect(await screen.findByText('Il preventivo arriva venerdì.')).toBeInTheDocument();
  });

  it('⌘O asks for files and imports the ones chosen', async () => {
    core.chosen = ['/n/a.md', '/n/b.md'];
    renderApp();
    fireEvent.keyDown(window, { key: 'o', code: 'KeyO', metaKey: true });
    await waitFor(() => expect(commands('import_notes')).toHaveLength(1));
    expect(commands('choose_notes_to_import')[0]?.args).toEqual({
      title: 'Import notes and documents',
      filter: 'Markdown, text, Word and PDF files',
    });
    expect(await screen.findByText('Imported 2 notes.')).toBeInTheDocument();
  });

  it('does nothing when the open panel is cancelled', async () => {
    renderApp();
    fireEvent.keyDown(window, { key: 'o', code: 'KeyO', metaKey: true });
    await waitFor(() => expect(commands('choose_notes_to_import')).toHaveLength(1));
    await act(() => Promise.resolve());
    expect(commands('import_notes')).toHaveLength(0);
  });

  it('runs from the command bar and from the native menu', async () => {
    const user = renderApp();
    fireEvent.keyDown(window, { key: 'k', code: 'KeyK', metaKey: true });
    const option = await screen.findByRole('menuitem', { name: /Import notes…/ });
    expect(option).toHaveTextContent('⌘O');
    await user.click(option);
    await waitFor(() => expect(commands('choose_notes_to_import')).toHaveLength(1));

    act(() => core.handlers.get(MENU_COMMAND_EVENT)?.({ payload: 'importNotes' }));
    await waitFor(() => expect(commands('choose_notes_to_import')).toHaveLength(2));
  });

  it('says so when the import fails', async () => {
    core.failImport = true;
    renderApp();
    await waitFor(() => expect(webview.handler).toBeDefined());
    act(() => webview.drag({ type: 'drop', paths: ['/n/a.md'], position }));
    expect(
      await screen.findByText("The notes couldn't be imported (internal)."),
    ).toBeInTheDocument();
  });
});
