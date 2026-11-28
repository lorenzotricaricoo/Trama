import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '../i18n/I18nProvider';
import type { SourceRow } from '../notes/api';
import type { PersonPage, PersonRow, Project } from './api';
import PeopleScreen from './PeopleScreen';

/** A core in memory, behind the same commands as `knowledge.rs`. */
const core = vi.hoisted(() => ({
  calls: [] as { cmd: string; args: Record<string, unknown> }[],
  people: [] as unknown[],
  pages: {} as Record<string, unknown>,
}));

vi.mock('@tauri-apps/api/core', () => ({
  isTauri: () => true,
  invoke: vi.fn((cmd: string, args: Record<string, unknown> = {}) => {
    core.calls.push({ cmd, args });
    switch (cmd) {
      case 'list_people':
        return Promise.resolve(core.people);
      case 'get_person_page':
        return Promise.resolve(core.pages[args.id as string]);
      case 'update_person_details':
        return Promise.resolve('change-1');
      case 'add_person_name':
        return Promise.resolve('change-2');
      case 'merge_people':
        return Promise.resolve('change-3');
      case 'undo_change':
        return Promise.resolve();
      default:
        return Promise.reject(new Error(`unexpected command ${cmd}`));
    }
  }),
}));

const commands = (cmd: string) => core.calls.filter((call) => call.cmd === cmd);

const NOV = (day: number) => Date.UTC(2026, 10, day, 10, 0);

const meeting = (id: string, title: string, day: number): SourceRow => ({
  id,
  kind: 'meeting',
  title,
  occurredAt: NOV(day),
  updatedAt: NOV(day),
  preview: null,
  status: 'ready',
  durationMs: 30 * 60_000,
});
const KICKOFF = meeting('kickoff', 'Atlas kickoff', 12);
const REVIEW = meeting('review', 'Hosting review', 20);

const project = (id: string, name: string, icon: string): Project => ({
  id,
  name,
  description: '',
  icon,
  color: 'pc2',
  aliases: [],
  archived: false,
  createdAt: NOV(1),
  updatedAt: NOV(1),
});

const row = (id: string, name: string, role = ''): PersonRow => ({
  id,
  name,
  role,
  isMe: false,
  aliases: [],
  openActions: 0,
  mentions: 0,
});

const GIULIA_PAGE: PersonPage = {
  person: { id: 'giulia', name: 'Giulia Rossi', role: 'Acme', isMe: false, aliases: ['Giuli'] },
  projects: [
    project('atlas', 'Atlas', 'globe-hemisphere-west'),
    project('hosting', 'Hosting move', 'cloud-arrow-up'),
  ],
  actions: [
    {
      id: 'a1',
      kind: 'action',
      text: 'Send the test keys',
      state: 'open',
      projectId: 'atlas',
      ownerId: 'giulia',
      dueOn: null,
      decidedOn: null,
      closedBy: null,
      createdAt: NOV(12),
      citations: [],
    },
  ],
  mentions: [
    {
      sourceId: 'review',
      role: 'mentioned',
      atMs: 60_000,
      quote: 'Giulia moves the servers',
      charStart: null,
      charEnd: null,
    },
    {
      sourceId: 'kickoff',
      role: 'mentioned',
      atMs: 764_000,
      quote: 'Giulia has the keys',
      charStart: null,
      charEnd: null,
    },
  ],
  sources: [KICKOFF, REVIEW],
  meetings: 2,
  notes: [],
  history: 3,
};

const MARCO_PAGE: PersonPage = {
  ...GIULIA_PAGE,
  person: { id: 'marco', name: 'Marco Ferri', role: '', isMe: false, aliases: [] },
  projects: [],
  actions: [],
  mentions: [],
  sources: [],
  meetings: 0,
};

function renderPeople(personId?: string) {
  const handlers = {
    onNotice: vi.fn(),
    onOpenPerson: vi.fn(),
    onOpenProject: vi.fn(),
    onOpenCitation: vi.fn(),
  };
  const user = userEvent.setup();
  render(
    <I18nProvider locale="en">
      <PeopleScreen personId={personId} {...handlers} />
    </I18nProvider>,
  );
  return { user, ...handlers };
}

beforeEach(() => {
  core.calls = [];
  core.people = [row('giulia', 'Giulia Rossi', 'Acme'), row('marco', 'Marco Ferri')];
  core.pages = { giulia: GIULIA_PAGE, marco: MARCO_PAGE };
});

