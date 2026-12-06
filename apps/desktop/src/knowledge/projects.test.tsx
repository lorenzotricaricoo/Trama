import { act, render, renderHook, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '../i18n/I18nProvider';
import { createBundle, createTranslate } from '../i18n/catalogs';
import { findPassage } from '../notes/NoteScreen';
import { citationOpener } from '../screens/screens';
import type { Navigation } from '../shell/navigation';
import { Sidebar } from '../shell/Sidebar';
import type { Citation, Item, Overview, ProjectPage, ProjectRow } from './api';
import { projectBrief } from './brief';
import ProjectScreen from './ProjectScreen';
import { ProjectsScreen } from './ProjectsScreen';
import { useProjects } from './useProjects';
import { commands, fakeCore, unexpected } from '../test/core';
import { sourceRow } from '../test/fixtures';

/** A core in memory, behind the same commands as `knowledge.rs`. */
const core = {
  calls: [] as { cmd: string; args: Record<string, unknown> }[],
  page: null as unknown,
  /** get_project_page waits for this, when set. */
  hold: null as Promise<void> | null,
  /** get_project_page rejects with this code while set. */
  pageFails: null as string | null,
  knowledge: undefined as
    undefined | ((event: { payload: { revision: number; kinds: string[] } }) => void),
  versions: [] as unknown[],
  version: {} as Record<string, unknown>,
  /** What list_projects answers, or rejects while null. */
  projects: [] as unknown[] | null,
};

// Not the shared `eventModule`: here the listener goes away when the screen stops listening,
// and the tests see whether a screen still listens.
vi.mock('@tauri-apps/api/event', () => ({
  listen: async (name: string, handler: typeof core.knowledge) => {
    if (name === 'knowledge') core.knowledge = handler;
    return () => {
      if (core.knowledge === handler) core.knowledge = undefined;
    };
  },
}));

vi.mock('@tauri-apps/api/core', () => import('../test/core').then((m) => m.coreModule));

fakeCore(core, (cmd, args) => {
  switch (cmd) {
    case 'get_project_page':
      return (core.hold ?? Promise.resolve()).then(() =>
        core.pageFails ? Promise.reject(core.pageFails) : core.page,
      );
    case 'list_page_versions':
      return Promise.resolve(core.versions);
    case 'get_page_version':
      return Promise.resolve(core.version[args.versionId as string]);
    case 'update_project_details':
      return Promise.resolve('change-1');
    case 'list_projects':
      return core.projects ? Promise.resolve(core.projects) : Promise.reject('storage');
    case 'merge_projects':
      return Promise.resolve('change-2');
    case 'undo_change':
      return Promise.resolve();
    default:
      return unexpected(cmd);
  }
});

const NOV = (day: number) => new Date(2026, 10, day, 10, 0).getTime();
/** The local day of a time as `2026-11-12`: the days of the tests are local, as the app's. */
const isoDay = (at: number) => {
  const date = new Date(at);
  const two = (n: number) => String(n).padStart(2, '0');
  return `${date.getFullYear()}-${two(date.getMonth() + 1)}-${two(date.getDate())}`;
};

const KICKOFF = sourceRow(NOV(12), {
  id: 'kickoff',
  kind: 'meeting',
  title: 'Atlas kickoff',
  durationMs: 40 * 60_000,
});
const ROLES = sourceRow(NOV(20), { id: 'roles', kind: 'note', title: 'Notes on roles' });

function item(overrides: Partial<Item> & Pick<Item, 'id' | 'kind' | 'text'>): Item {
  return {
    state: overrides.kind === 'decision' || overrides.kind === 'requirement' ? 'active' : 'open',
    projectId: 'atlas',
    ownerId: null,
    dueOn: null,
    decidedOn: null,
    closedBy: null,
    createdAt: NOV(12),
    citations: [],
    confident: true,
    ...overrides,
  };
}

const ATLAS = {
  id: 'atlas',
  name: 'Atlas',
  description: 'Customer portal with company SSO.',
  icon: 'globe-hemisphere-west',
  color: 'pc2' as const,
  aliases: ['Portal'],
  archived: false,
  createdAt: NOV(12),
  updatedAt: NOV(27),
};

/**
 * The lists and counts the core gives with `items`, as a fixture: every item listed by its
 * kind and confidence (the core decides what is in force: `knowledge/views/pages.rs`).
 */
function listed(items: readonly Item[]): Pick<ProjectPage, 'lists' | 'counts'> {
  const of = (kind: Item['kind']) => ({
    sure: items.filter((i) => i.kind === kind && i.confident).map((i) => i.id),
    unsure: items.filter((i) => i.kind === kind && !i.confident).map((i) => i.id),
  });
  const sure = items.filter((i) => i.confident);
  const count = (kind: Item['kind']) => sure.filter((i) => i.kind === kind).length;
  const open = sure.filter((i) => i.kind === 'action' && i.state === 'open').length;
  return {
    lists: {
      decisions: of('decision'),
      requirements: of('requirement'),
      actions: of('action'),
      questions: of('openQuestion'),
    },
    counts: {
      decisions: count('decision'),
      requirements: count('requirement'),
      openActions: open,
      closedActions: count('action') - open,
      questions: count('openQuestion'),
    },
  };
}

function page(overrides: Partial<ProjectPage> = {}): ProjectPage {
  const base = basePage(overrides);
  return { ...listed(base.items), ...base };
}

function basePage(
  overrides: Partial<ProjectPage>,
): Omit<ProjectPage, 'lists' | 'counts'> & Partial<Pick<ProjectPage, 'lists' | 'counts'>> {
  return {
    project: ATLAS,
    overview: null,
    overviewVersions: null,
    overviewStatus: 'no_model',
    sources: [KICKOFF, ROLES],
    items: [
      item({
        id: 'd1',
        kind: 'decision',
        text: 'OAuth for the SSO',
        decidedOn: '2026-11-27',
        citations: [
          {
            sourceId: 'kickoff',
            role: 'opened',
            atMs: 764_000,
            quote: 'We go with OAuth',
            charStart: null,
            charEnd: null,
          },
        ],
      }),
      item({
        id: 'r1',
        kind: 'requirement',
        text: 'Roles come from the provider groups',
        citations: [
          {
            sourceId: 'roles',
            role: 'opened',
            atMs: null,
            quote: 'groups in the token',
            charStart: 10,
            charEnd: 29,
          },
        ],
      }),
      item({ id: 'a1', kind: 'action', text: 'Send the test keys', ownerId: 'giulia' }),
      item({
        id: 'a2',
        kind: 'action',
        text: 'Share the API spec',
        state: 'done',
        closedBy: 'curator',
      }),
      item({ id: 'q1', kind: 'openQuestion', text: 'Which roles do we need?' }),
    ],
    people: [{ id: 'giulia', name: 'Giulia Rossi', role: 'Acme', isMe: false, aliases: [] }],
    notes: [],
    history: 4,
    ...overrides,
  };
}

const HOSTING: ProjectRow = {
  ...ATLAS,
  id: 'hosting',
  name: 'Hosting move',
  icon: 'cloud-arrow-up',
  color: 'pc5',
  aliases: [],
  decisions: 1,
  openActions: 0,
  sources: 2,
};

const AT_KICKOFF: Citation = {
  sourceId: 'kickoff',
  role: 'mentioned',
  atMs: 200_000,
  quote: 'the portal',
  charStart: null,
  charEnd: null,
};
const IN_ROLES: Citation = {
  sourceId: 'roles',
  role: 'opened',
  atMs: null,
  quote: 'groups in the token',
  charStart: 10,
  charEnd: 29,
};

/** The overview as the page writer leaves it: a goal and a state, every statement cited. */
function overview(overrides: Partial<Overview> = {}): Overview {
  const sections = overrides.sections ?? [
    {
      key: 'goal',
      sentences: [{ text: 'Atlas is the customer portal.', citations: [AT_KICKOFF] }],
    },
    { key: 'state', sentences: [{ text: 'The SSO goes through OAuth.', citations: [IN_ROLES] }] },
  ];
  return {
    pageId: 'page-atlas',
    versionId: 'v2',
    number: 2,
    versions: 2,
    writtenAt: NOV(27),
    language: 'en',
    model: 'strong',
    stale: false,
    ...overrides,
    sections,
    sentences: sections.flatMap((section) => section.sentences),
  };
}

function renderProject(props: Partial<Parameters<typeof ProjectScreen>[0]> = {}) {
  const handlers = {
    onNotice: vi.fn(),
    onOpenCitation: vi.fn(),
    onOpenSource: vi.fn(),
    onOpenProject: vi.fn(),
  };
  const user = userEvent.setup();
  render(
    <I18nProvider locale="en">
      <ProjectScreen
        projectId="atlas"
        projects={[{ ...ATLAS, decisions: 1, openActions: 1, sources: 2 }, HOSTING]}
        {...handlers}
        {...props}
      />
    </I18nProvider>,
  );
  return { user, ...handlers };
}

beforeEach(() => {
  core.calls = [];
  core.page = page();
  core.pageFails = null;
  core.hold = null;
  core.versions = [];
  core.version = {};
  core.projects = [];
});

describe('Projects list', () => {
  it('shows a card for each project with its counts, and opens it', async () => {
    const onOpenProject = vi.fn();
    const user = userEvent.setup();
    render(
      <I18nProvider locale="en">
        <ProjectsScreen projects={[HOSTING]} onOpenProject={onOpenProject} />
      </I18nProvider>,
    );
    const card = screen.getByRole('row', { name: 'Hosting move' });
    expect(within(card).getByText('decision')).toBeInTheDocument();
    expect(within(card).getByText('sources')).toBeInTheDocument();
    await user.click(card);
    expect(onOpenProject).toHaveBeenCalledWith('hosting');
  });

  it('explains where projects come from when there are none', () => {
    render(
      <I18nProvider locale="it">
        <ProjectsScreen projects={[]} onOpenProject={vi.fn()} />
      </I18nProvider>,
    );
    expect(screen.getByRole('heading', { name: 'Ancora nessun progetto' })).toBeInTheDocument();
  });

  it('says the projects could not be read, never that there are none (FE-08)', async () => {
    const onRetry = vi.fn();
    const user = userEvent.setup();
    render(
      <I18nProvider locale="en">
        <ProjectsScreen projects={null} failed onRetry={onRetry} onOpenProject={vi.fn()} />
      </I18nProvider>,
    );
    const alert = screen.getByRole('alert');
    expect(alert).toHaveTextContent('Couldn’t read the projects.');
    expect(screen.queryByRole('heading', { name: 'No projects yet' })).toBeNull();
    await user.click(within(alert).getByRole('button', { name: 'Try again' }));
    expect(onRetry).toHaveBeenCalledTimes(1);
  });

  it('keeps the projects read before when a read again fails, with a line above', async () => {
    const onRetry = vi.fn();
    const user = userEvent.setup();
    render(
      <I18nProvider locale="en">
        <ProjectsScreen projects={[HOSTING]} failed onRetry={onRetry} onOpenProject={vi.fn()} />
      </I18nProvider>,
    );
    const alert = screen.getByRole('alert');
    expect(alert).toHaveTextContent(
      'Couldn’t read the projects again: this list may be out of date.',
    );
    expect(screen.getByRole('row', { name: 'Hosting move' })).toBeInTheDocument();
    await user.click(within(alert).getByRole('button', { name: 'Try again' }));
    expect(onRetry).toHaveBeenCalledTimes(1);
  });
});

describe('Project page', () => {
  it('updates the open project when a curator commit arrives without navigation', async () => {
    renderProject();
    await screen.findByText('Atlas kickoff');
    core.page = page({ sources: [{ ...KICKOFF, title: 'After curation' }] });
    act(() => core.knowledge?.({ payload: { revision: 1, kinds: ['items', 'projects'] } }));
    expect(await screen.findByText('After curation')).toBeInTheDocument();
  });

  it('shows a failed read as failed, and reads again with Try again', async () => {
    core.pageFails = 'storage';
    const { user } = renderProject();
    const alert = await screen.findByRole('alert');
    expect(within(alert).getByText('Cannot open this project')).toBeInTheDocument();
    expect(within(alert).getByText(/could not be read just now/)).toBeInTheDocument();
    expect(within(alert).queryByText(/may have been removed/)).not.toBeInTheDocument();
    expect(screen.queryByRole('heading', { level: 1, name: /Atlas/ })).not.toBeInTheDocument();

    core.pageFails = null;
    await user.click(within(alert).getByRole('button', { name: 'Try again' }));
    expect(await screen.findByRole('heading', { level: 1, name: /Atlas/ })).toBeInTheDocument();
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  });

  it('says a project that is gone may have been removed', async () => {
    core.pageFails = 'project_not_found';
    renderProject();
    const alert = await screen.findByRole('alert');
    expect(within(alert).getByText(/may have been removed/)).toBeInTheDocument();
    expect(within(alert).getByRole('button', { name: 'Try again' })).toBeInTheDocument();
  });

  it('shows no old page while a failed read is tried again', async () => {
    const { user } = renderProject();
    await screen.findByRole('heading', { level: 1, name: /Atlas/ });
    core.pageFails = 'storage';
    act(() => core.knowledge?.({ payload: { revision: 1, kinds: ['items'] } }));
    const alert = await screen.findByRole('alert');
    // The retry waits: nothing of the old page shows meanwhile.
    let release = () => {};
    core.pageFails = null;
    core.hold = new Promise<void>((resolve) => (release = resolve));
    await user.click(within(alert).getByRole('button', { name: 'Try again' }));
    expect(screen.queryByRole('heading', { level: 1, name: /Atlas/ })).not.toBeInTheDocument();
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    act(() => release());
    expect(await screen.findByRole('heading', { level: 1, name: /Atlas/ })).toBeInTheDocument();
  });

  it('reads again only for what the page shows', async () => {
    renderProject();
    await screen.findByRole('heading', { level: 1, name: /Atlas/ });
    const before = commands('get_project_page').length;
    act(() => core.knowledge?.({ payload: { revision: 1, kinds: ['trash', 'doubts'] } }));
    await act(async () => {});
    expect(commands('get_project_page')).toHaveLength(before);
  });

  it('shows a reread that fails after a change as failed, not the old page', async () => {
    renderProject();
    await screen.findByRole('heading', { level: 1, name: /Atlas/ });
    core.pageFails = 'storage';
    act(() => core.knowledge?.({ payload: { revision: 1, kinds: ['items'] } }));
    expect(await screen.findByText('Cannot open this project')).toBeInTheDocument();
  });

  it('does not take the note being written to another project, nor back', async () => {
    const user = userEvent.setup();
    const props = {
      projects: [{ ...ATLAS, decisions: 1, openActions: 1, sources: 2 }, HOSTING],
      onNotice: vi.fn(),
      onOpenCitation: vi.fn(),
      onOpenSource: vi.fn(),
      onOpenProject: vi.fn(),
    };
    const { rerender } = render(
      <I18nProvider locale="en">
        <ProjectScreen projectId="atlas" {...props} />
      </I18nProvider>,
    );
    await screen.findByRole('heading', { level: 1, name: /Atlas/ });
    await user.click(screen.getByRole('button', { name: 'Write' }));
    await user.type(screen.getByRole('textbox', { name: 'Note for the curator' }), 'Only Atlas');

    const show = async (projectId: string) => {
      const reads = commands('get_project_page').length;
      rerender(
        <I18nProvider locale="en">
          <ProjectScreen projectId={projectId} {...props} />
        </I18nProvider>,
      );
      await waitFor(() => expect(commands('get_project_page').length).toBeGreaterThan(reads));
      expect(commands('get_project_page').at(-1)?.args).toMatchObject({ id: projectId });
      await screen.findByRole('heading', { level: 1 });
    };
    await show('hosting');
    expect(screen.queryByRole('textbox', { name: 'Note for the curator' })).toBeNull();
    await show('atlas');
    expect(screen.queryByRole('textbox', { name: 'Note for the curator' })).toBeNull();
  });

  it('keeps the note being written through a failed reread and Try again', async () => {
    const { user } = renderProject();
    await screen.findByRole('heading', { level: 1, name: /Atlas/ });
    await user.click(screen.getByRole('button', { name: 'Write' }));
    await user.type(
      screen.getByRole('textbox', { name: 'Note for the curator' }),
      'Ask Giulia about the roles',
    );

    core.pageFails = 'storage';
    act(() => core.knowledge?.({ payload: { revision: 1, kinds: ['items'] } }));
    const alert = await screen.findByRole('alert');
    // The failure takes the page's place, the composer with it.
    expect(screen.queryByRole('textbox', { name: 'Note for the curator' })).toBeNull();

    core.pageFails = null;
    await user.click(within(alert).getByRole('button', { name: 'Try again' }));
    expect(await screen.findByRole('textbox', { name: 'Note for the curator' })).toHaveValue(
      'Ask Giulia about the roles',
    );
  });

  it('shows the items in force with their citations', async () => {
    renderProject();
    expect(await screen.findByRole('heading', { level: 1, name: /Atlas/ })).toBeInTheDocument();
    expect(screen.getByText('Customer portal with company SSO.')).toBeInTheDocument();
    expect(screen.getByText('OAuth for the SSO')).toBeInTheDocument();
    expect(screen.getByText('Which roles do we need?')).toBeInTheDocument();
    expect(screen.getByText('1 open · 1 closed')).toBeInTheDocument();
    expect(screen.getByText('closed by the curator')).toBeInTheDocument();
    // The sources, numbered as the citations show them.
    expect(screen.getByText('Atlas kickoff', { selector: '.pj-src-name' })).toBeInTheDocument();
    expect(screen.getByText('Notes on roles', { selector: '.pj-src-name' })).toBeInTheDocument();
    expect(screen.getByText('Giulia Rossi', { selector: '.pj-pers-name' })).toBeInTheDocument();
  });

  it('opens the meeting at the minute when a citation is pressed', async () => {
    const { user, onOpenCitation } = renderProject();
    const chip = await screen.findByRole('button', {
      name: 'Citation 1: Atlas kickoff · opens at 12:44',
    });
    await user.click(chip);
    expect(onOpenCitation).toHaveBeenCalledWith(
      expect.objectContaining({ sourceId: 'kickoff', atMs: 764_000 }),
      KICKOFF,
    );
    const passage = screen.getByRole('button', {
      name: 'Citation 2: Notes on roles · opens the quoted passage',
    });
    await user.click(passage);
    expect(onOpenCitation).toHaveBeenLastCalledWith(
      expect.objectContaining({ sourceId: 'roles', quote: 'groups in the token' }),
      ROLES,
    );
  });

  it('renames the project with an Undo in the notice', async () => {
    const { user, onNotice } = renderProject();
    await user.click(await screen.findByRole('button', { name: 'Atlas' }));
    const field = screen.getByRole('textbox', { name: 'Project name' });
    await user.clear(field);
    await user.type(field, 'Atlas portal{Enter}');
    await waitFor(() => expect(onNotice).toHaveBeenCalled());
    expect(commands('update_project_details')[0]?.args).toEqual({
      id: 'atlas',
      name: 'Atlas portal',
      icon: null,
      color: null,
    });
    const [text, action] = onNotice.mock.calls[0] as [string, { label: string; run: () => void }];
    expect(text).toBe('Project renamed “Atlas portal”');
    expect(action.label).toBe('Undo');
    action.run();
    await waitFor(() => expect(commands('undo_change')[0]?.args).toEqual({ changeId: 'change-1' }));
    await waitFor(() =>
      expect(onNotice).toHaveBeenLastCalledWith(
        'Change undone',
        expect.objectContaining({ label: 'Redo' }),
      ),
    );
  });

  it('merges the project into another one', async () => {
    const { user, onNotice, onOpenProject } = renderProject();
    await user.click(await screen.findByRole('button', { name: 'More actions' }));
    await user.click(screen.getByRole('menuitem', { name: 'Merge into another project…' }));
    const dialog = screen.getByRole('dialog', { name: 'Merge “Atlas” into another project' });
    const merge = within(dialog).getByRole('button', { name: 'Merge' });
    expect(merge).toBeDisabled();
    await user.click(within(dialog).getByRole('button', { name: /Into/ }));
    await user.click(screen.getByRole('option', { name: 'Hosting move' }));
    await user.click(merge);
    await waitFor(() => expect(onOpenProject).toHaveBeenCalledWith('hosting', 'atlas'));
    expect(commands('merge_projects')[0]?.args).toEqual({ id: 'atlas', into: 'hosting' });
    expect(onNotice.mock.calls[0]?.[0]).toBe('“Atlas” merged into “Hosting move”');
  });

  it('opens the page of a person from the people and the owners', async () => {
    const onOpenPerson = vi.fn();
    const { user } = renderProject({ onOpenPerson });
    const aside = await screen.findByRole('complementary', {
      name: 'People, sources and timeline',
    });
    await user.click(within(aside).getByRole('button', { name: /Giulia Rossi/ }));
    expect(onOpenPerson).toHaveBeenCalledWith('giulia');
    await user.click(screen.getByRole('button', { name: 'Giulia Rossi' }));
    expect(onOpenPerson).toHaveBeenCalledTimes(2);
  });

  it('changes the icon and colour from the big icon, with an Undo in the notice (FE-11)', async () => {
    const { user, onNotice } = renderProject();
    await user.click(
      await screen.findByRole('button', { name: 'Change the icon and colour of Atlas' }),
    );
    await user.click(screen.getByRole('radio', { name: 'Amber' }));
    await waitFor(() => expect(onNotice).toHaveBeenCalled());
    expect(commands('update_project_details')[0]?.args).toEqual({
      id: 'atlas',
      name: null,
      icon: null,
      color: 'pc5',
    });
    const [text, action] = onNotice.mock.calls[0] as [string, { label: string; run: () => void }];
    expect(text).toBe('Icon and colour of “Atlas” changed');
    expect(action.label).toBe('Undo');
    action.run();
    await waitFor(() => expect(commands('undo_change')[0]?.args).toEqual({ changeId: 'change-1' }));
  });

  it('copies a brief with the citations', async () => {
    const { user, onNotice } = renderProject();
    // After userEvent.setup(), which installs a clipboard of its own.
    const writeText = vi.fn(() => Promise.resolve());
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } });
    await user.click(await screen.findByRole('button', { name: 'Copy brief for Claude' }));
    await waitFor(() => expect(onNotice).toHaveBeenCalled());
    const text = (writeText.mock.calls[0] as unknown as [string])[0];
    expect(text).toContain('# Atlas');
    expect(text).toContain('- OAuth for the SSO (Nov 27) [1 · 12:44]');
    expect(text).toContain('- [ ] Send the test keys — Giulia Rossi');
    expect(text).toContain('1. Atlas kickoff — meeting, Nov 12');
  });

  it('shows the overview with numbered citations once the curator writes one', async () => {
    core.page = page({ overview: overview(), overviewStatus: 'ready' });
    const { user, onOpenCitation } = renderProject();
    expect(await screen.findByText('Atlas is the customer portal.')).toBeInTheDocument();
    expect(screen.getByText('The SSO goes through OAuth.')).toBeInTheDocument();
    // The description gives way to the overview.
    expect(screen.queryByText('Customer portal with company SSO.')).not.toBeInTheDocument();
    const overviewRegion = screen.getByRole('region', { name: 'Overview' });
    expect(
      within(overviewRegion).getByText('written by the curator from 2 sources · updated Nov 27'),
    ).toBeInTheDocument();
    await user.click(
      within(overviewRegion).getByRole('button', {
        name: 'Citation 2: Notes on roles · opens the quoted passage',
      }),
    );
    expect(onOpenCitation).toHaveBeenCalledWith(expect.objectContaining({ charStart: 10 }), ROLES);
  });

  it('reads the past versions of the overview from its history', async () => {
    const current = overview();
    const first = overview({
      versionId: 'v1',
      number: 1,
      writtenAt: NOV(20),
      sections: [{ key: 'goal', sentences: [{ text: 'Atlas starts.', citations: [AT_KICKOFF] }] }],
    });
    core.page = page({ overview: current, overviewStatus: 'ready' });
    core.versions = [
      { id: 'v2', number: 2, writtenAt: NOV(27), model: 'strong', language: 'en', sentences: 2 },
      { id: 'v1', number: 1, writtenAt: NOV(20), model: 'strong', language: 'en', sentences: 1 },
    ];
    core.version = {
      v2: { overview: current, sources: [KICKOFF, ROLES] },
      v1: { overview: first, sources: [KICKOFF] },
    };
    const { user, onOpenCitation } = renderProject();
    await user.click(await screen.findByRole('button', { name: '2 versions' }));
    const dialog = await screen.findByRole('dialog', {
      name: 'Versions of the overview of Atlas',
    });
    const versions = within(dialog).getByRole('listbox', { name: 'Versions' });
    await waitFor(() =>
      expect(within(versions).getByRole('option', { name: /Version 2/ })).toHaveAttribute(
        'aria-selected',
        'true',
      ),
    );
    expect(await within(dialog).findByText('The SSO goes through OAuth.')).toBeInTheDocument();

    // The keyboard moves to the older version, and shows it as it was written.
    await user.keyboard('{ArrowDown}');
    expect(await within(dialog).findByText('Atlas starts.')).toBeInTheDocument();
    expect(commands('get_page_version').map((call) => call.args.versionId)).toEqual(['v2', 'v1']);

    // A citation of a past version opens its source, and the history closes.
    await user.click(
      within(dialog).getByRole('button', { name: 'Citation 1: Atlas kickoff · opens at 03:20' }),
    );
    expect(onOpenCitation).toHaveBeenCalledWith(AT_KICKOFF, KICKOFF);
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
  });

  it('says why there is no overview yet', async () => {
    renderProject();
    expect(
      await screen.findByText(/No overview yet: choose a model for Pages in Settings/),
    ).toBeInTheDocument();
    // Until then the description stands in.
    expect(screen.getByText('Customer portal with company SSO.')).toBeInTheDocument();
  });

  it('keeps saying "no overview yet" for a page that never had a version', async () => {
    core.page = page({ overviewStatus: 'empty', overviewVersions: null });
    renderProject();
    expect(await screen.findByText(/No overview yet: the curator writes one/)).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /version/ })).not.toBeInTheDocument();
  });

  it('reaches the earlier versions of a page with nothing left to say', async () => {
    const first = overview({
      versionId: 'v1',
      number: 1,
      writtenAt: NOV(20),
      sections: [{ key: 'goal', sentences: [{ text: 'Atlas starts.', citations: [AT_KICKOFF] }] }],
    });
    const emptied = overview({ versionId: 'v2', number: 2, sections: [] });
    core.page = page({
      overviewStatus: 'empty',
      overviewVersions: { pageId: 'page-atlas', versionId: 'v2', versions: 2 },
    });
    core.versions = [
      { id: 'v2', number: 2, writtenAt: NOV(27), model: 'strong', language: 'en', sentences: 0 },
      { id: 'v1', number: 1, writtenAt: NOV(20), model: 'strong', language: 'en', sentences: 1 },
    ];
    core.version = {
      v2: { overview: emptied, sources: [] },
      v1: { overview: first, sources: [KICKOFF] },
    };
    const { user } = renderProject();
    expect(await screen.findByText(/Nothing left to say for now/)).toBeInTheDocument();
    expect(screen.queryByText(/No overview yet/)).not.toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: '2 versions' }));
    const dialog = await screen.findByRole('dialog', {
      name: 'Versions of the overview of Atlas',
    });
    // The empty version opens as an empty state, not as sources in the trash.
    expect(
      await within(dialog).findByText('Nothing was left to say when this version was written.'),
    ).toBeInTheDocument();
    expect(within(dialog).queryByRole('alert')).not.toBeInTheDocument();
    expect(within(dialog).queryByText(/is in the trash/)).not.toBeInTheDocument();
    // An older version still reads.
    await user.keyboard('{ArrowDown}');
    expect(await within(dialog).findByText('Atlas starts.')).toBeInTheDocument();
  });

  it('labels a version whose sources are all in the trash differently', async () => {
    const gone = overview({ versionId: 'v2', number: 2, sections: [] });
    core.page = page({
      overviewStatus: 'empty',
      overviewVersions: { pageId: 'page-atlas', versionId: 'v2', versions: 1 },
    });
    core.versions = [
      { id: 'v2', number: 2, writtenAt: NOV(27), model: 'strong', language: 'en', sentences: 3 },
    ];
    core.version = { v2: { overview: gone, sources: [] } };
    const { user } = renderProject();
    await user.click(await screen.findByRole('button', { name: '1 version' }));
    expect(
      await screen.findByText('Every source this version cited is in the trash.'),
    ).toBeInTheDocument();
  });

  it('says when the curator is writing the overview, in Italian too', async () => {
    core.page = page({ overviewStatus: 'writing' });
    render(
      <I18nProvider locale="it">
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
    expect(
      await screen.findByText('Il curatore sta scrivendo la panoramica dalle ultime fonti.'),
    ).toBeInTheDocument();
  });
});

