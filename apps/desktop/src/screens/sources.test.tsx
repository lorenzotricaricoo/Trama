import { act, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '../i18n/I18nProvider';
import type { Job } from '../jobs/useJobs';
import type { Project } from '../knowledge/api';
import type { SearchResult, SourceRow } from '../notes/api';
import { CommandBar, type CommandBarState } from '../shell/CommandBar';
import { HomeScreen } from './HomeScreen';
import { SourcesScreen } from './SourcesScreen';
import { changed, commands, fakeCore, unexpected } from '../test/core';
import { project, sourceRow } from '../test/fixtures';

/** A core in memory, behind the same commands as `notes.rs`. */
const core = {
  calls: [] as { cmd: string; args: Record<string, unknown> }[],
  rows: [] as SourceRow[],
  results: [] as SearchResult[],
  /** Whether the results have every word searched, or some of them. */
  matched: 'all' as 'all' | 'some',
  /** The reads that fail. */
  fails: new Set<string>(),
  /** The rows of a page of `list_sources`, when set (else the limit asked). */
  pageSize: 0,
  /** `list_sources` waits for this, when set. */
  hold: null as Promise<void> | null,
  /** A page after the first fails while set. */
  failMore: false,
  handlers: new Map<string, (event: { payload: unknown }) => void>(),
};

vi.mock('@tauri-apps/api/core', () => import('../test/core').then((m) => m.coreModule));
vi.mock('@tauri-apps/api/event', () => import('../test/core').then((m) => m.eventModule));

fakeCore(
  core,
  (cmd, args) => {
    if (core.fails.has(cmd)) return Promise.reject(new Error(`${cmd} failed`));
    switch (cmd) {
      case 'list_sources': {
        const kind = args.kind as string | null;
        const project = args.project as string | null;
        const rows = core.rows.filter(
          (row) =>
            (!kind || row.kind === kind) &&
            (!project || (row.projectIds ?? []).includes(project)) &&
            (!args.withoutProject || (row.projectIds ?? []).length === 0),
        );
        const size = core.pageSize || Number(args.limit ?? 100);
        const before = args.before as { id: string } | null;
        const from = before ? rows.findIndex((row) => row.id === before.id) + 1 : 0;
        const sources = rows.slice(from, from + size);
        const last = sources.at(-1);
        const next =
          last && from + size < rows.length ? { occurredAt: last.occurredAt, id: last.id } : null;
        if (before && core.failMore) return Promise.reject(new Error('list_sources failed'));
        return (core.hold ?? Promise.resolve()).then(() => ({ sources, next }));
      }
      case 'source_counts': {
        const project = args.project as string | null;
        const rows = core.rows.filter(
          (row) => !project || (row.projectIds ?? []).includes(project),
        );
        return Promise.resolve({
          meetings: rows.filter((row) => row.kind === 'meeting').length,
          notes: rows.filter((row) => row.kind === 'note').length,
          documents: rows.filter((row) => row.kind === 'document').length,
          withoutProject: core.rows.filter((row) => (row.projectIds ?? []).length === 0).length,
          trashRetentionDays: 30,
        });
      }
      case 'search_sources':
        return (core.hold ?? Promise.resolve()).then(() => ({
          results: core.results.slice(0, Number(args.limit ?? 100)),
          matched: core.matched,
        }));
      case 'search_knowledge':
        return Promise.resolve({ projects: [], people: [], items: [], matched: 'all' });
      case 'get_home':
        return Promise.resolve({
          meetingsThisWeek: 0,
          openActions: 0,
          changes: [],
          uncertainChanges: [],
          uncertainCount: 0,
          projects: [],
          people: [],
        });
      case 'list_doubts':
        return Promise.resolve([]);
      default:
        return unexpected(cmd);
    }
  },
  { listeners: core.handlers },
);

/** Announces a change of the knowledge, as the core does after a write. */
const NOW = Date.now();

const SYNC = sourceRow(NOW, {
  id: 'm1',
  kind: 'meeting',
  title: 'Roadmap sync',
  durationMs: 48 * 60_000,
});
const BUSY = sourceRow(NOW, {
  id: 'm2',
  kind: 'meeting',
  title: 'Weekly',
  status: 'processing',
  trashBlocked: 'transcribing',
});
const NOTE = sourceRow(NOW, { id: 'n1', kind: 'note', preview: 'Ideas for the launch' });
const OFFER = sourceRow(NOW, { id: 'd1', kind: 'document', title: 'Supplier offer' });

beforeEach(() => {
  core.calls.length = 0;
  core.rows = [SYNC, BUSY, NOTE];
  core.results = [];
  core.matched = 'all';
  core.fails.clear();
  core.pageSize = 0;
  core.hold = null;
  core.failMore = false;
});

const ATLAS = project(NOW, { id: 'atlas', name: 'Atlas', icon: 'rocket-launch', color: 'pc2' });
const ORION = project(NOW, { id: 'orion', name: 'Orion', icon: 'rocket-launch', color: 'pc4' });
const VEGA = project(NOW, { id: 'vega', name: 'Vega', icon: 'rocket-launch', color: 'pc5' });

function showSources(
  jobs: Job[] = [],
  projects: Project[] | null = null,
  kind?: 'meeting' | 'note' | 'document',
) {
  const user = userEvent.setup();
  const onOpenMeeting = vi.fn();
  const onOpenNote = vi.fn();
  const onOpenDocument = vi.fn();
  render(
    <I18nProvider locale="en">
      <SourcesScreen
        kind={kind}
        jobs={jobs}
        onOpenMeeting={onOpenMeeting}
        onOpenDocument={onOpenDocument}
        onOpenNote={onOpenNote}
        onNewNote={vi.fn()}
        projects={projects}
        onTrash={vi.fn()}
      />
    </I18nProvider>,
  );
  return { user, onOpenMeeting, onOpenNote, onOpenDocument };
}

describe('Sources', () => {
  it('lists meetings and notes with their status and length, and filters them', async () => {
    const { user, onOpenNote } = showSources();
    const list = await screen.findByRole('grid', { name: 'Sources' });
    const rows = within(list).getAllByRole('row');
    expect(rows.map((r) => r.textContent)).toEqual([
      expect.stringContaining('Roadmap sync'),
      expect.stringContaining('WeeklyProcessing'),
      expect.stringContaining('Ideas for the launch'),
    ]);
    expect(rows[0]).toHaveTextContent('48 min');
    expect(screen.getByRole('radio', { name: /^All\s*3$/ })).toBeChecked();
    expect(screen.getByText('3 sources')).toBeInTheDocument();

    await user.click(screen.getByRole('radio', { name: /^Notes\s*1$/ }));
    expect(commands('list_sources').at(-1)?.args.kind).toBe('note');
    await waitFor(() =>
      expect(
        within(screen.getByRole('grid', { name: 'Sources' })).getAllByRole('row'),
      ).toHaveLength(1),
    );
    await user.dblClick(screen.getByRole('row', { name: 'Ideas for the launch' }));
    expect(onOpenNote).toHaveBeenCalledWith('n1');
  });

  it('filters the documents, with their count, and opens one on its page (#433)', async () => {
    core.rows = [SYNC, NOTE, OFFER];
    const { user, onOpenDocument, onOpenNote } = showSources();
    await screen.findByRole('grid', { name: 'Sources' });
    await user.click(screen.getByRole('radio', { name: /^Documents\s*1$/ }));
    expect(commands('list_sources').at(-1)?.args.kind).toBe('document');
    await user.dblClick(await screen.findByRole('row', { name: 'Supplier offer' }));
    expect(onOpenDocument).toHaveBeenCalledWith('d1');
    expect(onOpenNote).not.toHaveBeenCalled();
  });

  it('opens on the meetings from Home’s count of the week’s meetings (#387)', async () => {
    showSources([], null, 'meeting');
    await screen.findByRole('grid', { name: 'Sources' });
    expect(screen.getByRole('radio', { name: /^Meetings\s*\d+$/ })).toBeChecked();
    expect(commands('list_sources').at(-1)?.args.kind).toBe('meeting');
  });

  it('finds the words said in a meeting and opens it at that minute', async () => {
    core.results = [
      {
        source: SYNC,
        hits: [
          { kind: 'transcript', excerpt: 'we chose \u0002OAuth\u0003 for login', atMs: 65_000 },
          { kind: 'recordingNote', excerpt: '\u0002OAuth\u0003 provider?', atMs: 90_000 },
        ],
      },
      {
        source: NOTE,
        hits: [{ kind: 'note', excerpt: 'notes on \u0002OAuth\u0003', atMs: null }],
      },
    ];
    const { user, onOpenMeeting, onOpenNote } = showSources();
    await screen.findByRole('grid', { name: 'Sources' });
    await user.type(screen.getByRole('searchbox', { name: 'Search sources' }), 'oauth');

    const results = await screen.findByRole('grid', { name: 'Search results' });
    expect(within(results).getAllByRole('row')).toHaveLength(2);
    expect(within(results).getAllByText('OAuth')[0]?.tagName).toBe('MARK');
    expect(commands('search_sources').at(-1)?.args).toEqual({
      query: 'oauth',
      kind: null,
      limit: null,
    });
    expect(screen.getByText('2 results')).toBeInTheDocument();
    expect(screen.getByRole('radio', { name: /^Meetings\s*1$/ })).toBeInTheDocument();

    await user.click(
      within(results).getByRole('button', { name: 'Open at 01:30: OAuth provider?' }),
    );
    expect(onOpenMeeting).toHaveBeenLastCalledWith('m1', 90_000);

    // The row opens at its first moment.
    await user.dblClick(within(results).getByRole('row', { name: 'Roadmap sync' }));
    expect(onOpenMeeting).toHaveBeenLastCalledWith('m1', 65_000);

    await user.click(screen.getByRole('radio', { name: /^Notes\s*1$/ }));
    const notes = screen.getByRole('grid', { name: 'Search results' });
    expect(within(notes).getAllByRole('row')).toHaveLength(1);
    await user.dblClick(within(notes).getByRole('row'));
    expect(onOpenNote).toHaveBeenCalledWith('n1');
  });

  it('says when the results have only some of the words, and marks a summary hit', async () => {
    core.matched = 'some';
    core.results = [
      {
        source: SYNC,
        hits: [
          {
            kind: 'summary',
            excerpt: 'The \u0002launch\u0003 moves to January',
            atMs: 42_000,
          },
        ],
      },
    ];
    const { user, onOpenMeeting } = showSources();
    await screen.findByRole('grid', { name: 'Sources' });
    await user.type(
      screen.getByRole('searchbox', { name: 'Search sources' }),
      'when is the launch',
    );
    const results = await screen.findByRole('grid', { name: 'Search results' });
    expect(
      screen.getByText('No source has every word: these have some of them.'),
    ).toBeInTheDocument();
    const row = within(results).getByRole('row', { name: 'Roadmap sync' });
    expect(within(row).getByText('In the summary')).toBeInTheDocument();
    expect(within(row).getByText('launch').tagName).toBe('MARK');
    // A key point with a time opens the meeting there.
    await user.click(within(row).getByRole('button', { name: /^Open at 00:42/ }));
    expect(onOpenMeeting).toHaveBeenLastCalledWith('m1', 42_000);

    // Every word found: no line.
    core.matched = 'all';
    await user.type(screen.getByRole('searchbox', { name: 'Search sources' }), '!');
    await waitFor(() =>
      expect(commands('search_sources').at(-1)?.args.query).toBe('when is the launch!'),
    );
    await waitFor(() =>
      expect(
        screen.queryByText('No source has every word: these have some of them.'),
      ).not.toBeInTheDocument(),
    );
  });

  it('says when nothing is found, and clears the search', async () => {
    const { user } = showSources();
    await screen.findByRole('grid', { name: 'Sources' });
    await user.type(screen.getByRole('searchbox', { name: 'Search sources' }), 'zebra');
    expect(await screen.findByText('Nothing found for “zebra”')).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Clear filters' }));
    expect(await screen.findByRole('grid', { name: 'Sources' })).toBeInTheDocument();
    expect(screen.getByRole('searchbox', { name: 'Search sources' })).toHaveValue('');
  });

  it('shows the projects of each source and filters by project', async () => {
    core.rows = [
      { ...SYNC, projectIds: ['atlas'] },
      { ...BUSY, projectIds: ['atlas', 'orion', 'vega'] },
      { ...NOTE, projectIds: [] },
    ];
    const { user } = showSources([], [ATLAS, ORION, VEGA]);
    const list = await screen.findByRole('grid', { name: 'Sources' });
    expect(screen.getByText('PROJECTS')).toBeInTheDocument();
    const rows = within(list).getAllByRole('row');
    expect(rows[0]).toHaveTextContent('Atlas');
    // Two chips, then how many more.
    expect(rows[1]).toHaveTextContent(/Atlas.*Orion.*\+1/);
    expect(rows[1]).not.toHaveTextContent('Vega');
    expect(rows[2]).toHaveTextContent('no project');

    // Only the sources without a project.
    const without = screen.getByRole('radio', { name: /^Without project\s*1$/ });
    await user.click(without);
    expect(without).toBeChecked();
    expect(commands('list_sources').at(-1)?.args).toMatchObject({
      kind: null,
      project: null,
      withoutProject: true,
    });
    await waitFor(() =>
      expect(
        within(screen.getByRole('grid', { name: 'Sources' })).getAllByRole('row'),
      ).toHaveLength(1),
    );
    expect(screen.getByRole('row', { name: 'Ideas for the launch' })).toBeInTheDocument();
    expect(screen.getByText('1 source')).toBeInTheDocument();

    // A project, with the keyboard: the segments go back to every source.
    const picker = screen.getByRole('button', { name: /All projects/ });
    await user.click(picker);
    await user.click(await screen.findByRole('option', { name: 'Orion' }));
    expect(screen.getByRole('radio', { name: /^All\s*1$/ })).toBeChecked();
    expect(commands('list_sources').at(-1)?.args).toMatchObject({
      project: 'orion',
      withoutProject: false,
    });
    expect(commands('source_counts').at(-1)?.args).toEqual({ project: 'orion' });
    await waitFor(() =>
      expect(
        within(screen.getByRole('grid', { name: 'Sources' })).getAllByRole('row'),
      ).toHaveLength(1),
    );
    expect(screen.getByRole('row', { name: 'Weekly' })).toBeInTheDocument();

    // Back to every project.
    await user.click(screen.getByRole('button', { name: /Orion/ }));
    await user.click(await screen.findByRole('option', { name: 'All projects' }));
    await waitFor(() =>
      expect(
        within(screen.getByRole('grid', { name: 'Sources' })).getAllByRole('row'),
      ).toHaveLength(3),
    );
  });

  it('keeps the filters and the picker when the project picked has no sources', async () => {
    core.rows = [{ ...SYNC, projectIds: ['atlas'] }, NOTE];
    const { user } = showSources([], [ATLAS, ORION]);
    await screen.findByRole('row', { name: 'Roadmap sync' });
    await user.click(screen.getByRole('button', { name: /All projects/ }));
    await user.click(await screen.findByRole('option', { name: 'Orion' }));

    expect(await screen.findByText('Nothing of this kind in this project.')).toBeInTheDocument();
    expect(screen.queryByText(/^Record a meeting/)).toBeNull();
    expect(screen.getByRole('radiogroup', { name: 'Show' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: /Orion/ })).toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: 'Clear filters' }));
    expect(await screen.findByRole('row', { name: 'Roadmap sync' })).toBeInTheDocument();
  });

  it('filters search results by project too', async () => {
    core.rows = [
      { ...SYNC, projectIds: ['atlas'] },
      { ...NOTE, projectIds: [] },
    ];
    core.results = [
      {
        source: { ...SYNC, projectIds: ['atlas'] },
        hits: [{ kind: 'transcript', excerpt: 'the \u0002launch\u0003', atMs: 1000 }],
      },
      {
        source: { ...NOTE, projectIds: [] },
        hits: [{ kind: 'note', excerpt: 'Ideas for the \u0002launch\u0003', atMs: null }],
      },
    ];
    const { user } = showSources([], [ATLAS]);
    await screen.findByRole('grid', { name: 'Sources' });
    await user.type(screen.getByRole('searchbox', { name: 'Search sources' }), 'launch');
    const results = await screen.findByRole('grid', { name: 'Search results' });
    expect(within(results).getAllByRole('row')).toHaveLength(2);
    await user.click(screen.getByRole('radio', { name: /^Without project\s*1$/ }));
    expect(within(results).getAllByRole('row')).toHaveLength(1);
    expect(within(results).getByRole('row')).toHaveTextContent('no project');
  });

  it('says when every source has a project', async () => {
    core.rows = [{ ...SYNC, projectIds: ['atlas'] }];
    const { user } = showSources([], [ATLAS]);
    await screen.findByRole('grid', { name: 'Sources' });
    await user.click(screen.getByRole('radio', { name: /^Without project\s*0$/ }));
    expect(await screen.findByText('Every source belongs to a project.')).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Clear filters' }));
    expect(screen.getByRole('radio', { name: /^All\s*1$/ })).toBeChecked();
  });

  it('invites to start when the library is empty', async () => {
    core.rows = [];
    showSources();
    expect(
      await screen.findByRole('heading', { name: 'Everything you bring into Trama lands here' }),
    ).toBeInTheDocument();
  });

  it('says the list could not be read, never that the library is empty (FE-08)', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    core.fails.add('list_sources');
    const { user } = showSources();
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent('Couldn’t read the sources.');
    expect(screen.queryByRole('heading', { name: /lands here/ })).toBeNull();
    expect(screen.queryByText(/^\d+ sources?$/)).toBeNull();

    core.fails.clear();
    await user.click(within(alert).getByRole('button', { name: 'Try again' }));
    const list = await screen.findByRole('grid', { name: 'Sources' });
    expect(within(list).getAllByRole('row')).toHaveLength(3);
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('says the search failed, never that nothing was found (FE-08)', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    core.results = [
      { source: NOTE, hits: [{ kind: 'note', excerpt: 'the \u0002launch\u0003', atMs: null }] },
    ];
    const { user } = showSources();
    await screen.findByRole('grid', { name: 'Sources' });
    core.fails.add('search_sources');
    await user.type(screen.getByRole('searchbox', { name: 'Search sources' }), 'launch');
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent('Couldn’t search the sources.');
    expect(screen.queryByText(/Nothing found/)).toBeNull();

    core.fails.clear();
    await user.click(within(alert).getByRole('button', { name: 'Try again' }));
    const results = await screen.findByRole('grid', { name: 'Search results' });
    expect(within(results).getAllByRole('row')).toHaveLength(1);
  });

  it('reads the list again when the sources change, keeping the rows meanwhile', async () => {
    showSources();
    const list = await screen.findByRole('grid', { name: 'Sources' });
    expect(within(list).getAllByRole('row')).toHaveLength(3);
    const listed = commands('list_sources').length;
    core.rows = [...core.rows, sourceRow(NOW, { id: 'n2', kind: 'note', preview: 'A new idea' })];
    // A change of the items only does not concern the list.
    changed(['items']);
    expect(commands('list_sources')).toHaveLength(listed);
    // A burst: the rows stay while the list is read again, once in flight and once queued.
    changed(['sources']);
    changed(['sources', 'trash']);
    changed(['sources']);
    expect(within(screen.getByRole('grid', { name: 'Sources' })).getAllByRole('row')).toHaveLength(
      3,
    );
    await waitFor(() =>
      expect(
        within(screen.getByRole('grid', { name: 'Sources' })).getAllByRole('row'),
      ).toHaveLength(4),
    );
    expect(commands('list_sources').length - listed).toBeLessThanOrEqual(2);
  });

  it('shows no counts on the filters when the search failed', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    const { user } = showSources();
    await screen.findByRole('grid', { name: 'Sources' });
    expect(screen.getByRole('radio', { name: /^Meetings\s*2$/ })).toBeInTheDocument();
    core.fails.add('search_sources');
    await user.type(screen.getByRole('searchbox', { name: 'Search sources' }), 'launch');
    await screen.findByRole('alert');
    for (const name of ['All', 'Meetings', 'Notes', 'Without project']) {
      expect(screen.getByRole('radio', { name })).toBeInTheDocument();
    }
    expect(screen.queryByText(/^\d+ (sources?|results?)$/)).toBeNull();
  });
});

