import { clearMocks, mockIPC } from '@tauri-apps/api/mocks';
import { act, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { createBundle, createTranslate } from '../i18n/catalogs';
import { I18nProvider } from '../i18n/I18nProvider';
import type { ExportProgress, LibraryExport } from '../export/api';
import { ExportGroup } from './ExportGroup';

const events = vi.hoisted(() => ({
  handlers: new Map<string, (event: { payload: unknown }) => void>(),
}));

vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn((name: string, handler: (event: { payload: unknown }) => void) => {
    events.handlers.set(name, handler);
    return Promise.resolve(() => events.handlers.delete(name));
  }),
}));

const DONE: LibraryExport = {
  path: '/tmp/exports/Trama export 2027-01-15',
  folderName: 'Trama export 2027-01-15',
  counts: { meetings: 12, notes: 1, documents: 0, projects: 3, people: 5, items: 40, changes: 90 },
};

/** The shell, with `export_library` answered by `run`. */
function mockShell(run: () => Promise<LibraryExport | null>) {
  const calls: { cmd: string; args: unknown }[] = [];
  mockIPC((cmd, args) => {
    calls.push({ cmd, args });
    switch (cmd) {
      case 'export_library':
        return run();
      case 'cancel_export':
      case 'reveal_export':
        return null;
      default:
        return null;
    }
  });
  return calls;
}

function renderGroup() {
  const user = userEvent.setup();
  render(
    <I18nProvider locale="en">
      <ExportGroup />
    </I18nProvider>,
  );
  return user;
}

const group = () => screen.getByRole('region', { name: 'Export' });

function progress(payload: ExportProgress) {
  act(() => events.handlers.get('export-progress')?.({ payload }));
}

afterEach(() => {
  clearMocks();
  events.handlers.clear();
  vi.restoreAllMocks();
});

describe('Export, in Settings', () => {
  it('says what an export holds and leaves out', () => {
    mockShell(() => Promise.resolve(null));
    renderGroup();
    expect(group()).toHaveTextContent(
      'a Markdown file for each meeting, note, document, project and person, a copy of each document’s file',
    );
    expect(group()).toHaveTextContent(
      'It leaves out the audio, the provider keys and the settings, and nothing in the trash goes in.',
    );
  });

  it('exports with progress, then says where it went and shows it in its folder', async () => {
    let finish: (result: LibraryExport) => void = () => {};
    const calls = mockShell(
      () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
    );
    const user = renderGroup();
    await user.click(within(group()).getByRole('button', { name: 'Export the library…' }));
    expect(calls.find((call) => call.cmd === 'export_library')?.args).toEqual({
      title: 'Choose where to export the library',
      labels: { me: 'Me', others: 'Others', note: 'Note' },
    });

    await waitFor(() => expect(events.handlers.has('export-progress')).toBe(true));
    progress({ done: 5, total: 20 });
    expect(await within(group()).findByText('Exporting… 5 of 20')).toBeInTheDocument();
    expect(within(group()).getByRole('progressbar')).toHaveAttribute('aria-valuenow', '25');

    finish(DONE);
    expect(
      await within(group()).findByText(
        'Exported to “Trama export 2027-01-15”: 12 meetings, 1 note, 3 projects, 5 people.',
      ),
    ).toBeInTheDocument();
    expect(within(group()).getByText(DONE.path)).toBeInTheDocument();
    expect(within(group()).queryByRole('progressbar')).not.toBeInTheDocument();

    await user.click(within(group()).getByRole('button', { name: 'Show in folder' }));
    await waitFor(() => expect(calls.some((call) => call.cmd === 'reveal_export')).toBe(true));
  });

  it('counts the documents when the bundle holds any (#433)', () => {
    const counts = { name: 'x', meetings: 2, notes: 1, projects: 0, people: 1 };
    const t = createTranslate(createBundle('en'));
    const it_ = createTranslate(createBundle('it'));
    expect(t('settings-export-done', { ...counts, documents: 0 })).toBe(
      'Exported to “x”: 2 meetings, 1 note, 0 projects, 1 person.',
    );
    expect(t('settings-export-done', { ...counts, documents: 2 })).toBe(
      'Exported to “x”: 2 meetings, 1 note, 2 documents, 0 projects, 1 person.',
    );
    expect(it_('settings-export-done', { ...counts, documents: 1 })).toBe(
      'Esportata in «x»: 2 meeting, 1 nota, 1 documento, 0 progetti, 1 persona.',
    );
  });

  it('cancels a running export, and says nothing was written', async () => {
    let fail: (code: string) => void = () => {};
    const calls = mockShell(
      () =>
        new Promise((_, reject) => {
          fail = reject;
        }),
    );
    const user = renderGroup();
    await user.click(within(group()).getByRole('button', { name: 'Export the library…' }));
    await user.click(await within(group()).findByRole('button', { name: 'Cancel' }));
    await waitFor(() => expect(calls.some((call) => call.cmd === 'cancel_export')).toBe(true));

    fail('cancelled');
    expect(
      await within(group()).findByText('Export cancelled. Nothing was written.'),
    ).toBeInTheDocument();
    expect(within(group()).queryByRole('alert')).not.toBeInTheDocument();
    expect(within(group()).getByRole('button', { name: 'Export the library…' })).toBeEnabled();
  });

  it('says nothing when the folder panel is cancelled', async () => {
    mockShell(() => Promise.resolve(null));
    const user = renderGroup();
    await user.click(within(group()).getByRole('button', { name: 'Export the library…' }));
    expect(
      await within(group()).findByRole('button', { name: 'Export the library…' }),
    ).toBeInTheDocument();
    expect(within(group()).queryByRole('status')).not.toBeInTheDocument();
    expect(within(group()).queryByRole('alert')).not.toBeInTheDocument();
  });

  it.each([
    ['export_inside_library', "Choose a folder outside the library: an export can't go inside it."],
    ['export_running', 'Trama is already exporting the library. Wait for it to finish.'],
    [
      'export_failed',
      "Trama couldn't write the export, and left nothing half-written. Check that the disk has free space and that you can write in that folder, then try again.",
    ],
  ])('says why an export failed: %s', async (code, message) => {
    mockShell(() => Promise.reject(code));
    const user = renderGroup();
    await user.click(within(group()).getByRole('button', { name: 'Export the library…' }));
    expect(await within(group()).findByRole('alert')).toHaveTextContent(message);
  });
});