describe('Opening citations', () => {
  it('opens a meeting at the minute and a note at the passage', () => {
    const navigate = vi.fn();
    const open = citationOpener({ navigate } as unknown as Navigation);
    open(
      {
        sourceId: 'kickoff',
        role: 'opened',
        atMs: 764_000,
        quote: 'x',
        charStart: null,
        charEnd: null,
      },
      KICKOFF,
    );
    expect(navigate).toHaveBeenCalledWith('meeting', 'kickoff', 764_000);
    open(
      { sourceId: 'roles', role: 'opened', atMs: null, quote: 'groups', charStart: 4, charEnd: 10 },
      ROLES,
    );
    expect(navigate).toHaveBeenLastCalledWith('note', 'roles', {
      quote: 'groups',
      start: 4,
      end: 10,
    });
  });

  it('finds the passage of a note, even after the text moved', () => {
    const body = 'Intro. The provider puts the groups in the token.';
    expect(findPassage(body, { quote: 'groups in the token', start: 0, end: 5 })).toEqual({
      from: 29,
      to: 48,
    });
    expect(findPassage(body, { quote: 'gone', start: 0, end: 6 })).toEqual({ from: 0, to: 6 });
    expect(findPassage(body, { quote: 'gone', start: 0, end: 900 })).toBeUndefined();
  });

  it('reads the stretch of a quote no longer found in characters, not UTF-16 units (X-12)', () => {
    // The core counts Unicode scalars; the editor counts UTF-16 units: 😀 is one, then two.
    expect(findPassage('😀 changed', { quote: 'old', start: 2, end: 5 })).toEqual({
      from: 3,
      to: 6,
    });
    expect(findPassage('😀', { quote: 'old', start: 1, end: 2 })).toBeUndefined();
  });

  it('finds the passage of a note imported with Windows line ends where the editor has it', () => {
    // The core counts the `\r` of each line end; the editor has one `\n` there.
    expect(findPassage('a\r\nb\r\nchanged text', { quote: 'old', start: 6, end: 13 })).toEqual({
      from: 4,
      to: 11,
    });
    expect(findPassage('a\rb\rchanged text', { quote: 'old', start: 4, end: 11 })).toEqual({
      from: 4,
      to: 11,
    });
    // A quote over two lines, with the line end it was quoted with.
    expect(
      findPassage('x\r\n- one\r\n- two', { quote: '- one\r\n- two', start: null, end: null }),
    ).toEqual({ from: 2, to: 13 });
  });
});