describe('Sources: Show more', () => {
  const MORE = [
    SYNC,
    BUSY,
    NOTE,
    sourceRow(NOW, { id: 'n2', kind: 'note', preview: 'A second idea' }),
    sourceRow(NOW, { id: 'm3', kind: 'meeting', title: 'Retro' }),
    sourceRow(NOW, { id: 'n3', kind: 'note', preview: 'A third idea' }),
  ];
  const listed = () =>
    within(screen.getByRole('grid', { name: 'Sources' }))
      .getAllByRole('row')
      .map((r) => r.getAttribute('aria-label') ?? r.textContent);

  beforeEach(() => {
    core.rows = MORE;
    core.pageSize = 2;
  });

  it('keeps the pages shown when the next one fails, and reads it with Try again', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    const { user } = showSources();
    await screen.findByRole('grid', { name: 'Sources' });
    expect(listed()).toHaveLength(2);

    core.failMore = true;
    await user.click(screen.getByRole('button', { name: 'Show more' }));
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent('Couldn’t read more sources.');
    expect(listed()).toHaveLength(2);
    expect(screen.queryByRole('button', { name: 'Show more' })).toBeNull();

    core.failMore = false;
    await user.click(within(alert).getByRole('button', { name: 'Try again' }));
    await waitFor(() => expect(listed()).toHaveLength(4));
    expect(screen.queryByRole('alert')).toBeNull();
    expect(screen.getByRole('button', { name: 'Show more' })).toBeEnabled();
  });

  it('keeps the pages shown while it reads again after Show more failed', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    const { user } = showSources();
    await screen.findByRole('grid', { name: 'Sources' });
    core.failMore = true;
    await user.click(screen.getByRole('button', { name: 'Show more' }));
    const alert = await screen.findByRole('alert');

    // Through Try again: the read waits, the rows stay.
    let release = () => {};
    core.hold = new Promise<void>((resolve) => (release = resolve));
    await user.click(within(alert).getByRole('button', { name: 'Try again' }));
    await act(async () => {});
    expect(listed()).toHaveLength(2);
    core.hold = null;
    act(() => release());
    // It fails again: the failure line is back, under the same rows.
    expect(await screen.findByText('Couldn’t read more sources.')).toBeInTheDocument();
    expect(listed()).toHaveLength(2);

    // Through a change of the sources: the same.
    core.failMore = false;
    core.hold = new Promise<void>((resolve) => (release = resolve));
    const reads = commands('list_sources').length;
    changed(['sources']);
    await waitFor(() => expect(commands('list_sources').length).toBeGreaterThan(reads));
    expect(listed()).toHaveLength(2);
    core.hold = null;
    act(() => release());
    await waitFor(() => expect(listed()).toHaveLength(4));
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('leaves Show more pressable while the list is read again for a change', async () => {
    showSources();
    await screen.findByRole('grid', { name: 'Sources' });
    let release = () => {};
    core.hold = new Promise<void>((resolve) => (release = resolve));
    const reads = commands('list_sources').length;
    changed(['sources']);
    await waitFor(() => expect(commands('list_sources').length).toBeGreaterThan(reads));
    expect(screen.getByRole('button', { name: 'Show more' })).toBeEnabled();
    act(() => release());
    await act(async () => {});
  });

  it('never appends a page of the filter left to the one picked (X-12)', async () => {
    const { user } = showSources();
    await screen.findByRole('grid', { name: 'Sources' });
    let release = () => {};
    core.hold = new Promise<void>((resolve) => (release = resolve));
    await user.click(screen.getByRole('button', { name: 'Show more' }));
    await user.click(screen.getByRole('radio', { name: /^Notes/ }));
    core.hold = null;
    act(() => release());
    await waitFor(() => expect(listed()).toEqual(['Ideas for the launch', 'A second idea']));
    await act(async () => {});
    expect(listed()).toEqual(['Ideas for the launch', 'A second idea']);
    expect(commands('list_sources').at(-1)?.args).toMatchObject({ kind: 'note', before: null });
  });
});

