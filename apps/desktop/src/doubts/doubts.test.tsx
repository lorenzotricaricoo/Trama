import { act, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '../i18n/I18nProvider';
import { createBundle, createTranslate } from '../i18n/catalogs';
import type { SourceRow } from '../notes/api';
import { Sidebar } from '../shell/Sidebar';
import type { PersonRow, ProjectRow } from '../knowledge/api';
import type { DoubtCard } from './api';
import { choices, dragOutcome, question } from './choices';
import DoubtsScreen from './DoubtsScreen';
import { type Call, changed, commands, fakeCore, listener, unexpected } from '../test/core';
import { personRow, projectRow } from '../test/fixtures';

vi.mock('@tauri-apps/api/core', () => import('../test/core').then((m) => m.coreModule));
vi.mock('@tauri-apps/api/event', () => import('../test/core').then((m) => m.eventModule));

/**
 * A core in memory, behind the same commands as `doubts.rs`. The `knowledge` listener is
 * once for the whole window, so it outlives each test.
 */
const core = {
  calls: [] as Call[],
  doubts: [] as { id: string; state?: string }[],
  /** Whether the screen runs as in the app, listening to the `knowledge` event. */
  tauri: false,
  /** Commands that fail, as `cmd` or `cmd:id`. */
  failing: new Set<string>(),
  /** Commands that fail once with an error code, as the core says it. */
  codes: new Map<string, string>(),
  /** Answers that wait until the test lets them reach the core. */
  holding: false,
  held: [] as (() => void)[],
  /** `skip_doubt` waits in `held`, then fails. */
  skipFailsLater: false,
  /** The doubts the core answers together with one (the same new project). */
  together: new Map<string, string[]>(),
  /** What `list_people` and `list_projects` give the picker. */
  people: [] as PersonRow[],
  projects: [] as ProjectRow[],
};

fakeCore(
  core,
  (cmd, args) => {
    if (core.failing.has(cmd) || core.failing.has(`${cmd}:${String(args.id)}`)) {
      return Promise.reject(new Error(`${cmd} failed`));
    }
    const code = core.codes.get(cmd);
    if (code !== undefined) {
      core.codes.delete(cmd);
      return Promise.reject(code);
    }
    switch (cmd) {
      case 'list_doubts':
        return Promise.resolve([...core.doubts]);
      case 'answer_doubt': {
        // An answered doubt is no longer waiting, nor those answered with it.
        const answered = [String(args.id), ...(core.together.get(String(args.id)) ?? [])];
        const answer = () => {
          core.doubts = core.doubts.filter((doubt) => !answered.includes(doubt.id));
        };
        if (!core.holding) {
          answer();
          return Promise.resolve(answered);
        }
        return new Promise<string[]>((resolve) =>
          core.held.push(() => {
            answer();
            resolve(answered);
          }),
        );
      }
      case 'list_people':
        return Promise.resolve([...core.people]);
      case 'list_projects':
        return Promise.resolve([...core.projects]);
      case 'skip_doubt':
        if (core.skipFailsLater)
          return new Promise((_, reject) =>
            core.held.push(() => reject(new Error('skip_doubt failed'))),
          );
        return Promise.resolve();
      case 'reopen_doubt':
        return Promise.resolve();
      case 'unanswer_doubt':
        return Promise.resolve([String(args.id), ...(core.together.get(String(args.id)) ?? [])]);
      default:
        return unexpected(cmd);
    }
  },
  { tauri: () => core.tauri },
);

/** The core says the doubts changed, as at the end of a run of the curator. */
const doubtsChanged = () => changed(['doubts']);
const listening = () => waitFor(() => expect(listener('knowledge')).toBeDefined());

const t = createTranslate(createBundle('en'));

const SYNC: SourceRow = {
  id: 'sync',
  kind: 'meeting',
  title: 'Weekly sync',
  occurredAt: new Date(2026, 10, 26, 10).getTime(),
  updatedAt: new Date(2026, 10, 26, 11).getTime(),
  preview: null,
  status: 'ready',
  durationMs: 32 * 60_000,
  trashBlocked: null,
};

const SUBJECT: DoubtCard['subject'] = {
  text: null,
  other: null,
  itemKind: null,
  updates: false,
  project: null,
  projects: [],
  stale: false,
  quietSince: null,
  quietDays: null,
  excluded: [],
  preselected: [],
};

function doubt(overrides: Partial<DoubtCard> & Pick<DoubtCard, 'id' | 'kind'>): DoubtCard {
  return {
    state: 'open',
    createdAt: 1,
    confidence: 0.6,
    source: SYNC,
    quotes: [],
    sources: [],
    proposal: 'yes',
    options: [
      { key: 'yes', person: null, project: null },
      { key: 'no', person: null, project: null },
    ],
    subject: { ...SUBJECT },
    together: [],
    ...overrides,
  };
}

const NEW_PROJECT = doubt({
  id: 'd1',
  kind: 'newProject',
  quotes: [
    {
      sourceId: 'sync',
      role: 'mentioned',
      atMs: 690_000,
      quote: 'we have to look at the contracts again in January',
      charStart: null,
      charEnd: null,
    },
  ],
  subject: {
    ...SUBJECT,
    project: { name: 'Contract renewals', description: '', icon: 'book-open', color: 'pc4' },
  },
});

const SAME_PERSON = doubt({
  id: 'd2',
  kind: 'samePerson',
  proposal: 'person:marco',
  options: [
    { key: 'person:marco', person: 'Marco Bassi', project: null },
    { key: 'no', person: null, project: null },
  ],
  subject: { ...SUBJECT, text: 'Marco B.', other: 'Marco Bassi' },
});

const BRIEF: SourceRow = {
  ...SYNC,
  id: 'brief',
  kind: 'note',
  title: 'Orsa brief',
  occurredAt: new Date(2026, 9, 2, 9).getTime(),
  durationMs: null,
  trashBlocked: null,
};

const quote = (sourceId: string, text: string, atMs: number | null) => ({
  sourceId,
  role: 'opened' as const,
  atMs,
  quote: text,
  charStart: atMs === null ? 0 : null,
  charEnd: atMs === null ? text.length : null,
});

const SAME_PROJECT = doubt({
  id: 'd3',
  kind: 'sameProject',
  source: SYNC,
  sources: [SYNC, BRIEF],
  quotes: [
    quote('sync', 'the Orsa app goes to beta in March', 125_000),
    quote('brief', 'Orsa needs the new login screens', null),
  ],
  proposal: 'project:orsa',
  options: [
    { key: 'project:orsa', person: null, project: 'Orsa' },
    { key: 'no', person: null, project: null },
  ],
  subject: {
    ...SUBJECT,
    text: 'Orsa app',
    other: 'Orsa',
    projects: [
      {
        id: 'orsa-app',
        name: 'Orsa app',
        description: '',
        icon: 'rocket-launch',
        color: 'pc2',
        quotes: [quote('sync', 'the Orsa app goes to beta in March', 125_000)],
      },
      {
        id: 'orsa',
        name: 'Orsa',
        description: 'The loyalty app for the bakeries',
        icon: 'cube',
        color: 'pc5',
        quotes: [quote('brief', 'Orsa needs the new login screens', null)],
      },
    ],
  },
});

const STALE_ACTION = doubt({
  id: 'd4',
  kind: 'closeAction',
  confidence: 0.5,
  source: BRIEF,
  sources: [BRIEF],
  quotes: [quote('brief', "I'll prepare the press kit", null)],
  proposal: 'done',
  options: [
    { key: 'open', person: null, project: null },
    { key: 'done', person: null, project: null },
    { key: 'dropped', person: null, project: null },
  ],
  subject: {
    ...SUBJECT,
    text: 'Prepare the press kit',
    itemKind: 'action',
    stale: true,
    // The days are the core's: the card does not count them from `quietSince`.
    quietSince: Date.now(),
    quietDays: 44,
  },
});

const PEOPLE = [
  personRow('marco', 'Marco Bassi', 'Sales'),
  personRow('mb', 'Marco B.'),
  personRow('anna', 'Anna Rossi', 'Design lead', ['Annina']),
  personRow('luca', 'Luca Verdi', 'Engineering'),
];

const PROJECTS = [
  projectRow(1, { id: 'orsa', name: 'Orsa', icon: 'cube', color: 'pc3' }),
  projectRow(1, { id: 'website', name: 'Website', icon: 'cube', color: 'pc3' }),
  projectRow(1, { id: 'legal', name: 'Legal review', icon: 'cube', color: 'pc3' }),
  projectRow(1, { id: 'old', name: 'Old intranet', icon: 'cube', color: 'pc3', archived: true }),
];

/** The same-person card, with the people it is about left out of the picker. */
const SOMEONE = { ...SAME_PERSON, subject: { ...SAME_PERSON.subject, excluded: ['marco', 'mb'] } };

function renderScreen() {
  const onOpenCitation = vi.fn();
  const onOpenSource = vi.fn();
  const onNotice = vi.fn();
  const user = userEvent.setup();
  render(
    <I18nProvider locale="en">
      <DoubtsScreen
        onNotice={onNotice}
        onOpenSource={onOpenSource}
        onOpenCitation={onOpenCitation}
      />
    </I18nProvider>,
  );
  return { user, onOpenCitation, onOpenSource, onNotice };
}

const heading = (name: string | RegExp) => screen.findByRole('heading', { level: 2, name });

beforeEach(() => {
  core.calls = [];
  core.doubts = [NEW_PROJECT, SAME_PERSON];
  core.tauri = false;
  core.failing = new Set();
  core.holding = false;
  core.held = [];
  core.skipFailsLater = false;
  core.people = PEOPLE;
  core.projects = PROJECTS;
  core.codes = new Map();
  core.together = new Map();
});

describe('Doubts (flow F5)', () => {
  it('shows one card: the source, the question, the quotes and the answers', async () => {
    const { user, onOpenCitation, onOpenSource } = renderScreen();
    const card = (await heading('Create the project “Contract renewals”?')).closest('article');
    expect(card).not.toBeNull();
    const top = within(card as HTMLElement);
    expect(screen.getByText('1 of 2')).toBeInTheDocument();
    expect(top.getByText('Contract renewals')).toBeInTheDocument();
    expect(top.getByText('we have to look at the contracts again in January')).toBeInTheDocument();
    const create = top.getByRole('button', { name: /Yes, create the project/ });
    expect(create).toHaveTextContent('my proposal');
    expect(top.getByRole('button', { name: /Yes, but change the name/ })).toBeInTheDocument();
    expect(top.getByRole('button', { name: /No, it isn't a project/ })).toBeInTheDocument();
    // The card below is seen, not reached.
    expect(screen.getByText(/“Marco B.” and “Marco Bassi”/).closest('article')).toHaveAttribute(
      'aria-hidden',
      'true',
    );

    await user.click(top.getByRole('button', { name: 'Open Weekly sync at 11:30' }));
    expect(onOpenCitation).toHaveBeenCalledWith(NEW_PROJECT.quotes[0], SYNC);
    await user.click(top.getByRole('link', { name: 'Weekly sync' }));
    expect(onOpenSource).toHaveBeenCalledWith(SYNC);
  });

  it('accepts the proposal with →, then the next card comes up', async () => {
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('{ArrowRight}');
    expect(await heading('Are “Marco B.” and “Marco Bassi” the same person?')).toBeInTheDocument();
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(1));
    expect(commands('answer_doubt')[0]?.args).toEqual({
      id: 'd1',
      option: 'yes',
      project: null,
      other: null,
    });
    expect(screen.getByRole('status')).toHaveTextContent('Answered: Yes, create the project');
    expect(screen.getByText('2 of 2')).toBeInTheDocument();
  });

  it('answers with the number keys', async () => {
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('3');
    await heading(/Marco B./);
    await user.keyboard('1');
    expect(await heading('All clear')).toBeInTheDocument();
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(2));
    expect(commands('answer_doubt').map((call) => call.args.option)).toEqual([
      'no',
      'person:marco',
    ]);
    expect(screen.getByText('2 of 2 resolved')).toBeInTheDocument();
  });

  it('skips with ←, and Z brings the card back', async () => {
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('{ArrowLeft}');
    await heading(/Marco B./);
    await waitFor(() => expect(commands('skip_doubt')[0]?.args).toEqual({ id: 'd1' }));

    await user.keyboard('z');
    expect(await heading(/Create the project/)).toBeInTheDocument();
    await waitFor(() => expect(commands('reopen_doubt')[0]?.args).toEqual({ id: 'd1' }));
  });

  it('takes an answer back with Undo', async () => {
    const { user } = renderScreen();
    await user.click(await screen.findByRole('button', { name: /Accept the proposal/ }));
    await heading(/Marco B./);
    await user.click(screen.getByRole('button', { name: /^Undo/ }));
    expect(await heading(/Create the project/)).toBeInTheDocument();
    await waitFor(() => expect(commands('unanswer_doubt')[0]?.args).toEqual({ id: 'd1' }));
    expect(screen.getByRole('status')).toHaveTextContent('Choice undone');
  });

  it('settles the same new project proposed for another source with one answer', async () => {
    const other = doubt({
      ...NEW_PROJECT,
      id: 'd3',
      subject: {
        ...NEW_PROJECT.subject,
        project: { name: 'contract  RENEWALS', description: '', icon: null, color: null },
      },
    });
    core.doubts = [{ ...NEW_PROJECT, together: ['d3'] }, other, SAME_PERSON];
    core.together.set('d1', ['d3']);
    const { user } = renderScreen();
    await heading(/Create the project/);
    expect(screen.getByText('1 of 3')).toBeInTheDocument();
    const sibling = /contract\s+RENEWALS/;
    expect(screen.queryAllByText(sibling)).not.toHaveLength(0);
    await user.keyboard('{ArrowRight}');
    expect(await heading(/Marco B./)).toBeInTheDocument();
    await waitFor(() => expect(screen.queryAllByText(sibling)).toHaveLength(0));
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(1));

    // Undo brings both back, the one answered first on top.
    await user.keyboard('z');
    expect(await heading('Create the project “Contract renewals”?')).toBeInTheDocument();
    expect(await screen.findAllByText(sibling)).not.toHaveLength(0);
    await waitFor(() => expect(commands('unanswer_doubt')[0]?.args).toEqual({ id: 'd1' }));

    await user.keyboard('3');
    expect(await heading(/Marco B./)).toBeInTheDocument();
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(2));
    expect(commands('answer_doubt').map((call) => call.args.id)).toEqual(['d1', 'd1']);
  });

  it('leaves a card the core did not answer with the one answered, whatever its name', async () => {
    // The same name, but the core answers only the card answered: the other stays.
    const other = doubt({
      ...NEW_PROJECT,
      id: 'd3',
      subject: {
        ...NEW_PROJECT.subject,
        project: { name: 'contract  RENEWALS', description: '', icon: null, color: null },
      },
    });
    core.doubts = [NEW_PROJECT, SAME_PERSON, other];
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('{ArrowRight}');
    expect(await heading(/Marco B./)).toBeInTheDocument();
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(1));
    await user.keyboard('{ArrowRight}');
    expect(await heading(/contract\s+RENEWALS/)).toBeInTheDocument();
  });

  it('sets aside the cards an answer settles while it is on its way', async () => {
    const sibling = doubt({ ...NEW_PROJECT, id: 'd3', together: ['d1'] });
    core.doubts = [{ ...NEW_PROJECT, together: ['d3'] }, SAME_PERSON, sibling];
    core.together.set('d1', ['d3']);
    core.holding = true;
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('{ArrowRight}');
    expect(await heading(/Marco B./)).toBeInTheDocument();
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(1));
    // The first answer is held: the sibling is not the next card, so it can't be answered.
    await user.keyboard('{ArrowRight}');
    await waitFor(() => expect(screen.queryByRole('heading', { name: /Marco B./ })).toBeNull());
    expect(screen.queryByRole('heading', { name: /Create the project/ })).toBeNull();
    act(() => core.held.splice(0).forEach((release) => release()));
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(2));
    act(() => core.held.splice(0).forEach((release) => release()));
    expect(commands('answer_doubt').map((call) => call.args.id)).toEqual(['d1', 'd2']);
    expect(screen.queryByText(/doubt changed/)).toBeNull();
  });

  it('brings back a card set aside that the core did not answer, where it was', async () => {
    // d3 comes before d2: answered alone, d1 gives it back its place, ahead of d2.
    const sibling = doubt({ ...NEW_PROJECT, id: 'd3', together: ['d1'] });
    core.doubts = [{ ...NEW_PROJECT, together: ['d3'] }, sibling, SAME_PERSON];
    core.holding = true;
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('{ArrowRight}');
    expect(await heading(/Marco B./)).toBeInTheDocument();
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(1));
    // While the answer waits, d3 is not counted as done.
    const bar = screen.getByRole('progressbar', { name: 'Progress' });
    expect(bar.querySelectorAll('[data-step="done"]')).toHaveLength(1);
    core.holding = false;
    act(() => core.held.splice(0).forEach((release) => release()));
    expect(await heading(/Create the project/)).toBeInTheDocument();
    await user.keyboard('{ArrowRight}');
    expect(await heading(/Marco B./)).toBeInTheDocument();
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(2));
    expect(commands('answer_doubt').map((call) => call.args.id)).toEqual(['d1', 'd3']);
  });

  it('focuses a card that comes back into an empty queue', async () => {
    const sibling = doubt({ ...NEW_PROJECT, id: 'd3', together: ['d1'] });
    core.doubts = [{ ...NEW_PROJECT, together: ['d3'] }, sibling];
    core.holding = true;
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('{ArrowRight}');
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(1));
    // The queue is empty for a while: it says so, and the card that left is gone. Its exit
    // takes animation frames after the one in which the answer moved the focus, so that
    // move is over too, and nothing left will move the focus when the card comes back.
    // The focus is not on the stage: the answer focused the leaving card's question, and
    // it went with the card.
    await waitFor(() => {
      expect(document.querySelector('.ds-empty')).not.toBeNull();
      expect(screen.queryByRole('heading', { name: /Create the project/ })).toBeNull();
      expect(document.body).toHaveFocus();
    });
    act(() => core.held.splice(0).forEach((release) => release()));
    const back = await heading(/Create the project/);
    await waitFor(() => expect(back).toHaveFocus());
  });

  it('focuses a card that comes back into an empty queue when the frame comes first', async () => {
    // On a busy machine the frame the refocus waits for can come before the render that
    // brings the card back. Here the frame is taken as soon as the answer asks for it,
    // which is before any render it causes.
    const sibling = doubt({ ...NEW_PROJECT, id: 'd3', together: ['d1'] });
    core.doubts = [{ ...NEW_PROJECT, together: ['d3'] }, sibling];
    core.holding = true;
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('{ArrowRight}');
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(1));
    await waitFor(() => {
      expect(document.querySelector('.ds-empty')).not.toBeNull();
      expect(screen.queryByRole('heading', { name: /Create the project/ })).toBeNull();
      expect(document.body).toHaveFocus();
    });
    const frame = vi.spyOn(window, 'requestAnimationFrame').mockImplementation((callback) => {
      queueMicrotask(() => callback(performance.now()));
      return 0;
    });
    try {
      act(() => core.held.splice(0).forEach((release) => release()));
      const back = await heading(/Create the project/);
      await waitFor(() => expect(back).toHaveFocus());
    } finally {
      frame.mockRestore();
    }
  });

  it('puts the cards set aside back in place when the answer fails', async () => {
    // d5 was skipped, d3 still to do: both settle with d1, whose answer fails.
    const skippedSibling = doubt({ ...NEW_PROJECT, id: 'd5', together: ['d1', 'd3'] });
    const sibling = doubt({ ...NEW_PROJECT, id: 'd3', together: ['d1', 'd5'] });
    core.doubts = [
      skippedSibling,
      { ...NEW_PROJECT, together: ['d3', 'd5'] },
      SAME_PERSON,
      sibling,
    ];
    core.failing.add('answer_doubt');
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('{ArrowLeft}');
    await waitFor(() => expect(commands('skip_doubt')).toHaveLength(1));
    await user.keyboard('{ArrowRight}');
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(1));
    // d1 is back on top, d3 right after it, then d2; d5 is skipped again.
    expect(await heading(/Create the project/)).toBeInTheDocument();
    const bar = screen.getByRole('progressbar', { name: 'Progress' });
    await waitFor(() => expect(bar.querySelectorAll('[data-step="skip"]')).toHaveLength(1));
    core.failing.clear();
    await user.keyboard('{ArrowLeft}');
    expect(await heading(/Create the project/)).toBeInTheDocument();
    await user.keyboard('{ArrowLeft}');
    expect(await heading(/Marco B./)).toBeInTheDocument();
    await waitFor(() => expect(commands('skip_doubt')).toHaveLength(3));
    expect(commands('skip_doubt').map((call) => call.args.id)).toEqual(['d5', 'd1', 'd3']);
  });

  it('leaves a card set aside by an answer when its skip fails meanwhile', async () => {
    // d3 is skipped, then d1 answered at once: the skip fails while the answer waits.
    const sibling = doubt({ ...NEW_PROJECT, id: 'd3', together: ['d1'] });
    core.doubts = [sibling, { ...NEW_PROJECT, together: ['d3'] }, SAME_PERSON];
    core.together.set('d1', ['d3']);
    core.skipFailsLater = true;
    core.holding = true;
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('{ArrowLeft}');
    await waitFor(() => expect(commands('skip_doubt')).toHaveLength(1));
    await user.keyboard('{ArrowRight}');
    expect(await heading(/Marco B./)).toBeInTheDocument();
    // The skip fails while d1's answer is still on its way: d3 stays aside, d2 on top.
    act(() => core.held.splice(0).forEach((release) => release()));
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(1));
    await user.keyboard('{ArrowRight}');
    core.holding = false;
    act(() => core.held.splice(0).forEach((release) => release()));
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(2));
    expect(commands('answer_doubt').map((call) => call.args.id)).toEqual(['d1', 'd2']);
  });

  it('undoes an answer whose cards were set aside, all of them back on top', async () => {
    const sibling = doubt({ ...NEW_PROJECT, id: 'd3', together: ['d1'] });
    core.doubts = [{ ...NEW_PROJECT, together: ['d3'] }, SAME_PERSON, sibling];
    core.together.set('d1', ['d3']);
    core.holding = true;
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('{ArrowRight}');
    expect(await heading(/Marco B./)).toBeInTheDocument();
    // Undo while the answer waits: d1 is back at once, d3 with it once the core says.
    await user.keyboard('z');
    expect(await heading(/Create the project/)).toBeInTheDocument();
    core.holding = false;
    act(() => core.held.splice(0).forEach((release) => release()));
    await waitFor(() => expect(commands('unanswer_doubt')[0]?.args).toEqual({ id: 'd1' }));
    await user.keyboard('{ArrowLeft}');
    expect(await heading(/Create the project/)).toBeInTheDocument();
    await user.keyboard('{ArrowLeft}');
    expect(await heading(/Marco B./)).toBeInTheDocument();
    await waitFor(() => expect(commands('skip_doubt')).toHaveLength(2));
    expect(commands('skip_doubt').map((call) => call.args.id)).toEqual(['d1', 'd3']);
  });

  it('drops the skip of a card the core answered with another', async () => {
    const sibling = doubt({ ...NEW_PROJECT, id: 'd5', together: ['d1'] });
    core.doubts = [sibling, { ...NEW_PROJECT, together: ['d5'] }, SAME_PERSON];
    core.together.set('d1', ['d5']);
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('{ArrowLeft}');
    await waitFor(() => expect(commands('skip_doubt')).toHaveLength(1));
    await user.keyboard('{ArrowRight}');
    expect(await heading(/Marco B./)).toBeInTheDocument();
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(1));
    // Answered with d1, d5 is no longer skipped: Undo takes back the answer, then nothing.
    await user.keyboard('z');
    await waitFor(() => expect(commands('unanswer_doubt')[0]?.args).toEqual({ id: 'd1' }));
    expect(await heading(/Create the project/)).toBeInTheDocument();
    await waitFor(() => expect(screen.getByRole('button', { name: /^Undo/ })).toBeDisabled());
    expect(commands('reopen_doubt')).toHaveLength(0);
  });

  it('creates a new project with another name, icon and colour', async () => {
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('2');
    const editor = await screen.findByRole('group', { name: /New project with name/ });
    const name = within(editor).getByRole('textbox', { name: 'Project name' });
    expect(name).toHaveFocus();
    await user.clear(name);
    await user.type(name, 'Renewals 2027');
    await user.click(within(editor).getByRole('radio', { name: 'Rocket' }));
    await user.click(within(editor).getByRole('radio', { name: 'Coral' }));
    expect(within(editor).getByRole('button', { name: /Create “Renewals 2027”/ })).toBeEnabled();
    await user.click(name);
    await user.keyboard('{Enter}');
    await heading(/Marco B./);
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(1));
    expect(commands('answer_doubt')[0]?.args).toEqual({
      id: 'd1',
      option: 'yes',
      project: { name: 'Renewals 2027', icon: 'rocket-launch', color: 'pc1' },
      other: null,
    });
  });

  it('goes back from the editor with Escape, without answering', async () => {
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.click(screen.getByRole('button', { name: /Yes, but change the name/ }));
    const name = await screen.findByRole('textbox', { name: 'Project name' });
    await user.clear(name);
    expect(screen.getByRole('button', { name: /Create “untitled”/ })).toBeDisabled();
    await user.keyboard('{Escape}');
    expect(await heading(/Create the project/)).toBeInTheDocument();
    expect(commands('answer_doubt')).toHaveLength(0);
  });

  it('offers the skipped doubts again when the queue is done', async () => {
    core.doubts = [{ ...NEW_PROJECT, state: 'skipped' }, SAME_PERSON];
    const { user } = renderScreen();
    await heading(/Marco B./);
    await user.keyboard('{ArrowLeft}');
    expect(await heading("That's all for now")).toBeInTheDocument();
    expect(screen.getByText(/You skipped 2 doubts/)).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Go back to the 2 skipped' }));
    expect(await heading(/Create the project/)).toBeInTheDocument();
    await waitFor(() =>
      expect(commands('reopen_doubt').map((call) => call.args.id)).toEqual(['d1', 'd2']),
    );
  });

  it('says when an answer cannot be saved, and keeps the card', async () => {
    const { invoke } = await import('@tauri-apps/api/core');
    vi.mocked(invoke).mockImplementationOnce(() => Promise.resolve(core.doubts));
    vi.mocked(invoke).mockImplementationOnce(() => Promise.reject(new Error('storage')));
    const { user, onNotice } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('{ArrowRight}');
    await waitFor(() =>
      expect(onNotice).toHaveBeenCalledWith("Couldn't save the answer. Try again."),
    );
    expect(await heading(/Create the project/)).toBeInTheDocument();
  });
});

