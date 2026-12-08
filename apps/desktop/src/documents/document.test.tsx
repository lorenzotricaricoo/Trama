import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '../i18n/I18nProvider';
import { sourceScreen } from '../shell/navigation';
import type { NotePassage } from '../shell/navigation';
import { commands, fakeCore, unexpected } from '../test/core';
import type { Document } from './api';
import DocumentScreen, { passageRange } from './DocumentScreen';

/** A core in memory, behind the commands of `documents.rs` (#433). */
const core = {
  calls: [] as { cmd: string; args: Record<string, unknown> }[],
  openFails: false,
  hasOriginal: true,
};

const DOCUMENT_ID = 'doc-1';
const BODY = 'Offerta fornitori\n\nMarta manda il preventivo entro venerdì.';

vi.mock('@tauri-apps/api/core', () => import('../test/core').then((m) => m.coreModule));
vi.mock('@tauri-apps/api/event', () => import('../test/core').then((m) => m.eventModule));

fakeCore(core, (cmd, args) => {
  switch (cmd) {
    case 'get_document':
      return Promise.resolve({
        id: DOCUMENT_ID,
        title: 'Offerta',
        body: BODY,
        occurredAt: new Date(2025, 4, 1, 9, 0).getTime(),
        importedAt: new Date(2026, 10, 27).getTime(),
        name: 'Offerta',
        format: 'docx',
        fileName: 'Offerta fornitori.docx',
        fileBytes: 20_480,
        pageCount: null,
        hasOriginal: core.hasOriginal,
      } satisfies Document);
    case 'open_document_original':
      return core.openFails ? Promise.reject('original_not_opened') : Promise.resolve(null);
    case 'set_note_title':
      return Promise.resolve(String(args.title));
    case 'get_source_knowledge':
      return Promise.reject(new Error('no knowledge'));
    default:
      return unexpected(cmd);
  }
});

const notices: string[] = [];

function renderDocument(passage?: NotePassage) {
  const user = userEvent.setup();
  render(
    <I18nProvider locale="en">
      <DocumentScreen
        documentId={DOCUMENT_ID}
        passage={passage}
        onNotice={(message) => notices.push(message)}
        onTrash={() => undefined}
      />
    </I18nProvider>,
  );
  return user;
}

beforeEach(() => {
  core.calls.length = 0;
  core.openFails = false;
  core.hasOriginal = true;
  notices.length = 0;
});

describe('A document’s page (#433)', () => {
  it('opens from Sources and citations on its own screen', () => {
    expect(sourceScreen('document')).toBe('document');
    expect(sourceScreen('note')).toBe('note');
    expect(sourceScreen('meeting')).toBe('meeting');
  });

  it('shows the text read-only, the facts of the file, and opens the original by its id', async () => {
    const user = renderDocument();
    const text = await screen.findByRole('document', { name: 'Text of the document' });
    expect(text).toHaveTextContent('Marta manda il preventivo entro venerdì.');
    expect(screen.queryByRole('textbox', { name: 'Text of the document' })).toBeNull();
    expect(screen.getByText('Word document · Offerta fornitori.docx · 20 KB')).toBeInTheDocument();
    expect(screen.getByText(/Imported on/)).toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: 'Open the original' }));
    expect(commands('open_document_original')).toEqual([
      { cmd: 'open_document_original', args: { id: DOCUMENT_ID } },
    ]);
  });

  it('says so when the original cannot be opened, and offers none it does not keep', async () => {
    core.openFails = true;
    const user = renderDocument();
    await user.click(await screen.findByRole('button', { name: 'Open the original' }));
    await waitFor(() => expect(notices).toEqual(['The original file can’t be opened.']));
  });

  it('offers no original when Trama keeps none', async () => {
    core.hasOriginal = false;
    renderDocument();
    await screen.findByRole('document', { name: 'Text of the document' });
    expect(screen.queryByRole('button', { name: 'Open the original' })).toBeNull();
  });

  it('opens at the passage a citation points to', async () => {
    renderDocument({ quote: 'il preventivo', start: null, end: null });
    const text = await screen.findByRole('document', { name: 'Text of the document' });
    expect(text.querySelector('mark')).toHaveTextContent('il preventivo');
  });

  it('renames the document as a note is renamed', async () => {
    const user = renderDocument();
    const title = await screen.findByRole('textbox', { name: 'Document title' });
    await waitFor(() => expect(title).toHaveValue('Offerta'));
    await user.clear(title);
    await user.type(title, 'Offerta Q3{Enter}');
    await waitFor(() =>
      expect(commands('set_note_title').at(-1)?.args).toEqual({
        id: DOCUMENT_ID,
        title: 'Offerta Q3',
      }),
    );
  });
});

describe('passageRange', () => {
  it('finds the quote, else the stretch counted in Unicode scalars', () => {
    expect(passageRange('abc def', { quote: 'def', start: null, end: null })).toEqual({
      from: 4,
      to: 7,
    });
    // An emoji is one scalar for the core and two code units for the page.
    expect(passageRange('😀 abc', { quote: 'gone', start: 2, end: 5 })).toEqual({
      from: 3,
      to: 6,
    });
    expect(passageRange('abc', { quote: 'gone', start: 1, end: 9 })).toBeUndefined();
  });
});
