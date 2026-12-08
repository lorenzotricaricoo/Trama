import { act, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { DoubtCard } from '../doubts/api';
import { I18nProvider } from '../i18n/I18nProvider';
import type { HomeOverview, Project } from '../knowledge/api';
import type { SourceRow } from '../notes/api';
import { weekStart } from '../i18n/dates';
import { HomeScreen } from './HomeScreen';
import { changed, commands, fakeCore, unexpected } from '../test/core';
import { sourceRow } from '../test/fixtures';

/** A core in memory, behind the commands Home reads (`home.rs`, `doubts.rs`, `notes.rs`). */
const core = {
  calls: [] as { cmd: string; args: Record<string, unknown> }[],
  rows: [] as SourceRow[],
  overview: null as HomeOverview | null,
  doubts: [] as DoubtCard[],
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
      case 'undo_change':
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
        citation: null,
        source: KICKOFF,
        reason: null,
        reasonSource: null,
        fromDoubt: false,
        tag: 'added',
        shownFields: [],
      },
    ],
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

function showHome() {
  const user = userEvent.setup();
  const props = {
    onOpenMeeting: vi.fn(),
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
      <HomeScreen projects={[ATLAS]} {...props} />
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
