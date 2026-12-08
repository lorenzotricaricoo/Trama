import { clearMocks, mockIPC } from '@tauri-apps/api/mocks';
import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '../i18n/I18nProvider';
import { dateFormats } from '../i18n/dates';
import type { RestoredPayload } from '../bindings';
import type { Backup, StartedOver } from './api';
import { BackupsGroup } from './BackupsGroup';
import { StartedOverContext } from './useStartedOver';

const DAILY: Backup = {
  fileName: 'trama-backup-20261207T153012.345Z-schema13-daily.db',
  path: '/tmp/test-backups/trama-backup-20261207T153012.345Z-schema13-daily.db',
  takenAt: 1_796_657_412_345,
  schemaVersion: 13,
  reason: 'daily',
  size: 4_200_000,
};

const BEFORE_UPDATE: Backup = {
  fileName: 'trama-backup-20261201T090000.000Z-schema12-before_migration.db',
  path: '/tmp/test-backups/trama-backup-20261201T090000.000Z-schema12-before_migration.db',
  takenAt: 1_796_115_600_000,
  schemaVersion: 12,
  reason: 'before_migration',
  size: 3_900_000,
};

const MANUAL: Backup = {
  ...DAILY,
  fileName: 'trama-backup-20261207T160000.000Z-schema13-manual.db',
  path: '/tmp/test-backups/trama-backup-20261207T160000.000Z-schema13-manual.db',
  takenAt: 1_796_659_200_000,
  reason: 'manual',
};

/**
 * The shell, with the copies in `backups`, `backup_now` answered by `backUp` and
 * `restore_backup` by `restore`. Each restore asked is in `restored`.
 */
function mockShell(
  backups: Backup[],
  backUp: () => Promise<Backup> | Backup,
  restore: () => Promise<RestoredPayload> | RestoredPayload = () => ({
    takenAt: DAILY.takenAt,
    setAside: null,
  }),
) {
  const calls: string[] = [];
  const restored: unknown[] = [];
  mockIPC((cmd, args) => {
    calls.push(cmd);
    switch (cmd) {
      case 'list_backups':
        return [...backups];
      case 'backup_now':
        return backUp();
      case 'restore_backup':
        restored.push(args);
        return restore();
      case 'plugin:event|listen':
        return 1;
      default:
        return null;
    }
  });
  return Object.assign(calls, { restored });
}

function renderGroup(onStartedOver: (done: StartedOver) => void = () => {}) {
  const user = userEvent.setup();
  render(
    <I18nProvider locale="en">
      <StartedOverContext.Provider value={onStartedOver}>
        <BackupsGroup />
      </StartedOverContext.Provider>
    </I18nProvider>,
  );
  return user;
}

const at = (time: number) => dateFormats('en').dateTime.format(time);
const group = () => screen.getByRole('region', { name: 'Backups' });

afterEach(() => {
  clearMocks();
  vi.restoreAllMocks();
});

