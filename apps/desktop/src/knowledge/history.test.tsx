import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '../i18n/I18nProvider';
import type { CuratorNote, HistoryEntry, Item, ProjectPage } from './api';
import ProjectScreen from './ProjectScreen';
import { commands, fakeCore, unexpected } from '../test/core';
import { sourceRow } from '../test/fixtures';

/** A core in memory, behind the same commands as `knowledge.rs` and `history.rs`. */
const core = {
  calls: [] as { cmd: string; args: Record<string, unknown> }[],
  page: null as unknown,
  history: [] as unknown[],
  /** Commands that reject, to see what the screen does on a failure. */
  failing: new Set<string>(),
  /** When set, undos wait here until the test lets them finish. */
  held: null as (() => void)[] | null,
};

vi.mock('@tauri-apps/api/core', () => import('../test/core').then((m) => m.coreModule));

fakeCore(core, (cmd) => {
  if (core.failing.has(cmd)) return Promise.reject(new Error(`${cmd} failed`));
  switch (cmd) {
    case 'get_project_page':
      return Promise.resolve(core.page);
    case 'get_project_history':
      return Promise.resolve(core.history);
    case 'set_action_closed':
      return Promise.resolve('close-1');
    case 'add_curator_note':
      return Promise.resolve('note-1');
    case 'edit_curator_note':
      return Promise.resolve('edit-1');
    case 'remove_curator_note':
      return Promise.resolve('remove-1');
    case 'undo_change':
      if (core.held) {
        const held = core.held;
        return new Promise<void>((resolve) => held.push(resolve));
      }
      return Promise.resolve();
    case 'redo_change':
      return Promise.resolve();
    case 'get_profile':
      return Promise.resolve({ id: 'me', name: '', role: '', isMe: true, aliases: [] });
    default:
      return unexpected(cmd);
  }
});

const at = (hour: number) => new Date(2026, 10, 27, hour, 5).getTime();

const KICKOFF = sourceRow(at(9), {
  id: 'kickoff',
  kind: 'meeting',
  title: 'Atlas kickoff',
  durationMs: 40 * 60_000,
});

function item(overrides: Partial<Item> & Pick<Item, 'id' | 'kind' | 'text'>): Item {
  return {
    state: 'open',
    projectId: 'atlas',
    ownerId: null,
    dueOn: null,
    decidedOn: null,
    closedBy: null,
    createdAt: at(9),
    citations: [],
    confident: true,
    ...overrides,
  };
}

const KEYS = item({
  id: 'a1',
  kind: 'action',
  text: 'Send the test keys',
  citations: [
    {
      sourceId: 'kickoff',
      role: 'opened',
      atMs: 754_000,
      quote: 'Giulia sends the keys',
      charStart: null,
      charEnd: null,
      page: null,
    },
  ],
});

function page(notes: CuratorNote[] = []): ProjectPage {
  return {
    overview: null,
    overviewVersions: null,
    overviewStatus: 'no_model',
    project: {
      id: 'atlas',
      name: 'Atlas',
      description: '',
      icon: 'globe-hemisphere-west',
      color: 'pc2',
      aliases: [],
      archived: false,
      createdAt: at(9),
      updatedAt: at(9),
    },
    sources: [KICKOFF],
    items: [KEYS, item({ id: 'a2', kind: 'action', text: 'Share the spec', state: 'done' })],
    people: [],
    notes,
    history: 3,
    lists: {
      decisions: { sure: [], unsure: [] },
      requirements: { sure: [], unsure: [] },
      actions: { sure: [KEYS.id, 'a2'], unsure: [] },
      questions: { sure: [], unsure: [] },
    },
    counts: {
      decisions: 0,
      requirements: 0,
      openActions: 1,
      closedActions: 1,
      questions: 0,
      lessCertainDecisions: 0,
      lessCertainRequirements: 0,
      lessCertainOpenActions: 0,
      lessCertainClosedActions: 0,
      lessCertainQuestions: 0,
    },
  };
}