describe('Doubts listed again, and answers that fail', () => {
  const undoButton = () => screen.getByRole('button', { name: /^Undo/ });

  beforeEach(() => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
  });

  it('does not bring back a card answered a moment ago when the doubts are listed again', async () => {
    core.tauri = true;
    core.holding = true;
    const { user } = renderScreen();
    await heading(/Create the project/);
    await listening();
    await user.keyboard('{ArrowRight}');
    await heading(/Marco B./);
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(1));

    // The curator ends a run while the answer is still on its way.
    doubtsChanged();
    act(() => core.held.shift()?.());
    await waitFor(() => expect(commands('list_doubts')).toHaveLength(2));

    core.holding = false;
    await user.keyboard('{ArrowRight}');
    expect(await heading('All clear')).toBeInTheDocument();
    expect(screen.getByText('2 of 2 resolved')).toBeInTheDocument();
  });

  it('adds the new doubts and drops the ones the core withdrew', async () => {
    core.tauri = true;
    const { user } = renderScreen();
    await heading(/Create the project/);
    await listening();
    expect(screen.getByText('1 of 2')).toBeInTheDocument();

    // The maintenance pass settled “Marco B.” and asked about the press kit.
    core.doubts = [NEW_PROJECT, STALE_ACTION];
    doubtsChanged();
    await waitFor(() => expect(commands('list_doubts')).toHaveLength(2));
    await waitFor(() => expect(screen.queryByText(/Marco B./)).not.toBeInTheDocument());
    expect(screen.getByText('1 of 2')).toBeInTheDocument();

    await user.keyboard('{ArrowRight}');
    expect(await heading(/press kit/)).toBeInTheDocument();
    await user.keyboard('{ArrowRight}');
    expect(await heading('All clear')).toBeInTheDocument();
  });

  it('refreshes the open card when the knowledge behind it changes (B16)', async () => {
    core.tauri = true;
    renderScreen();
    await heading('Create the project “Contract renewals”?');
    await listening();
    // The project's name changes elsewhere: the card that asks about it follows.
    const renamed = doubt({
      ...NEW_PROJECT,
      subject: {
        ...NEW_PROJECT.subject,
        project: { name: 'Renewals', description: '', icon: 'book-open', color: 'pc4' },
      },
    });
    core.doubts = [renamed, SAME_PERSON];
    changed(['projects']);
    expect(await heading('Create the project “Renewals”?')).toBeInTheDocument();
    expect(screen.getByText('1 of 2')).toBeInTheDocument();
  });

  it('moves a card between the queue and the skipped ones on a re-list (B16)', async () => {
    core.tauri = true;
    const { user } = renderScreen();
    await heading(/Create the project/);
    await listening();

    // Skipped elsewhere (another window): it leaves the queue for the skipped ones.
    core.doubts = [{ ...NEW_PROJECT, state: 'skipped' }, SAME_PERSON];
    doubtsChanged();
    expect(await heading(/Marco B./)).toBeInTheDocument();
    await user.keyboard('{ArrowLeft}');
    expect(await heading("That's all for now")).toBeInTheDocument();
    expect(screen.getByText(/You skipped 2 doubts/)).toBeInTheDocument();

    // Opened again elsewhere: back in the queue.
    core.doubts = [NEW_PROJECT, { ...SAME_PERSON, state: 'skipped' }];
    doubtsChanged();
    expect(await heading(/Create the project/)).toBeInTheDocument();
  });

  it('keeps the card being edited when the doubts are listed again', async () => {
    core.tauri = true;
    const { user } = renderScreen();
    await heading(/Create the project/);
    await listening();
    await user.keyboard('2');
    const name = await screen.findByRole('textbox', { name: 'Project name' });
    await user.clear(name);
    await user.type(name, 'Renewals 2027');

    // The card being edited is gone from the core's list (answered in another window):
    // without the protection the re-list would withdraw it under the user's hands.
    core.doubts = [SAME_PERSON];
    doubtsChanged();
    await waitFor(() => expect(commands('list_doubts')).toHaveLength(2));
    // Let the merge run.
    await act(async () => {});
    expect(screen.getByRole('textbox', { name: 'Project name' })).toHaveValue('Renewals 2027');
    expect(screen.getByRole('textbox', { name: 'Project name' })).toHaveFocus();

    // Another version of it, while it is still being edited: the user's text stays too.
    const renamed = doubt({
      ...NEW_PROJECT,
      subject: {
        ...NEW_PROJECT.subject,
        project: { name: 'Something else', description: '', icon: null, color: null },
      },
    });
    core.doubts = [renamed, SAME_PERSON];
    doubtsChanged();
    await waitFor(() => expect(commands('list_doubts')).toHaveLength(3));
    await act(async () => {});
    expect(screen.getByRole('textbox', { name: 'Project name' })).toHaveValue('Renewals 2027');
  });

  it('says when the doubts cannot be listed again, and keeps the cards', async () => {
    core.tauri = true;
    const { user } = renderScreen();
    await heading(/Create the project/);
    await listening();

    core.failing.add('list_doubts');
    doubtsChanged();
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'Couldn’t read the doubts again: these cards may be out of date.',
    );
    expect(screen.getByRole('heading', { level: 2, name: /Create the project/ })).toBeVisible();

    core.failing.delete('list_doubts');
    await user.click(screen.getByRole('button', { name: 'Try again' }));
    await waitFor(() => expect(screen.queryByRole('alert')).not.toBeInTheDocument());
  });

  it('says when the doubts cannot be read, never that there are none', async () => {
    core.failing.add('list_doubts');
    const { user } = renderScreen();
    expect(await heading('Couldn’t read the doubts.')).toBeInTheDocument();
    expect(screen.queryByText('All clear')).not.toBeInTheDocument();

    core.failing.delete('list_doubts');
    await user.click(screen.getByRole('button', { name: 'Try again' }));
    expect(await heading(/Create the project/)).toBeInTheDocument();
  });

  it('puts a skip back as it was when it cannot be saved', async () => {
    core.failing.add('skip_doubt');
    const { user, onNotice } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('{ArrowLeft}');
    await waitFor(() =>
      expect(onNotice).toHaveBeenCalledWith("Couldn't save the answer. Try again."),
    );
    expect(await heading(/Create the project/)).toBeInTheDocument();
    // Nothing to take back: the skip never happened.
    expect(undoButton()).toBeDisabled();
  });

  it('leaves the other cards where they were when the answer fails', async () => {
    const sibling = doubt({
      ...NEW_PROJECT,
      id: 'd5',
      subject: {
        ...NEW_PROJECT.subject,
        project: { name: 'contract  RENEWALS', description: '', icon: null, color: null },
      },
    });
    core.doubts = [sibling, NEW_PROJECT, SAME_PERSON];
    const { user, onNotice } = renderScreen();
    await heading(/contract\s+RENEWALS/);
    await user.keyboard('{ArrowLeft}');
    await heading('Create the project “Contract renewals”?');
    await waitFor(() => expect(commands('skip_doubt')).toHaveLength(1));

    core.failing.add('answer_doubt');
    await user.keyboard('{ArrowRight}');
    await waitFor(() =>
      expect(onNotice).toHaveBeenCalledWith("Couldn't save the answer. Try again."),
    );
    expect(await heading('Create the project “Contract renewals”?')).toBeInTheDocument();

    // The sibling is skipped again, and its skip can still be taken back.
    expect(undoButton()).toBeEnabled();
    await user.keyboard('z');
    expect(await heading(/contract\s+RENEWALS/)).toBeInTheDocument();
    await waitFor(() => expect(commands('reopen_doubt')[0]?.args).toEqual({ id: 'd5' }));
  });

  it('keeps an answer when taking it back cannot be saved', async () => {
    core.failing.add('unanswer_doubt');
    const { user, onNotice } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('{ArrowRight}');
    await heading(/Marco B./);
    await user.keyboard('z');
    await waitFor(() =>
      expect(onNotice).toHaveBeenCalledWith("Couldn't save the answer. Try again."),
    );
    expect(await heading(/Marco B./)).toBeInTheDocument();
    // The answer stands, so it can be taken back again.
    expect(undoButton()).toBeEnabled();
    await user.keyboard('z');
    await waitFor(() => expect(commands('unanswer_doubt')).toHaveLength(2));
  });

  it('keeps aside the skipped doubts that cannot be opened again', async () => {
    core.doubts = [{ ...NEW_PROJECT, state: 'skipped' }, SAME_PERSON];
    core.failing.add('reopen_doubt:d1');
    const { user, onNotice } = renderScreen();
    await heading(/Marco B./);
    await user.keyboard('{ArrowLeft}');
    await user.click(await screen.findByRole('button', { name: 'Go back to the 2 skipped' }));
    await waitFor(() =>
      expect(onNotice).toHaveBeenCalledWith("Couldn't save the answer. Try again."),
    );
    // “Marco B.” is open again; the new project is still skipped.
    await waitFor(() => expect(screen.queryByText(/Create the project/)).not.toBeInTheDocument());
    expect(await heading(/Marco B./)).toBeInTheDocument();
    await user.keyboard('{ArrowLeft}');
    expect(await heading("That's all for now")).toBeInTheDocument();
    expect(screen.getByText(/You skipped 2 doubts/)).toBeInTheDocument();
  });
});

