import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, vi } from 'vitest';
import { I18nProvider } from '../i18n/I18nProvider';
import { createBundle, createTranslate } from '../i18n/catalogs';
import type { SourceRow } from '../notes/api';
import type { PersonRow, ProjectRow } from '../knowledge/api';
import type { DoubtCard } from './api';
import DoubtsScreen from './DoubtsScreen';
import { type Call, changed, fakeCore, listener, unexpected } from '../test/core';
import { personRow, projectRow } from '../test/fixtures';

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
      page: null,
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
  page: null,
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

export {
  core,
  doubtsChanged,
  listening,
  t,
  SYNC,
  SUBJECT,
  doubt,
  NEW_PROJECT,
  SAME_PERSON,
  BRIEF,
  quote,
  SAME_PROJECT,
  STALE_ACTION,
  PEOPLE,
  PROJECTS,
  SOMEONE,
  renderScreen,
  heading,
};