describe('Backups, in Settings', () => {
  it('says when the last copy was made, how many are kept, and lists them', async () => {
    mockShell([DAILY, BEFORE_UPDATE], () => DAILY);
    renderGroup();

    expect(await screen.findByText(`Last copy ${at(DAILY.takenAt)}`)).toBeInTheDocument();
    expect(within(group()).getByText('2 copies kept')).toBeInTheDocument();
    const list = within(group()).getByLabelText('Copies of the library');
    const rows = within(list).getAllByRole('definition');
    expect(rows.map((row) => row.textContent)).toEqual([
      'Daily · 4.2 MB',
      'Restore…',
      'Before an update · 3.9 MB',
      'Restore…',
    ]);
    expect(within(list).getByText(at(BEFORE_UPDATE.takenAt))).toBeInTheDocument();
    // Where they are, and what they hold.
    expect(group()).toHaveTextContent('Backups folder');
    expect(group()).toHaveTextContent(
      "It doesn't hold the audio, the files kept of your documents, the provider keys or the settings.",
    );
  });

  it('says when the first copy will be made while there is none', async () => {
    mockShell([], () => MANUAL);
    renderGroup();

    expect(await screen.findByText('No copy yet')).toBeInTheDocument();
    expect(
      within(group()).getByText(/Trama makes the first one a few minutes after it opens/),
    ).toBeInTheDocument();
    expect(within(group()).queryByLabelText('Copies of the library')).not.toBeInTheDocument();
  });

  it('makes a copy now, disabled while it runs, then reads the list again', async () => {
    const backups: Backup[] = [DAILY];
    let finish: (backup: Backup) => void = () => {};
    const calls = mockShell(
      backups,
      () =>
        new Promise<Backup>((resolve) => {
          finish = (backup) => {
            backups.unshift(backup);
            resolve(backup);
          };
        }),
    );
    const user = renderGroup();
    await screen.findByText('1 copy kept');

    const button = within(group()).getByRole('button', { name: 'Back up now' });
    await user.click(button);
    await waitFor(() => expect(button).toBeDisabled());
    expect(calls.filter((cmd) => cmd === 'backup_now')).toHaveLength(1);

    finish(MANUAL);
    expect(await within(group()).findByText('2 copies kept')).toBeInTheDocument();
    expect(within(group()).getByText(`Last copy ${at(MANUAL.takenAt)}`)).toBeInTheDocument();
    expect(within(group()).getByText('Made by you · 4.2 MB')).toBeInTheDocument();
    expect(button).toBeEnabled();
    expect(calls.filter((cmd) => cmd === 'list_backups')).toHaveLength(2);
  });

  it.each([
    ['library_recording', 'A meeting is being recorded: stop the recording, then try again.'],
    [
      'backup_running',
      'Trama is already backing up the library. Wait for it to finish, then try again.',
    ],
    [
      'backup_damaged',
      "The backup didn't pass its check, so it was deleted. Your earlier backups are as they were. Try again.",
    ],
    [
      'backup_failed',
      "Trama couldn't write the backup. Check that the disk has free space, then try again.",
    ],
  ])('says why a copy could not be made: %s', async (code, message) => {
    mockShell([DAILY], () => Promise.reject(code));
    const user = renderGroup();
    await screen.findByText('1 copy kept');

    const button = within(group()).getByRole('button', { name: 'Back up now' });
    await user.click(button);
    expect(await within(group()).findByRole('alert')).toHaveTextContent(message);
    expect(button).toBeEnabled();
    // The earlier copies are still listed.
    expect(within(group()).getByText('1 copy kept')).toBeInTheDocument();
  });

  it('restores a copy once confirmed, saying what goes and that the library is kept', async () => {
    const calls = mockShell(
      [DAILY, BEFORE_UPDATE],
      () => DAILY,
      () => ({
        takenAt: BEFORE_UPDATE.takenAt,
        setAside: null,
      }),
    );
    const done: StartedOver[] = [];
    const user = renderGroup((value) => done.push(value));
    await screen.findByText('2 copies kept');
    const date = at(BEFORE_UPDATE.takenAt);
    const restore = within(group()).getByRole('button', {
      name: `Restore the copy of ${date}…`,
    });

    // Asked first; cancelling restores nothing.
    await user.click(restore);
    let dialog = await screen.findByRole('alertdialog', {
      name: `Restore the copy of ${date}?`,
    });
    expect(dialog).toHaveTextContent(`The library goes back to how it was on ${date}.`);
    expect(dialog).toHaveTextContent("won't be in it any more");
    expect(dialog).toHaveTextContent(
      'Trama keeps the library as it is now as a backup, so you can go back to it.',
    );
    expect(dialog).toHaveTextContent(
      'The audio files and the files of your documents are not touched.',
    );
    expect(within(dialog).getByRole('button', { name: 'Cancel' })).toHaveFocus();
    await user.click(within(dialog).getByRole('button', { name: 'Cancel' }));
    await waitFor(() => expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument());
    expect(calls.restored).toEqual([]);

    await user.click(restore);
    dialog = await screen.findByRole('alertdialog');
    await user.click(within(dialog).getByRole('button', { name: 'Restore' }));
    await waitFor(() =>
      expect(done).toEqual([{ kind: 'restored', takenAt: BEFORE_UPDATE.takenAt, setAside: null }]),
    );
    expect(calls.restored).toEqual([{ fileName: BEFORE_UPDATE.fileName }]);
  });

  it('lists a copy made before a restore with its reason', async () => {
    mockShell([{ ...MANUAL, reason: 'before_restore' }], () => DAILY);
    renderGroup();
    expect(await within(group()).findByText('Before a restore · 4.2 MB')).toBeInTheDocument();
  });

  it.each([
    ['library_recording', 'A meeting is being recorded: stop the recording, then try again.'],
    [
      'restore_job_running',
      'Trama is working on the library: a transcription, a summary or the curator. Wait for it to finish, then try again.',
    ],
    [
      'restore_damaged',
      "That copy didn't pass its check, so it wasn't restored. Nothing changed. Try an earlier copy.",
    ],
    [
      'restore_other_library',
      "That copy is of another library, so it wasn't restored. Nothing changed.",
    ],
    [
      'restore_newer',
      'That copy was made by a newer version of Trama. Update Trama to restore it. Nothing changed.',
    ],
    ['restore_failed', "Trama couldn't restore the copy. The library is as it was."],
  ])('says why a copy could not be restored: %s', async (code, message) => {
    mockShell(
      [DAILY],
      () => DAILY,
      () => Promise.reject(code),
    );
    const done: StartedOver[] = [];
    const user = renderGroup((value) => done.push(value));
    await screen.findByText('1 copy kept');

    await user.click(
      within(group()).getByRole('button', { name: `Restore the copy of ${at(DAILY.takenAt)}…` }),
    );
    await user.click(
      within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Restore' }),
    );
    expect(await within(group()).findByRole('alert')).toHaveTextContent(message);
    expect(done).toEqual([]);
    expect(within(group()).getByText('1 copy kept')).toBeInTheDocument();
  });

  it('says so when the copies cannot be read', async () => {
    // The failed read is logged; that is not what this test looks at.
    vi.spyOn(console, 'error').mockImplementation(() => {});
    mockIPC((cmd) => {
      if (cmd === 'list_backups') return Promise.reject('backup_failed');
      if (cmd === 'plugin:event|listen') return 1;
      return null;
    });
    renderGroup();

    expect(await screen.findByText('Couldn’t read the backups.')).toBeInTheDocument();
    expect(screen.queryByText('No copy yet')).not.toBeInTheDocument();
  });
});