function entry(overrides: Partial<HistoryEntry> & Pick<HistoryEntry, 'id'>): HistoryEntry {
  return {
    at: at(10),
    actor: 'user',
    operation: 'create',
    targetKind: 'item',
    targetId: 'a1',
    state: 'applied',
    subject: 'Send the test keys',
    itemKind: 'action',
    about: null,
    fields: [],
    citation: null,
    source: null,
    reason: null,
    reasonSource: null,
    fromDoubt: false,
    // As the core tags them: given by each entry that is not a new item.
    tag: 'added',
    shownFields: [],
    ...overrides,
  };
}

const HISTORY: HistoryEntry[] = [
  entry({ id: 'c3', at: at(12), operation: 'close', tag: 'closed' }),
  entry({
    id: 'c2',
    at: at(11),
    operation: 'update',
    targetKind: 'project',
    targetId: 'atlas',
    subject: 'Atlas',
    itemKind: null,
    fields: [{ key: 'name', before: 'Portal', after: 'Atlas' }],
    state: 'undone',
    tag: 'project-renamed',
    shownFields: ['name'],
  }),
  entry({
    id: 'c1',
    actor: 'curator',
    citation: KEYS.citations[0] ?? null,
    source: KICKOFF,
  }),
];

function renderProject() {
  const handlers = {
    onNotice: vi.fn(),
    onOpenCitation: vi.fn(),
    onOpenSource: vi.fn(),
    onOpenProject: vi.fn(),
  };
  const user = userEvent.setup();
  render(
    <I18nProvider locale="en">
      <ProjectScreen projectId="atlas" projects={[]} {...handlers} />
    </I18nProvider>,
  );
  return { user, ...handlers };
}

beforeEach(() => {
  core.calls = [];
  core.page = page();
  core.history = HISTORY;
  core.failing = new Set();
  core.held = null;
});

