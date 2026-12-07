import { act, cleanup, screen, within } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { localMidnight } from '../i18n/dates';
import type { Item } from './api';
import { core, isoDay, item, ME, page, renderProject } from './projects.fixtures';

// Not the shared `eventModule`: the page reads again when a test announces a change.
vi.mock('@tauri-apps/api/event', () => ({
  listen: async (name: string, handler: typeof core.knowledge) => {
    if (name === 'knowledge') core.knowledge = handler;
    return () => {
      if (core.knowledge === handler) core.knowledge = undefined;
    };
  },
}));

vi.mock('@tauri-apps/api/core', () => import('../test/core').then((m) => m.coreModule));

beforeEach(() => {
  core.calls = [];
  core.page = page();
  core.pageFails = null;
  core.hold = null;
  core.projects = [];
  core.me = ME;
});

/** A calendar day `days` from the user's today, as a due date. */
const due = (days: number) => isoDay(localMidnight(Date.now(), days));

const action = (id: string, text: string, overrides: Partial<Item> = {}) =>
  item({ id, kind: 'action', text, ...overrides });

const GIULIA = { id: 'giulia', name: 'Giulia Rossi', role: 'Acme', isMe: false, aliases: [] };
const PAOLO = { id: 'paolo', name: 'Paolo Conti', role: '', isMe: false, aliases: [] };

/** Actions of every kind: late, today, later, with no date, closed; owned by three people. */
const ACTIONS = [
  action('n1', 'Write the minutes', { ownerId: 'giulia' }),
  action('l1', 'Book the venue', { ownerId: 'paolo', dueOn: due(9) }),
  action('c1', 'Send the agenda', { ownerId: 'me', state: 'done', closedBy: 'user' }),
  action('o1', 'Renew the certificate', { ownerId: 'me', dueOn: due(-3) }),
  action('t1', 'Call the supplier', { ownerId: 'giulia', dueOn: due(0) }),
  action('c2', 'Draft the plan', { ownerId: 'giulia', state: 'dropped' }),
  action('o2', 'Pay the invoice', { ownerId: 'giulia', dueOn: due(-10) }),
];

function withActions(actions: readonly Item[] = ACTIONS, others: readonly Item[] = []) {
  core.page = page({ items: [...actions, ...others], people: [GIULIA, PAOLO] });
}

async function actionsTile() {
  return (await screen.findByRole('heading', { name: /^Actions/ })).closest('section')!;
}

/** The texts of the actions shown in a tile, top to bottom. */
const shown = (tile: HTMLElement) =>
  [...tile.querySelectorAll('.pj-act-text')].map((node) => node.textContent);

describe('Actions by due date (#356)', () => {
  it('lists the open actions by due date, those without one last, the closed folded', async () => {
    withActions();
    renderProject();
    const tile = await actionsTile();
    expect(shown(tile)).toEqual([
      'Pay the invoice',
      'Renew the certificate',
      'Call the supplier',
      'Book the venue',
      'Write the minutes',
    ]);
    // The count is of the whole list.
    expect(within(tile).getByText('5 open · 2 closed')).toBeInTheDocument();
  });

  it('says an action is overdue or due today, and marks it', async () => {
    withActions();
    renderProject();
    const tile = await actionsTile();
    const dueOf = (text: string) =>
      within(tile).getByText(text).closest('li')!.querySelector('.pj-due')!;
    expect(dueOf('Pay the invoice')).toHaveTextContent(/^Overdue · /);
    expect(dueOf('Pay the invoice')).toHaveAttribute('data-due', 'overdue');
    expect(dueOf('Call the supplier')).toHaveTextContent('Due today');
    expect(dueOf('Call the supplier')).toHaveAttribute('data-due', 'today');
    expect(dueOf('Book the venue')).toHaveTextContent(/^due /);
    expect(dueOf('Book the venue')).not.toHaveAttribute('data-due');
  });

  it('does not call a closed action overdue', async () => {
    withActions([action('c3', 'Old task', { state: 'done', dueOn: due(-5) })]);
    const { user } = renderProject();
    const tile = await actionsTile();
    await user.click(within(tile).getByRole('button', { name: '1 closed' }));
    const date = within(tile).getByText('Old task').closest('li')!.querySelector('.pj-due')!;
    expect(date).toHaveTextContent(/^due /);
    expect(date).not.toHaveAttribute('data-due');
  });

  it('names the user as the owner of their actions', async () => {
    withActions();
    renderProject();
    const tile = await actionsTile();
    const row = (await within(tile).findByText('Renew the certificate')).closest('li')!;
    expect(await within(row).findByText('Marta Neri')).toBeInTheDocument();
  });
});

