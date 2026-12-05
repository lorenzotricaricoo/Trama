import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '../i18n/I18nProvider';
import { createBundle, createTranslate } from '../i18n/catalogs';
import { historyReason } from '../knowledge/HistoryDrawer';
import type { HistoryEntry } from '../knowledge/api';
import type { SourceRow } from '../notes/api';
import { SourcesScreen } from '../screens/SourcesScreen';
import { trashFromPage } from '../screens/screens';
import type { Navigation } from '../shell/navigation';
import { Notice, useNotice } from '../shell/Notice';
import type { TrashedSource } from './api';
import { SourceMenu } from './SourceMenu';
import { TrashList, daysLeft } from './TrashList';
import { useMoveToTrash } from './useTrash';

const DAY = 24 * 60 * 60 * 1000;
const NOW = Date.now();

/** A core in memory, behind the same commands as `notes.rs` and `trash.rs`. */
const core = vi.hoisted(() => ({
  calls: [] as { cmd: string; args: Record<string, unknown> }[],
  rows: [] as SourceRow[],
  trash: [] as TrashedSource[],
  refuse: null as string | null,
  /** list_trash rejects while true. */
  listFails: false,
  notifyTrash: () => {},
  holdRestore: false,
  /** restore_source waits for these, by id (the request stays in flight). */
  held: new Map<string, () => void>(),
  /** The name `get_note` gives each note, as the core names it. */
  noteNames: new Map<string, string | null>(),
  /** `get_note` fails, as when the library can't be read. */
  noteReadFails: false,
  /** restore_source and delete_source_for_good reject with this code while set. */
  restoreFails: null as string | null,
  deleteFails: null as string | null,
  /** How many days the core keeps a source in the trash. */
  retentionDays: 30,
}));

vi.mock('@tauri-apps/api/event', () => ({
  listen: async (name: string, handler: (event: unknown) => void) => {
    let revision = 0;
    if (name === 'knowledge')
      // A source in or out of the trash changes both, as `knowledge_events.rs` says.
      core.notifyTrash = () =>
        handler({ payload: { revision: ++revision, kinds: ['sources', 'trash'] } });
    return () => {};
  },
}));

vi.mock('@tauri-apps/api/core', () => ({
  isTauri: () => true,
  invoke: vi.fn((cmd: string, args: Record<string, unknown> = {}) => {
    core.calls.push({ cmd, args });
    const id = args.id as string;
    switch (cmd) {
      case 'list_sources':
        return Promise.resolve({ sources: core.rows, next: null });
      case 'source_counts':
        return Promise.resolve({
          meetings: core.rows.filter((row) => row.kind === 'meeting').length,
          notes: core.rows.filter((row) => row.kind === 'note').length,
          withoutProject: core.rows.length,
          trash: core.trash.length,
          trashRetentionDays: core.retentionDays,
        });
      case 'trash_source': {
        if (core.refuse) return Promise.reject(core.refuse);
        const row = core.rows.find((candidate) => candidate.id === id);
        if (!row) return Promise.reject('storage');
        core.rows = core.rows.filter((candidate) => candidate.id !== id);
        core.trash = [{ ...row, deletedAt: NOW, expiresAt: NOW + 30 * DAY }, ...core.trash];
        core.notifyTrash();
        return Promise.resolve();
      }
      case 'restore_source': {
        if (core.restoreFails) return Promise.reject(core.restoreFails);
        if (core.held.has(id)) return Promise.reject(new Error('held twice'));
        const settle = (): Promise<void> => {
          const row = core.trash.find((candidate) => candidate.id === id);
          if (!row) return Promise.reject('storage');
          core.trash = core.trash.filter((candidate) => candidate.id !== id);
          core.rows = [...core.rows, row];
          core.notifyTrash();
          return Promise.resolve();
        };
        if (core.holdRestore) {
          return new Promise<void>((resolve, reject) => {
            core.held.set(id, () => settle().then(resolve, reject));
          });
        }
        const row = core.trash.find((candidate) => candidate.id === id);
        if (!row) return Promise.reject('storage');
        core.trash = core.trash.filter((candidate) => candidate.id !== id);
        core.rows = [...core.rows, row];
        core.notifyTrash();
        return Promise.resolve();
      }
      case 'delete_source_for_good':
        if (core.deleteFails) return Promise.reject(core.deleteFails);
        core.trash = core.trash.filter((candidate) => candidate.id !== id);
        core.notifyTrash();
        return Promise.resolve();
      case 'list_trash':
        if (core.listFails) return Promise.reject('storage');
        return Promise.resolve(core.trash);
      case 'get_note':
        if (core.noteReadFails) return Promise.reject('storage');
        return Promise.resolve({
          id,
          title: '',
          body: 'not read for its name',
          versionNumber: 1,
          occurredAt: NOW,
          createdAt: NOW,
          updatedAt: NOW,
          name: core.noteNames.get(id) ?? null,
        });
      default:
        return Promise.reject(new Error(`unexpected command ${cmd}`));
    }
  }),
}));