describe('Brief', () => {
  it('lists the items in force, the people and the numbered sources', () => {
    const t = createTranslate(createBundle('it'));
    const text = projectBrief(page(), {
      t,
      sourceName: (source) => source.title,
      day: (at) => (typeof at === 'string' ? at : isoDay(at)),
    });
    expect(text).toBe(
      [
        '# Atlas',
        '',
        'Customer portal with company SSO.',
        '',
        'Chiamato anche: Portal',
        '',
        '## Decisioni',
        '',
        '- OAuth for the SSO (2026-11-27) [1 · 12:44]',
        '',
        '## Requisiti',
        '',
        '- Roles come from the provider groups [2]',
        '',
        '## Azioni',
        '',
        '- [ ] Send the test keys — Giulia Rossi',
        '- [x] Share the API spec',
        '',
        '## Domande aperte',
        '',
        '- Which roles do we need?',
        '',
        '## Persone',
        '',
        '- Giulia Rossi — Acme',
        '',
        '## Fonti',
        '',
        '1. Atlas kickoff — meeting, 2026-11-12',
        '2. Notes on roles — nota, 2026-11-20',
        '',
      ].join('\n'),
    );
  });
});

/** `count` actions the curator recorded below its threshold. */
const unsureActions = (count: number, from = 1) =>
  Array.from({ length: count }, (_, n) =>
    item({ id: `u${n + from}`, kind: 'action', text: `Maybe task ${n + from}`, confident: false }),
  );