describe('Doubts of the maintenance pass', () => {
  it('shows two projects side by side, each with its own quote', async () => {
    core.doubts = [SAME_PROJECT];
    const { user, onOpenCitation } = renderScreen();
    const card = (await heading('Are “Orsa app” and “Orsa” the same project?')).closest('article');
    const top = within(card as HTMLElement);
    expect(top.getByText('Orsa app')).toBeInTheDocument();
    expect(top.getByText('No description')).toBeInTheDocument();
    expect(top.getByText('The loyalty app for the bakeries')).toBeInTheDocument();
    expect(top.getByText('Stays')).toBeInTheDocument();
    expect(top.queryByText('Why I have a doubt')).not.toBeInTheDocument();
    // The quotes come from two sources: the card names none of them.
    expect(top.getByText('Asked by the curator')).toBeInTheDocument();
    expect(top.getByRole('button', { name: /Yes, merge into “Orsa”/ })).toHaveTextContent(
      'my proposal',
    );
    expect(top.getByRole('button', { name: /No, they're two projects/ })).toBeInTheDocument();

    // Each quote opens its own source.
    await user.click(top.getByRole('button', { name: 'Open Orsa brief at the passage' }));
    expect(onOpenCitation).toHaveBeenCalledWith(SAME_PROJECT.quotes[1], BRIEF);
    await user.click(top.getByRole('button', { name: 'Open Weekly sync at 02:05' }));
    expect(onOpenCitation).toHaveBeenCalledWith(SAME_PROJECT.quotes[0], SYNC);

    await user.keyboard('1');
    expect(await heading('All clear')).toBeInTheDocument();
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(1));
    expect(commands('answer_doubt')[0]?.args).toEqual({
      id: 'd3',
      option: 'project:orsa',
      project: null,
      other: null,
    });
  });

  it('shows a quote without its Markdown marks', async () => {
    core.doubts = [
      doubt({
        ...STALE_ACTION,
        quotes: [quote('brief', '- **Anna Rossi**: finish the [analysis](https://x.test/a)', null)],
      }),
    ];
    const { user, onOpenCitation } = renderScreen();
    const card = (await heading('Is “Prepare the press kit” still open?')).closest('article');
    const top = within(card as HTMLElement);
    expect(top.getByText('Anna Rossi: finish the analysis')).toBeInTheDocument();
    // Opening the passage still uses the stored quote, not the displayed one.
    await user.click(top.getByRole('button', { name: /passage/i }));
    expect(onOpenCitation).toHaveBeenCalledWith(
      expect.objectContaining({
        quote: '- **Anna Rossi**: finish the [analysis](https://x.test/a)',
      }),
      BRIEF,
    );
  });

  it('shows a quote from a meeting as it was said', async () => {
    const speech = 'we said 2 * 3 * 4, snake_case_name, # 5, [sic], a > b\n- one\n1. two';
    core.doubts = [
      doubt({
        ...STALE_ACTION,
        source: SYNC,
        sources: [SYNC],
        quotes: [quote('sync', speech, 5_000)],
      }),
    ];
    renderScreen();
    const card = (await heading('Is “Prepare the press kit” still open?')).closest('article');
    expect(
      within(card as HTMLElement).getByText(
        (_, el) => el?.tagName === 'Q' && el.textContent === speech,
      ),
    ).toBeInTheDocument();
  });

  it('asks whether a forgotten action is still open', async () => {
    core.doubts = [STALE_ACTION];
    const { user } = renderScreen();
    const card = (await heading('Is “Prepare the press kit” still open?')).closest('article');
    const top = within(card as HTMLElement);
    expect(top.getByText('Nobody has mentioned it for 44 days')).toBeInTheDocument();
    expect(top.getByText("I'll prepare the press kit")).toBeInTheDocument();
    const labels = top
      .getAllByRole('button')
      .filter((button) => button.classList.contains('ds-opt'))
      .map((button) => button.querySelector('.ds-ol')?.textContent);
    expect(labels).toEqual(['Yes, still open', "No, it's done", 'No, it was dropped']);
    expect(top.getByRole('button', { name: /No, it's done/ })).toHaveTextContent('my proposal');

    await user.keyboard('3');
    expect(await heading('All clear')).toBeInTheDocument();
    await waitFor(() => expect(commands('answer_doubt')[0]?.args.option).toBe('dropped'));
  });

  it('read the same in Italian', () => {
    const tIt = createTranslate(createBundle('it'));
    expect(question(tIt, SAME_PROJECT)).toBe('«Orsa app» e «Orsa» sono lo stesso progetto?');
    expect(choices(tIt, SAME_PROJECT).map((choice) => choice.label)).toEqual([
      'Sì, uniscilo a «Orsa»',
      'No, sono due progetti',
      'Un altro progetto…',
    ]);
    expect(question(tIt, STALE_ACTION)).toBe('«Prepare the press kit» è ancora aperta?');
    expect(choices(tIt, STALE_ACTION).map((choice) => choice.label)).toEqual([
      'Sì, è ancora aperta',
      'No, è fatta',
      'No, è stata abbandonata',
    ]);
  });

  it('keep the old wording for an action a source says is done', () => {
    const closed = doubt({ ...STALE_ACTION, subject: { ...STALE_ACTION.subject, stale: false } });
    expect(question(t, closed)).toBe('Is the action “Prepare the press kit” done?');
  });
});

describe('Doubt cards', () => {
  it('ask about items, updates, closed actions and replaced decisions', () => {
    const item = (subject: Partial<DoubtCard['subject']>, kind: DoubtCard['kind'] = 'item') =>
      doubt({
        id: 'x',
        kind,
        subject: { ...NEW_PROJECT.subject, project: null, ...subject },
      });
    expect(question(t, item({ text: 'Send the keys', itemKind: 'action' }))).toBe(
      'Add the action “Send the keys”?',
    );
    expect(
      question(
        t,
        item({ text: 'Release in February', other: 'Release in January', updates: true }),
      ),
    ).toBe('Does “Release in February” update “Release in January”?');
    expect(question(t, item({ text: 'Send the keys' }, 'closeAction'))).toBe(
      'Is the action “Send the keys” done?',
    );
    expect(question(t, item({ text: 'February', other: 'January' }, 'replaceDecision'))).toBe(
      'Does “February” replace “January”?',
    );
    expect(question(t, item({}, 'assignment'))).toBe("The curator isn't sure about this change.");
  });

  it('name each known person when there are several', () => {
    const many = doubt({
      ...SAME_PERSON,
      options: [
        { key: 'person:a', person: 'Marco Bassi', project: null },
        { key: 'person:b', person: 'Marco Bianchi', project: null },
        { key: 'no', person: null, project: null },
      ],
    });
    expect(question(t, many)).toBe('Is “Marco B.” someone you already know?');
    expect(choices(t, many).map((choice) => choice.label)).toEqual([
      "Yes, it's Marco Bassi",
      "Yes, it's Marco Bianchi",
      'No, someone new',
      "It's someone else…",
    ]);
  });

  it('count a drag as an answer when it goes far or fast enough', () => {
    expect(dragOutcome(120, 0)).toBe('accept');
    expect(dragOutcome(40, 800)).toBe('accept');
    expect(dragOutcome(20, 800)).toBe('stay');
    expect(dragOutcome(-115, 0)).toBe('skip');
    expect(dragOutcome(-40, -700)).toBe('skip');
    expect(dragOutcome(80, 100)).toBe('stay');
  });
});

describe('Doubts progress with many doubts', () => {
  const many = (count: number) =>
    Array.from({ length: count }, (_, index) =>
      doubt({ id: `m${index}`, kind: 'samePerson', ...{ proposal: 'no' } }),
    );

  it('keeps one step per doubt and the counter for few doubts', async () => {
    core.doubts = many(3);
    renderScreen();
    const bar = await screen.findByRole('progressbar', { name: 'Progress' });
    expect(bar).toHaveAttribute('aria-valuetext', '1 of 3');
    expect(bar).not.toHaveAttribute('data-compact');
    expect(bar.querySelectorAll('.ds-step')).toHaveLength(3);
    expect(screen.getByText('1 of 3')).toBeInTheDocument();
  });

  it('turns into a compact bar past 20 doubts, with the counter and what is done', async () => {
    core.doubts = many(91);
    const { user } = renderScreen();
    const bar = await screen.findByRole('progressbar', { name: 'Progress' });
    expect(bar).toHaveAttribute('data-compact', 'true');
    expect(bar).toHaveAttribute('aria-valuemax', '91');
    expect(bar).toHaveAttribute('aria-valuetext', '1 of 91');
    expect(screen.getByText('1 of 91')).toBeInTheDocument();
    await user.keyboard('{ArrowRight}');
    await waitFor(() => {
      expect(screen.getByText('2 of 91')).toBeInTheDocument();
    });
    expect(bar).toHaveAttribute('aria-valuenow', '1');
    expect(bar.querySelectorAll('[data-step="done"]')).toHaveLength(1);
  });
});

describe('Doubts in the sidebar', () => {
  it('shows how many are waiting', () => {
    render(
      <I18nProvider locale="en">
        <Sidebar
          active="home"
          collapsed={false}
          counts={{ doubts: 3 }}
          onNavigate={vi.fn()}
          onToggle={vi.fn()}
          onRecord={vi.fn()}
          onCommandBar={vi.fn()}
        />
      </I18nProvider>,
    );
    const link = screen.getByRole('link', { name: 'Doubts, 3 waiting' });
    expect(link).toHaveTextContent('3');
  });
});

describe('Another person or project (#148)', () => {
  const picker = (name: string | RegExp) => screen.findByRole('group', { name });
  const options = (list: HTMLElement) =>
    within(list)
      .getAllByRole('option')
      .map((option) => option.querySelector('.ds-pick-name')?.textContent);

  beforeEach(() => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
  });

  it('offers a third answer to a same-person doubt, and in Italian', () => {
    expect(choices(t, SAME_PERSON).at(-1)).toMatchObject({
      option: 'other',
      label: "It's someone else…",
      pick: true,
    });
    const tIt = createTranslate(createBundle('it'));
    expect(choices(tIt, SAME_PERSON).at(-1)?.label).toBe('È un’altra persona…');
    expect(choices(tIt, NEW_PROJECT).at(-1)?.label).toBe('Un altro progetto…');
  });

  it('answers with another person found by a search', async () => {
    core.doubts = [SOMEONE];
    const { user } = renderScreen();
    await heading(/Marco B./);
    await user.keyboard('3');
    const group = await picker('Who is “Marco B.”?');
    const search = within(group).getByLabelText('Search people');
    await waitFor(() => expect(search).toHaveFocus());
    const list = within(group).getByRole('listbox', { name: 'People' });
    // The people the doubt is about are not offered again.
    await waitFor(() => expect(options(list)).toEqual(['Anna Rossi', 'Luca Verdi']));

    // An alias finds the person too.
    await user.keyboard('annina');
    await waitFor(() => expect(options(list)).toEqual(['Anna Rossi']));
    await user.keyboard('{ArrowDown}{Enter}');

    expect(await heading('All clear')).toBeInTheDocument();
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(1));
    expect(commands('answer_doubt')[0]?.args).toEqual({
      id: 'd2',
      option: 'other',
      project: null,
      other: { ids: ['anna'], newName: null },
    });
    expect(screen.getByRole('status')).toHaveTextContent('Answered: Anna Rossi');
    await user.click(screen.getByRole('button', { name: /^Undo/ }));
    await waitFor(() => expect(commands('unanswer_doubt')[0]?.args).toEqual({ id: 'd2' }));
  });

  it('adds someone new with the name typed', async () => {
    core.doubts = [SOMEONE];
    const { user } = renderScreen();
    await heading(/Marco B./);
    await user.click(screen.getByRole('button', { name: /It's someone else/ }));
    const group = await picker('Who is “Marco B.”?');
    const list = within(group).getByRole('listbox', { name: 'People' });
    await waitFor(() => expect(options(list)).toHaveLength(2));
    await user.keyboard('Marco  Bellini');
    await waitFor(() => expect(options(list)).toEqual(['Add “Marco Bellini” as a new person']));
    // A name somebody already goes by is that person, not a new one.
    await user.clear(within(group).getByLabelText(/^Search/));
    await user.keyboard('annina');
    await waitFor(() => expect(options(list)).toEqual(['Anna Rossi']));
    await user.clear(within(group).getByLabelText(/^Search/));
    await user.keyboard('Marco Bellini');
    await user.click(await within(list).findByRole('option', { name: /Marco Bellini/ }));

    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(1));
    expect(commands('answer_doubt')[0]?.args.other).toEqual({ ids: [], newName: 'Marco Bellini' });
  });

  it('goes back with Escape, without answering, to the option it came from', async () => {
    core.doubts = [SOMEONE];
    const { user } = renderScreen();
    await heading(/Marco B./);
    await user.keyboard('3');
    await picker('Who is “Marco B.”?');
    await user.keyboard('{Escape}');
    const back = await screen.findByRole('button', { name: /It's someone else/ });
    await waitFor(() => expect(back).toHaveFocus());
    expect(commands('answer_doubt')).toHaveLength(0);
    expect(screen.queryByRole('group', { name: 'Who is “Marco B.”?' })).not.toBeInTheDocument();
  });

  it('ticks two projects, one of them new, and confirms with ⌘↵', async () => {
    core.doubts = [NEW_PROJECT];
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('4');
    const group = await picker('Which projects does this source belong to?');
    const list = within(group).getByRole('listbox', { name: 'Projects' });
    // An archived project is not offered.
    await waitFor(() => expect(options(list)).toEqual(['Orsa', 'Website', 'Legal review']));
    expect(within(group).getByRole('button', { name: /Choose a project/ })).toBeDisabled();

    await user.keyboard('web{Enter}');
    await user.clear(within(group).getByLabelText(/^Search/));
    await user.keyboard('Contracts 2027');
    await user.click(await within(list).findByRole('option', { name: /Contracts 2027/ }));
    const chosen = within(group).getByRole('group', { name: 'Chosen' });
    expect(within(chosen).getByRole('button', { name: 'Remove Website' })).toBeInTheDocument();
    expect(
      within(chosen).getByRole('button', { name: 'Remove Contracts 2027' }),
    ).toBeInTheDocument();

    await user.keyboard('{Meta>}{Enter}{/Meta}');
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(1));
    expect(commands('answer_doubt')[0]?.args).toEqual({
      id: 'd1',
      option: 'other',
      project: null,
      other: { ids: ['website'], newName: 'Contracts 2027' },
    });
  });

  it.each(['Meta', 'Control'])('confirms the ticked projects with %s+Enter', async (key) => {
    core.doubts = [NEW_PROJECT];
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('4');
    await picker('Which projects does this source belong to?');
    await user.keyboard('web{Enter}');
    await user.keyboard(`{${key}>}{Enter}{/${key}}`);
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(1));
    expect(commands('answer_doubt')[0]?.args.other).toEqual({ ids: ['website'], newName: null });
  });

  it('brings back the cards set aside when another project settles nothing else', async () => {
    // Moved to an existing project, d1 answers no new project: the core settles d1 alone.
    const sibling = doubt({ ...NEW_PROJECT, id: 'd3', together: ['d1'] });
    core.doubts = [{ ...NEW_PROJECT, together: ['d3'] }, sibling, SAME_PERSON];
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('4');
    const group = await picker('Which projects does this source belong to?');
    await user.keyboard('web{Enter}');
    await user.keyboard('{Meta>}{Enter}{/Meta}');
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(1));
    expect(commands('answer_doubt')[0]?.args.other).toEqual({ ids: ['website'], newName: null });
    // d3 is back in its place, before d2: the next answer is d3's.
    await waitFor(() => expect(group).not.toBeInTheDocument());
    await user.keyboard('{ArrowRight}');
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(2));
    expect(commands('answer_doubt').map((call) => call.args.id)).toEqual(['d1', 'd3']);
  });

  it('takes a project out again with its chip', async () => {
    core.doubts = [NEW_PROJECT];
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('4');
    const group = await picker('Which projects does this source belong to?');
    const list = within(group).getByRole('listbox', { name: 'Projects' });
    await user.click(await within(list).findByRole('option', { name: /Orsa/ }));
    await user.click(within(list).getByRole('option', { name: /Legal review/ }));
    await user.click(within(group).getByRole('button', { name: 'Remove Orsa' }));
    await user.click(within(group).getByRole('button', { name: /Assign to 1 project/ }));
    await waitFor(() =>
      expect(commands('answer_doubt')[0]?.args.other).toEqual({ ids: ['legal'], newName: null }),
    );
  });

  it('says when the people cannot be read, and reads them again', async () => {
    core.doubts = [SOMEONE];
    core.failing.add('list_people');
    const { user } = renderScreen();
    await heading(/Marco B./);
    await user.keyboard('3');
    const group = await picker('Who is “Marco B.”?');
    expect(await within(group).findByText('Couldn’t read the people.')).toBeInTheDocument();
    // Never an empty list.
    expect(within(group).queryByRole('listbox')).not.toBeInTheDocument();

    core.failing.delete('list_people');
    await user.click(within(group).getByRole('button', { name: 'Try again' }));
    const list = await within(group).findByRole('listbox', { name: 'People' });
    await waitFor(() => expect(options(list)).toEqual(['Anna Rossi', 'Luca Verdi']));
  });

  it('says so when the library has nobody else', async () => {
    core.doubts = [SOMEONE];
    core.people = PEOPLE.slice(0, 2);
    const { user } = renderScreen();
    await heading(/Marco B./);
    await user.keyboard('3');
    const group = await picker('Who is “Marco B.”?');
    expect(
      await within(group).findByText('No other people yet. Type a name to add one.'),
    ).toBeInTheDocument();
    await user.keyboard('zzz');
    expect(await within(group).findByText(/Add “zzz” as a new person/)).toBeInTheDocument();
  });

  it('keeps the choice when the answer cannot be saved', async () => {
    core.doubts = [SOMEONE];
    core.failing.add('answer_doubt');
    const { user, onNotice } = renderScreen();
    await heading(/Marco B./);
    await user.keyboard('3');
    let group = await picker('Who is “Marco B.”?');
    await user.click(await within(group).findByRole('option', { name: /Luca Verdi/ }));
    await waitFor(() =>
      expect(onNotice).toHaveBeenCalledWith("Couldn't save the answer. Try again."),
    );

    group = await picker('Who is “Marco B.”?');
    expect(within(group).getByRole('alert')).toHaveTextContent('Couldn’t save this answer.');
    const again = within(group).getByRole('button', { name: "It's Luca Verdi" });
    core.failing.delete('answer_doubt');
    await user.click(again);
    expect(await heading('All clear')).toBeInTheDocument();
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(2));
    expect(commands('answer_doubt')[1]?.args.other).toEqual({ ids: ['luca'], newName: null });
  });

  it('gives the chosen person again with ↵ after an answer that failed', async () => {
    core.doubts = [SOMEONE];
    core.failing.add('answer_doubt');
    const { user } = renderScreen();
    await heading(/Marco B./);
    await user.keyboard('3');
    await picker('Who is “Marco B.”?');
    await user.keyboard('luca{Enter}');
    const group = await picker('Who is “Marco B.”?');
    await within(group).findByRole('alert');
    core.failing.delete('answer_doubt');
    // The row chosen before is still chosen: ↵ on it answers, it does not let it go.
    await user.clear(within(group).getByLabelText('Search people'));
    await user.keyboard('luca{Enter}');
    expect(await heading('All clear')).toBeInTheDocument();
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(2));
    expect(commands('answer_doubt')[1]?.args.other).toEqual({ ids: ['luca'], newName: null });
  });

  it('lets the failed choice go when the picker is left with Esc', async () => {
    core.doubts = [SOMEONE];
    core.failing.add('answer_doubt');
    const { user } = renderScreen();
    await heading(/Marco B./);
    await user.keyboard('3');
    let group = await picker('Who is “Marco B.”?');
    await user.click(await within(group).findByRole('option', { name: /Luca Verdi/ }));
    group = await picker('Who is “Marco B.”?');
    expect(await within(group).findByRole('alert')).toBeInTheDocument();
    await user.keyboard('{Escape}');
    await user.click(await screen.findByRole('button', { name: /It's someone else/ }));
    group = await picker('Who is “Marco B.”?');
    expect(within(group).queryByRole('alert')).not.toBeInTheDocument();
  });

  it('starts an assignment with its proposed project ticked, so both can be chosen', async () => {
    const assignment = doubt({
      id: 'd6',
      kind: 'assignment',
      subject: {
        ...SUBJECT,
        project: { name: 'Orsa', description: '', icon: 'cube', color: 'pc5' },
        preselected: ['orsa'],
      },
    });
    core.doubts = [assignment];
    const { user } = renderScreen();
    await heading('Does this source belong to “Orsa”?');
    await user.click(screen.getByRole('button', { name: /Another project/ }));
    const group = await picker('Which projects does this source belong to?');
    const list = within(group).getByRole('listbox', { name: 'Projects' });
    expect(await within(list).findByRole('option', { name: /^Orsa/ })).toHaveAttribute(
      'aria-selected',
      'true',
    );
    await user.click(within(list).getByRole('option', { name: /Website/ }));
    await user.click(within(group).getByRole('button', { name: /Assign to 2 projects/ }));
    await waitFor(() =>
      expect(commands('answer_doubt')[0]?.args.other).toEqual({
        ids: ['orsa', 'website'],
        newName: null,
      }),
    );
  });

  it('says a name belongs to an archived project rather than make it again', async () => {
    core.doubts = [NEW_PROJECT];
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('4');
    const group = await picker('Which projects does this source belong to?');
    await within(group).findByRole('option', { name: /Website/ });
    await user.keyboard('old intranet');
    expect(
      await within(group).findByText(
        '“Old intranet” is an archived project. Take it out of the archive to choose it.',
      ),
    ).toBeInTheDocument();
    expect(within(group).queryByRole('option', { name: /Create the project/ })).toBeNull();
  });

  it('says that a second new project takes the place of the first', async () => {
    core.doubts = [NEW_PROJECT];
    const { user } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('4');
    const group = await picker('Which projects does this source belong to?');
    const list = within(group).getByRole('listbox', { name: 'Projects' });
    await within(list).findByRole('option', { name: /Website/ });
    await user.keyboard('Alpha');
    await user.click(
      await within(list).findByRole('option', { name: /Create the project “Alpha”/ }),
    );
    await user.clear(within(group).getByLabelText(/^Search/));
    await user.keyboard('Beta');
    expect(
      await within(list).findByRole('option', {
        name: /Create the project “Beta”.*Instead of “Alpha”: one new project at a time\./,
      }),
    ).toBeInTheDocument();
  });

  it('reads the doubts again when one changed meanwhile, instead of asking to try again', async () => {
    core.doubts = [SOMEONE];
    core.codes.set('answer_doubt', 'doubt_changed');
    const { user, onNotice } = renderScreen();
    await heading(/Marco B./);
    await user.keyboard('3');
    const group = await picker('Who is “Marco B.”?');
    await user.click(await within(group).findByRole('option', { name: /Luca Verdi/ }));
    await waitFor(() =>
      expect(onNotice).toHaveBeenCalledWith('This doubt changed meanwhile, so I read it again.'),
    );
    expect(onNotice).not.toHaveBeenCalledWith("Couldn't save the answer. Try again.");
    await waitFor(() => expect(commands('list_doubts').length).toBeGreaterThan(1));
    expect(screen.queryByRole('group', { name: 'Who is “Marco B.”?' })).not.toBeInTheDocument();
  });

  it('says in the picker that the new name is someone’s', async () => {
    core.doubts = [SOMEONE];
    core.codes.set('answer_doubt', 'name_taken');
    const { user, onNotice } = renderScreen();
    await heading(/Marco B./);
    await user.keyboard('3');
    let group = await picker('Who is “Marco B.”?');
    await within(group).findByRole('option', { name: /Luca Verdi/ });
    await user.keyboard('Giulia Neri');
    await user.click(await within(group).findByRole('option', { name: /Giulia Neri/ }));
    group = await picker('Who is “Marco B.”?');
    expect(await within(group).findByRole('alert')).toHaveTextContent(
      '“Giulia Neri” is already a name in the library: choose it from the list.',
    );
    expect(onNotice).not.toHaveBeenCalled();
  });
});