function row(overrides: Partial<SourceRow> & Pick<SourceRow, 'id' | 'kind'>): SourceRow {
  return {
    title: '',
    occurredAt: NOW,
    updatedAt: NOW,
    preview: null,
    status: overrides.kind === 'meeting' ? 'ready' : null,
    durationMs: null,
    trashBlocked: null,
    projectIds: [],
    ...overrides,
  };
}

const SYNC = row({ id: 'm1', kind: 'meeting', title: 'Roadmap sync' });
const BUSY = row({
  id: 'm2',
  kind: 'meeting',
  title: 'Weekly',
  status: 'processing',
  trashBlocked: 'transcribing',
});
const NOTE = row({ id: 'n1', kind: 'note', preview: 'Ideas for the launch' });

const commands = (cmd: string) => core.calls.filter((call) => call.cmd === cmd);

beforeEach(() => {
  core.calls.length = 0;
  core.rows = [SYNC, BUSY, NOTE];
  core.trash = [];
  core.refuse = null;
  core.listFails = false;
  core.retentionDays = 30;
  core.holdRestore = false;
  core.held.clear();
  core.noteNames.clear();
  core.noteReadFails = false;
  core.restoreFails = null;
  core.deleteFails = null;
});

/** Sources with the notice and the trash wired as in the app. */
function Harness() {
  const notice = useNotice();
  const moveToTrash = useMoveToTrash(notice.show);
  return (
    <>
      <SourcesScreen
        jobs={[]}
        onOpenMeeting={vi.fn()}
        onOpenNote={vi.fn()}
        onNewNote={vi.fn()}
        onTrash={moveToTrash}
        onNotice={notice.show}
      />
      <Notice notice={notice.notice} onDismiss={notice.dismiss} />
    </>
  );
}

function showSources() {
  const user = userEvent.setup();
  render(
    <I18nProvider locale="en">
      <Harness />
    </I18nProvider>,
  );
  return { user };
}

describe('Moving a source to the trash', () => {
  it('moves the focused row with ⌫ and brings it back with Undo', async () => {
    const { user } = showSources();
    const list = await screen.findByRole('grid', { name: 'Sources' });
    const sync = within(list).getByRole('row', { name: 'Roadmap sync' });
    await user.click(sync);
    await user.keyboard('{Backspace}');

    await waitFor(() => expect(commands('trash_source')).toHaveLength(1));
    expect(commands('trash_source')[0]?.args).toEqual({ id: 'm1' });
    const status = screen.getByRole('status');
    await waitFor(() => expect(status).toHaveTextContent('“Roadmap sync” moved to the trash'));
    // The list reads again without it, and the Trash filter counts it.
    await waitFor(() =>
      expect(
        within(screen.getByRole('grid', { name: 'Sources' })).queryByText('Roadmap sync'),
      ).toBeNull(),
    );
    expect(await screen.findByRole('radio', { name: /^Trash\s*1$/ })).toBeInTheDocument();

    await user.click(within(status).getByRole('button', { name: 'Undo' }));
    await waitFor(() => expect(commands('restore_source')[0]?.args).toEqual({ id: 'm1' }));
    await waitFor(() => expect(status).toHaveTextContent('“Roadmap sync” is back in Sources'));
    expect(await screen.findByRole('row', { name: 'Roadmap sync' })).toBeInTheDocument();
  });

  it('offers it in the context menu of a row, disabled while a meeting is transcribed', async () => {
    const { user } = showSources();
    const list = await screen.findByRole('grid', { name: 'Sources' });

    fireEvent.contextMenu(within(list).getByRole('row', { name: 'Weekly' }));
    let menu = await screen.findByRole('menu', { name: 'More actions' });
    const blocked = within(menu).getByRole('menuitem', { name: /Move to trash/ });
    expect(blocked).toHaveAttribute('aria-disabled', 'true');
    expect(blocked).toHaveTextContent('Wait for the transcription');
    await user.keyboard('{Escape}');
    await waitFor(() => expect(screen.queryByRole('menu')).toBeNull());

    fireEvent.contextMenu(within(list).getByText('Ideas for the launch'));
    menu = await screen.findByRole('menu', { name: 'More actions' });
    await user.click(within(menu).getByRole('menuitem', { name: /Move to trash/ }));
    await waitFor(() => expect(commands('trash_source')[0]?.args).toEqual({ id: 'n1' }));
  });

  it('explains why the core refused it', async () => {
    core.refuse = 'source_recording';
    const { user } = showSources();
    const list = await screen.findByRole('grid', { name: 'Sources' });
    await user.click(within(list).getByRole('row', { name: 'Roadmap sync' }));
    await user.keyboard('{Backspace}');
    await waitFor(() =>
      expect(screen.getByRole('status')).toHaveTextContent(
        'A meeting can’t go to the trash while it’s recording. Stop the recording first.',
      ),
    );
    expect(within(screen.getByRole('status')).queryByRole('button', { name: 'Undo' })).toBeNull();
  });
});