describe('Home', () => {
  function showHome() {
    const user = userEvent.setup();
    const onOpenMeeting = vi.fn();
    const onSources = vi.fn();
    const onNewNote = vi.fn();
    const onRecord = vi.fn();
    render(
      <I18nProvider locale="en">
        <HomeScreen
          onOpenMeeting={onOpenMeeting}
          onOpenDocument={vi.fn()}
          onOpenNote={vi.fn()}
          onSources={onSources}
          onNewNote={onNewNote}
          onRecord={onRecord}
        />
      </I18nProvider>,
    );
    return { user, onOpenMeeting, onSources, onNewNote, onRecord };
  }

  it('shows the latest meetings and the recent notes', async () => {
    const { user, onOpenMeeting, onSources } = showHome();
    expect(await screen.findByRole('heading', { level: 1, name: 'Overview' })).toBeInTheDocument();
    const meetings = await screen.findByRole('grid', { name: /Latest meetings/ });
    expect(await within(meetings).findAllByRole('row')).toHaveLength(2);
    expect(within(meetings).getByRole('row', { name: 'Roadmap sync' })).toHaveTextContent('48 min');
    const notes = screen.getByRole('grid', { name: /Recent notes/ });
    expect(within(notes).getByRole('row')).toHaveTextContent('Ideas for the launch');

    // What is being processed shows in the top bar, as on every screen.
    expect(within(meetings).getByRole('row', { name: 'Weekly' })).toHaveTextContent('Processing');

    await user.dblClick(within(meetings).getByRole('row', { name: 'Roadmap sync' }));
    expect(onOpenMeeting).toHaveBeenCalledWith('m1');
    await user.click(screen.getByRole('button', { name: 'All sources' }));
    expect(onSources).toHaveBeenCalled();
  });

  it('invites to start when there is nothing yet, by recording or by writing', async () => {
    core.rows = [];
    const { user, onNewNote, onRecord } = showHome();
    expect(
      await screen.findByRole('heading', { name: 'Your overview starts here' }),
    ).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: /Record meeting/ }));
    expect(onRecord).toHaveBeenCalledTimes(1);
    await user.click(screen.getByRole('button', { name: /New note/ }));
    expect(onNewNote).toHaveBeenCalledTimes(1);
  });
});