describe('History drawer', () => {
  it('shows the chip and the fields the core says', async () => {
    core.history = [
      entry({
        id: 'c9',
        operation: 'update',
        fields: [{ key: 'text', before: 'Send the keys', after: 'Send the test keys' }],
        tag: 'reopened',
        shownFields: [],
      }),
    ];
    const { user } = renderProject();
    await user.click(await screen.findByRole('button', { name: /History/ }));
    const drawer = await screen.findByRole('dialog', { name: 'History' });
    expect(
      within(drawer).getByRole('button', { name: /Action reopened · Send the test keys/ }),
    ).toBeInTheDocument();
    expect(within(drawer).queryByText('Send the keys')).not.toBeInTheDocument();
  });

  it('lists the changes, the curator with its source and the user as “by you”', async () => {
    const { user, onOpenCitation } = renderProject();
    await user.click(await screen.findByRole('button', { name: /History/ }));
    const drawer = await screen.findByRole('dialog', { name: 'History' });
    expect(commands('get_project_history')[0]?.args).toEqual({ id: 'atlas' });
    expect(within(drawer).getByText('Atlas · 3 changes · 2 by you')).toBeInTheDocument();

    const rows = within(drawer).getAllByRole('listitem');
    expect(rows).toHaveLength(3);
    expect(within(rows[0]!).getByText('Action closed')).toBeInTheDocument();
    expect(within(rows[0]!).getByText('by you')).toBeInTheDocument();
    // An undone change is struck through and offers Redo.
    expect(within(rows[1]!).getByText('undone')).toBeInTheDocument();
    expect(within(rows[1]!).getByText('Portal')).toHaveClass('hd-was');
    expect(
      within(rows[1]!).getByRole('button', { name: 'Redo: Project renamed · Atlas' }),
    ).toBeInTheDocument();
    // The curator's change opens its source at the minute.
    expect(within(rows[2]!).getByText('New action')).toBeInTheDocument();
    await user.click(within(rows[2]!).getByRole('button', { name: 'Open Atlas kickoff at 12:34' }));
    expect(onOpenCitation).toHaveBeenCalledWith(KEYS.citations[0], KICKOFF);
  });

  it('filters by who made the change', async () => {
    const { user } = renderProject();
    await user.click(await screen.findByRole('button', { name: /History/ }));
    const drawer = await screen.findByRole('dialog', { name: 'History' });
    await user.click(within(drawer).getByRole('radio', { name: /By the curator/ }));
    expect(within(drawer).getAllByRole('listitem')).toHaveLength(1);
    core.history = [HISTORY[0]!];
    await user.click(within(drawer).getByRole('radio', { name: /All/ }));
    expect(within(drawer).getAllByRole('listitem')).toHaveLength(3);
  });

  it('shows an empty state when the filter leaves nothing', async () => {
    core.history = [HISTORY[0]!];
    const { user } = renderProject();
    await user.click(await screen.findByRole('button', { name: /History/ }));
    const drawer = await screen.findByRole('dialog', { name: 'History' });
    await user.click(within(drawer).getByRole('radio', { name: /By the curator/ }));
    expect(within(drawer).getByText('Nothing here')).toBeInTheDocument();
  });

  it('undoes and redoes a change from its row, with a notice that offers the opposite', async () => {
    const { user, onNotice } = renderProject();
    await user.click(await screen.findByRole('button', { name: /History/ }));
    const drawer = await screen.findByRole('dialog', { name: 'History' });
    await user.click(
      within(drawer).getByRole('button', { name: 'Undo: Action closed · Send the test keys' }),
    );
    await waitFor(() => expect(commands('undo_change')[0]?.args).toEqual({ changeId: 'c3' }));
    await waitFor(() => expect(onNotice).toHaveBeenCalled());
    const [text, action] = onNotice.mock.lastCall as [string, { label: string; run: () => void }];
    expect(text).toBe('Change undone');
    expect(action.label).toBe('Redo');
    action.run();
    await waitFor(() => expect(commands('redo_change')[0]?.args).toEqual({ changeId: 'c3' }));

    await user.click(within(drawer).getByRole('button', { name: 'Redo: Project renamed · Atlas' }));
    await waitFor(() => expect(commands('redo_change')[1]?.args).toEqual({ changeId: 'c2' }));
  });

  it('closes with Escape', async () => {
    const { user } = renderProject();
    await user.click(await screen.findByRole('button', { name: /History/ }));
    await screen.findByRole('dialog', { name: 'History' });
    await user.keyboard('{Escape}');
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
  });
});

describe('Actions', () => {
  it('closes an action by hand with its checkbox, with Undo', async () => {
    const { user, onNotice } = renderProject();
    const check = await screen.findByRole('checkbox', { name: 'Closed: Send the test keys' });
    expect(check).not.toBeChecked();
    // The closed actions are folded under their row (#356).
    await user.click(screen.getByRole('button', { name: '1 closed' }));
    expect(screen.getByRole('checkbox', { name: 'Closed: Share the spec' })).toBeChecked();
    await user.click(check);
    await waitFor(() =>
      expect(commands('set_action_closed')[0]?.args).toEqual({ id: 'a1', closed: true }),
    );
    const [text, action] = onNotice.mock.lastCall as [string, { label: string }];
    expect(text).toBe('Action closed by you');
    expect(action.label).toBe('Undo');
  });

  it('reopens a closed action from its menu', async () => {
    const { user, onNotice } = renderProject();
    await user.click(await screen.findByRole('button', { name: '1 closed' }));
    const row = screen.getByText('Share the spec').closest('li')!;
    await user.click(within(row).getByRole('button', { name: 'More on “Share the spec”' }));
    await user.click(await screen.findByRole('menuitem', { name: 'Reopen the action' }));
    await waitFor(() =>
      expect(commands('set_action_closed')[0]?.args).toEqual({ id: 'a2', closed: false }),
    );
    expect(onNotice.mock.lastCall?.[0]).toBe('Action reopened');
  });

  it('opens the source of an action from its menu', async () => {
    const { user, onOpenCitation } = renderProject();
    const row = (await screen.findByText('Send the test keys')).closest('li')!;
    await user.click(within(row).getByRole('button', { name: 'More on “Send the test keys”' }));
    await user.click(await screen.findByRole('menuitem', { name: /Open the source/ }));
    expect(onOpenCitation).toHaveBeenCalledWith(KEYS.citations[0], KICKOFF);
  });
});

