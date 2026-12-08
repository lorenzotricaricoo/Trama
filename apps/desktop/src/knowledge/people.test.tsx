import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '../i18n/I18nProvider';
import type { SourceRow } from '../notes/api';
import type { Item, PersonPage } from './api';
import { localMidnight } from '../i18n/dates';
import PeopleScreen from './PeopleScreen';
import { changed, commands, fakeCore, unexpected } from '../test/core';
import { personRow, project, sourceRow } from '../test/fixtures';

/** A core in memory, behind the same commands as `knowledge.rs`. */
const core = {
  calls: [] as { cmd: string; args: Record<string, unknown> }[],
  people: [] as unknown[],
  pages: {} as Record<string, unknown>,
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
      case 'update_item':
        return Promise.resolve('change-4');
      case 'undo_change':
        return Promise.resolve();
      case 'save_person_markdown':
        return Promise.resolve(null);
      default:
        return unexpected(cmd);
    }
  },
  { listeners: core.handlers },
);

/** Announces a change of the knowledge, as the core does after a write. */
const NOV = (day: number) => new Date(2026, 10, day, 10, 0).getTime();

const meeting = (id: string, title: string, day: number): SourceRow =>
  sourceRow(NOV(day), { id, kind: 'meeting', title, durationMs: 30 * 60_000 });
const KICKOFF = meeting('kickoff', 'Atlas kickoff', 12);
const REVIEW = meeting('review', 'Hosting review', 20);

const GIULIA_PAGE: PersonPage = {
  person: { id: 'giulia', name: 'Giulia Rossi', role: 'Acme', isMe: false, aliases: ['Giuli'] },
  overview: {
    pageId: 'page-giulia',
    versionId: 'pv1',
    number: 1,
    versions: 1,
    writtenAt: NOV(20),
    language: 'en',
    model: 'strong',
    stale: true,
    sections: [
      {
        key: 'role',
        sentences: [
          {
            text: 'Giulia runs the infrastructure at Acme.',
            citations: [
              {
                sourceId: 'review',
                role: 'mentioned',
                atMs: 60_000,
                quote: 'Giulia moves the servers',
                charStart: null,
                charEnd: null,
                page: null,
              },
            ],
          },
        ],
      },
    ],
    sentences: [],
  },
  overviewVersions: null,
  overviewStatus: 'ready',
  projects: [
    project(NOV(1), { id: 'atlas', name: 'Atlas', icon: 'globe-hemisphere-west', color: 'pc2' }),
    project(NOV(1), { id: 'hosting', name: 'Hosting move', icon: 'cloud-arrow-up', color: 'pc2' }),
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
      confident: true,
    },
  ],
  lessCertainOpenActions: 0,
  lessCertainClosedActions: 0,
  mentions: [
    {
      sourceId: 'review',
      role: 'mentioned',
      atMs: 60_000,
      quote: 'Giulia moves the servers',
      charStart: null,
      charEnd: null,
      page: null,
    },
    {
      sourceId: 'kickoff',
      role: 'mentioned',
      atMs: 764_000,
      quote: 'Giulia has the keys',
      charStart: null,
      charEnd: null,
      page: null,
    },
  ],
  sources: [KICKOFF, REVIEW],
  meetings: 2,
  notes: [],
  history: 3,
};

GIULIA_PAGE.overview!.sentences = GIULIA_PAGE.overview!.sections.flatMap((s) => s.sentences);

const MARCO_PAGE: PersonPage = {
  ...GIULIA_PAGE,
  person: { id: 'marco', name: 'Marco Ferri', role: '', isMe: false, aliases: [] },
  overview: null,
  overviewStatus: 'empty',
  overviewVersions: null,
  projects: [],
  actions: [],
  mentions: [],
  sources: [],
  meetings: 0,
};

function renderPeople(personId?: string, focusItemId?: string) {
  const handlers = {
    onNotice: vi.fn(),
    onOpenPerson: vi.fn(),
    onOpenProject: vi.fn(),
    onOpenCitation: vi.fn(),
  };
  const user = userEvent.setup();
  render(
    <I18nProvider locale="en">
      <PeopleScreen personId={personId} focusItemId={focusItemId} {...handlers} />
    </I18nProvider>,
  );
  return { user, ...handlers };
}