describe('Lists and counts from the core', () => {
  // An item the core does not list (a replaced decision, say) is not shown, and the tiles
  // count what the core counts.
  const unlisted = () => {
    const base = page();
    return page({
      items: [
        ...base.items,
        item({ id: 'd0', kind: 'decision', text: 'Passwords for the portal', state: 'replaced' }),
      ],
      lists: base.lists,
      counts: { ...base.counts, decisions: 7, openActions: 5, closedActions: 2 },
    });
  };

  it('shows the items the core lists, with its counts', async () => {
    core.page = unlisted();
    renderProject();
    const decisions = (await screen.findByRole('heading', { name: /Decisions/ })).closest(
      'section',
    )!;
    expect(within(decisions).getByText('7')).toBeInTheDocument();
    expect(within(decisions).getByText(/OAuth for the SSO/)).toBeInTheDocument();
    expect(within(decisions).queryByText(/Passwords for the portal/)).not.toBeInTheDocument();
    const actions = screen.getByRole('heading', { name: /Actions/ }).closest('section')!;
    expect(within(actions).getByText('5 open · 2 closed')).toBeInTheDocument();
  });

  it('briefs the items the core lists', () => {
    const t = createTranslate(createBundle('en'));
    const text = projectBrief(unlisted(), {
      t,
      sourceName: (source) => source.title,
      day: (at) => (typeof at === 'string' ? at : isoDay(at)),
    });
    expect(text).toContain('OAuth for the SSO');
    expect(text).not.toContain('Passwords for the portal');
  });
});

