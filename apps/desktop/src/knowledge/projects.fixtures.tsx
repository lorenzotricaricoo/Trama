import { render } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { vi } from 'vitest';
import { I18nProvider } from '../i18n/I18nProvider';
import type { Citation, Item, Overview, Person, ProjectPage, ProjectRow } from './api';
import ProjectScreen from './ProjectScreen';
import { fakeCore, unexpected } from '../test/core';
import { sourceRow } from '../test/fixtures';

/** The user: the project's people leave them out, *Mine* and their actions' owner name them. */
export const ME: Person = { id: 'me', name: 'Marta Neri', role: '', isMe: true, aliases: [] };

/** A core in memory, behind the same commands as `knowledge.rs`. */
export const core = {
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
  /** The user's person (get_profile), or rejects while null. */
  me: ME as Person | null,
};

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
    case 'get_profile':
      return core.me ? Promise.resolve(core.me) : Promise.reject('storage');
    case 'list_projects':
      return core.projects ? Promise.resolve(core.projects) : Promise.reject('storage');
    case 'merge_projects':
      return Promise.resolve('change-2');
    case 'update_item':
      return Promise.resolve('change-3');
    case 'undo_change':
      return Promise.resolve();
    case 'save_project_markdown':
      // The disk is full, say.
      return Promise.reject('export_failed');
    default:
      return unexpected(cmd);
  }
});

export const NOV = (day: number) => new Date(2026, 10, day, 10, 0).getTime();
/** The local day of a time as `2026-11-12`: the days of the tests are local, as the app's. */
export const isoDay = (at: number) => {
  const date = new Date(at);
  const two = (n: number) => String(n).padStart(2, '0');
  return `${date.getFullYear()}-${two(date.getMonth() + 1)}-${two(date.getDate())}`;
};

export const KICKOFF = sourceRow(NOV(12), {
  id: 'kickoff',
  kind: 'meeting',
  title: 'Atlas kickoff',
  durationMs: 40 * 60_000,
});
export const ROLES = sourceRow(NOV(20), { id: 'roles', kind: 'note', title: 'Notes on roles' });

export function item(overrides: Partial<Item> & Pick<Item, 'id' | 'kind' | 'text'>): Item {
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

export const ATLAS = {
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
  const unsure = items.filter((i) => !i.confident);
  const lessCertain = (kind: Item['kind']) => unsure.filter((i) => i.kind === kind).length;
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
      lessCertainDecisions: lessCertain('decision'),
      lessCertainRequirements: lessCertain('requirement'),
      lessCertainOpenActions: unsure.filter((i) => i.kind === 'action' && i.state === 'open')
        .length,
      lessCertainClosedActions: unsure.filter((i) => i.kind === 'action' && i.state !== 'open')
        .length,
      lessCertainQuestions: lessCertain('openQuestion'),
    },
  };
}

export function page(overrides: Partial<ProjectPage> = {}): ProjectPage {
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
            page: null,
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
            page: null,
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

export const HOSTING: ProjectRow = {
  ...ATLAS,
  id: 'hosting',
  name: 'Hosting move',
  icon: 'cloud-arrow-up',
  color: 'pc5',
  aliases: [],
  decisions: 1,
  openActions: 0,
  lessCertainDecisions: 0,
  lessCertainOpenActions: 0,
  sources: 2,
};

export const AT_KICKOFF: Citation = {
  sourceId: 'kickoff',
  role: 'mentioned',
  atMs: 200_000,
  quote: 'the portal',
  charStart: null,
  charEnd: null,
  page: null,
};
const IN_ROLES: Citation = {
  sourceId: 'roles',
  role: 'opened',
  atMs: null,
  quote: 'groups in the token',
  charStart: 10,
  charEnd: 29,
  page: null,
};

/** The overview as the page writer leaves it: a goal and a state, every statement cited. */
export function overview(overrides: Partial<Overview> = {}): Overview {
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

export function renderProject(props: Partial<Parameters<typeof ProjectScreen>[0]> = {}) {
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
        projects={[
          {
            ...ATLAS,
            decisions: 1,
            openActions: 1,
            lessCertainDecisions: 0,
            lessCertainOpenActions: 0,
            sources: 2,
          },
          HOSTING,
        ]}
        {...handlers}
        {...props}
      />
    </I18nProvider>,
  );
  return { user, ...handlers };
}
