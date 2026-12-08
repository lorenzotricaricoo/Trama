import { clearMocks, mockIPC } from '@tauri-apps/api/mocks';
import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '../i18n/I18nProvider';
import type { StartedOver, StartupNotice } from '../settings/api';
import { StartedOverContext } from '../settings/useStartedOver';
import { useStartupNotices } from '../settings/useStartupNotices';
import { StartupNotices } from './StartupNotices';

vi.mock('@tauri-apps/api/core', async (original) => ({
  ...(await original<typeof import('@tauri-apps/api/core')>()),
  isTauri: () => true,
}));

const CHOSEN = '/Volumes/Archive/Trama';
const DEFAULT = '/Users/test/Library/Application Support/Trama/Library';
const BACKUPS = '/Users/test/Library/Application Support/Trama/Backups';
const NEWEST = 'trama-backup-20261207T153012.345Z-schema13-daily.db';

/** A notice about the chosen library, with only the fields its code uses. */
function notice(code: StartupNotice['code'], fields: Partial<StartupNotice> = {}): StartupNotice {
  return {
    code,
    path: CHOSEN,
    openLibrary: null,
    found: null,
    supported: null,
    backup: null,
    backupsDir: null,
    ...fields,
  };
}

/** The window's part that reads the notices at start and shows them. */
function Harness() {
  const { notices, dismiss } = useStartupNotices();
  return <StartupNotices notices={notices} onDismiss={dismiss} />;
}

function renderNotices(notices: StartupNotice[], locale: 'en' | 'it' = 'en') {
  mockIPC((cmd) => (cmd === 'startup_notices' ? notices : null));
  const user = userEvent.setup();
  render(
    <I18nProvider locale={locale}>
      <Harness />
    </I18nProvider>,
  );
  return user;
}

afterEach(() => clearMocks());

describe('StartupNotices', () => {
  it.each([
    {
      name: 'a library whose disk is gone: says which library is open instead',
      notice: notice('library_unavailable', { openLibrary: DEFAULT }),
      says: [CHOSEN, `go to the default library, in ${DEFAULT}`],
      action: /Connect the disk or check the folder's permissions/,
    },
    {
      name: 'a library a newer Trama wrote: both versions',
      notice: notice('library_newer', { found: 15, supported: 13 }),
      says: ['library version 15', 'reads up to 13', 'no other library was opened'],
      action: /Update Trama/,
    },
    {
      name: 'a library another Trama holds',
      notice: notice('library_locked'),
      says: ['open in another Trama', 'no other library was opened'],
      action: /Close the other Trama/,
    },
    {
      name: 'a library whose backup before an update failed',
      notice: notice('library_backup_failed', { backupsDir: BACKUPS }),
      says: [`copies it to ${BACKUPS}`, 'left as it was'],
      action: /Free some space on the disk/,
    },
    {
      name: 'a damaged library: the newest backup and where it is',
      notice: notice('library_damaged', { backup: NEWEST, backupsDir: BACKUPS }),
      says: ['damaged', 'changed nothing in it', 'keeps the damaged files, as they are'],
      action: new RegExp(`Restore the newest backup, ${NEWEST}, from ${BACKUPS}`),
    },
    {
      name: 'a damaged library without a backup',
      notice: notice('library_damaged', { backupsDir: BACKUPS }),
      says: [`no backup to restore in ${BACKUPS}`],
      action: /make a copy of it before you try anything else/,
    },
    {
      name: 'no library at all',
      notice: notice('library_failed'),
      says: ['nothing can be recorded'],
      action: /Check that the disk is connected/,
    },
  ])('$name', async ({ notice, says, action }) => {
    renderNotices([notice]);
    const alert = await screen.findByRole('alert');
    for (const text of says) expect(alert).toHaveTextContent(text);
    expect(alert).toHaveTextContent(action);
  });

  it('says it in Italian too', async () => {
    renderNotices([notice('library_damaged', { backup: NEWEST, backupsDir: BACKUPS })], 'it');
    expect(await screen.findByRole('alert')).toHaveTextContent(
      `Ripristina il backup più recente, ${NEWEST}, che trovi in ${BACKUPS}`,
    );
  });

  it('restores the newest backup of a damaged library once confirmed', async () => {
    const restored: unknown[] = [];
    mockIPC((cmd, args) => {
      if (cmd === 'startup_notices') {
        return [notice('library_damaged', { backup: NEWEST, backupsDir: BACKUPS })];
      }
      if (cmd === 'restore_damaged_library') {
        restored.push(args);
        return { takenAt: 1_796_657_412_345, setAside: `${BACKUPS}/library-before-restore-x` };
      }
      return null;
    });
    const done: StartedOver[] = [];
    const user = userEvent.setup();
    render(
      <I18nProvider locale="en">
        <StartedOverContext.Provider value={(value) => done.push(value)}>
          <Harness />
        </StartedOverContext.Provider>
      </I18nProvider>,
    );

    await user.click(await screen.findByRole('button', { name: 'Restore the newest backup…' }));
    const dialog = await screen.findByRole('alertdialog', {
      name: 'Restore the newest backup?',
    });
    expect(dialog).toHaveTextContent(`The library goes back to how it was in ${NEWEST}.`);
    expect(dialog).toHaveTextContent('The damaged files are kept as they are');
    await user.click(within(dialog).getByRole('button', { name: 'Restore' }));
    await waitFor(() =>
      expect(done).toEqual([
        {
          kind: 'restored',
          takenAt: 1_796_657_412_345,
          setAside: `${BACKUPS}/library-before-restore-x`,
        },
      ]),
    );
    expect(restored).toEqual([{ fileName: NEWEST }]);
  });

  it('says why the damaged library was not restored', async () => {
    mockIPC((cmd) => {
      if (cmd === 'startup_notices') {
        return [notice('library_damaged', { backup: NEWEST, backupsDir: BACKUPS })];
      }
      if (cmd === 'restore_damaged_library') return Promise.reject('restore_other_library');
      return null;
    });
    const user = userEvent.setup();
    render(
      <I18nProvider locale="en">
        <Harness />
      </I18nProvider>,
    );
    await user.click(await screen.findByRole('button', { name: 'Restore the newest backup…' }));
    await user.click(
      within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Restore' }),
    );
    expect(await screen.findByText(/That copy is of another library/)).toBeInTheDocument();
  });

  it('offers no restore without a backup, nor for another problem', async () => {
    renderNotices([notice('library_damaged', { backupsDir: BACKUPS }), notice('library_locked')]);
    await screen.findByRole('alert');
    expect(screen.queryByRole('button', { name: /Restore/ })).not.toBeInTheDocument();
  });

  it('stays until the user closes it', async () => {
    const user = renderNotices([notice('library_locked')]);
    const alert = await screen.findByRole('alert');
    // A bottom notice goes away after a few seconds; this one does not.
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(alert).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Close' }));
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  });

  it('shows nothing when Trama started without a problem', async () => {
    renderNotices([]);
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  });
});