beforeEach(() => {
  core.calls = [];
  core.people = [personRow('giulia', 'Giulia Rossi', 'Acme'), personRow('marco', 'Marco Ferri')];
  core.pages = { giulia: GIULIA_PAGE, marco: MARCO_PAGE };
  core.fails.clear();
});

describe('People: reads that follow the knowledge (#198)', () => {
  it('updates the open person when the curator finishes, keeping a fold open (#215)', async () => {
    const unsure = {
      ...GIULIA_PAGE.actions[0]!,
      id: 'u1',
      text: 'Maybe call Paolo',
      confident: false,
    };
    core.pages = {
      ...core.pages,
      giulia: { ...GIULIA_PAGE, actions: [...GIULIA_PAGE.actions, unsure] },
    };
    const { user } = renderPeople('giulia');
    const tile = (await screen.findByRole('heading', { name: /Actions/ })).closest('section')!;
    await user.click(within(tile).getByRole('button', { name: '1 more, less certain' }));
    expect(within(tile).getByText('Maybe call Paolo')).toBeInTheDocument();

    // The curator read a new meeting: a new action of hers, and an edit to her projects.
    core.pages = {
      ...core.pages,
      giulia: {
        ...GIULIA_PAGE,
        actions: [
          ...GIULIA_PAGE.actions,
          unsure,
          { ...GIULIA_PAGE.actions[0]!, id: 'a2', text: 'Book the review room' },
        ],
      },
    };
    const read = commands('get_person_page').length;
    changed(['items']);
    expect(await within(tile).findByText('Book the review room')).toBeInTheDocument();
    expect(commands('get_person_page')).toHaveLength(read + 1);
    // The fold stays open and the page stays on screen while it is read again.
    expect(within(tile).getByText('Maybe call Paolo')).toBeInTheDocument();
    expect(within(tile).getByRole('button', { name: 'Less certain · 1' })).toHaveAttribute(
      'aria-expanded',
      'true',
    );
  });

  it('does not read the person again for a change elsewhere', async () => {
    renderPeople('giulia');
    await screen.findByRole('heading', { level: 2, name: /Giulia Rossi/ });
    const read = commands('get_person_page').length;
    changed(['doubts']);
    changed(['trash']);
    await waitFor(() => expect(commands('get_person_page')).toHaveLength(read));
  });

  it('says the person could not be read, with Retry (FE-08)', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    core.fails.add('get_person_page');
    const { user } = renderPeople('giulia');
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent('Cannot open this person');
    expect(alert).toHaveTextContent('They could not be read just now.');

    core.fails.clear();
    await user.click(within(alert).getByRole('button', { name: 'Try again' }));
    expect(
      await screen.findByRole('heading', { level: 2, name: /Giulia Rossi/ }),
    ).toBeInTheDocument();
  });

  it('says the list could not be read, never that there is nobody (FE-08)', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    core.fails.add('list_people');
    const { user } = renderPeople();
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent('Couldn’t read the people.');
    expect(screen.queryByText(/where people come from/i)).toBeNull();

    core.fails.clear();
    await user.click(within(alert).getByRole('button', { name: 'Try again' }));
    expect(await screen.findByRole('option', { name: /Marco Ferri/ })).toBeInTheDocument();
  });

  it('keeps the note being written when the person is not read again, and after Try again', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    const { user } = renderPeople('giulia');
    await screen.findByRole('heading', { level: 2, name: /Giulia Rossi/ });
    await user.click(screen.getByRole('button', { name: 'Write' }));
    await user.type(screen.getByRole('textbox', { name: 'Note for the curator' }), 'She left Acme');

    core.fails.add('get_person_page');
    changed(['items']);
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent('Cannot open this person');
    expect(screen.queryByRole('textbox', { name: 'Note for the curator' })).toBeNull();

    core.fails.clear();
    await user.click(within(alert).getByRole('button', { name: 'Try again' }));
    expect(await screen.findByRole('textbox', { name: 'Note for the curator' })).toHaveValue(
      'She left Acme',
    );
  });

  it('keeps the list, the person and the note being written when the list is not read again', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    const { user } = renderPeople('giulia');
    await screen.findByRole('heading', { level: 2, name: /Giulia Rossi/ });
    await user.click(screen.getByRole('button', { name: 'Write' }));
    await user.type(screen.getByRole('textbox', { name: 'Note for the curator' }), 'She left Acme');

    core.fails.add('list_people');
    const lists = commands('list_people').length;
    changed(['people']);
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent(
      'Couldn’t read the people again: this list may be out of date.',
    );
    expect(commands('list_people')).toHaveLength(lists + 1);
    expect(screen.getByRole('option', { name: /Marco Ferri/ })).toBeInTheDocument();
    expect(screen.getByRole('heading', { level: 2, name: /Giulia Rossi/ })).toBeInTheDocument();
    expect(screen.getByRole('textbox', { name: 'Note for the curator' })).toHaveValue(
      'She left Acme',
    );

    core.fails.clear();
    core.people = [...core.people, personRow('anna', 'Anna Bianchi')];
    await user.click(within(alert).getByRole('button', { name: 'Try again' }));
    expect(await screen.findByRole('option', { name: /Anna Bianchi/ })).toBeInTheDocument();
    expect(screen.queryByRole('alert')).toBeNull();
    expect(screen.getByRole('textbox', { name: 'Note for the curator' })).toHaveValue(
      'She left Acme',
    );
  });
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

  it('folds their less certain actions under the confident ones (ADR 0010)', async () => {
    const unsure = (id: string, text: string) => ({
      ...GIULIA_PAGE.actions[0]!,
      id,
      text,
      confident: false,
    });
    core.pages = {
      ...core.pages,
      giulia: {
        ...GIULIA_PAGE,
        actions: [
          ...GIULIA_PAGE.actions,
          unsure('u1', 'Maybe call Paolo'),
          unsure('u2', 'Maybe book'),
        ],
      },
    };
    const { user } = renderPeople();
    const tile = (await screen.findByRole('heading', { name: /Actions/ })).closest('section')!;
    expect(within(tile).getByText('1 open')).toBeInTheDocument();
    expect(within(tile).queryByText('Maybe call Paolo')).not.toBeInTheDocument();
    await user.click(within(tile).getByRole('button', { name: '2 more, less certain' }));
    expect(within(tile).getByText('Maybe call Paolo').closest('li')).toHaveAttribute('data-unsure');
    expect(within(tile).getByRole('button', { name: 'Less certain · 2' })).toHaveAttribute(
      'aria-expanded',
      'true',
    );
  });

  it('opens their actions when none is confident, and counts them beside the header (#336)', async () => {
    const unsure = (id: string, text: string) => ({
      ...GIULIA_PAGE.actions[0]!,
      id,
      text,
      confident: false,
    });
    core.pages = {
      ...core.pages,
      giulia: {
        ...GIULIA_PAGE,
        actions: [unsure('u1', 'Maybe call Paolo'), unsure('u2', 'Maybe book')],
        lessCertainOpenActions: 2,
      },
    };
    const { user } = renderPeople();
    const tile = (await screen.findByRole('heading', { name: /Actions/ })).closest('section')!;
    expect(within(tile).getByText('Maybe call Paolo').closest('li')).toHaveAttribute('data-unsure');
    const heading = within(tile).getByRole('button', { name: 'Less certain · 2' });
    expect(heading).toHaveAttribute('aria-expanded', 'true');
    // Under the header's count and beside the tile's.
    expect(screen.getAllByText('+2 less certain')).toHaveLength(2);
    expect(within(tile).getByText('+2 less certain')).toBeInTheDocument();
    await user.click(heading);
    expect(within(tile).queryByText('Maybe call Paolo')).not.toBeInTheDocument();
  });

  it('counts her open and closed less certain actions in the tile, as its fold row does (#336)', async () => {
    const unsure = (id: string, state: 'open' | 'done') => ({
      ...GIULIA_PAGE.actions[0]!,
      id,
      text: `Maybe ${id}`,
      state,
      confident: false,
    });
    core.pages = {
      ...core.pages,
      giulia: {
        ...GIULIA_PAGE,
        actions: [...GIULIA_PAGE.actions, unsure('u1', 'open'), unsure('u2', 'done')],
        lessCertainOpenActions: 1,
        lessCertainClosedActions: 1,
      },
    };
    renderPeople();
    const tile = (await screen.findByRole('heading', { name: /Actions/ })).closest('section')!;
    expect(within(tile).getByText('+2 less certain')).toBeInTheDocument();
    expect(within(tile).getByRole('button', { name: '2 more, less certain' })).toBeInTheDocument();
    // The header counts open actions only.
    expect(screen.getByText('+1 less certain')).toBeInTheDocument();
  });

  it('says nothing of less certain actions when she has none (#336)', async () => {
    renderPeople();
    await screen.findByRole('heading', { name: /Actions/ });
    expect(screen.queryByText(/less certain/)).not.toBeInTheDocument();
  });

  it('opens the fold of a less certain action the search found (ADR 0010)', async () => {
    core.pages = {
      ...core.pages,
      giulia: {
        ...GIULIA_PAGE,
        actions: [
          ...GIULIA_PAGE.actions,
          { ...GIULIA_PAGE.actions[0]!, id: 'u1', text: 'Maybe call Paolo', confident: false },
        ],
      },
    };
    renderPeople('giulia', 'u1');
    const tile = (await screen.findByRole('heading', { name: /Actions/ })).closest('section')!;
    expect(await within(tile).findByText('Maybe call Paolo')).toBeInTheDocument();
    expect(within(tile).getByRole('button', { name: 'Less certain · 1' })).toHaveAttribute(
      'aria-expanded',
      'true',
    );
  });

  it('orders her open actions by due date, says which are late, and folds the closed (#356)', async () => {
    const day = (days: number) => {
      const date = new Date(localMidnight(Date.now(), days));
      const two = (n: number) => String(n).padStart(2, '0');
      return `${date.getFullYear()}-${two(date.getMonth() + 1)}-${two(date.getDate())}`;
    };
    const action = (id: string, text: string, more: Partial<Item>): Item => ({
      ...GIULIA_PAGE.actions[0]!,
      id,
      text,
      ...more,
    });
    core.pages = {
      ...core.pages,
      giulia: {
        ...GIULIA_PAGE,
        actions: [
          action('n1', 'Write the minutes', { dueOn: null }),
          action('l1', 'Book the venue', { dueOn: day(4), projectId: 'hosting' }),
          action('c1', 'Send the agenda', { state: 'done', closedBy: 'curator' }),
          action('o1', 'Pay the invoice', { dueOn: day(-2) }),
          action('t1', 'Call the supplier', { dueOn: day(0), projectId: 'hosting' }),
        ],
      },
    };
    const { user } = renderPeople();
    const tile = (await screen.findByRole('heading', { name: /Actions/ })).closest('section')!;
    const texts = () => [...tile.querySelectorAll('.pj-act-text')].map((node) => node.textContent);
    expect(texts()).toEqual([
      'Pay the invoice',
      'Call the supplier',
      'Book the venue',
      'Write the minutes',
    ]);
    const row = (text: string) => within(tile).getByText(text).closest('li')!;
    expect(within(row('Pay the invoice')).getByText(/^Overdue · /)).toBeInTheDocument();
    expect(within(row('Call the supplier')).getByText('Due today')).toBeInTheDocument();
    // Each still says its project.
    expect(
      within(row('Call the supplier')).getByRole('button', { name: /Hosting move/ }),
    ).toBeInTheDocument();

    const fold = within(tile).getByRole('button', { name: '1 closed' });
    expect(fold).toHaveAttribute('aria-expanded', 'false');
    expect(within(tile).queryByText('Send the agenda')).not.toBeInTheDocument();
    await user.click(fold);
    expect(within(tile).getByText('Send the agenda')).toBeInTheDocument();
    expect(within(tile).getByRole('button', { name: 'Closed · 1' })).toHaveAttribute(
      'aria-expanded',
      'true',
    );
  });

  it('shows a mention without its Markdown marks', async () => {
    const NOTE: SourceRow = { ...KICKOFF, id: 'memo', kind: 'note', title: 'Memo' };
    const stored = '* **Giulia** moves the [servers](https://x.test)';
    const speech = 'Giulia said 2 * 3 * 4, snake_case_name, # 5, [sic], a > b\n- one\n1. two';
    const note = { sourceId: 'memo', role: 'mentioned' as const, atMs: null, quote: stored };
    const said = { sourceId: 'review', role: 'mentioned' as const, atMs: 60_000, quote: speech };
    core.pages = {
      ...core.pages,
      giulia: {
        ...GIULIA_PAGE,
        mentions: [
          { ...note, charStart: 0, charEnd: stored.length },
          { ...said, charStart: null, charEnd: null },
        ],
        sources: [NOTE, REVIEW],
      },
    };
    const { user, onOpenCitation } = renderPeople('giulia');
    const plain = await screen.findByText('Giulia moves the servers');
    // A meeting's quote is speech: nothing in it is Markdown, so nothing is dropped.
    const spoken = screen.getByText((_, el) => el?.tagName === 'Q' && el.textContent === speech);
    expect(spoken).toBeInTheDocument();
    // Opening the passage still uses the stored quote, not the displayed one.
    await user.click(within(plain.closest('li') as HTMLElement).getByRole('button'));
    expect(onOpenCitation).toHaveBeenCalledWith(expect.objectContaining({ quote: stored }), NOTE);
  });

  it('shows the overview of a person below their projects, cited', async () => {
    const { user, onOpenCitation } = renderPeople('giulia');
    const overview = await screen.findByRole('region', { name: 'Overview' });
    expect(
      within(overview).getByText('Giulia runs the infrastructure at Acme.'),
    ).toBeInTheDocument();
    expect(within(overview).getByText('being updated with the latest sources')).toBeInTheDocument();
    expect(within(overview).getByRole('button', { name: '1 version' })).toBeInTheDocument();
    await user.click(
      within(overview).getByRole('button', { name: 'Citation 2: Hosting review · opens at 01:00' }),
    );
    expect(onOpenCitation).toHaveBeenCalledWith(
      expect.objectContaining({ sourceId: 'review', atMs: 60_000 }),
      REVIEW,
    );
    // The overview comes after the projects, before the actions.
    const projects = screen.getByRole('group', { name: 'Projects' });
    expect(
      projects.compareDocumentPosition(overview) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
  });

  it('explains an empty overview', async () => {
    renderPeople('marco');
    expect(
      await screen.findByText(/the curator writes one once the sources mention this person/),
    ).toBeInTheDocument();
  });

  it('reaches the earlier versions of a person with nothing left to say', async () => {
    core.pages.marco = {
      ...MARCO_PAGE,
      overviewVersions: { pageId: 'page-marco', versionId: 'v3', versions: 3 },
    };
    renderPeople('marco');
    expect(await screen.findByText(/Nothing left to say for now/)).toBeInTheDocument();
    expect(screen.getByRole('button', { name: '3 versions' })).toBeInTheDocument();
    expect(screen.queryByText(/No overview yet/)).not.toBeInTheDocument();
  });

  it('shows no overview on the page of the user', async () => {
    core.people = [{ ...personRow('me', 'Lia'), isMe: true }];
    core.pages = {
      me: { ...MARCO_PAGE, person: { id: 'me', name: 'Lia', role: '', isMe: true, aliases: [] } },
    };
    renderPeople('me');
    expect(await screen.findByRole('heading', { level: 2, name: /Lia/ })).toBeInTheDocument();
    expect(screen.queryByRole('region', { name: 'Overview' })).not.toBeInTheDocument();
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

  it('gives one of her actions to someone else from its menu (#386)', async () => {
    const { user, onNotice } = renderPeople('giulia');
    const row = (await screen.findByText('Send the test keys')).closest('li')!;
    await user.click(within(row).getByRole('button', { name: 'More on “Send the test keys”' }));
    await user.click(screen.getByRole('menuitem', { name: 'Owner…' }));
    const dialog = screen.getByRole('dialog', { name: 'Who owns “Send the test keys”?' });
    await user.click(await within(dialog).findByRole('option', { name: /Marco Ferri/ }));
    await waitFor(() =>
      expect(commands('update_item')[0]?.args).toEqual({
        id: 'a1',
        correction: { field: 'owner', id: 'marco' },
      }),
    );
    expect(onNotice).toHaveBeenCalledWith(
      'Now Marco Ferri’s',
      expect.objectContaining({ label: 'Undo' }),
    );
  });

  it('saves the page as Markdown, and says nothing when the panel is cancelled', async () => {
    const { user, onNotice } = renderPeople('giulia');
    await user.click(await screen.findByRole('button', { name: 'More actions' }));
    await user.click(screen.getByRole('menuitem', { name: 'Save as Markdown…' }));
    await waitFor(() =>
      expect(commands('save_person_markdown')[0]?.args).toEqual({
        id: 'giulia',
        title: 'Save as Markdown',
        filter: 'Markdown',
      }),
    );
    expect(onNotice).not.toHaveBeenCalled();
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
    await waitFor(() => expect(onOpenPerson).toHaveBeenCalledWith('giulia', 'marco'));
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