describe('Less certain items (ADR 0010)', () => {
  it('shows 3 confident actions and folds the 12 others under one counted row', async () => {
    core.page = page({
      items: [
        item({ id: 'a1', kind: 'action', text: 'Send the test keys' }),
        item({ id: 'a2', kind: 'action', text: 'Book the review' }),
        item({ id: 'a3', kind: 'action', text: 'Ship the pilot', state: 'done' }),
        ...unsureActions(12),
      ],
    });
    const { user } = renderProject();
    const tile = (await screen.findByRole('heading', { name: /Actions/ })).closest('section')!;
    // The count is of the confident actions only.
    expect(within(tile).getByText('2 open · 1 closed')).toBeInTheDocument();
    expect(within(tile).getAllByRole('listitem')).toHaveLength(4);
    expect(within(tile).queryByText('Maybe task 1')).not.toBeInTheDocument();
    const fold = within(tile).getByRole('button', { name: '12 more, less certain' });
    expect(fold).toHaveAttribute('aria-expanded', 'false');

    await user.click(fold);
    const open = within(tile).getByRole('button', { name: 'Less certain · 12' });
    expect(open).toHaveAttribute('aria-expanded', 'true');
    // Open, they are rows like the others, with the same controls, in a quieter colour.
    const row = within(tile).getByText('Maybe task 7').closest('li')!;
    expect(row).toHaveAttribute('data-unsure');
    expect(within(row).getByRole('checkbox')).toBeInTheDocument();
    expect(within(row).getByRole('button', { name: 'More on “Maybe task 7”' })).toBeInTheDocument();
    expect(within(tile).getAllByText(/^Maybe task/)).toHaveLength(12);

    await user.click(open);
    expect(within(tile).queryByText('Maybe task 7')).not.toBeInTheDocument();
  });

  it('shows only the folded row for a list with no confident item', async () => {
    core.page = page({
      items: [
        item({ id: 'a1', kind: 'action', text: 'Send the test keys' }),
        ...Array.from({ length: 6 }, (_, n) =>
          item({ id: `r${n}`, kind: 'requirement', text: `Maybe need ${n}`, confident: false }),
        ),
        item({ id: 'q1', kind: 'openQuestion', text: 'Is it monthly?', confident: false }),
      ],
    });
    renderProject();
    const tile = (await screen.findByRole('heading', { name: /Requirements/ })).closest('section')!;
    expect(within(tile).getByText('0')).toBeInTheDocument();
    expect(within(tile).getByRole('button', { name: '6 less certain' })).toBeInTheDocument();
    expect(within(tile).queryByText('No requirements recorded.')).not.toBeInTheDocument();
    // Open questions show their tile for the less certain ones too.
    const questions = screen.getByRole('heading', { name: /Open questions/ }).closest('section')!;
    expect(within(questions).getByRole('button', { name: '1 less certain' })).toBeInTheDocument();
  });

  it('keeps the less certain decisions out of the timeline', async () => {
    core.page = page({
      items: [
        item({ id: 'd1', kind: 'decision', text: 'OAuth for the SSO', decidedOn: '2026-11-27' }),
        item({ id: 'd2', kind: 'decision', text: 'Maybe drop SAML', confident: false }),
      ],
    });
    renderProject();
    const timeline = (await screen.findByRole('heading', { name: 'Timeline' })).closest('section')!;
    expect(within(timeline).getByText(/decided: OAuth for the SSO/)).toBeInTheDocument();
    expect(within(timeline).queryByText(/Maybe drop SAML/)).not.toBeInTheDocument();
  });

  it('keeps an open fold open, with its new count, when the page reads again', async () => {
    core.page = page({
      items: [item({ id: 'a1', kind: 'action', text: 'Send the keys' }), ...unsureActions(3)],
    });
    const { user } = renderProject();
    const tile = (await screen.findByRole('heading', { name: /Actions/ })).closest('section')!;
    await user.click(within(tile).getByRole('button', { name: '3 more, less certain' }));
    expect(within(tile).getByText('Maybe task 3')).toBeInTheDocument();

    // The curator records one more while the page is open.
    core.page = page({
      items: [item({ id: 'a1', kind: 'action', text: 'Send the keys' }), ...unsureActions(4)],
    });
    act(() => core.knowledge?.({ payload: { revision: 1, kinds: ['items'] } }));
    expect(await within(tile).findByText('Maybe task 4')).toBeInTheDocument();
    expect(within(tile).getByRole('button', { name: 'Less certain · 4' })).toHaveAttribute(
      'aria-expanded',
      'true',
    );
  });

  it('opens the folded list of a less certain item the command bar found', async () => {
    core.page = page({
      items: [item({ id: 'a1', kind: 'action', text: 'Send the keys' }), ...unsureActions(3)],
    });
    renderProject({ focusItemId: 'u2' });
    expect(await screen.findByText('Maybe task 2')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Less certain · 3' })).toHaveAttribute(
      'aria-expanded',
      'true',
    );
  });

  it('puts the less certain items of the brief apart, said as such', () => {
    const t = createTranslate(createBundle('en'));
    const text = projectBrief(
      page({
        items: [
          item({ id: 'a1', kind: 'action', text: 'Send the test keys' }),
          item({ id: 'u1', kind: 'action', text: 'Maybe call the vendor', confident: false }),
          item({
            id: 'u2',
            kind: 'action',
            text: 'Booked the room',
            state: 'done',
            confident: false,
          }),
          item({
            id: 'u3',
            kind: 'decision',
            text: 'Release in January',
            decidedOn: '2026-11-20',
            confident: false,
          }),
          item({ id: 'u4', kind: 'requirement', text: 'Export to CSV', confident: false }),
          item({ id: 'u5', kind: 'openQuestion', text: 'SMS too?', confident: false }),
        ],
        people: [],
        sources: [],
      }),
      { t, sourceName: (source) => source.title, day: (at) => String(at) },
    );
    expect(text).toContain('## Actions\n\n- [ ] Send the test keys\n');
    // Each keeps its kind, and an action its state, so an assistant can tell them apart.
    expect(text).toContain(
      '## Less certain (mentioned, not confirmed)\n\n' +
        '- Decision: Release in January (2026-11-20)\n' +
        '- Requirement: Export to CSV\n' +
        '- [ ] Action: Maybe call the vendor\n' +
        '- [x] Action: Booked the room\n' +
        '- Open question: SMS too?\n',
    );
  });
});

