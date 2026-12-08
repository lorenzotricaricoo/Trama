import { render, renderHook, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '../i18n/I18nProvider';
import { OpenSettingsContext, type ActionsWhose } from '../shell/navigation';
import { changed, commands, fakeCore, unexpected } from '../test/core';
import ActionsScreen from './ActionsScreen';
import type { ActionOwner, ActionsView, Item, Person, Project } from './api';
import { useOverdueCount } from './useOverdueCount';
import { forgetRemembered } from './useRemembered';
import { sourceRow } from '../test/fixtures';

vi.mock('@tauri-apps/api/core', () => import('../test/core').then((m) => m.coreModule));
vi.mock('@tauri-apps/api/event', () => import('../test/core').then((m) => m.eventModule));

const NOV_12 = new Date(2026, 10, 12, 10, 0).getTime();
const KICKOFF = sourceRow(NOV_12, { id: 'kickoff', kind: 'meeting', title: 'Atlas kickoff' });
const ATLAS: Project = {
  id: 'atlas',
  name: 'Atlas',
  description: '',
  icon: 'globe-hemisphere-west',
  color: 'pc2',
  aliases: [],
  archived: false,
  createdAt: NOV_12,
  updatedAt: NOV_12,
};

/** An item of Atlas as the core sends it: open, confident, with no date or quote. */
function item(overrides: Partial<Item> & Pick<Item, 'id' | 'kind' | 'text'>): Item {
  return {
    state: 'open',
    projectId: 'atlas',
    ownerId: null,
    dueOn: null,
    decidedOn: null,
    closedBy: null,
    createdAt: NOV_12,
    citations: [],
    confident: true,
    ...overrides,
  };
}

const ME: Person = { id: 'me', name: 'Marta Neri', role: '', isMe: true, aliases: [] };
const GIULIA: Person = { id: 'giulia', name: 'Giulia Rossi', role: '', isMe: false, aliases: [] };

/** A core in memory behind `list_actions` and the edits of a row. */
const core = {
  calls: [] as { cmd: string; args: Record<string, unknown> }[],
  me: ME,
  actions: [] as Item[],
  /** Reads of the open actions that fail. */
  fails: false,
};

/** What `list_actions` answers: the core's view of the actions of `owner`. */
function view(owner: ActionOwner, closed: boolean): ActionsView {
  const whose = core.actions.filter(
    (action) => owner.kind === 'everyone' || action.ownerId === 'me',
  );
  const actions = whose.filter((action) => (action.state === 'open') !== closed);
  return {
    me: core.me,
    actions,
    closed: whose.filter((action) => action.state !== 'open').length,
    projects: [ATLAS],
    people: [ME, GIULIA],
    sources: [KICKOFF],
    noted: [],
  };
}

fakeCore(core, (cmd, args) => {
  switch (cmd) {
    case 'list_actions':
      if (core.fails && !args.closed) return Promise.reject(new Error('storage'));
      return Promise.resolve(view(args.owner as ActionOwner, args.closed as boolean));
    case 'set_action_closed': {
      const id = args.id as string;
      core.actions = core.actions.map((action) =>
        action.id === id
          ? {
              ...action,
              state: args.closed ? 'done' : 'open',
              closedBy: args.closed ? 'user' : null,
            }
          : action,
      );
      return Promise.resolve(`close-${id}`);
    }
    case 'undo_change': {
      const id = (args.changeId as string).replace('close-', '');
      core.actions = core.actions.map((action) =>
        action.id === id ? { ...action, state: 'open', closedBy: null } : action,
      );
      return Promise.resolve(null);
    }
    case 'add_curator_note':
      return Promise.resolve('note-1');
    default:
      return unexpected(cmd);
  }
});

const action = (id: string, text: string, dueOn: string | null, overrides: Partial<Item> = {}) =>
  item({ id, kind: 'action', text, dueOn, ownerId: 'me', ...overrides });

/**
 * The user's actions on Wednesday 9 December 2026, whose week (in English) runs from
 * Sunday 6 to Saturday 12.
 */
const MINE = [
  action('n1', 'Write the minutes', null),
  action('l1', 'Send the report', '2026-12-13'),
  action('w2', 'Book the venue', '2026-12-12'),
  action('o2', 'Pay the invoice', '2026-12-07', {
    citations: [
      {
        sourceId: 'kickoff',
        role: 'opened',
        atMs: 764_000,
        quote: 'Marta pays it',
        charStart: null,
        charEnd: null,
        page: null,
      },
    ],
  }),
  action('w1', 'Call the supplier', '2026-12-09'),
  action('o1', 'Renew the certificate', '2026-12-01'),
  action('u1', 'Maybe order chairs', '2026-12-10', { confident: false }),
  action('c1', 'Send the agenda', null, { state: 'done', closedBy: 'user' }),
];
const HERS = action('g1', 'Draft the contract', '2026-12-02', { ownerId: 'giulia' });

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['Date'] });
  vi.setSystemTime(new Date(2026, 11, 9, 15, 0));
  forgetRemembered();
  core.calls = [];
  core.me = ME;
  core.actions = [...MINE, HERS];
  core.fails = false;
});

