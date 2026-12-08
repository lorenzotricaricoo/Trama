import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ItemCorrection } from '../bindings';
import { I18nProvider } from '../i18n/I18nProvider';
import { changed, commands, fakeCore, unexpected } from '../test/core';
import { sourceRow } from '../test/fixtures';
import ActionsScreen from './ActionsScreen';
import type { ActionOwner, ActionsView, Item, Person, Project, ProjectRow } from './api';
import { forgetRemembered } from './useRemembered';

vi.mock('@tauri-apps/api/core', () => import('../test/core').then((m) => m.coreModule));
vi.mock('@tauri-apps/api/event', () => import('../test/core').then((m) => m.eventModule));

const NOV_12 = new Date(2026, 10, 12, 10, 0).getTime();
const KICKOFF = sourceRow(NOV_12, { id: 'kickoff', kind: 'meeting', title: 'Atlas kickoff' });

const project = (id: string, name: string, archived = false): Project => ({
  id,
  name,
  description: '',
  icon: 'globe-hemisphere-west',
  color: 'pc2',
  aliases: [],
  archived,
  createdAt: NOV_12,
  updatedAt: NOV_12,
});
const ATLAS = project('atlas', 'Atlas');
const ORBIT = project('orbit', 'Orbit');
const OLD = project('old', 'Old portal', true);
const row = (p: Project): ProjectRow => ({
  ...p,
  decisions: 0,
  openActions: 0,
  lessCertainDecisions: 0,
  lessCertainOpenActions: 0,
  sources: 0,
});

const ME: Person = { id: 'me', name: 'Marta Neri', role: '', isMe: true, aliases: [] };
const GIULIA: Person = {
  id: 'giulia',
  name: 'Giulia Rossi',
  role: 'Acme',
  isMe: false,
  aliases: ['Giuli'],
};
const PAOLO: Person = { id: 'paolo', name: 'Paolo Conti', role: '', isMe: false, aliases: [] };
const person = (p: Person) => ({ ...p, openActions: 0, lessCertainOpenActions: 0, mentions: 0 });

const action = (id: string, text: string, overrides: Partial<Item> = {}): Item => ({
  id,
  kind: 'action',
  text,
  state: 'open',
  projectId: 'atlas',
  ownerId: 'me',
  dueOn: null,
  decidedOn: null,
  closedBy: null,
  createdAt: NOV_12,
  citations: [],
  confident: true,
  ...overrides,
});

/** A core in memory behind the Actions screen and the corrections of its rows. */
const core = {
  calls: [] as { cmd: string; args: Record<string, unknown> }[],
  actions: [] as Item[],
  /** The code the next correction is refused with. */
  refuse: null as string | null,
};

function view(owner: ActionOwner, closed: boolean): ActionsView {
  const whose = core.actions.filter((a) => owner.kind === 'everyone' || a.ownerId === 'me');
  return {
    me: ME,
    actions: whose.filter((a) => (a.state === 'open') !== closed),
    closed: whose.filter((a) => a.state !== 'open').length,
    projects: [ATLAS, ORBIT],
    people: [ME, GIULIA, PAOLO],
    sources: [KICKOFF],
    noted: [],
  };
}

/** What a correction writes on an item, as the core does. */
function corrected(item: Item, correction: ItemCorrection): Item {
  switch (correction.field) {
    case 'text':
      return { ...item, text: correction.text };
    case 'owner':
      return { ...item, ownerId: correction.id };
    case 'dueOn':
      return { ...item, dueOn: correction.date };
    case 'decidedOn':
      return { ...item, decidedOn: correction.date };
    case 'project':
      return { ...item, projectId: correction.id };
  }
}

fakeCore(core, (cmd, args) => {
  switch (cmd) {
    case 'list_actions':
      return Promise.resolve(view(args.owner as ActionOwner, args.closed as boolean));
    case 'list_people':
      return Promise.resolve([ME, GIULIA, PAOLO].map(person));
    case 'list_projects':
      return Promise.resolve([ATLAS, ORBIT, OLD].map(row));
    case 'update_item': {
      if (core.refuse) return Promise.reject(core.refuse);
      const id = args.id as string;
      const correction = args.correction as ItemCorrection;
      core.actions = core.actions.map((a) => (a.id === id ? corrected(a, correction) : a));
      return Promise.resolve(`fix-${id}`);
    }
    case 'undo_change':
      return Promise.resolve(null);
    default:
      return unexpected(cmd);
  }
});

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['Date'] });
  vi.setSystemTime(new Date(2026, 11, 9, 15, 0));
  forgetRemembered();
  core.calls = [];
  core.refuse = null;
  core.actions = [
    action('o2', 'Pay the invoice', { dueOn: '2026-12-07' }),
    action('n1', 'Write the minutes'),
  ];
});

afterEach(() => {
  vi.useRealTimers();
});

function showActions() {
  const user = userEvent.setup();
  const onNotice = vi.fn();
  render(
    <I18nProvider locale="en">
      <ActionsScreen
        onNotice={onNotice}
        onOpenProject={vi.fn()}
        onOpenPerson={vi.fn()}
        onOpenCitation={vi.fn()}
      />
    </I18nProvider>,
  );
  return { user, onNotice };
}