describe('The Trash filter', () => {
  beforeEach(() => {
    core.trash = [
      {
        ...NOTE,
        id: 'n9',
        preview: 'Old plan',
        deletedAt: NOW - 28 * DAY,
        expiresAt: NOW + 2 * DAY,
      },
      { ...SYNC, id: 'm9', title: 'Kickoff', deletedAt: NOW - DAY, expiresAt: NOW + 29 * DAY },
    ];
  });

  it('lists the trash with when each source goes, and restores one', async () => {
    const { user } = showSources();
    await user.click(await screen.findByRole('radio', { name: /^Trash\s*2$/ }));
    const list = await screen.findByRole('grid', { name: 'Sources in the trash' });
    const rows = within(list).getAllByRole('row');
    expect(rows).toHaveLength(2);
    expect(rows[0]).toHaveTextContent('Old plan');
    expect(rows[0]).toHaveTextContent('in 2 days');
    expect(rows[1]).toHaveTextContent('in 29 days');
    expect(screen.getByText(/stay in the trash for 30 days/)).toBeInTheDocument();
    // The project filter and the search don't apply to the trash.
    expect(screen.queryByRole('button', { name: /All projects/ })).toBeNull();

    const listed = commands('list_trash').length;
    await user.click(within(list).getByRole('button', { name: 'Restore “Kickoff”' }));
    await waitFor(() => expect(commands('restore_source')[0]?.args).toEqual({ id: 'm9' }));
    await waitFor(() => expect(within(list).getAllByRole('row')).toHaveLength(1));
    expect(screen.getByRole('status')).toHaveTextContent('“Kickoff” is back in Sources');
    // One read of the trash per restore, from the change the core announces (FE-19).
    expect(commands('list_trash')).toHaveLength(listed + 1);
  });

  it('says how many days the core keeps a source in the trash', async () => {
    core.retentionDays = 14;
    const { user } = showSources();
    await user.click(await screen.findByRole('radio', { name: /^Trash\s*2$/ }));
    expect(await screen.findByText(/stay in the trash for 14 days/)).toBeInTheDocument();
  });

  it('keeps the note, without a number, while the days are not known', async () => {
    render(
      <I18nProvider locale="en">
        <TrashList onNotice={() => {}} />
      </I18nProvider>,
    );
    const note = await screen.findByText(/stay in the trash for a while/);
    expect(note.textContent).not.toMatch(/\d/);
  });

  it('empties and disables the search in the trash', async () => {
    const { user } = showSources();
    const search = await screen.findByRole('searchbox', { name: 'Search sources' });
    await user.type(search, 'plan');
    await user.click(screen.getByRole('radio', { name: /^Trash\s*2$/ }));
    await waitFor(() => expect(search).toBeDisabled());
    expect(search).toHaveValue('');

    // Out of the trash, the search is free again and has nothing left from before.
    await user.click(screen.getByRole('radio', { name: /^All/ }));
    await waitFor(() => expect(search).toBeEnabled());
    expect(search).toHaveValue('');
  });

  it('moves the focus of the search to the Trash filter, not to nothing', async () => {
    const { user } = showSources();
    const search = await screen.findByRole('searchbox', { name: 'Search sources' });
    await user.click(search);
    const trash = screen.getByRole('radio', { name: /^Trash\s*2$/ });
    // A click that leaves the focus where it was, as a shortcut would.
    fireEvent.click(trash);
    await waitFor(() => expect(search).toBeDisabled());
    expect(trash).toHaveFocus();
  });

  it('deletes for good only after a confirmation that says it cannot be undone', async () => {
    const { user } = showSources();
    await user.click(await screen.findByRole('radio', { name: /^Trash\s*2$/ }));
    const list = await screen.findByRole('grid', { name: 'Sources in the trash' });

    await user.click(within(list).getByRole('button', { name: 'Delete “Old plan” for good' }));
    let dialog = await screen.findByRole('alertdialog');
    expect(dialog).toHaveTextContent('Delete “Old plan” for good?');
    expect(dialog).toHaveTextContent('This can’t be undone.');
    await user.click(within(dialog).getByRole('button', { name: 'Cancel' }));
    expect(commands('delete_source_for_good')).toHaveLength(0);

    await user.click(within(list).getByRole('button', { name: 'Delete “Old plan” for good' }));
    dialog = await screen.findByRole('alertdialog');
    const listed = commands('list_trash').length;
    await user.click(within(dialog).getByRole('button', { name: 'Delete for good' }));
    await waitFor(() => expect(commands('delete_source_for_good')[0]?.args).toEqual({ id: 'n9' }));
    await waitFor(() => expect(within(list).getAllByRole('row')).toHaveLength(1));
    expect(screen.getByRole('status')).toHaveTextContent('“Old plan” deleted for good');
    expect(commands('list_trash')).toHaveLength(listed + 1);
  });

  it('keeps each row disabled until its own request settles', async () => {
    core.holdRestore = true;
    const { user } = showSources();
    await user.click(await screen.findByRole('radio', { name: /^Trash\s*2$/ }));
    const list = await screen.findByRole('grid', { name: 'Sources in the trash' });
    const button = (name: string) => within(list).getByRole('button', { name });

    await user.click(button('Restore “Old plan”'));
    await user.click(button('Restore “Kickoff”'));
    await waitFor(() => expect(core.held.size).toBe(2));
    for (const name of ['Old plan', 'Kickoff']) {
      expect(button(`Restore “${name}”`)).toBeDisabled();
      expect(button(`Delete “${name}” for good`)).toBeDisabled();
    }

    // The first one settles: the second is still in flight, so it stays disabled.
    await act(async () => {
      core.held.get('n9')?.();
    });
    await waitFor(() => expect(within(list).getAllByRole('row')).toHaveLength(1));
    expect(button('Restore “Kickoff”')).toBeDisabled();
    expect(button('Delete “Kickoff” for good')).toBeDisabled();

    await act(async () => {
      core.held.get('m9')?.();
    });
    expect(await screen.findByText('The trash is empty.')).toBeInTheDocument();
  });

  it('says when a restore fails, and keeps the source in the trash', async () => {
    core.restoreFails = 'storage';
    const { user } = showSources();
    await user.click(await screen.findByRole('radio', { name: /^Trash\s*2$/ }));
    const list = await screen.findByRole('grid', { name: 'Sources in the trash' });
    const quiet = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      await user.click(within(list).getByRole('button', { name: 'Restore “Kickoff”' }));
      await waitFor(() =>
        expect(screen.getByRole('status')).toHaveTextContent('Couldn’t restore it (storage).'),
      );
      expect(commands('restore_source')).toEqual([{ cmd: 'restore_source', args: { id: 'm9' } }]);
      expect(within(list).getAllByRole('row')).toHaveLength(2);
      // The row can be tried again once the request settled.
      await waitFor(() =>
        expect(within(list).getByRole('button', { name: 'Restore “Kickoff”' })).toBeEnabled(),
      );
    } finally {
      quiet.mockRestore();
    }
  });

  it('says when a delete for good fails, and keeps the source in the trash', async () => {
    core.deleteFails = 'storage';
    const { user } = showSources();
    await user.click(await screen.findByRole('radio', { name: /^Trash\s*2$/ }));
    const list = await screen.findByRole('grid', { name: 'Sources in the trash' });
    const quiet = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      await user.click(within(list).getByRole('button', { name: 'Delete “Old plan” for good' }));
      const dialog = await screen.findByRole('alertdialog');
      await user.click(within(dialog).getByRole('button', { name: 'Delete for good' }));
      await waitFor(() =>
        expect(screen.getByRole('status')).toHaveTextContent('Couldn’t delete it (storage).'),
      );
      expect(commands('delete_source_for_good')).toEqual([
        { cmd: 'delete_source_for_good', args: { id: 'n9' } },
      ]);
      expect(within(list).getAllByRole('row')).toHaveLength(2);
      await waitFor(() =>
        expect(
          within(list).getByRole('button', { name: 'Delete “Old plan” for good' }),
        ).toBeEnabled(),
      );
    } finally {
      quiet.mockRestore();
    }
  });

  it('shows a failed read, not an empty trash, and reads again with Retry', async () => {
    const { user } = showSources();
    const trash = await screen.findByRole('radio', { name: /^Trash\s*2$/ });
    core.listFails = true;
    await user.click(trash);
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent('Couldn’t read the trash.');
    expect(screen.queryByText('The trash is empty.')).toBeNull();

    core.listFails = false;
    await user.click(within(alert).getByRole('button', { name: 'Try again' }));
    const list = await screen.findByRole('grid', { name: 'Sources in the trash' });
    expect(within(list).getAllByRole('row')).toHaveLength(2);
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('says when the trash is empty', async () => {
    core.trash = [];
    const { user } = showSources();
    await user.click(await screen.findByRole('radio', { name: /^Trash\s*0$/ }));
    expect(await screen.findByText('The trash is empty.')).toBeInTheDocument();
  });
});

