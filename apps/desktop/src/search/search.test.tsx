import { act, render, renderHook, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '../i18n/I18nProvider';
import type { Item, Person, Project } from '../knowledge/api';
import { ITEM_FOCUS_MS, useItemFocus } from '../knowledge/useItemFocus';
import type { SourceRow, SourceSearch } from '../notes/api';
import { itemOpener } from '../screens/screens';
import { CommandBar, type CommandBarState } from '../shell/CommandBar';
import { useNavigation, type Navigation } from '../shell/navigation';
import type { ItemHit, KnowledgeResults } from './api';
import { commands, fakeCore, unexpected } from '../test/core';

/** A core in memory, behind the same commands as `search.rs` and `notes.rs`. */
const core = {
  calls: [] as { cmd: string; args: Record<string, unknown> }[],
  knowledge: { projects: [], people: [], items: [], matched: 'all' } as KnowledgeResults,
  sources: { results: [], matched: 'all' } as SourceSearch,
};

vi.mock('@tauri-apps/api/core', () => import('../test/core').then((m) => m.coreModule));

fakeCore(core, (cmd) => {
  switch (cmd) {
    case 'search_sources':
      return Promise.resolve(core.sources);
    case 'search_knowledge':
      return Promise.resolve(core.knowledge);
    default:
      return unexpected(cmd);
  }
});

const NOW = new Date(2026, 10, 20, 10, 0).getTime();

const ATLAS: Project = {
  id: 'atlas',
  name: 'Atlas',
  description: '',
  icon: 'rocket-launch',
  color: 'pc2',
  aliases: ['ATL'],
  archived: false,
  createdAt: NOW,
  updatedAt: NOW,
};

const GIULIA: Person = {
  id: 'giulia',
  name: 'Giulia Ricci',
  role: 'Product, client side',
  isMe: false,
  aliases: ['Gigi'],
};

function item(overrides: Partial<Item> & Pick<Item, 'id' | 'kind' | 'text'>): Item {
  return {
    state: overrides.kind === 'decision' || overrides.kind === 'requirement' ? 'active' : 'open',
    projectId: null,
    ownerId: null,
    dueOn: null,
    decidedOn: null,
    closedBy: null,
    createdAt: NOW,
    citations: [],
    confident: true,
    ...overrides,
  };
}

const DECISION: ItemHit = {
  item: item({ id: 'd1', kind: 'decision', text: 'Giulia signs off the launch plan' }),
  excerpt: '\u0002Giulia\u0003 signs off the launch plan',
  project: ATLAS,
  opens: { page: 'project', id: 'atlas' },
};

function bar(): CommandBarState {
  return {
    state: 'open',
    isOpen: true,
    open: vi.fn(),
    close: vi.fn(),
    toggle: vi.fn(),
    closed: vi.fn(),
  };
}

beforeEach(() => {
  core.calls.length = 0;
  core.knowledge = {
    projects: [{ project: ATLAS, field: 'alias', excerpt: '\u0002ATL\u0003' }],
    people: [{ person: GIULIA, field: 'name', excerpt: '\u0002Giul\u0003ia Ricci' }],
    items: [DECISION],
    matched: 'all',
  };
  core.sources = { results: [], matched: 'all' };
});

function showBar(locale: 'en' | 'it' = 'en') {
  const user = userEvent.setup();
  const handlers = {
    onOpenSource: vi.fn(),
    onOpenProject: vi.fn(),
    onOpenPerson: vi.fn(),
    onOpenItem: vi.fn(),
  };
  const state = bar();
  render(
    <I18nProvider locale={locale}>
      <CommandBar bar={state} commands={[]} {...handlers} />
    </I18nProvider>,
  );
  return { user, state, ...handlers };
}

describe('Command bar: projects, people and items', () => {
  it('opens the page of a person typed by name', async () => {
    const { user, state, onOpenPerson } = showBar();
    await user.type(screen.getByRole('textbox', { name: 'Search or type a command' }), 'giul');
    const person = await screen.findByRole('menuitem', { name: /Giulia Ricci/ });
    expect(person).toHaveTextContent('Product, client side');
    expect(within(person).getByText('Giul').tagName).toBe('MARK');
    expect(commands('search_knowledge').at(-1)?.args).toEqual({ query: 'giul', limit: 5 });

    // People come right after the projects, before the items and the sources.
    await user.keyboard('{ArrowDown}{Enter}');
    expect(onOpenPerson).toHaveBeenCalledWith('giulia');
    expect(state.close).toHaveBeenCalled();
  });

  it('groups the results by kind, with the other name that matched', async () => {
    const { user, onOpenProject, onOpenItem } = showBar();
    await user.type(screen.getByRole('textbox', { name: 'Search or type a command' }), 'atl');
    const project = await screen.findByRole('menuitem', { name: /Atlas, also called ATL/ });
    expect(project).toHaveTextContent('Project');
    const groups = screen.getAllByRole('group');
    expect(groups).toEqual([
      screen.getByRole('group', { name: 'Projects' }),
      screen.getByRole('group', { name: 'People' }),
      screen.getByRole('group', { name: 'Found by the curator' }),
    ]);
    const decision = screen.getByRole('menuitem', { name: /^Decision: Giulia signs off/ });
    expect(decision).toHaveTextContent('Decision · Atlas');

    await user.click(decision);
    expect(onOpenItem).toHaveBeenCalledWith(DECISION);
    expect(onOpenProject).not.toHaveBeenCalled();
  });

  it('marks a less certain item, as its list does (ADR 0010)', async () => {
    core.knowledge = {
      projects: [],
      people: [],
      matched: 'all',
      items: [
        DECISION,
        {
          ...DECISION,
          item: item({ id: 'u1', kind: 'action', text: 'Giulia maybe calls', confident: false }),
          excerpt: '\u0002Giulia\u0003 maybe calls',
        },
      ],
    };
    const { user } = showBar();
    await user.type(screen.getByRole('textbox', { name: 'Search or type a command' }), 'giulia');
    const unsure = await screen.findByRole('menuitem', { name: /Giulia maybe calls/ });
    expect(unsure).toHaveAccessibleName('Action: Giulia maybe calls, Atlas, less certain');
    expect(unsure).toHaveTextContent('Action · Atlas · less certain');
    expect(unsure).toHaveAttribute('data-unsure');
    const sure = screen.getByRole('menuitem', { name: /signs off/ });
    expect(sure).not.toHaveTextContent('less certain');
  });

  it('opens a project from its result', async () => {
    const { user, onOpenProject } = showBar();
    await user.type(screen.getByRole('textbox', { name: 'Search or type a command' }), 'atl');
    await user.click(await screen.findByRole('menuitem', { name: /^Atlas,/ }));
    expect(onOpenProject).toHaveBeenCalledWith('atlas');
  });

  it('speaks Italian', async () => {
    const { user } = showBar('it');
    await user.type(screen.getByRole('textbox', { name: 'Cerca o scrivi un comando' }), 'atl');
    expect(
      await screen.findByRole('menuitem', { name: /Atlas, detto anche ATL/ }),
    ).toBeInTheDocument();
    expect(screen.getByRole('group', { name: 'Ricavato dal curatore' })).toBeInTheDocument();
    expect(screen.getByRole('menuitem', { name: /^Decisione:/ })).toBeInTheDocument();
  });
});

describe('Command bar: results for some of the words', () => {
  const MEETING: SourceRow = {
    id: 'm1',
    kind: 'meeting',
    title: 'Roadmap sync',
    occurredAt: NOW,
    updatedAt: NOW,
    preview: null,
    status: 'ready',
    durationMs: 60_000,
    trashBlocked: null,
  };

  it('says so in one quiet line, and marks a hit in the summary', async () => {
    core.knowledge = { projects: [], people: [], items: [DECISION], matched: 'some' };
    core.sources = {
      matched: 'some',
      results: [
        {
          source: MEETING,
          hits: [{ kind: 'summary', excerpt: 'The \u0002launch\u0003 plan', atMs: 30_000 }],
        },
      ],
    };
    const { user, onOpenSource } = showBar();
    await user.type(
      screen.getByRole('textbox', { name: 'Search or type a command' }),
      'who signs the launch',
    );
    const meeting = await screen.findByRole('menuitem', { name: /Roadmap sync/ });
    expect(screen.getByRole('status')).toHaveTextContent('Results for some of your words.');
    expect(within(meeting).getByText('In the summary')).toBeInTheDocument();
    expect(meeting).toHaveTextContent('00:30');
    await user.click(meeting);
    expect(onOpenSource).toHaveBeenCalledWith(MEETING, 30_000);
  });

  it('says nothing when every word was found', async () => {
    const { user } = showBar('it');
    await user.type(screen.getByRole('textbox', { name: 'Cerca o scrivi un comando' }), 'atl');
    await screen.findByRole('menuitem', { name: /Atlas, detto anche ATL/ });
    expect(screen.queryByText('Risultati per alcune delle parole cercate.')).toBeNull();
  });

  it('speaks Italian', async () => {
    core.knowledge = { projects: [], people: [], items: [DECISION], matched: 'some' };
    core.sources = {
      matched: 'all',
      results: [
        {
          source: MEETING,
          hits: [{ kind: 'summary', excerpt: 'Il \u0002lancio\u0003', atMs: null }],
        },
      ],
    };
    const { user } = showBar('it');
    await user.type(
      screen.getByRole('textbox', { name: 'Cerca o scrivi un comando' }),
      'chi firma il lancio',
    );
    const meeting = await screen.findByRole('menuitem', { name: /Roadmap sync/ });
    expect(screen.getByRole('status')).toHaveTextContent(
      'Risultati per alcune delle parole cercate.',
    );
    expect(within(meeting).getByText('Nel riassunto')).toBeInTheDocument();
  });
});

describe('Opening an item found', () => {
  function navigation(): Navigation {
    return { navigate: vi.fn() } as unknown as Navigation;
  }

  it('shows it on its project page, its owner page, or at its quote', () => {
    const nav = navigation();
    const openCitation = vi.fn();
    const open = itemOpener(nav, openCitation);

    open(DECISION);
    expect(nav.navigate).toHaveBeenLastCalledWith('project', 'atlas', { itemId: 'd1' });

    const action = item({ id: 'a1', kind: 'action', text: 'Send the quote' });
    open({ item: action, excerpt: '', project: null, opens: { page: 'person', id: 'giulia' } });
    expect(nav.navigate).toHaveBeenLastCalledWith('people', 'giulia', { itemId: 'a1' });

    const source: SourceRow = {
      id: 'n1',
      kind: 'note',
      title: 'Ideas',
      occurredAt: NOW,
      updatedAt: NOW,
      preview: null,
      status: null,
      durationMs: null,
      trashBlocked: null,
    };
    const citation = {
      sourceId: 'n1',
      role: 'opened' as const,
      atMs: null,
      quote: 'the quote',
      charStart: 4,
      charEnd: 13,
      page: null,
    };
    open({ item: action, excerpt: '', project: null, opens: { page: 'source', source, citation } });
    expect(openCitation).toHaveBeenCalledWith(citation, source);
  });

  it('remembers the item in the navigation of a project or person page', () => {
    const { result } = renderHook(() => useNavigation());
    act(() => result.current.navigate('project', 'atlas', { itemId: 'd1' }));
    expect(result.current.projectId).toBe('atlas');
    expect(result.current.focusItemId).toBe('d1');
    expect(result.current.notePassage).toBeUndefined();
    act(() => result.current.navigate('people', 'giulia', { itemId: 'a1' }));
    expect(result.current.personId).toBe('giulia');
    expect(result.current.focusItemId).toBe('a1');
    act(() => result.current.navigate('project', 'atlas'));
    expect(result.current.focusItemId).toBeUndefined();
    act(() => result.current.navigate('note', 'n1', { quote: 'q', start: 0, end: 1 }));
    expect(result.current.notePassage).toEqual({ quote: 'q', start: 0, end: 1 });
    expect(result.current.focusItemId).toBeUndefined();
  });

  it('highlights the row of the item and moves the focus to it', () => {
    vi.useFakeTimers();
    try {
      function Page({ ready }: { ready: boolean }) {
        useItemFocus('d1', ready);
        return (
          <ul>
            <li data-item="d0">Other</li>
            <li data-item="d1">Found</li>
          </ul>
        );
      }
      const { rerender } = render(<Page ready={false} />);
      const row = screen.getByText('Found');
      expect(row).not.toHaveAttribute('data-found');
      rerender(<Page ready />);
      expect(row).toHaveAttribute('data-found');
      expect(row).toHaveFocus();
      expect(screen.getByText('Other')).not.toHaveAttribute('data-found');
      act(() => vi.advanceTimersByTime(ITEM_FOCUS_MS));
      expect(row).not.toHaveAttribute('data-found');
    } finally {
      vi.useRealTimers();
    }
  });
});