const menuOf = (text: string) => screen.getByRole('button', { name: `More on “${text}”` });

/** Opens the "…" menu of a row and chooses `entry`. */
async function choose(user: ReturnType<typeof userEvent.setup>, text: string, entry: string) {
  await user.click(menuOf(text));
  await user.click(screen.getByRole('menuitem', { name: entry }));
}

/** The corrections sent to the core. */
const corrections = () => commands('update_item').map((call) => call.args);

/** The last notice, with its action. */
function lastNotice(onNotice: ReturnType<typeof vi.fn>) {
  const [text, action] = onNotice.mock.calls.at(-1) as [
    string,
    { label: string; run: () => void } | undefined,
  ];
  return { text, action };
}

describe('Correcting an item by hand (#386)', () => {
  it('offers the corrections in the row’s menu', async () => {
    const { user } = showActions();
    await screen.findByText('Pay the invoice');
    await user.click(menuOf('Pay the invoice'));
    const names = screen.getAllByRole('menuitem').map((item) => item.textContent);
    expect(names).toEqual(
      expect.arrayContaining(['Edit text', 'Owner…', 'Due date…', 'Move to project…']),
    );
  });

  it('edits the text in place: Enter saves, the focus goes back, Undo takes it back', async () => {
    const { user, onNotice } = showActions();
    await screen.findByText('Pay the invoice');
    await choose(user, 'Pay the invoice', 'Edit text');
    const field = screen.getByRole('textbox', { name: 'Text of the item' });
    expect(field).toHaveValue('Pay the invoice');
    await waitFor(() => expect(field).toHaveFocus());
    await user.clear(field);
    await user.type(field, 'Pay the hotel  invoice{Enter}');
    await waitFor(() =>
      expect(corrections()).toEqual([
        { id: 'o2', correction: { field: 'text', text: 'Pay the hotel invoice' } },
      ]),
    );
    changed(['items']);
    expect(await screen.findByText('Pay the hotel invoice')).toBeInTheDocument();
    expect(screen.queryByRole('textbox', { name: 'Text of the item' })).not.toBeInTheDocument();
    await waitFor(() => expect(menuOf('Pay the hotel invoice')).toHaveFocus());

    const { text, action: undo } = lastNotice(onNotice);
    expect(text).toBe('Text changed');
    expect(undo?.label).toBe('Undo');
    undo?.run();
    await waitFor(() => expect(commands('undo_change')[0]?.args).toEqual({ changeId: 'fix-o2' }));
  });

  it('cancels the text with Escape, and saves nothing', async () => {
    const { user } = showActions();
    await screen.findByText('Pay the invoice');
    await choose(user, 'Pay the invoice', 'Edit text');
    const field = screen.getByRole('textbox', { name: 'Text of the item' });
    await user.type(field, ' twice{Escape}');
    expect(screen.queryByRole('textbox', { name: 'Text of the item' })).not.toBeInTheDocument();
    expect(screen.getByText('Pay the invoice')).toBeInTheDocument();
    expect(corrections()).toEqual([]);
    await waitFor(() => expect(menuOf('Pay the invoice')).toHaveFocus());
  });

  it('keeps the field open, and says why, when the text is refused', async () => {
    const { user, onNotice } = showActions();
    await screen.findByText('Pay the invoice');
    await choose(user, 'Pay the invoice', 'Edit text');
    core.refuse = 'empty_text';
    const field = screen.getByRole('textbox', { name: 'Text of the item' });
    await user.clear(field);
    await user.type(field, '{Enter}');
    await waitFor(() => expect(onNotice).toHaveBeenCalledWith('The text cannot be empty.'));
    expect(screen.getByRole('textbox', { name: 'Text of the item' })).toBeInTheDocument();
  });

  it('gives the action to someone else, found by searching, or to no one', async () => {
    const { user, onNotice } = showActions();
    await screen.findByText('Pay the invoice');
    await choose(user, 'Pay the invoice', 'Owner…');
    const dialog = screen.getByRole('dialog', { name: 'Who owns “Pay the invoice”?' });
    const list = within(dialog).getByRole('listbox', { name: 'People' });
    // The current owner is ticked; "No one" comes first.
    expect(await within(list).findByRole('option', { name: /Marta Neri/ })).toHaveAttribute(
      'aria-selected',
      'true',
    );
    expect(within(list).getAllByRole('option')[0]).toHaveTextContent('No one');
    await user.type(within(dialog).getByRole('textbox', { name: 'Search people' }), 'giuli');
    expect(
      within(list)
        .getAllByRole('option')
        .map((o) => o.textContent),
    ).toEqual([expect.stringContaining('Giulia Rossi')]);
    await user.click(within(list).getByRole('option', { name: /Giulia Rossi/ }));
    await waitFor(() =>
      expect(corrections()).toEqual([{ id: 'o2', correction: { field: 'owner', id: 'giulia' } }]),
    );
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    expect(lastNotice(onNotice).text).toBe('Now Giulia Rossi’s');
    expect(lastNotice(onNotice).action?.label).toBe('Undo');
  });

  it('chooses the owner from the keyboard', async () => {
    const { user } = showActions();
    await screen.findByText('Pay the invoice');
    await choose(user, 'Pay the invoice', 'Owner…');
    const search = screen.getByRole('textbox', { name: 'Search people' });
    await waitFor(() => expect(search).toHaveFocus());
    await screen.findByRole('option', { name: /Paolo Conti/ });
    await user.keyboard('Paolo{ArrowDown}{Enter}');
    await waitFor(() =>
      expect(corrections()).toEqual([{ id: 'o2', correction: { field: 'owner', id: 'paolo' } }]),
    );
  });

  it('leaves an action to no one, and closes with Escape without a change', async () => {
    const { user, onNotice } = showActions();
    await screen.findByText('Pay the invoice');
    await choose(user, 'Pay the invoice', 'Owner…');
    await user.keyboard('{Escape}');
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    expect(corrections()).toEqual([]);
    await waitFor(() => expect(menuOf('Pay the invoice')).toHaveFocus());

    await choose(user, 'Pay the invoice', 'Owner…');
    await user.click(await screen.findByRole('option', { name: 'No one' }));
    await waitFor(() =>
      expect(corrections()).toEqual([{ id: 'o2', correction: { field: 'owner', id: null } }]),
    );
    expect(lastNotice(onNotice).text).toBe('Owned by no one');
  });

  it('sets the due date, or takes it away', async () => {
    const { user, onNotice } = showActions();
    await screen.findByText('Pay the invoice');
    await choose(user, 'Pay the invoice', 'Due date…');
    const dialog = screen.getByRole('dialog', { name: 'When is “Pay the invoice” due?' });
    const field = within(dialog).getByLabelText('Due date');
    expect(field).toHaveAttribute('type', 'date');
    expect(field).toHaveValue('2026-12-07');
    const save = within(dialog).getByRole('button', { name: 'Save the date' });
    expect(save).toBeDisabled();
    await user.clear(field);
    await user.type(field, '2026-12-20');
    await user.click(save);
    await waitFor(() =>
      expect(corrections()).toEqual([
        { id: 'o2', correction: { field: 'dueOn', date: '2026-12-20' } },
      ]),
    );
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    expect(lastNotice(onNotice).text).toMatch(/^Due /);

    changed(['items']);
    await waitFor(() =>
      expect(screen.getByText('Pay the invoice').closest('li')).toHaveTextContent(/Dec 20/),
    );
    await choose(user, 'Pay the invoice', 'Due date…');
    await user.click(screen.getByRole('button', { name: 'No date' }));
    await waitFor(() =>
      expect(corrections().at(-1)).toEqual({
        id: 'o2',
        correction: { field: 'dueOn', date: null },
      }),
    );
    expect(lastNotice(onNotice).text).toBe('No due date');
  });

  it('keeps the due date dialog open when the date is refused', async () => {
    const { user, onNotice } = showActions();
    await screen.findByText('Write the minutes');
    await choose(user, 'Write the minutes', 'Due date…');
    // An action with no date: nothing to take away.
    expect(screen.getByRole('button', { name: 'No date' })).toBeDisabled();
    core.refuse = 'invalid_date';
    await user.type(screen.getByLabelText('Due date'), '2026-12-20');
    await user.click(screen.getByRole('button', { name: 'Save the date' }));
    await waitFor(() => expect(onNotice).toHaveBeenCalledWith('That date does not exist.'));
    expect(screen.getByRole('dialog')).toBeInTheDocument();
  });

  it('moves the action to another project, never to an archived one', async () => {
    const { user, onNotice } = showActions();
    await screen.findByText('Pay the invoice');
    await choose(user, 'Pay the invoice', 'Move to project…');
    const dialog = screen.getByRole('dialog', { name: 'Move “Pay the invoice” to…' });
    const list = within(dialog).getByRole('listbox', { name: 'Projects' });
    await within(list).findByRole('option', { name: 'Orbit' });
    expect(
      within(list)
        .getAllByRole('option')
        .map((o) => o.textContent),
    ).toEqual(['No project', 'Atlas', 'Orbit']);
    expect(within(list).getByRole('option', { name: 'Atlas' })).toHaveAttribute(
      'aria-selected',
      'true',
    );
    await user.click(within(list).getByRole('option', { name: 'Orbit' }));
    await waitFor(() =>
      expect(corrections()).toEqual([{ id: 'o2', correction: { field: 'project', id: 'orbit' } }]),
    );
    expect(lastNotice(onNotice).text).toBe('Moved to Orbit');
  });

  it('says so when the correction fails, and changes nothing', async () => {
    const { user, onNotice } = showActions();
    await screen.findByText('Pay the invoice');
    core.refuse = 'storage';
    await choose(user, 'Pay the invoice', 'Move to project…');
    await user.click(await screen.findByRole('option', { name: 'No project' }));
    await waitFor(() =>
      expect(onNotice).toHaveBeenCalledWith('The item was not changed. Try again.'),
    );
    expect(screen.getByRole('dialog')).toBeInTheDocument();
  });
});
