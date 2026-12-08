import { act, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { DoubtCard } from '../doubts/api';
import { I18nProvider } from '../i18n/I18nProvider';
import type { Job } from '../jobs/useJobs';
import type { ActionsView, HomeOverview, Item, Project } from '../knowledge/api';
import type { SourceRow } from '../notes/api';
import { weekStart } from '../i18n/dates';
import { OpenSettingsContext } from '../shell/navigation';
import { HomeScreen } from './HomeScreen';
import { changed, commands, fakeCore, unexpected } from '../test/core';
import { failedJob, item, sourceRow } from '../test/fixtures';

/** A core in memory, behind the commands Home reads (`home.rs`, `doubts.rs`, `notes.rs`). */
const core = {
  calls: [] as { cmd: string; args: Record<string, unknown> }[],
  rows: [] as SourceRow[],
  overview: null as HomeOverview | null,
  doubts: [] as DoubtCard[],
  /** The user's actions, open and closed (`list_actions`). */
  actions: [] as Item[],
  /** When set, undos wait here until the test lets them finish. */
  held: null as (() => void)[] | null,
  /** When set, reads of Home's overview wait here until the test lets them finish. */
  homeHeld: null as (() => void)[] | null,
  /** The reads that fail. */
  fails: new Set<string>(),
  handlers: new Map<string, (event: { payload: unknown }) => void>(),
};

vi.mock('@tauri-apps/api/core', () => import('../test/core').then((m) => m.coreModule));
vi.mock('@tauri-apps/api/event', () => import('../test/core').then((m) => m.eventModule));

fakeCore(
  core,
  (cmd, args) => {
    if (core.fails.has(cmd)) return Promise.reject(new Error(`${cmd} failed`));
    switch (cmd) {
      case 'list_sources':
        return Promise.resolve({
          sources: core.rows.filter((row) => row.kind === args.kind),
          next: null,
        });
      case 'get_home':
        // A held read answers when the test lets it.
        return core.homeHeld
          ? new Promise((resolve) => core.homeHeld!.push(() => resolve(core.overview)))
          : Promise.resolve(core.overview);
      case 'list_doubts':
        return Promise.resolve(core.doubts);
      case 'list_actions':
        return Promise.resolve(myActions(args.closed as boolean));
      case 'set_action_closed': {
        const id = args.id as string;
        core.actions = core.actions.map((action) =>
          action.id === id ? { ...action, state: args.closed ? 'done' : 'open' } : action,
        );
        return Promise.resolve(`close-${id}`);
      }
      case 'job_targets':
        return Promise.resolve(
          (args.ids as string[]).flatMap((id) =>
            id === KICKOFF.id ? [{ id, source: KICKOFF, page: null }] : [],
          ),
        );
      case 'retry_job':
        return Promise.resolve(null);
      case 'undo_change':
        if (typeof args.changeId === 'string' && args.changeId.startsWith('close-')) {
          const id = args.changeId.replace('close-', '');
          core.actions = core.actions.map((action) =>
            action.id === id ? { ...action, state: 'open' } : action,
          );
        }
        if (core.held) {
          const held = core.held;
          return new Promise((resolve) => held.push(() => resolve(null)));
        }
        return Promise.resolve(null);
      case 'answer_doubt':
      case 'unanswer_doubt':
      case 'redo_change':
        return Promise.resolve(null);
      default:
        return unexpected(cmd);
    }
  },
  { listeners: core.handlers },
);

const NOW = Date.now();

/** What `list_actions` answers for the user's actions. */
function myActions(closed: boolean): ActionsView {
  return {
    me: { id: 'me', name: 'Marta Neri', role: '', isMe: true, aliases: [] },
    actions: core.actions.filter((action) => (action.state === 'open') !== closed),
    closed: core.actions.filter((action) => action.state !== 'open').length,
    projects: [ATLAS],
    people: [],
    sources: [KICKOFF],
    noted: [],
  };
}

const ATLAS: Project = {
  id: 'p1',
  name: 'Atlas',
  description: '',
  icon: 'globe-hemisphere-west',
  color: 'pc2',
  aliases: [],
  archived: false,
  createdAt: 0,
  updatedAt: 0,
};

const KICKOFF = sourceRow(NOW - 60_000, {
  id: 'm1',
  kind: 'meeting',
  title: 'Atlas kickoff',
  durationMs: 42 * 60_000,
  projectIds: ['p1'],
});

/** Where the curator read the decision of `c1`. */
const QUOTE = {
  sourceId: 'm1',
  role: 'opened' as const,
  atMs: 5 * 60_000,
  quote: 'We go with OAuth',
  charStart: null,
  charEnd: null,
  page: null,
};

function overview(overrides: Partial<HomeOverview> = {}): HomeOverview {
  return {
    meetingsThisWeek: 4,
    openActions: 7,
    lessCertainOpenActions: 0,
    changes: [
      {
        id: 'c1',
        at: NOW - 5 * 60_000,
        actor: 'curator',
        operation: 'create',
        targetKind: 'item',
        targetId: 'i1',
        state: 'applied',
        subject: 'OAuth for the SSO',
        itemKind: 'decision',
        about: null,
        fields: [],
        citation: QUOTE,
        source: KICKOFF,
        reason: null,
        reasonSource: null,
        fromDoubt: false,
        tag: 'added',
        shownFields: [],
        opens: { page: 'project', id: 'p1' },
      },
    ],
    meetings: [],
    uncertainChanges: [],
    uncertainCount: 0,
    projects: [{ ...ATLAS, lastActivity: NOW - 60_000, news: 2 }],
    people: [
      {
        id: 'u1',
        name: 'Giulia Rossi',
        role: 'Client IT',
        isMe: false,
        aliases: [],
        mention: {
          sourceId: 'm1',
          role: 'mentioned',
          atMs: 18 * 60_000 + 2_000,
          quote: 'I will send the keys by Friday',
          charStart: null,
          charEnd: null,
          page: null,
        },
        source: KICKOFF,
      },
    ],
    ...overrides,
  };
}

const DOUBT: DoubtCard = {
  id: 'd1',
  kind: 'assignment',
  state: 'open',
  createdAt: NOW,
  confidence: 0.6,
  source: KICKOFF,
  quotes: [],
  sources: [KICKOFF],
  proposal: 'yes',
  options: [
    { key: 'yes', person: null, project: null },
    { key: 'no', person: null, project: null },
  ],
  subject: {
    text: null,
    other: null,
    itemKind: null,
    updates: false,
    project: { name: 'Hosting', description: '', icon: null, color: null },
    projects: [],
    stale: false,
    quietSince: null,
    quietDays: null,
    excluded: [],
    preselected: [],
  },
  together: [],
};

function showHome({
  jobs = [],
  openSettings,
}: { jobs?: Job[]; openSettings?: (section: string) => void } = {}) {
  const user = userEvent.setup();
  const props = {
    onMeetings: vi.fn(),
    onMyActions: vi.fn(),
    onOpenPage: vi.fn(),
    onOpenMeeting: vi.fn(),
    onOpenDocument: vi.fn(),
    onOpenNote: vi.fn(),
    onSources: vi.fn(),
    onNewNote: vi.fn(),
    onNotice: vi.fn(),
    onOpenProject: vi.fn(),
    onOpenPerson: vi.fn(),
    onOpenCitation: vi.fn(),
    onDoubts: vi.fn(),
    onActions: vi.fn(),
  };
  render(
    <I18nProvider locale="en">
      <OpenSettingsContext.Provider value={openSettings ?? null}>
        <HomeScreen projects={[ATLAS]} jobs={jobs} {...props} />
      </OpenSettingsContext.Provider>
    </I18nProvider>,
  );
  return { user, ...props };
}

beforeEach(() => {
  core.calls = [];
  core.held = null;
  core.homeHeld = null;
  core.rows = [KICKOFF];
  core.overview = overview();
  core.doubts = [DOUBT];
  core.actions = [];
  core.fails.clear();
});

describe('Home (phase 2)', () => {
  it('counts the week and shows the meetings with their project', async () => {
    core.doubts = [DOUBT, { ...DOUBT, id: 'd2' }, { ...DOUBT, id: 'd3', state: 'skipped' }];
    showHome();
    expect(await screen.findByText('meetings this week')).toBeInTheDocument();
    expect(screen.getByText('4')).toBeInTheDocument();
    expect(screen.getByText('open actions')).toBeInTheDocument();
    expect(await screen.findByText('doubts to resolve')).toBeInTheDocument();
    expect(screen.getByText('3')).toBeInTheDocument();
    const meetings = await screen.findByRole('grid', { name: /Latest meetings/ });
    expect(await within(meetings).findByRole('row', { name: 'Atlas kickoff' })).toHaveTextContent(
      'Atlas',
    );
    expect(commands('get_home')[0]?.args).toEqual({ weekStart: weekStart('en') });
  });

  it('answers the first doubt in place, with Undo', async () => {
    const { user, onNotice } = showHome();
    expect(await screen.findByText(/Does this source belong to .Hosting.\?/)).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: /Yes, it.s Hosting.*my proposal/ }));
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(1));
    expect(commands('answer_doubt')[0]?.args).toEqual({
      id: 'd1',
      option: 'yes',
      project: null,
      other: null,
    });
    await waitFor(() => expect(onNotice).toHaveBeenCalled());
    // The answer changes the knowledge: Home reads the doubts again from its event.
    const listed = commands('list_doubts').length;
    core.doubts = [];
    changed(['doubts', 'sources']);
    await waitFor(() => expect(commands('list_doubts')).toHaveLength(listed + 1));
    expect(await screen.findByText('All in order')).toBeInTheDocument();
    const [, action] = onNotice.mock.calls[0] as [string, { run: () => void }];
    action.run();
    await waitFor(() => expect(commands('unanswer_doubt')).toHaveLength(1));
  });

  it('says which part could not be read, never that it is empty (FE-08)', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    core.fails.add('get_home').add('list_doubts');
    const { user } = showHome();
    const meetings = await screen.findByRole('grid', { name: /Latest meetings/ });
    expect(await within(meetings).findByRole('row', { name: 'Atlas kickoff' })).toBeInTheDocument();
    const changes = await screen.findByRole('region', { name: /Curator.s changes/ });
    expect(within(changes).getByRole('alert')).toHaveTextContent(
      'Couldn’t read what the curator did.',
    );
    expect(screen.queryByText('All in order')).not.toBeInTheDocument();
    expect(screen.queryByText('meetings this week')).not.toBeInTheDocument();

    core.fails.clear();
    await user.click(within(changes).getByRole('button', { name: 'Try again' }));
    expect(await within(changes).findByText('OAuth for the SSO')).toBeInTheDocument();
  });

  it('says once when nothing could be read, and reads it all again', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    core.fails.add('get_home').add('list_doubts').add('list_sources');
    const { user } = showHome();
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent('Couldn’t read the library');
    // Not the invitation to start: something is there, it just could not be read.
    expect(screen.queryByRole('heading', { name: 'Your overview starts here' })).toBeNull();

    core.fails.clear();
    await user.click(within(alert).getByRole('button', { name: 'Try again' }));
    expect(await screen.findByText('meetings this week')).toBeInTheDocument();
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('keeps what it shows while it reads again after a change', async () => {
    showHome();
    const meetings = await screen.findByRole('grid', { name: /Latest meetings/ });
    await within(meetings).findByRole('row', { name: 'Atlas kickoff' });
    const read = commands('list_sources').length;
    // A burst of changes: at most one read in flight and one queued, and no blank in between.
    for (let i = 0; i < 5; i += 1) changed(['sources']);
    expect(within(meetings).getByRole('row', { name: 'Atlas kickoff' })).toBeInTheDocument();
    await waitFor(() => expect(commands('list_sources').length).toBeGreaterThan(read));
    // Each read of the tile is two lists (meetings and notes).
    expect(commands('list_sources').length - read).toBeLessThanOrEqual(4);
    expect(within(meetings).getByRole('row', { name: 'Atlas kickoff' })).toBeInTheDocument();
  });

  it('sends "yes, but" and the evidence to the queue', async () => {
    core.doubts = [
      {
        ...DOUBT,
        kind: 'newProject',
        subject: { ...DOUBT.subject, project: { ...DOUBT.subject.project!, name: 'Renewals' } },
      },
      { ...DOUBT, id: 'd2' },
    ];
    const { user, onDoubts } = showHome();
    await user.click(await screen.findByRole('button', { name: /Yes, but change the name/ }));
    expect(onDoubts).toHaveBeenCalledTimes(1);
    expect(commands('answer_doubt')).toHaveLength(0);
    await user.click(screen.getByRole('button', { name: /the other doubt/ }));
    expect(onDoubts).toHaveBeenCalledTimes(2);
  });

  it('says when the curator has no questions', async () => {
    core.doubts = [];
    showHome();
    expect(await screen.findByText('All in order')).toBeInTheDocument();
    expect(screen.getByText('The curator has no other questions.')).toBeInTheDocument();
  });

  it('undoes a change of the curator, then offers Redo', async () => {
    const { user, onNotice } = showHome();
    const changes = await screen.findByRole('region', { name: /Curator.s changes/ });
    expect(within(changes).getByText('New decision')).toBeInTheDocument();
    await user.click(
      within(changes).getByRole('button', { name: /Undo: New decision · OAuth for the SSO/ }),
    );
    await waitFor(() => expect(commands('undo_change')[0]?.args).toEqual({ changeId: 'c1' }));
    await waitFor(() => expect(onNotice).toHaveBeenCalledWith('Change undone', expect.anything()));
  });

  it('folds the changes about less certain items under the others (ADR 0010)', async () => {
    const [decision] = overview().changes;
    const unsure = (id: string, subject: string) => ({
      ...decision!,
      id,
      subject,
      itemKind: 'action' as const,
    });
    core.overview = overview({
      uncertainChanges: [unsure('c2', 'Maybe call the vendor'), unsure('c3', 'Maybe book a room')],
      uncertainCount: 2,
    });
    const { user } = showHome();
    const changes = await screen.findByRole('region', { name: /Curator.s changes/ });
    expect(within(changes).getByText('OAuth for the SSO')).toBeInTheDocument();
    expect(within(changes).queryByText('Maybe call the vendor')).not.toBeInTheDocument();
    await user.click(within(changes).getByRole('button', { name: '2 more, less certain' }));
    const row = within(changes).getByText('Maybe call the vendor').closest('li')!;
    expect(row).toHaveAttribute('data-unsure');
    // Still a change of the curator's, with its Undo.
    expect(
      within(row).getByRole('button', { name: /Undo: New action · Maybe call the vendor/ }),
    ).toBeInTheDocument();
  });

  it('opens the less certain changes when there is no other change to show (#336)', async () => {
    const [decision] = overview().changes;
    core.overview = overview({
      changes: [],
      uncertainChanges: [
        { ...decision!, id: 'c2', subject: 'Maybe call the vendor', itemKind: 'action' },
      ],
      uncertainCount: 1,
    });
    const { user } = showHome();
    const changes = await screen.findByRole('region', { name: /Curator.s changes/ });
    expect(within(changes).getByText('Maybe call the vendor')).toBeInTheDocument();
    const heading = within(changes).getByRole('button', { name: 'Less certain · 1' });
    expect(heading).toHaveAttribute('aria-expanded', 'true');
    await user.click(heading);
    expect(within(changes).queryByText('Maybe call the vendor')).not.toBeInTheDocument();
    expect(within(changes).getByRole('button', { name: '1 less certain' })).toHaveAttribute(
      'aria-expanded',
      'false',
    );
  });

  it('keeps the less certain changes open when a confident one arrives later (#336)', async () => {
    const [decision] = overview().changes;
    const unsure = (id: string, subject: string) => ({
      ...decision!,
      id,
      subject,
      itemKind: 'action' as const,
    });
    const uncertainChanges = [unsure('c2', 'Maybe call the vendor'), unsure('c3', 'Maybe book')];
    core.overview = overview({ changes: [], uncertainChanges, uncertainCount: 2 });
    showHome();
    const changes = await screen.findByRole('region', { name: /Curator.s changes/ });
    expect(await within(changes).findByText('Maybe call the vendor')).toBeInTheDocument();

    // The curator makes a confident change while the less certain ones are being read.
    core.overview = overview({ uncertainChanges, uncertainCount: 2 });
    changed(['items']);
    expect(await within(changes).findByText('OAuth for the SSO')).toBeInTheDocument();
    expect(within(changes).getByText('Maybe call the vendor')).toBeInTheDocument();
    expect(within(changes).getByRole('button', { name: 'Less certain · 2' })).toHaveAttribute(
      'aria-expanded',
      'true',
    );
  });

  it('counts the less certain open actions beside the others, only when there are some (#336)', async () => {
    core.overview = overview({ openActions: 0, lessCertainOpenActions: 21 });
    showHome();
    expect(await screen.findByText('+21 less certain')).toBeInTheDocument();
    expect(screen.getByText('open actions')).toBeInTheDocument();
  });

  it('opens the actions it counts from the count of open actions (#377)', async () => {
    const { user, onActions } = showHome();
    const open = await screen.findByRole('button', { name: 'open actions' });
    await user.click(open);
    expect(onActions).toHaveBeenCalledTimes(1);
    // The number belongs to the same stat: the button's label sits right under it.
    expect(open.closest('div')).toHaveTextContent('7');
  });

  it('shows no less certain count when there is none (#336)', async () => {
    showHome();
    expect(await screen.findByText('meetings this week')).toBeInTheDocument();
    expect(screen.queryByText(/less certain/)).not.toBeInTheDocument();
  });

  it('counts every less certain change and says when only the latest are listed', async () => {
    // #213 review: a long meeting records more than Home lists; the count stays true.
    const [decision] = overview().changes;
    core.overview = overview({
      uncertainChanges: [
        { ...decision!, id: 'c2', subject: 'Maybe call the vendor', itemKind: 'action' },
      ],
      uncertainCount: 120,
    });
    const { user } = showHome();
    const changes = await screen.findByRole('region', { name: /Curator.s changes/ });
    await user.click(within(changes).getByRole('button', { name: '120 more, less certain' }));
    expect(within(changes).getByRole('button', { name: 'Less certain · 120' })).toBeInTheDocument();
    expect(within(changes).getByText('Showing the latest 1')).toBeInTheDocument();
  });

  it('keeps each change busy until its own undo ends', async () => {
    const [decision] = overview().changes;
    core.overview = overview({
      changes: [
        decision!,
        { ...decision!, id: 'c2', subject: 'Roles still open', itemKind: 'openQuestion' },
      ],
    });
    core.held = [];
    const held = core.held;
    const { user } = showHome();
    const changes = await screen.findByRole('region', { name: /Curator.s changes/ });
    const first = within(changes).getByRole('button', {
      name: /Undo: New decision · OAuth for the SSO/,
    });
    const second = within(changes).getByRole('button', { name: /Undo: .* · Roles still open/ });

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

  it('opens a project, a person and where they were last mentioned', async () => {
    const { user, onOpenProject, onOpenPerson, onOpenCitation } = showHome();
    const projects = await screen.findByRole('grid', { name: /Active projects/ });
    // The grid mounts before react-aria has built its rows: wait for the row, not the grid.
    const atlas = await within(projects).findByRole('row', { name: 'Atlas' });
    expect(atlas).toHaveTextContent('2 new');
    await user.dblClick(atlas);
    expect(onOpenProject).toHaveBeenCalledWith('p1');

    const people = screen.getByRole('region', { name: /Recent people/ });
    await user.click(within(people).getByRole('button', { name: /Giulia Rossi/ }));
    expect(onOpenPerson).toHaveBeenCalledWith('u1');
    await user.click(within(people).getByRole('button', { name: /Atlas kickoff.*18:02/ }));
    expect(onOpenCitation).toHaveBeenCalledWith(
      expect.objectContaining({ atMs: 18 * 60_000 + 2_000 }),
      KICKOFF,
    );
  });
});

describe('Home says what needs the user (#387)', () => {
  beforeEach(() => {
    // Wednesday 9 December 2026: the week (in English) runs from Sunday 6 to Saturday 12.
    vi.useFakeTimers({ toFake: ['Date'] });
    vi.setSystemTime(new Date(2026, 11, 9, 15, 0));
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  const mine = (id: string, text: string, dueOn: string | null, fields: Partial<Item> = {}) =>
    item(NOW, { id, kind: 'action', text, dueOn, ownerId: 'me', ...fields });

  /** The user's actions: two overdue, one due today, three more this week, and others. */
  const MINE = [
    mine('l1', 'Send the report', '2026-12-13'),
    mine('w1', 'Book the venue', '2026-12-11'),
    mine('o2', 'Pay the invoice', '2026-12-07', { projectId: 'p1' }),
    mine('w2', 'Send the slides', '2026-12-12'),
    mine('t1', 'Call the supplier', '2026-12-09'),
    mine('n1', 'Write the minutes', null),
    mine('w3', 'Print the badges', '2026-12-10'),
    mine('o1', 'Renew the certificate', '2026-12-01'),
    mine('u1', 'Maybe order chairs', '2026-12-02', { confident: false }),
  ];

  const band = () => screen.findByRole('region', { name: 'Needs you' });
  const rowsOf = (region: HTMLElement) =>
    [...region.querySelectorAll('li[data-item]')].map((row) => row.getAttribute('data-item'));

  it('is not there when nothing needs the user: Home looks as before', async () => {
    core.doubts = [];
    core.actions = [mine('l1', 'Send the report', '2026-12-13'), mine('n1', 'Minutes', null)];
    showHome();
    expect(await screen.findByText('All in order')).toBeInTheDocument();
    await waitFor(() => expect(commands('list_actions').length).toBeGreaterThan(0));
    expect(screen.queryByRole('region', { name: 'Needs you' })).toBeNull();
    expect(screen.queryByText(/all clear/i)).toBeNull();
  });

  it('lists the overdue actions first, then those due this week, five at most', async () => {
    core.doubts = [];
    core.actions = MINE;
    const { user, onMyActions, onOpenProject } = showHome();
    const region = await band();
    await waitFor(() => expect(rowsOf(region)).toEqual(['o1', 'o2', 't1', 'w3', 'w1']));
    // Each row is the action's: its due date in words, its project.
    const today = region.querySelector('li[data-item="t1"]') as HTMLElement;
    expect(today).toHaveTextContent('Due today');
    const late = region.querySelector('li[data-item="o1"]') as HTMLElement;
    expect(within(late).getByText(/Overdue/)).toHaveAttribute('data-due', 'overdue');
    const paid = region.querySelector('li[data-item="o2"]') as HTMLElement;
    await user.click(within(paid).getByRole('button', { name: 'Atlas' }));
    expect(onOpenProject).toHaveBeenCalledWith('p1');
    // The rest is on the Actions screen, on the user's.
    await user.click(within(region).getByRole('button', { name: 'and 1 more' }));
    await user.click(within(region).getByRole('button', { name: 'My actions' }));
    expect(onMyActions).toHaveBeenCalledTimes(2);
    expect(within(region).queryByText('Maybe order chairs')).toBeNull();
  });

  it('closes an action from the band, with Undo', async () => {
    core.doubts = [];
    core.actions = [mine('o1', 'Renew the certificate', '2026-12-01')];
    const { user, onNotice } = showHome();
    const region = await band();
    await user.click(
      await within(region).findByRole('checkbox', { name: 'Closed: Renew the certificate' }),
    );
    await waitFor(() =>
      expect(commands('set_action_closed')[0]?.args).toEqual({ id: 'o1', closed: true }),
    );
    await waitFor(() =>
      expect(onNotice).toHaveBeenCalledWith('Action closed by you', expect.anything()),
    );
    // Closed, it leaves the band, and the band with it.
    changed(['items']);
    await waitFor(() => expect(screen.queryByRole('region', { name: 'Needs you' })).toBeNull());

    const [, undo] = onNotice.mock.calls[0] as [string, { run: () => void }];
    undo.run();
    await waitFor(() => expect(commands('undo_change')[0]?.args).toEqual({ changeId: 'close-o1' }));
    changed(['items']);
    expect(
      await within(await band()).findByRole('checkbox', { name: 'Closed: Renew the certificate' }),
    ).not.toBeChecked();
  });

  it('says the curator has a question, and opens Doubts', async () => {
    core.doubts = [DOUBT, { ...DOUBT, id: 'd2' }];
    const { user, onDoubts } = showHome();
    const region = await band();
    const line = within(region).getByRole('button', { name: /The curator has 2 questions/ });
    expect(line).toHaveTextContent('about Atlas kickoff');
    // The question itself is asked once, in the tile below.
    expect(within(region).queryByText(/Does this source belong/)).toBeNull();
    await user.click(line);
    expect(onDoubts).toHaveBeenCalledTimes(1);
  });

  it('shows the work that failed with its next step', async () => {
    core.doubts = [];
    const openSettings = vi.fn();
    const { user, onOpenMeeting } = showHome({
      openSettings,
      jobs: [
        failedJob({ id: 'j1', kind: 'summarize', targetId: 'm1', errorCode: 'budget_exceeded' }),
        failedJob({ id: 'j2', kind: 'curate', targetId: 'm1', errorCode: null }),
      ],
    });
    const region = await band();
    expect(region).toHaveTextContent('This month’s budget is used up, so the summary waits.');
    await user.click(within(region).getByRole('button', { name: 'Raise the budget' }));
    expect(openSettings).toHaveBeenCalledWith('providers');

    expect(region).toHaveTextContent("The curator couldn't read this source.");
    await user.click(within(region).getByRole('button', { name: /Try again, Curator reading/ }));
    await waitFor(() => expect(commands('retry_job')[0]?.args).toEqual({ id: 'j2' }));

    // Each names what it worked on, and opens it.
    await user.click(
      await within(region).findByRole('button', { name: 'Summarizing · Atlas kickoff' }),
    );
    expect(onOpenMeeting).toHaveBeenCalledWith('m1');
  });

  it('opens what a change is about, highlighted on its page, and where it was read', async () => {
    const { user, onOpenPage, onOpenCitation } = showHome();
    const changes = await screen.findByRole('region', { name: /Curator.s changes/ });
    await user.click(within(changes).getByRole('button', { name: 'OAuth for the SSO' }));
    expect(onOpenPage).toHaveBeenCalledWith({ page: 'project', id: 'p1' }, 'i1');
    await user.click(
      within(changes).getByRole('button', {
        name: 'Open where the curator read it: Atlas kickoff',
      }),
    );
    expect(onOpenCitation).toHaveBeenCalledWith(QUOTE, KICKOFF);
    // Undo stays.
    expect(
      within(changes).getByRole('button', { name: /Undo: New decision · OAuth for the SSO/ }),
    ).toBeInTheDocument();
  });

  it('opens the source of a change no page shows', async () => {
    const [decision] = overview().changes;
    core.overview = overview({ changes: [{ ...decision!, opens: null }] });
    const { user, onOpenPage, onOpenCitation } = showHome();
    const changes = await screen.findByRole('region', { name: /Curator.s changes/ });
    await user.click(within(changes).getByRole('button', { name: 'OAuth for the SSO' }));
    expect(onOpenCitation).toHaveBeenCalledWith(QUOTE, KICKOFF);
    expect(onOpenPage).not.toHaveBeenCalled();
    // The name opens the source already: no second button for it.
    expect(within(changes).queryByRole('button', { name: /Open where the curator/ })).toBeNull();
  });

  it('says what came out of each meeting the curator read', async () => {
    core.rows = [
      KICKOFF,
      sourceRow(NOW - 120_000, { id: 'm2', kind: 'meeting', title: 'Standup' }),
    ];
    core.overview = overview({
      meetings: [{ sourceId: 'm1', decisions: 2, actions: 1, lessCertain: 3 }],
    });
    // The counts arrive after the meetings are listed: the rows show them all the same.
    core.homeHeld = [];
    const held = core.homeHeld;
    showHome();
    const meetings = await screen.findByRole('grid', { name: /Latest meetings/ });
    const kickoff = await within(meetings).findByRole('row', { name: 'Atlas kickoff' });
    expect(kickoff).not.toHaveTextContent('decisions');
    await waitFor(() => expect(held.length).toBeGreaterThan(0));
    act(() => held.forEach((release) => release()));
    await waitFor(() => expect(kickoff).toHaveTextContent('2 decisions · 1 action'));
    expect(kickoff).toHaveTextContent('+3 less certain');
    const standup = within(meetings).getByRole('row', { name: 'Standup' });
    expect(standup).not.toHaveTextContent(/decision|action/);
  });

  it('opens what every count counts', async () => {
    const { user, onMeetings, onActions, onDoubts } = showHome();
    await user.click(await screen.findByRole('button', { name: 'meetings this week' }));
    expect(onMeetings).toHaveBeenCalledTimes(1);
    await user.click(screen.getByRole('button', { name: 'open actions' }));
    expect(onActions).toHaveBeenCalledTimes(1);
    await user.click(await screen.findByRole('button', { name: 'doubt to resolve' }));
    expect(onDoubts).toHaveBeenCalledTimes(1);
  });
});

describe('Home past midnight', () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  /** Home open half a minute before midnight, with a meeting, a note and a project of that
   * morning. */
  async function openBeforeMidnight(year: number, month: number, day: number) {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    vi.setSystemTime(new Date(year, month, day, 23, 59, 30));
    const morning = new Date(year, month, day, 10).getTime();
    core.rows = [
      { ...KICKOFF, occurredAt: morning, updatedAt: morning },
      {
        ...KICKOFF,
        id: 'n1',
        kind: 'note',
        title: 'Roles',
        occurredAt: morning,
        updatedAt: morning,
      },
    ];
    core.overview = overview({ projects: [{ ...ATLAS, lastActivity: morning, news: 0 }] });
    showHome();
    for (const row of await rows()) expect(row).toHaveTextContent('10:00');
    expect(screen.getByText('meetings this week')).toBeInTheDocument();
  }

  const rows = async () =>
    Promise.all([
      within(await screen.findByRole('grid', { name: /Latest meetings/ })).findByRole('row', {
        name: 'Atlas kickoff',
      }),
      within(await screen.findByRole('grid', { name: /Active projects/ })).findByRole('row', {
        name: 'Atlas',
      }),
      within(await screen.findByRole('grid', { name: /Recent notes/ })).findByRole('row', {
        name: 'Roles',
      }),
    ]);

  async function passMidnight() {
    await act(async () => {
      vi.advanceTimersByTime(60_000);
    });
  }

  it('shows the new date and yesterday’s rows as yesterday, without reading the week again', async () => {
    // Monday 30 November to Tuesday: the same week.
    await openBeforeMidnight(2026, 10, 30);
    expect(screen.getByText('Monday, November 30')).toBeInTheDocument();
    const reads = commands('get_home').length;
    await passMidnight();
    expect(await screen.findByText('Tuesday, December 1')).toBeInTheDocument();
    for (const row of await rows()) {
      expect(row).toHaveTextContent('yesterday');
      expect(row).not.toHaveTextContent('10:00');
    }
    expect(screen.getByText('meetings this week')).toBeInTheDocument();
    expect(commands('get_home')).toHaveLength(reads);
  });

  it('reads the new week once, keeping the last one shown meanwhile', async () => {
    // Saturday 5 December to a Sunday that starts a new week in English.
    await openBeforeMidnight(2026, 11, 5);
    expect(commands('get_home').at(-1)?.args).toEqual({
      weekStart: weekStart('en', new Date(2026, 11, 5)),
    });
    const reads = commands('get_home').length;
    core.homeHeld = [];
    const held = core.homeHeld;
    await passMidnight();
    expect(await screen.findByText('Sunday, December 6')).toBeInTheDocument();
    await waitFor(() => expect(commands('get_home')).toHaveLength(reads + 1));
    expect(commands('get_home').at(-1)?.args).toEqual({
      weekStart: new Date(2026, 11, 6).getTime(),
    });
    // While the new week is read, the tiles keep the last one: no blank.
    expect(screen.getByText('meetings this week')).toBeInTheDocument();
    for (const row of await rows()) expect(row).toHaveTextContent('yesterday');
    act(() => held.forEach((release) => release()));
    await waitFor(() => expect(screen.getByText('meetings this week')).toBeInTheDocument());
    expect(commands('get_home')).toHaveLength(reads + 1);
  });
});

describe('weekStart', () => {
  it('is midnight of the first day of the week', () => {
    const wednesday = new Date(2026, 10, 25, 15, 30);
    expect(weekStart('it', wednesday)).toBe(new Date(2026, 10, 23).getTime());
  });

  /** `Intl.Locale` as an engine gives it: the week data in the shape the engine has. */
  function engineWith(week: Record<string, unknown>) {
    const real = Object.getOwnPropertyDescriptor(Intl, 'Locale');
    class Locale {
      constructor() {
        Object.assign(this, week);
      }
    }
    Object.defineProperty(Intl, 'Locale', { ...real, value: Locale });
    return () => {
      if (real) Object.defineProperty(Intl, 'Locale', real);
    };
  }

  const wednesday = new Date(2026, 10, 25, 15, 30);
  const SUNDAY = { firstDay: 7 };

  it('reads the first day from the getWeekInfo method', () => {
    const restore = engineWith({ getWeekInfo: () => SUNDAY });
    try {
      expect(weekStart('en', wednesday)).toBe(new Date(2026, 10, 22).getTime());
    } finally {
      restore();
    }
  });

  it('reads the first day from the weekInfo property of an engine without the method', () => {
    const restore = engineWith({ weekInfo: SUNDAY });
    try {
      expect(weekStart('en', wednesday)).toBe(new Date(2026, 10, 22).getTime());
    } finally {
      restore();
    }
  });

  it('keeps Monday when the engine has no week data', () => {
    const restore = engineWith({});
    try {
      expect(weekStart('en', wednesday)).toBe(new Date(2026, 10, 23).getTime());
    } finally {
      restore();
    }
  });
});