describe('Closed actions folded (#356)', () => {
  it('folds them under one counted row that opens in place', async () => {
    withActions();
    const { user } = renderProject();
    const tile = await actionsTile();
    expect(within(tile).queryByText('Send the agenda')).not.toBeInTheDocument();
    const fold = within(tile).getByRole('button', { name: '2 closed' });
    expect(fold).toHaveAttribute('aria-expanded', 'false');

    await user.click(fold);
    const open = within(tile).getByRole('button', { name: 'Closed · 2' });
    expect(open).toHaveAttribute('aria-expanded', 'true');
    // Open, they come after the open ones.
    expect(shown(tile).slice(-2)).toEqual(['Send the agenda', 'Draft the plan']);

    await user.click(open);
    expect(within(tile).queryByText('Send the agenda')).not.toBeInTheDocument();
  });

  it('opens and folds from the keyboard', async () => {
    withActions();
    const { user } = renderProject();
    const tile = await actionsTile();
    const fold = within(tile).getByRole('button', { name: '2 closed' });
    act(() => fold.focus());
    await user.keyboard('{Enter}');
    expect(within(tile).getByText('Draft the plan')).toBeInTheDocument();
    await user.keyboard(' ');
    expect(within(tile).queryByText('Draft the plan')).not.toBeInTheDocument();
  });

  it('stays open when the page reads again', async () => {
    withActions();
    const { user } = renderProject();
    const tile = await actionsTile();
    await user.click(within(tile).getByRole('button', { name: '2 closed' }));
    withActions([...ACTIONS, action('c4', 'Print the badges', { state: 'done' })]);
    act(() => core.knowledge?.({ payload: { revision: 1, kinds: ['items'] } }));
    expect(await within(tile).findByText('Print the badges')).toBeInTheDocument();
    expect(within(tile).getByRole('button', { name: 'Closed · 3' })).toHaveAttribute(
      'aria-expanded',
      'true',
    );
  });

  it('folds them even when nothing is open', async () => {
    withActions([action('c1', 'Send the agenda', { state: 'done' })]);
    renderProject();
    const tile = await actionsTile();
    expect(within(tile).getByRole('button', { name: '1 closed' })).toHaveAttribute(
      'aria-expanded',
      'false',
    );
    expect(within(tile).queryByText('No actions for now.')).not.toBeInTheDocument();
  });

  it('opens the fold of a closed action the command bar found', async () => {
    withActions();
    renderProject({ focusItemId: 'c2' });
    expect(await screen.findByText('Draft the plan')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Closed · 2' })).toHaveAttribute(
      'aria-expanded',
      'true',
    );
  });
});