describe('The "…" menu of a page', () => {
  it('moves the source to the trash, unless it is busy', async () => {
    const user = userEvent.setup();
    const onTrash = vi.fn();
    const { rerender } = render(
      <I18nProvider locale="en">
        <SourceMenu onTrash={onTrash} />
      </I18nProvider>,
    );
    await user.click(screen.getByRole('button', { name: 'More actions' }));
    await user.click(await screen.findByRole('menuitem', { name: 'Move to trash' }));
    expect(onTrash).toHaveBeenCalledTimes(1);

    rerender(
      <I18nProvider locale="en">
        <SourceMenu onTrash={onTrash} blocked="recording" />
      </I18nProvider>,
    );
    await user.click(screen.getByRole('button', { name: 'More actions' }));
    const item = await screen.findByRole('menuitem', { name: /Move to trash/ });
    expect(item).toHaveAttribute('aria-disabled', 'true');
    expect(item).toHaveTextContent('Stop the recording first');
    await act(async () => {
      await user.click(item);
    });
    expect(onTrash).toHaveBeenCalledTimes(1);
  });
});

describe('Moving the source of a page to the trash (its menu and ⌘K)', () => {
  /** A note page's menu: it moves the note with the name the page read, if any. */
  function NotePage({ shownName }: { shownName?: string | null }) {
    const notice = useNotice();
    const moveToTrash = useMoveToTrash(notice.show);
    return (
      <>
        <SourceMenu onTrash={() => void moveToTrash({ id: 'n1', kind: 'note', shownName })} />
        <Notice notice={notice.notice} onDismiss={notice.dismiss} />
      </>
    );
  }

  it.each([
    ['Launch ideas', '“Launch ideas” moved to the trash'],
    [null, '“Untitled note” moved to the trash'],
  ])('names a note %s as the core does once its edits are saved', async (name, said) => {
    core.noteNames.set('n1', name);
    const user = userEvent.setup();
    render(
      <I18nProvider locale="en">
        <NotePage />
      </I18nProvider>,
    );
    await user.click(screen.getByRole('button', { name: 'More actions' }));
    await user.click(await screen.findByRole('menuitem', { name: 'Move to trash' }));
    expect(await screen.findByRole('status')).toHaveTextContent(said);
    expect(core.calls.map((call) => call.cmd)).toEqual(['get_note', 'trash_source']);
  });

  it.each([
    ['Old title', '“Old title” moved to the trash'],
    [null, '“Untitled note” moved to the trash'],
  ])(
    'moves a note whose name can not be read, named %s as the page has it',
    async (shownName, said) => {
      core.noteReadFails = true;
      const user = userEvent.setup();
      render(
        <I18nProvider locale="en">
          <NotePage shownName={shownName} />
        </I18nProvider>,
      );
      await user.click(screen.getByRole('button', { name: 'More actions' }));
      await user.click(await screen.findByRole('menuitem', { name: 'Move to trash' }));
      expect(await screen.findByRole('status')).toHaveTextContent(said);
      expect(core.calls.map((call) => call.cmd)).toEqual(['get_note', 'trash_source']);
    },
  );

  it('leaves the page, and Undo opens it again', async () => {
    const nav = { canGoBack: true, back: vi.fn(), navigate: vi.fn() } as unknown as Navigation;
    let restored: (() => void) | undefined;
    const moveToTrash = vi.fn((_: unknown, options?: { onRestored?: () => void }) => {
      restored = options?.onRestored;
      return Promise.resolve(true);
    });
    trashFromPage(nav, moveToTrash)({ id: 'n1', kind: 'note', name: 'Plan' });
    await waitFor(() => expect(nav.back).toHaveBeenCalledTimes(1));
    expect(moveToTrash).toHaveBeenCalledWith(
      { id: 'n1', kind: 'note', name: 'Plan' },
      expect.anything(),
    );
    restored?.();
    expect(nav.navigate).toHaveBeenCalledWith('note', 'n1');
  });

  it('stays on the page when the core refuses, and goes to Sources without history', async () => {
    const nav = { canGoBack: false, back: vi.fn(), navigate: vi.fn() } as unknown as Navigation;
    trashFromPage(nav, () => Promise.resolve(false))({ id: 'm1', kind: 'meeting', name: 'x' });
    trashFromPage(nav, () => Promise.resolve(true))({ id: 'm2', kind: 'meeting', name: 'y' });
    // Both answers are already in: the page handles them in the order it asked, so once
    // the move it was granted has taken it to Sources, the refusal was handled too.
    await waitFor(() => expect(nav.navigate).toHaveBeenCalledWith('sources'));
    expect(nav.navigate).toHaveBeenCalledTimes(1);
    expect(nav.back).not.toHaveBeenCalled();
  });
});

