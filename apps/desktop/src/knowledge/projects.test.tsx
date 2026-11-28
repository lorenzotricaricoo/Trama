import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '../i18n/I18nProvider';
import { createBundle, createTranslate } from '../i18n/catalogs';
import type { SourceRow } from '../notes/api';
import { findPassage } from '../notes/NoteScreen';
import { citationOpener } from '../screens/screens';
import type { Navigation } from '../shell/navigation';
import { Sidebar } from '../shell/Sidebar';
import type { Item, ProjectPage, ProjectRow } from './api';
import { projectBrief } from './brief';
import ProjectScreen from './ProjectScreen';
import { ProjectsScreen } from './ProjectsScreen';

/** A core in memory, behind the same commands as `knowledge.rs`. */
const core = vi.hoisted(() => ({
  calls: [] as { cmd: string; args: Record<string, unknown> }[],
  page: null as unknown,
}));

vi.mock('@tauri-apps/api/core', () => ({
  isTauri: () => true,
  invoke: vi.fn((cmd: string, args: Record<string, unknown> = {}) => {
    core.calls.push({ cmd, args });
    switch (cmd) {
      case 'get_project_page':
        return Promise.resolve(core.page);
      case 'update_project_details':
        return Promise.resolve('change-1');
      case 'merge_projects':
        return Promise.resolve('change-2');
      case 'undo_change':
        return Promise.resolve();
      default:
        return Promise.reject(new Error(`unexpected command ${cmd}`));
    }
  }),
}));

const commands = (cmd: string) => core.calls.filter((call) => call.cmd === cmd);

const NOV = (day: number) => Date.UTC(2026, 10, day, 10, 0);

const KICKOFF: SourceRow = {
  id: 'kickoff',
  kind: 'meeting',
  title: 'Atlas kickoff',
  occurredAt: NOV(12),
  updatedAt: NOV(12),
  preview: null,
  status: 'ready',
  durationMs: 40 * 60_000,
};
const ROLES: SourceRow = {
  id: 'roles',
  kind: 'note',
  title: 'Notes on roles',
  occurredAt: NOV(20),
  updatedAt: NOV(20),
  preview: null,
  status: null,
  durationMs: null,
};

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

function page(overrides: Partial<ProjectPage> = {}): ProjectPage {
  return {
    project: ATLAS,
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

function renderProject(props: Partial<Parameters<typeof ProjectScreen>[0]> = {}) {
  const handlers = {
    onNotice: vi.fn(),
    onChanged: vi.fn(),
    onOpenCitation: vi.fn(),
    onOpenSource: vi.fn(),
    onOpenProject: vi.fn(),
  };
  const user = userEvent.setup();
  render(
    <I18nProvider locale="en">
      <ProjectScreen
        projectId="atlas"
        revision={0}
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
});

describe('Project page', () => {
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
    const { user, onNotice, onChanged } = renderProject();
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
    expect(onChanged).toHaveBeenCalled();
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
    await waitFor(() => expect(onOpenProject).toHaveBeenCalledWith('hosting'));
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

  it('changes the icon and colour from the big icon', async () => {
    const { user, onChanged } = renderProject();
    await user.click(
      await screen.findByRole('button', { name: 'Change the icon and colour of Atlas' }),
    );
    await user.click(screen.getByRole('radio', { name: 'Amber' }));
    await waitFor(() => expect(onChanged).toHaveBeenCalled());
    expect(commands('update_project_details')[0]?.args).toEqual({
      id: 'atlas',
      name: null,
      icon: null,
      color: 'pc5',
    });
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
    core.page = page({
      overview: {
        writtenAt: NOV(27),
        sentences: [
          {
            text: 'Atlas is the customer portal.',
            citations: [
              {
                sourceId: 'kickoff',
                role: 'mentioned',
                atMs: 200_000,
                quote: 'the portal',
                charStart: null,
                charEnd: null,
              },
            ],
          },
        ],
      },
    });
    renderProject();
    expect(await screen.findByText('Atlas is the customer portal.')).toBeInTheDocument();
    expect(
      screen.getByRole('button', { name: 'Citation 1: Atlas kickoff · opens at 03:20' }),
    ).toBeInTheDocument();
    // The description gives way to the overview.
    expect(screen.queryByText('Customer portal with company SSO.')).not.toBeInTheDocument();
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
});

describe('Brief', () => {
  it('lists the items in force, the people and the numbered sources', () => {
    const t = createTranslate(createBundle('it'));
    const text = projectBrief(page(), {
      t,
      sourceName: (source) => source.title,
      day: (at) => (typeof at === 'string' ? at : new Date(at).toISOString().slice(0, 10)),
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
});