describe('Filters of the actions (#356)', () => {
  const filter = (tile: HTMLElement, name: string) => within(tile).getByRole('radio', { name });

  it('shows the user’s actions with Mine, the closed ones still folded', async () => {
    withActions();
    const { user } = renderProject();
    const tile = await actionsTile();
    await user.click(filter(tile, 'Mine'));
    expect(shown(tile)).toEqual(['Renew the certificate']);
    expect(within(tile).getByRole('button', { name: '1 closed' })).toBeInTheDocument();
    // The count of the tile is still the whole list's; beside the filters, what shows.
    expect(within(tile).getByText('5 open · 2 closed')).toBeInTheDocument();
    expect(within(tile).getByText('2 of 7 actions')).toBeInTheDocument();
  });

  it('shows the overdue actions, earliest first, and none closed', async () => {
    withActions();
    const { user } = renderProject();
    const tile = await actionsTile();
    await user.click(filter(tile, 'Overdue'));
    expect(shown(tile)).toEqual(['Pay the invoice', 'Renew the certificate']);
    expect(within(tile).queryByRole('button', { name: /closed/ })).not.toBeInTheDocument();
    expect(within(tile).getByText('2 of 7 actions')).toBeInTheDocument();

    await user.click(filter(tile, 'All'));
    expect(shown(tile)).toHaveLength(5);
    expect(within(tile).queryByText(/of 7 actions/)).not.toBeInTheDocument();
  });

  it('shows the actions of one owner, picked by name', async () => {
    withActions();
    const { user } = renderProject();
    const tile = await actionsTile();
    await user.click(within(tile).getByRole('button', { name: /Owner/ }));
    await user.click(await screen.findByRole('option', { name: 'Giulia Rossi' }));
    expect(shown(tile)).toEqual(['Pay the invoice', 'Call the supplier', 'Write the minutes']);
    expect(within(tile).getByRole('button', { name: '1 closed' })).toBeInTheDocument();
    // An owner is not one of the three.
    expect(filter(tile, 'All')).not.toBeChecked();

    await user.click(filter(tile, 'All'));
    expect(shown(tile)).toHaveLength(5);
  });

  it('lists the owners with the user first', async () => {
    withActions();
    const { user } = renderProject();
    const tile = await actionsTile();
    await user.click(within(tile).getByRole('button', { name: /Owner/ }));
    const options = (await screen.findAllByRole('option')).map((option) => option.textContent);
    expect(options).toEqual(['Any owner', 'Marta Neri', 'Giulia Rossi', 'Paolo Conti']);
  });

  it('says when a filter keeps nothing', async () => {
    withActions([action('l1', 'Book the venue', { ownerId: 'paolo', dueOn: due(9) })]);
    const { user } = renderProject();
    const tile = await actionsTile();
    await user.click(filter(tile, 'Overdue'));
    expect(within(tile).getByText('Nothing is overdue.')).toBeInTheDocument();
    await user.click(filter(tile, 'Mine'));
    expect(within(tile).getByText('Nothing here is in your name.')).toBeInTheDocument();
    expect(within(tile).queryByText('No actions for now.')).not.toBeInTheDocument();
  });

  it('turns Mine off while the user cannot be read', async () => {
    core.me = null;
    withActions();
    renderProject();
    const tile = await actionsTile();
    expect(filter(tile, 'Mine')).toBeDisabled();
  });

  it('shows no filters for a project with no actions', async () => {
    withActions([]);
    renderProject();
    const tile = await actionsTile();
    expect(within(tile).getByText('No actions for now.')).toBeInTheDocument();
    expect(within(tile).queryByRole('radio')).not.toBeInTheDocument();
  });

  it('keeps the filter of the project when the page opens again', async () => {
    withActions();
    const { user } = renderProject();
    await user.click(filter(await actionsTile(), 'Overdue'));
    cleanup();
    renderProject();
    const tile = await actionsTile();
    expect(filter(tile, 'Overdue')).toBeChecked();
    expect(shown(tile)).toEqual(['Pay the invoice', 'Renew the certificate']);
  });

  it('shows an action the command bar found, whatever the filter', async () => {
    withActions();
    const { user } = renderProject();
    await user.click(filter(await actionsTile(), 'Overdue'));
    cleanup();
    renderProject({ focusItemId: 'l1' });
    expect(await screen.findByText('Book the venue')).toBeInTheDocument();
    expect(filter(await actionsTile(), 'All')).toBeChecked();
  });
});