describe('History drawer: undoing two rows at once', () => {
  it('keeps each row busy until its own undo ends', async () => {
    core.held = [];
    const held = core.held;
    const { user } = renderProject();
    await user.click(await screen.findByRole('button', { name: /History/ }));
    const drawer = await screen.findByRole('dialog', { name: 'History' });
    const first = within(drawer).getByRole('button', {
      name: 'Undo: Action closed · Send the test keys',
    });
    const second = within(drawer).getByRole('button', {
      name: 'Undo: New action · Send the test keys',
    });

    await user.click(first);
    await user.click(second);
    await waitFor(() => expect(commands('undo_change')).toHaveLength(2));
    expect(first).toBeDisabled();
    expect(second).toBeDisabled();

    // The first undo ends: only its own row comes back.
    held[0]!();
    await waitFor(() => expect(first).toBeEnabled());
    expect(second).toBeDisabled();

    held[1]!();
    await waitFor(() => expect(second).toBeEnabled());
  });
});

describe('Notes for the curator', () => {
  it('writes a note on the page with ⌘↵', async () => {
    const { user, onNotice } = renderProject();
    await screen.findByText('Send the test keys');
    expect(screen.getByText(/The opposite of a doubt/)).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Write' }));
    const field = screen.getByRole('textbox', { name: 'Note for the curator' });
    expect(field).toHaveFocus();
    await user.type(field, 'Atlas is also called Portal');
    await user.keyboard('{Meta>}{Enter}{/Meta}');
    await waitFor(() =>
      expect(commands('add_curator_note')[0]?.args).toEqual({
        targetKind: 'project',
        targetId: 'atlas',
        text: 'Atlas is also called Portal',
      }),
    );
    const [text, action] = onNotice.mock.lastCall as [string, { label: string }];
    expect(text).toBe('Note for the curator saved');
    expect(action.label).toBe('Undo');
  });

  it('writes a note on an action from its menu, or on the whole page instead', async () => {
    const { user } = renderProject();
    const row = (await screen.findByText('Send the test keys')).closest('li')!;
    await user.click(within(row).getByRole('button', { name: 'More on “Send the test keys”' }));
    await user.click(await screen.findByRole('menuitem', { name: 'Note for the curator…' }));
    expect(screen.getByText('Action · Send the test keys')).toBeInTheDocument();
    await user.type(
      screen.getByRole('textbox', { name: 'Note for the curator' }),
      'Marco sends them',
    );
    await user.click(screen.getByRole('button', { name: /Save the note/ }));
    await waitFor(() =>
      expect(commands('add_curator_note')[0]?.args).toEqual({
        targetKind: 'item',
        targetId: 'a1',
        text: 'Marco sends them',
      }),
    );
  });

  it.each(['Meta', 'Control'])('saves a note with %s+Enter', async (key) => {
    const { user } = renderProject();
    await screen.findByText('Send the test keys');
    await user.click(screen.getByRole('button', { name: 'Write' }));
    await user.type(screen.getByRole('textbox', { name: 'Note for the curator' }), 'Portal');
    await user.keyboard(`{${key}>}{Enter}{/${key}}`);
    await waitFor(() => expect(commands('add_curator_note')).toHaveLength(1));
  });

  it.each(['Escape', 'Cancel'])('gives the focus back to the Write button on %s', async (how) => {
    const { user } = renderProject();
    await screen.findByText('Send the test keys');
    await user.click(screen.getByRole('button', { name: 'Write' }));
    expect(screen.getByRole('textbox', { name: 'Note for the curator' })).toHaveFocus();
    if (how === 'Escape') await user.keyboard('{Escape}');
    else await user.click(screen.getByRole('button', { name: 'Cancel' }));
    await waitFor(() => expect(screen.getByRole('button', { name: 'Write' })).toHaveFocus());
  });

  it.each(['Escape', 'Cancel'])(
    'gives the focus back to the menu of the action on %s',
    async (how) => {
      const { user } = renderProject();
      const row = (await screen.findByText('Send the test keys')).closest('li')!;
      const more = within(row).getByRole('button', { name: 'More on “Send the test keys”' });
      await user.click(more);
      await user.click(await screen.findByRole('menuitem', { name: 'Note for the curator…' }));
      await waitFor(() =>
        expect(screen.getByRole('textbox', { name: 'Note for the curator' })).toHaveFocus(),
      );
      if (how === 'Escape') await user.keyboard('{Escape}');
      else await user.click(screen.getByRole('button', { name: 'Cancel' }));
      await waitFor(() => expect(more).toHaveFocus());
    },
  );

  it('forgets the menu that opened an earlier note', async () => {
    const { user } = renderProject();
    const row = (await screen.findByText('Send the test keys')).closest('li')!;
    await user.click(within(row).getByRole('button', { name: 'More on “Send the test keys”' }));
    await user.click(await screen.findByRole('menuitem', { name: 'Note for the curator…' }));
    await user.type(screen.getByRole('textbox', { name: 'Note for the curator' }), 'Monday');
    await user.click(screen.getByRole('button', { name: /Save the note/ }));
    await waitFor(() => expect(commands('add_curator_note')).toHaveLength(1));
    await waitFor(() =>
      expect(screen.queryByRole('textbox', { name: 'Note for the curator' })).toBeNull(),
    );

    // Opened again with nothing focused, Esc gives the focus to the Write button, not to the
    // menu of the action of the earlier note.
    act(() => (document.activeElement as HTMLElement | null)?.blur());
    fireEvent.click(screen.getByRole('button', { name: 'Write' }));
    const field = await screen.findByRole('textbox', { name: 'Note for the curator' });
    await waitFor(() => expect(field).toHaveFocus());
    await user.keyboard('{Escape}');
    await waitFor(() => expect(screen.getByRole('button', { name: 'Write' })).toHaveFocus());
  });

  it('keeps the composer and its text when the note is not saved, to try again', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    core.failing.add('add_curator_note');
    const { user, onNotice } = renderProject();
    await screen.findByText('Send the test keys');
    await user.click(screen.getByRole('button', { name: 'Write' }));
    await user.type(
      screen.getByRole('textbox', { name: 'Note for the curator' }),
      'Atlas is also called Portal',
    );
    await user.click(screen.getByRole('button', { name: /Save the note/ }));
    await waitFor(() =>
      expect(onNotice).toHaveBeenLastCalledWith('The note was not saved. Try again.'),
    );
    expect(screen.getByRole('textbox', { name: 'Note for the curator' })).toHaveValue(
      'Atlas is also called Portal',
    );

    core.failing.delete('add_curator_note');
    await user.click(screen.getByRole('button', { name: /Save the note/ }));
    await waitFor(() => expect(onNotice.mock.lastCall?.[0]).toBe('Note for the curator saved'));
    expect(screen.queryByRole('textbox', { name: 'Note for the curator' })).not.toBeInTheDocument();
    expect(commands('add_curator_note')).toHaveLength(2);
  });

  it('cancels the composer with Escape', async () => {
    const { user } = renderProject();
    await screen.findByText('Send the test keys');
    await user.click(screen.getByRole('button', { name: 'Note for the curator' }));
    await user.keyboard('Something{Escape}');
    expect(screen.queryByRole('textbox', { name: 'Note for the curator' })).not.toBeInTheDocument();
    expect(commands('add_curator_note')).toHaveLength(0);
  });

  it('edits and removes a note, and marks the action it is about', async () => {
    core.page = page([
      {
        id: 'n1',
        targetKind: 'item',
        targetId: 'a1',
        text: 'Marco sends them',
        createdAt: at(10),
        updatedAt: at(10),
      },
    ]);
    const { user, onNotice } = renderProject();
    expect(
      await screen.findByRole('img', { name: 'Has a note for the curator' }),
    ).toBeInTheDocument();
    expect(screen.getByText('Action · Send the test keys')).toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: 'Edit the note: Marco sends them' }));
    const field = screen.getByRole('textbox', { name: 'Note for the curator' });
    expect(field).toHaveValue('Marco sends them');
    await user.clear(field);
    await user.type(field, 'Marco sends them on Monday');
    await user.click(screen.getByRole('button', { name: /Save the change/ }));
    await waitFor(() =>
      expect(commands('edit_curator_note')[0]?.args).toEqual({
        id: 'n1',
        text: 'Marco sends them on Monday',
      }),
    );
    expect(onNotice.mock.lastCall?.[0]).toBe('Note edited');

    await user.click(screen.getByRole('button', { name: 'Remove the note: Marco sends them' }));
    await waitFor(() => expect(commands('remove_curator_note')[0]?.args).toEqual({ id: 'n1' }));
    expect(onNotice.mock.lastCall?.[0]).toBe('Note removed');
  });
});