describe('Helpers', () => {
  const t = createTranslate(createBundle('en'));
  const it_ = createTranslate(createBundle('it'));

  it('counts the days left', () => {
    expect(daysLeft(NOW + 30 * DAY, NOW)).toBe(30);
    expect(daysLeft(NOW + DAY / 2, NOW)).toBe(1);
    expect(daysLeft(NOW - DAY, NOW)).toBe(0);
  });

  it('agrees in Italian with the kind of source', () => {
    expect(it_('trash-moved', { name: 'Kickoff', kind: 'meeting' })).toBe(
      '“Kickoff” spostato nel cestino',
    );
    expect(it_('trash-moved', { name: 'Idee', kind: 'note' })).toBe('“Idee” spostata nel cestino');
    expect(it_('trash-goes-in', { days: 1 })).toBe('tra 1 giorno');
  });

  it('gives the reason of a change caused by the trash', () => {
    const entry = { reason: 'sourceTrashed', reasonSource: 'Kickoff' } as HistoryEntry;
    expect(historyReason(t, entry)).toBe('source in the trash: Kickoff');
    expect(historyReason(it_, entry)).toBe('fonte nel cestino: Kickoff');
    expect(historyReason(t, { ...entry, reasonSource: null })).toBe('source in the trash');
    expect(historyReason(t, { ...entry, reason: null })).toBeNull();
  });
});

describe('Day labels in the trash', () => {
  afterEach(() => vi.useRealTimers());

  it('shows “yesterday” for what was moved there when the window stays open past midnight', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    vi.setSystemTime(new Date(2026, 10, 30, 23, 59, 30));
    const moved = new Date(2026, 10, 30, 10).getTime();
    core.trash = [{ ...SYNC, deletedAt: moved, expiresAt: moved + 30 * DAY }];
    render(
      <I18nProvider locale="en">
        <TrashList onNotice={vi.fn()} />
      </I18nProvider>,
    );
    const list = await screen.findByRole('grid', { name: 'Sources in the trash' });
    expect(within(list).getByRole('row')).not.toHaveTextContent('yesterday');
    await act(async () => {
      vi.advanceTimersByTime(60_000);
    });
    expect(within(list).getByRole('row')).toHaveTextContent('yesterday');
  });
});