describe('Tiles of the project page (#356)', () => {
  const titles = () =>
    screen
      .getAllByRole('heading', { level: 2 })
      .map((heading) => heading.querySelector('.pj-tile-toggle')?.textContent)
      .filter(Boolean);

  it('puts the actions first, then decisions, requirements and questions', async () => {
    renderProject();
    await actionsTile();
    expect(titles()).toEqual(['Actions', 'Decisions', 'Requirements', 'Open questions']);
  });

  it('folds a tile from its header and opens it again, from the keyboard too', async () => {
    const { user } = renderProject();
    const tile = (await screen.findByRole('heading', { name: /^Decisions/ })).closest('section')!;
    const toggle = within(tile).getByRole('button', { name: 'Decisions' });
    expect(toggle).toHaveAttribute('aria-expanded', 'true');
    await user.click(toggle);
    expect(toggle).toHaveAttribute('aria-expanded', 'false');
    expect(within(tile).queryByText('OAuth for the SSO')).not.toBeInTheDocument();
    // The count stays in the header.
    expect(within(tile).getByText('1')).toBeInTheDocument();
    act(() => toggle.focus());
    await user.keyboard('{Enter}');
    expect(toggle).toHaveAttribute('aria-expanded', 'true');
    expect(within(tile).getByText('OAuth for the SSO')).toBeInTheDocument();
  });

  it('keeps a folded tile folded for that project only', async () => {
    const { user } = renderProject();
    await user.click(await screen.findByRole('button', { name: 'Decisions' }));
    cleanup();
    renderProject();
    expect(await screen.findByRole('button', { name: 'Decisions' })).toHaveAttribute(
      'aria-expanded',
      'false',
    );
    expect(screen.queryByText('OAuth for the SSO')).not.toBeInTheDocument();
    cleanup();
    core.page = page({ project: { ...page().project, id: 'hosting', name: 'Hosting move' } });
    renderProject({ projectId: 'hosting' });
    expect(await screen.findByRole('button', { name: 'Decisions' })).toHaveAttribute(
      'aria-expanded',
      'true',
    );
  });

  it('opens a folded tile that holds the item the command bar found', async () => {
    const { user } = renderProject();
    await user.click(await screen.findByRole('button', { name: 'Decisions' }));
    cleanup();
    renderProject({ focusItemId: 'd1' });
    expect(await screen.findByText('OAuth for the SSO')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Decisions' })).toHaveAttribute(
      'aria-expanded',
      'true',
    );
  });
});

describe('A project with many items (#356)', () => {
  it('shows 60 actions and 40 decisions in order', async () => {
    // Every fourth action is closed; the open ones are due over the past and next weeks.
    const actions = Array.from({ length: 60 }, (_, n) =>
      action(`a${n}`, `Task ${n}`, {
        ownerId: n % 3 === 0 ? 'me' : 'giulia',
        dueOn: n % 5 === 0 ? null : due(30 - n),
        state: n % 4 === 3 ? 'done' : 'open',
        createdAt: n,
      }),
    );
    const decisions = Array.from({ length: 40 }, (_, n) =>
      item({ id: `d${n}`, kind: 'decision', text: `Decision ${n}` }),
    );
    withActions(actions, decisions);
    const { user } = renderProject();
    const tile = await actionsTile();

    const open = actions.filter((a) => a.state === 'open');
    const expected = [
      ...open.filter((a) => a.dueOn !== null).sort((a, b) => (a.dueOn! < b.dueOn! ? -1 : 1)),
      ...open.filter((a) => a.dueOn === null),
    ].map((a) => a.text);
    expect(shown(tile)).toEqual(expected);
    expect(within(tile).getByText(`${open.length} open · 15 closed`)).toBeInTheDocument();
    expect(within(tile).getAllByText(/^Overdue · /).length).toBeGreaterThan(10);
    expect(screen.getByText('Decision 39')).toBeInTheDocument();

    await user.click(within(tile).getByRole('button', { name: '15 closed' }));
    expect(shown(tile)).toHaveLength(60);
  });
});