describe('Projects in the sidebar', () => {
  it('lists the projects and changes their icon and colour', async () => {
    const onOpenProject = vi.fn();
    const onProjectStyle = vi.fn();
    const user = userEvent.setup();
    render(
      <I18nProvider locale="en">
        <Sidebar
          active="projects"
          activeProjectId="hosting"
          collapsed={false}
          onNavigate={vi.fn()}
          onToggle={vi.fn()}
          onRecord={vi.fn()}
          onCommandBar={vi.fn()}
          projects={[HOSTING]}
          onOpenProject={onOpenProject}
          onProjectStyle={onProjectStyle}
        />
      </I18nProvider>,
    );
    const nav = screen.getByRole('navigation', { name: 'Main' });
    const item = within(nav).getByRole('link', { name: 'Hosting move' });
    // The project's page is open: its item is the current one, not Projects.
    expect(item).toHaveAttribute('aria-current', 'page');
    expect(within(nav).getByRole('link', { name: 'Projects' })).not.toHaveAttribute('aria-current');
    await user.click(item);
    expect(onOpenProject).toHaveBeenCalledWith('hosting');

    await user.click(
      screen.getByRole('button', { name: 'Change the icon and colour of Hosting move' }),
    );
    const picker = screen.getByRole('dialog', { name: 'Icon and colour · Hosting move' });
    expect(within(picker).getByRole('radio', { name: 'Cloud' })).toBeChecked();
    await user.click(within(picker).getByRole('radio', { name: 'Rocket' }));
    expect(onProjectStyle).toHaveBeenCalledWith('hosting', { icon: 'rocket-launch' });
  });

  it('says the projects could not be read, with Retry, instead of none (FE-08)', async () => {
    const onRetryProjects = vi.fn();
    const user = userEvent.setup();
    render(
      <I18nProvider locale="en">
        <Sidebar
          active="home"
          collapsed={false}
          onNavigate={vi.fn()}
          onToggle={vi.fn()}
          onRecord={vi.fn()}
          onCommandBar={vi.fn()}
          projects={[]}
          projectsFailed
          onRetryProjects={onRetryProjects}
          onOpenProject={vi.fn()}
          onProjectStyle={vi.fn()}
        />
      </I18nProvider>,
    );
    await user.click(
      screen.getByRole('button', { name: /Couldn’t read the projects\. Try again/ }),
    );
    expect(onRetryProjects).toHaveBeenCalledTimes(1);
  });

  it('keeps the projects read before above the failure, under one heading', () => {
    render(
      <I18nProvider locale="en">
        <Sidebar
          active="home"
          collapsed={false}
          onNavigate={vi.fn()}
          onToggle={vi.fn()}
          onRecord={vi.fn()}
          onCommandBar={vi.fn()}
          projects={[HOSTING]}
          projectsFailed
          onRetryProjects={vi.fn()}
          onOpenProject={vi.fn()}
          onProjectStyle={vi.fn()}
        />
      </I18nProvider>,
    );
    const nav = screen.getByRole('navigation', { name: 'Main' });
    const project = within(nav).getByRole('link', { name: 'Hosting move' });
    const failed = within(nav).getByRole('button', {
      name: /Couldn’t read the projects\. Try again/,
    });
    expect(project.compareDocumentPosition(failed) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(nav.querySelectorAll('.side-slabel')).toHaveLength(1);
  });
});

describe('useProjects', () => {
  it('keeps the last list when a read again fails, says so, and reads with retry', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    core.projects = [HOSTING];
    const { result } = renderHook(() => useProjects());
    await waitFor(() => expect(result.current.list).toEqual([HOSTING]));
    expect(result.current.failed).toBe(false);

    core.projects = null;
    act(() => core.knowledge?.({ payload: { revision: 1, kinds: ['projects'] } }));
    await waitFor(() => expect(result.current.failed).toBe(true));
    expect(result.current.list).toEqual([HOSTING]);

    const vega = { ...HOSTING, id: 'vega', name: 'Vega' };
    core.projects = [HOSTING, vega];
    act(() => result.current.retry());
    await waitFor(() => expect(result.current.list).toEqual([HOSTING, vega]));
    expect(result.current.failed).toBe(false);
  });

  it('has no list when the first read fails', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    core.projects = null;
    const { result } = renderHook(() => useProjects());
    await waitFor(() => expect(result.current.failed).toBe(true));
    expect(result.current.list).toBeNull();
  });
});