describe('Command bar search', () => {
  it('finds sources while typing and opens a meeting at the moment found', async () => {
    core.results = [
      {
        source: SYNC,
        hits: [{ kind: 'transcript', excerpt: 'the \u0002budget\u0003 is approved', atMs: 65_000 }],
      },
    ];
    const user = userEvent.setup();
    const onOpenSource = vi.fn();
    const bar: CommandBarState = {
      state: 'open',
      isOpen: true,
      open: vi.fn(),
      close: vi.fn(),
      toggle: vi.fn(),
      closed: vi.fn(),
    };
    render(
      <I18nProvider locale="en">
        <CommandBar bar={bar} commands={[]} onOpenSource={onOpenSource} />
      </I18nProvider>,
    );
    await user.type(screen.getByRole('textbox', { name: 'Search or type a command' }), 'b');

    await user.type(screen.getByRole('textbox', { name: 'Search or type a command' }), 'udget');
    const item = await screen.findByRole('menuitem', { name: /Roadmap sync/ });
    expect(item).toHaveTextContent('01:05');
    // One letter searched nothing: every search is for the whole word.
    expect(commands('search_sources').every((call) => call.args.query === 'budget')).toBe(true);
    expect(commands('search_sources').at(-1)?.args).toEqual({
      query: 'budget',
      kind: null,
      limit: 6,
    });
    await user.keyboard('{Enter}');
    expect(onOpenSource).toHaveBeenCalledWith(SYNC, 65_000);
    expect(bar.close).toHaveBeenCalled();
  });

  it('says a failed search failed, never that nothing was found, and searches again', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    core.results = [
      {
        source: SYNC,
        hits: [{ kind: 'transcript', excerpt: 'the \u0002budget\u0003 is approved', atMs: 65_000 }],
      },
    ];
    core.fails.add('search_sources');
    const user = userEvent.setup();
    const bar: CommandBarState = {
      state: 'open',
      isOpen: true,
      open: vi.fn(),
      close: vi.fn(),
      toggle: vi.fn(),
      closed: vi.fn(),
    };
    render(
      <I18nProvider locale="en">
        <CommandBar bar={bar} commands={[]} onOpenSource={vi.fn()} />
      </I18nProvider>,
    );
    await user.type(screen.getByRole('textbox', { name: 'Search or type a command' }), 'budget');
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent('Couldn’t search everything: some results may be missing.');
    expect(screen.queryByText('No results')).toBeNull();

    core.fails.clear();
    await user.click(within(alert).getByRole('button', { name: 'Try again' }));
    expect(await screen.findByRole('menuitem', { name: /Roadmap sync/ })).toBeInTheDocument();
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('says it could not search when every search failed, and not for the next words', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    core.results = [
      {
        source: SYNC,
        hits: [{ kind: 'transcript', excerpt: 'the \u0002budget\u0003 plan', atMs: 65_000 }],
      },
    ];
    core.fails.add('search_sources');
    core.fails.add('search_knowledge');
    const user = userEvent.setup();
    const bar: CommandBarState = {
      state: 'open',
      isOpen: true,
      open: vi.fn(),
      close: vi.fn(),
      toggle: vi.fn(),
      closed: vi.fn(),
    };
    render(
      <I18nProvider locale="en">
        <CommandBar bar={bar} commands={[]} onOpenSource={vi.fn()} />
      </I18nProvider>,
    );
    const field = screen.getByRole('textbox', { name: 'Search or type a command' });
    await user.type(field, 'budget');
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent(/^Couldn’t search\.Try again$/);
    expect(screen.queryByText('No results')).toBeNull();

    // Other words: the failure of the last ones is not said while they are searched.
    core.fails.clear();
    let release = () => {};
    core.hold = new Promise<void>((resolve) => (release = resolve));
    await user.type(field, ' plan');
    expect(screen.queryByRole('alert')).toBeNull();
    await waitFor(() => expect(commands('search_sources').at(-1)?.args.query).toBe('budget plan'));
    expect(screen.queryByRole('alert')).toBeNull();
    core.hold = null;
    act(() => release());
    expect(await screen.findByRole('menuitem', { name: /Roadmap sync/ })).toBeInTheDocument();
    expect(screen.queryByRole('alert')).toBeNull();
  });
});

describe('Day labels', () => {
  afterEach(() => vi.useRealTimers());

  it('shows “yesterday” on a row when the window stays open past midnight', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    vi.setSystemTime(new Date(2026, 10, 30, 23, 59, 30));
    core.rows = [{ ...SYNC, occurredAt: new Date(2026, 10, 30, 10).getTime() }];
    showSources();
    const list = await screen.findByRole('grid', { name: 'Sources' });
    expect(within(list).getByRole('row', { name: 'Roadmap sync' })).not.toHaveTextContent(
      'yesterday',
    );
    await act(async () => {
      vi.advanceTimersByTime(60_000);
    });
    expect(within(list).getByRole('row', { name: 'Roadmap sync' })).toHaveTextContent('yesterday');
  });
});