afterEach(() => {
  vi.useRealTimers();
});

function showActions(whose?: ActionsWhose) {
  const user = userEvent.setup();
  const props = {
    onNotice: vi.fn(),
    onOpenProject: vi.fn(),
    onOpenPerson: vi.fn(),
    onOpenCitation: vi.fn(),
  };
  const openSettings = vi.fn();
  render(
    <I18nProvider locale="en">
      <OpenSettingsContext.Provider value={openSettings}>
        <ActionsScreen whose={whose} {...props} />
      </OpenSettingsContext.Provider>
    </I18nProvider>,
  );
  return { user, openSettings, ...props };
}

/** The tiles of the groups, by title, with the texts of their rows. */
function groups() {
  return screen.queryAllByRole('heading', { level: 2 }).map((heading) => {
    const tile = heading.closest('section')!;
    return [
      heading.textContent,
      [...tile.querySelectorAll('.pj-act-text')].map((node) => node.textContent),
    ];
  });
}

const tileOf = (title: string) =>
  screen.getByRole('heading', { name: new RegExp(`^${title}`) }).closest('section')!;

describe('The Actions screen (#377)', () => {
  it('groups my open actions by due date around today and the week', async () => {
    showActions();
    await screen.findByText('Pay the invoice');
    expect(groups()).toEqual([
      ['Overdue2', ['Renew the certificate', 'Pay the invoice']],
      ['Due this week2', ['Call the supplier', 'Book the venue']],
      ['Later1', ['Send the report']],
      ['No date1', ['Write the minutes']],
    ]);
    expect(commands('list_actions')[0]?.args).toEqual({
      owner: { kind: 'mine' },
      closed: false,
      projectId: null,
    });
    // The rows say it, as on a project page.
    const due = (text: string) => screen.getByText(text).closest('li')!.querySelector('.pj-due')!;
    expect(due('Pay the invoice')).toHaveAttribute('data-due', 'overdue');
    expect(due('Call the supplier')).toHaveTextContent('Due today');
  });

  it('shows the project of each row and opens it, and the source at the minute', async () => {
    const { user, onOpenProject, onOpenCitation } = showActions();
    const row = (await screen.findByText('Pay the invoice')).closest('li')!;
    await user.click(within(row).getByRole('button', { name: 'Atlas' }));
    expect(onOpenProject).toHaveBeenCalledWith('atlas');
    await user.click(within(row).getByRole('button', { name: /^Citation 1/ }));
    expect(onOpenCitation).toHaveBeenCalledWith(
      expect.objectContaining({ atMs: 764_000 }),
      KICKOFF,
    );
    // Mine: no owner on the rows.
    expect(within(row).queryByText('Marta Neri')).not.toBeInTheDocument();
  });

  it('folds the less certain ones below the groups', async () => {
    const { user } = showActions();
    await screen.findByText('Pay the invoice');
    expect(screen.queryByText('Maybe order chairs')).not.toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: '1 more, less certain' }));
    expect(screen.getByText('Maybe order chairs').closest('li')).toHaveAttribute('data-unsure');
  });

  it('switches to everyone’s, with the owner of each row', async () => {
    const { user } = showActions();
    await screen.findByText('Pay the invoice');
    await user.click(screen.getByRole('radio', { name: 'Everyone' }));
    const hers = (await screen.findByText('Draft the contract')).closest('li')!;
    expect(within(hers).getByRole('button', { name: /Giulia Rossi/ })).toBeInTheDocument();
    expect(commands('list_actions').at(-1)?.args).toEqual({
      owner: { kind: 'everyone' },
      closed: false,
      projectId: null,
    });
    expect(within(tileOf('Overdue')).getAllByRole('listitem')).toHaveLength(3);
  });

  it('opens on everyone’s when asked, as from Home', async () => {
    showActions('everyone');
    expect(await screen.findByText('Draft the contract')).toBeInTheDocument();
    expect(screen.getByRole('radio', { name: 'Everyone' })).toBeChecked();
  });

  it('closes a row: it leaves its group, the closed count grows, and Undo brings it back', async () => {
    const { user, onNotice } = showActions();
    await screen.findByText('Pay the invoice');
    expect(screen.getByRole('button', { name: '1 closed' })).toBeInTheDocument();

    await user.click(screen.getByRole('checkbox', { name: 'Closed: Pay the invoice' }));
    await waitFor(() =>
      expect(commands('set_action_closed')[0]?.args).toEqual({ id: 'o2', closed: true }),
    );
    changed(['items']);
    await waitFor(() => expect(screen.queryByText('Pay the invoice')).not.toBeInTheDocument());
    expect(groups()[0]).toEqual(['Overdue1', ['Renew the certificate']]);
    expect(screen.getByRole('button', { name: '2 closed' })).toBeInTheDocument();

    await waitFor(() => expect(onNotice).toHaveBeenCalled());
    const [text, undo] = onNotice.mock.calls[0] as [string, { label: string; run: () => void }];
    expect(text).toBe('Action closed by you');
    expect(undo.label).toBe('Undo');
    undo.run();
    await waitFor(() => expect(commands('undo_change')[0]?.args).toEqual({ changeId: 'close-o2' }));
    changed(['items']);
    expect(await screen.findByText('Pay the invoice')).toBeInTheDocument();
    expect(groups()[0]).toEqual(['Overdue2', ['Renew the certificate', 'Pay the invoice']]);
  });

  it('reads the closed ones only when their fold opens', async () => {
    const { user } = showActions();
    await screen.findByText('Pay the invoice');
    expect(commands('list_actions').some((call) => call.args.closed)).toBe(false);
    await user.click(screen.getByRole('button', { name: '1 closed' }));
    expect(await screen.findByText('Send the agenda')).toBeInTheDocument();
    expect(commands('list_actions').at(-1)?.args).toEqual({
      owner: { kind: 'mine' },
      closed: true,
      projectId: null,
    });
    expect(screen.getByRole('button', { name: 'Closed · 1' })).toHaveAttribute(
      'aria-expanded',
      'true',
    );
  });

  it('writes a note for the curator from the row’s menu', async () => {
    const { user, onNotice } = showActions();
    await screen.findByText('Pay the invoice');
    await user.click(screen.getByRole('button', { name: 'More on “Pay the invoice”' }));
    await user.click(screen.getByRole('menuitem', { name: 'Note for the curator…' }));
    const dialog = screen.getByRole('dialog', { name: 'Note for the curator' });
    await user.type(within(dialog).getByRole('textbox'), 'Already paid by bank transfer');
    await user.click(within(dialog).getByRole('button', { name: 'Save the note' }));
    await waitFor(() =>
      expect(commands('add_curator_note')[0]?.args).toEqual({
        targetKind: 'item',
        targetId: 'o2',
        text: 'Already paid by bank transfer',
      }),
    );
    await waitFor(() => expect(onNotice).toHaveBeenCalled());
    expect(onNotice.mock.calls[0]?.[0]).toBe('Note for the curator saved');
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
  });

  it('says why nothing is in my name, and where to say who I am', async () => {
    core.me = { ...ME, name: '' };
    core.actions = [HERS];
    const { user, openSettings } = showActions();
    expect(await screen.findByText('Nothing is in your name')).toBeInTheDocument();
    expect(screen.getByText(/Tell it who you are/)).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Open your profile' }));
    expect(openSettings).toHaveBeenCalledWith('profile');
  });

  it('says how actions come in my name once I said who I am', async () => {
    core.actions = [HERS];
    showActions();
    expect(await screen.findByText('Nothing is in your name')).toBeInTheDocument();
    expect(
      screen.getByText(
        'The curator puts an action in your name when a meeting says you will do it.',
      ),
    ).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Open your profile' })).not.toBeInTheDocument();
  });

  it('says when nobody has an open action, and keeps the closed ones at hand', async () => {
    core.actions = [MINE.at(-1)!];
    showActions('everyone');
    expect(await screen.findByText('No open actions')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: '1 closed' })).toBeInTheDocument();
  });

  it('counts my confident overdue actions for the sidebar, and follows a change', async () => {
    core.actions = [
      ...MINE,
      HERS,
      action('u2', 'Maybe renew the domain', '2026-11-30', { confident: false }),
    ];
    const { result } = renderHook(() => useOverdueCount());
    // The two of mine past their date: not Giulia's, not the less certain one.
    await waitFor(() => expect(result.current).toBe(2));
    core.actions = core.actions.map((one) =>
      one.id === 'o1' ? { ...one, state: 'done' as const } : one,
    );
    changed(['items']);
    await waitFor(() => expect(result.current).toBe(1));
  });

  it('says it could not read the actions, never that there are none', async () => {
    core.fails = true;
    const { user } = showActions();
    expect(await screen.findByText('Couldn’t read the actions.')).toBeInTheDocument();
    expect(screen.queryByText('Nothing is in your name')).not.toBeInTheDocument();
    core.fails = false;
    await user.click(screen.getByRole('button', { name: 'Try again' }));
    expect(await screen.findByText('Pay the invoice')).toBeInTheDocument();
  });
});
