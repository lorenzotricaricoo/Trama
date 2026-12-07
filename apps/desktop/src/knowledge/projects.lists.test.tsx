import { act, screen, within } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { createBundle, createTranslate } from '../i18n/catalogs';
import { projectBrief } from './brief';
import { core, isoDay, item, page, renderProject } from './projects.fixtures';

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

beforeEach(() => {
  core.calls = [];
  core.page = page();
  core.pageFails = null;
  core.hold = null;
  core.versions = [];
  core.version = {};
  core.projects = [];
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

  it('opens a list with no confident item, and the user can fold it (#336)', async () => {
    core.page = page({
      items: [
        item({ id: 'a1', kind: 'action', text: 'Send the test keys' }),
        ...Array.from({ length: 6 }, (_, n) =>
          item({ id: `r${n}`, kind: 'requirement', text: `Maybe need ${n}`, confident: false }),
        ),
        item({ id: 'q1', kind: 'openQuestion', text: 'Is it monthly?', confident: false }),
      ],
    });
    const { user } = renderProject();
    const tile = (await screen.findByRole('heading', { name: /Requirements/ })).closest('section')!;
    expect(within(tile).getByText('0')).toBeInTheDocument();
    // Nothing is confident: the less certain ones start open, in their quieter look.
    const heading = within(tile).getByRole('button', { name: 'Less certain · 6' });
    expect(heading).toHaveAttribute('aria-expanded', 'true');
    expect(within(tile).getAllByText(/^Maybe need/)).toHaveLength(6);
    expect(within(tile).getByText('Maybe need 3').closest('li')).toHaveAttribute('data-unsure');
    expect(within(tile).queryByText('No requirements recorded.')).not.toBeInTheDocument();
    // Open questions show their tile for the less certain ones too, open as well.
    const questions = screen.getByRole('heading', { name: /Open questions/ }).closest('section')!;
    expect(within(questions).getByText('Is it monthly?')).toBeInTheDocument();
    // The actions have a confident one: their less certain items stay folded.
    const actions = screen.getByRole('heading', { name: /Actions/ }).closest('section')!;
    expect(within(actions).getByText('Send the test keys')).toBeInTheDocument();

    await user.click(heading);
    expect(within(tile).queryByText('Maybe need 3')).not.toBeInTheDocument();
    expect(within(tile).getByRole('button', { name: '6 less certain' })).toHaveAttribute(
      'aria-expanded',
      'false',
    );
  });

  it('counts the less certain items beside each tile, none when there are none (#336)', async () => {
    core.page = page({
      items: [
        item({ id: 'd1', kind: 'decision', text: 'OAuth for the SSO' }),
        item({ id: 'd2', kind: 'decision', text: 'Maybe SAML', confident: false }),
        item({ id: 'd3', kind: 'decision', text: 'Maybe SCIM', confident: false }),
        item({ id: 'r1', kind: 'requirement', text: 'Maybe audit log', confident: false }),
        item({ id: 'a1', kind: 'action', text: 'Maybe send the keys', confident: false }),
        item({ id: 'q1', kind: 'openQuestion', text: 'Is it monthly?' }),
      ],
    });
    renderProject();
    const section = async (name: RegExp) =>
      (await screen.findByRole('heading', { name })).closest('section')!;
    const decisions = await section(/Decisions/);
    expect(within(decisions).getByText('+2 less certain')).toBeInTheDocument();
    expect(within(await section(/Requirements/)).getByText('+1 less certain')).toBeInTheDocument();
    expect(within(await section(/Actions/)).getByText('+1 less certain')).toBeInTheDocument();
    // The one list with no less certain item says nothing.
    expect(within(await section(/Open questions/)).queryByText(/less certain/)).toBeNull();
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

  it('keeps a list that started with no confident item open when one becomes confident (#336)', async () => {
    core.page = page({ items: unsureActions(3) });
    renderProject();
    const tile = (await screen.findByRole('heading', { name: /Actions/ })).closest('section')!;
    expect(within(tile).getByText('Maybe task 3')).toBeInTheDocument();

    // The user ticks one off: it is theirs now, so confident; the others stay shown.
    core.page = page({
      items: [
        item({ id: 'u1', kind: 'action', text: 'Maybe task 1', state: 'done', confident: true }),
        ...unsureActions(2, 2),
      ],
    });
    act(() => core.knowledge?.({ payload: { revision: 1, kinds: ['items'] } }));
    expect(await within(tile).findByText('Maybe task 3')).toBeInTheDocument();
    expect(within(tile).getByRole('button', { name: 'Less certain · 2' })).toHaveAttribute(
      'aria-expanded',
      'true',
    );
  });

  it('counts open and closed less certain actions in the tile, as its fold row does (#336)', async () => {
    core.page = page({
      items: [
        item({ id: 'a1', kind: 'action', text: 'Send the keys' }),
        item({ id: 'u1', kind: 'action', text: 'Maybe task 1', confident: false }),
        item({ id: 'u2', kind: 'action', text: 'Maybe task 2', confident: false, state: 'done' }),
        item({
          id: 'u3',
          kind: 'action',
          text: 'Maybe task 3',
          confident: false,
          state: 'dropped',
        }),
      ],
    });
    renderProject();
    const tile = (await screen.findByRole('heading', { name: /Actions/ })).closest('section')!;
    expect(within(tile).getByText('+3 less certain')).toBeInTheDocument();
    expect(within(tile).getByRole('button', { name: '3 more, less certain' })).toBeInTheDocument();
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