describe('People', () => {
  it('shows the first person with both projects and both mentions', async () => {
    const { user, onOpenProject } = renderPeople();
    expect(
      await screen.findByRole('heading', { level: 2, name: /Giulia Rossi/ }),
    ).toBeInTheDocument();
    expect(screen.getByRole('option', { name: /Giulia Rossi/ })).toHaveAttribute(
      'aria-selected',
      'true',
    );
    expect(screen.getByText('Also called Giuli')).toBeInTheDocument();
    expect(screen.getByText('meetings together')).toBeInTheDocument();

    const projects = screen.getByRole('group', { name: 'Projects' });
    expect(within(projects).getByRole('button', { name: 'Atlas' })).toBeInTheDocument();
    await user.click(within(projects).getByRole('button', { name: 'Hosting move' }));
    expect(onOpenProject).toHaveBeenCalledWith('hosting');

    expect(screen.getByText('Giulia moves the servers')).toBeInTheDocument();
    expect(screen.getByText('Giulia has the keys')).toBeInTheDocument();
    expect(screen.getByText('Send the test keys')).toBeInTheDocument();
  });

  it('opens a mention at its minute', async () => {
    const { user, onOpenCitation } = renderPeople('giulia');
    await user.click(await screen.findByRole('button', { name: 'Open Atlas kickoff at 12:44' }));
    expect(onOpenCitation).toHaveBeenCalledWith(
      expect.objectContaining({ sourceId: 'kickoff', atMs: 764_000 }),
      KICKOFF,
    );
  });

  it('picks another person from the list', async () => {
    const { user, onOpenPerson } = renderPeople('giulia');
    await user.click(await screen.findByRole('option', { name: /Marco Ferri/ }));
    expect(onOpenPerson).toHaveBeenCalledWith('marco');
  });

  it('renames a person with an Undo in the notice', async () => {
    const { user, onNotice } = renderPeople('giulia');
    await user.click(await screen.findByRole('button', { name: 'Giulia Rossi' }));
    const field = screen.getByRole('textbox', { name: 'Name of the person' });
    await user.clear(field);
    await user.type(field, 'Giulia Bassi{Enter}');
    await waitFor(() => expect(onNotice).toHaveBeenCalled());
    expect(commands('update_person_details')[0]?.args).toEqual({
      id: 'giulia',
      name: 'Giulia Bassi',
      role: null,
    });
    const [text, action] = onNotice.mock.calls[0] as [string, { label: string; run: () => void }];
    expect(text).toBe('Renamed “Giulia Bassi”');
    action.run();
    await waitFor(() => expect(commands('undo_change')[0]?.args).toEqual({ changeId: 'change-1' }));
  });

  it('adds another name', async () => {
    const { user, onNotice } = renderPeople('giulia');
    await user.click(await screen.findByRole('button', { name: 'More actions' }));
    await user.click(screen.getByRole('menuitem', { name: 'Add another name…' }));
    const dialog = screen.getByRole('dialog', { name: 'Another name for Giulia Rossi' });
    const add = within(dialog).getByRole('button', { name: 'Add' });
    expect(add).toBeDisabled();
    await user.type(within(dialog).getByRole('textbox', { name: 'Name' }), 'G. Rossi');
    await user.click(add);
    await waitFor(() => expect(onNotice).toHaveBeenCalled());
    expect(commands('add_person_name')[0]?.args).toEqual({ id: 'giulia', alias: 'G. Rossi' });
    expect(onNotice.mock.calls[0]?.[0]).toBe('“G. Rossi” added to the names of Giulia Rossi');
  });

  it('merges a person into another one', async () => {
    const { user, onNotice, onOpenPerson } = renderPeople('marco');
    await user.click(await screen.findByRole('button', { name: 'More actions' }));
    await user.click(screen.getByRole('menuitem', { name: 'Merge into another person…' }));
    const dialog = screen.getByRole('dialog', { name: 'Merge “Marco Ferri” into another person' });
    await user.click(within(dialog).getByRole('button', { name: /Into/ }));
    await user.click(screen.getByRole('option', { name: 'Giulia Rossi' }));
    await user.click(within(dialog).getByRole('button', { name: 'Merge' }));
    await waitFor(() => expect(onOpenPerson).toHaveBeenCalledWith('giulia'));
    expect(commands('merge_people')[0]?.args).toEqual({ id: 'marco', into: 'giulia' });
    expect(onNotice.mock.calls[0]?.[0]).toBe('“Marco Ferri” merged into “Giulia Rossi”');
  });

  it('explains where people come from when there are none', async () => {
    core.people = [];
    render(
      <I18nProvider locale="it">
        <PeopleScreen
          personId={undefined}
          onNotice={vi.fn()}
          onOpenPerson={vi.fn()}
          onOpenProject={vi.fn()}
          onOpenCitation={vi.fn()}
        />
      </I18nProvider>,
    );
    expect(await screen.findByRole('heading', { name: 'Ancora nessuno' })).toBeInTheDocument();
  });
});