describe('History drawer: day labels', () => {
  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllEnvs();
  });

  async function openHistory(now: Date, entries: HistoryEntry[]) {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    vi.setSystemTime(now);
    core.history = entries;
    const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime.bind(vi) });
    render(
      <I18nProvider locale="en">
        <ProjectScreen
          projectId="atlas"
          projects={[]}
          onNotice={vi.fn()}
          onOpenCitation={vi.fn()}
          onOpenSource={vi.fn()}
          onOpenProject={vi.fn()}
        />
      </I18nProvider>,
    );
    await user.click(await screen.findByRole('button', { name: /History/ }));
    return screen.findByRole('dialog', { name: 'History' });
  }

  it('calls the day before “Yesterday” after the clocks went back', async () => {
    // 25 October 2026 has 25 hours in Rome: its first hour is more than a day ago.
    vi.stubEnv('TZ', 'Europe/Rome');
    const drawer = await openHistory(new Date(2026, 9, 26, 12), [
      entry({ id: 'c1', at: new Date(2026, 9, 25, 0, 30).getTime() }),
    ]);
    expect(within(drawer).getByText('Yesterday')).toBeInTheDocument();
  });

  it('calls the day before “Yesterday” on a day that has no midnight', async () => {
    // On 6 September 2026 the clocks in Santiago go from 00:00 to 01:00: that day starts at
    // 01:00, the one before at 00:00.
    vi.stubEnv('TZ', 'America/Santiago');
    expect(new Date(2026, 8, 6, 0, 30).getHours()).toBe(1);
    const drawer = await openHistory(new Date(2026, 8, 6, 12), [
      entry({ id: 'c1', at: new Date(2026, 8, 5, 10).getTime() }),
    ]);
    expect(within(drawer).getByText('Yesterday')).toBeInTheDocument();
  });

  it('moves today’s changes under “Yesterday” when the drawer stays open past midnight', async () => {
    const drawer = await openHistory(new Date(2026, 10, 27, 23, 59, 30), [
      entry({ id: 'c1', at: new Date(2026, 10, 27, 10).getTime() }),
    ]);
    expect(within(drawer).getByText('Today')).toBeInTheDocument();
    await act(async () => {
      vi.advanceTimersByTime(60_000);
    });
    expect(within(drawer).getByText('Yesterday')).toBeInTheDocument();
  });
});
