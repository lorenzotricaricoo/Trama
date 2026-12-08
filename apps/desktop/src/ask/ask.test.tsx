import { act, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ConversationView } from '../bindings';
import { I18nProvider } from '../i18n/I18nProvider';
import type { ProjectRow } from '../knowledge/api';
import { commands, fakeCore, unexpected } from '../test/core';
import { visible } from '../test/dom';
import { sourceRow } from '../test/fixtures';
import AskScreen from './AskScreen';
import { resetAsk } from './api';

vi.mock('@tauri-apps/api/core', () => import('../test/core').then((m) => m.coreModule));
vi.mock('@tauri-apps/api/event', () => import('../test/core').then((m) => m.eventModule));

const at = (hour: number) => new Date(2026, 10, 12, hour, 0).getTime();

const KICKOFF = sourceRow(at(9), { id: 'kickoff', kind: 'meeting', title: 'Atlas kick-off' });
const SUPPLIERS = sourceRow(at(11), { id: 'suppliers', kind: 'note', title: 'Supplier notes' });

const ATLAS = { id: 'atlas', name: 'Atlas', archived: false } as ProjectRow;

/** A conversation of one answered question, with one statement left out. */
const ANSWERED: ConversationView = {
  id: 'c1',
  title: 'When does Atlas ship?',
  scopeProjectId: 'atlas',
  scopeName: 'Atlas',
  questions: 1,
  createdAt: at(12),
  updatedAt: at(12),
  turns: [
    {
      id: 't1',
      question: 'When does Atlas ship?',
      answered: true,
      sentences: [
        {
          text: 'The launch moved to May.',
          citations: [
            {
              sourceId: 'kickoff',
              role: 'mentioned',
              atMs: 120_000,
              quote: 'We agreed to move the launch to May.',
              charStart: null,
              charEnd: null,
              page: null,
            },
          ],
        },
        {
          text: 'The printer is not chosen yet.',
          citations: [
            {
              sourceId: 'suppliers',
              role: 'mentioned',
              atMs: null,
              quote: 'Printing: two quotes in, one missing.',
              charStart: 10,
              charEnd: 47,
              page: null,
            },
          ],
        },
      ],
      sources: [KICKOFF, SUPPLIERS],
      leftOut: 1,
      nothingFound: false,
      searchedByMeaning: false,
      createdAt: at(12),
    },
  ],
};

const core = {
  calls: [] as { cmd: string; args: Record<string, unknown> }[],
  conversations: [] as ConversationView[],
  hasModel: true,
  sources: 2,
  documents: 0,
  /** When set, `ask_question` waits here until the test answers it. */
  held: null as ((answer: { view?: ConversationView; error?: string }) => void) | null,
  reply: null as ConversationView | null,
  error: null as string | null,
};

fakeCore(core, (cmd, args) => {
  switch (cmd) {
    case 'source_counts':
      return Promise.resolve({
        meetings: core.sources,
        notes: 0,
        documents: core.documents,
        withoutProject: 0,
        trash: 0,
        trashRetentionDays: 30,
      });
    case 'list_providers':
      return Promise.resolve([{ id: 'p1' }]);
    case 'task_models':
      return Promise.resolve(
        core.hasModel ? [{ task: 'answers', providerId: 'p1', modelId: 'answer-model' }] : [],
      );
    case 'list_conversations':
      // The list's rows: the conversations without their turns.
      return Promise.resolve(
        core.conversations.map((conversation) => {
          const row: Partial<ConversationView> = { ...conversation };
          delete row.turns;
          return row;
        }),
      );
    case 'get_conversation': {
      const found = core.conversations.find((c) => c.id === args.id);
      return found ? Promise.resolve(found) : Promise.reject('not_found');
    }
    case 'ask_question':
      if (core.held === null && core.error) return Promise.reject(core.error);
      return new Promise((resolve, reject) => {
        const answer = (result: { view?: ConversationView; error?: string }) => {
          if (result.error) return reject(result.error);
          core.conversations = [result.view!, ...core.conversations];
          resolve(result.view);
        };
        if (core.held === null && core.reply) answer({ view: core.reply });
        else core.held = answer;
      });
    case 'cancel_question':
      return Promise.resolve(null);
    case 'delete_conversation':
      core.conversations = core.conversations.filter((c) => c.id !== args.id);
      return Promise.resolve(null);
    default:
      return unexpected(cmd);
  }
});

beforeEach(() => {
  core.calls = [];
  core.conversations = [];
  core.hasModel = true;
  core.sources = 2;
  core.documents = 0;
  core.held = null;
  core.reply = null;
  core.error = null;
  resetAsk();
});

afterEach(() => resetAsk());

function renderAsk(onOpenCitation = vi.fn()) {
  render(
    <I18nProvider locale="en">
      <AskScreen projects={[ATLAS]} onOpenCitation={onOpenCitation} />
    </I18nProvider>,
  );
  return onOpenCitation;
}

async function typeQuestion(text: string) {
  const field = await screen.findByRole('textbox', { name: 'Question' });
  await userEvent.type(field, `${text}{Enter}`);
}

describe('Ask', () => {
  it('answers in sentences with their chips, the statement left out and the sources', async () => {
    core.held = null;
    const open = renderAsk();
    await typeQuestion('When does Atlas ship?');

    // While the model writes: the question, the progress line and Cancel.
    await visible(screen.findByText('Searching your meetings, notes and documents…'));
    expect(commands('ask_question')[0]?.args).toEqual({
      conversationId: null,
      projectId: null,
      question: 'When does Atlas ship?',
    });
    await act(async () => core.held!({ view: ANSWERED }));

    await visible(screen.findByText('The launch moved to May.'));
    expect(screen.getByText('1 statement left out: not found in your sources.')).toBeVisible();
    const sources = screen.getByRole('region', { name: 'Sources' });
    expect(within(sources).getByText('Atlas kick-off')).toBeVisible();
    expect(within(sources).getByText(/Meeting · .* · 02:00/)).toBeVisible();
    expect(within(sources).getByText('“We agreed to move the launch to May.”')).toBeVisible();

    // A chip opens the meeting at the minute it cites.
    await userEvent.click(screen.getByRole('button', { name: /^Citation 1:/ }));
    expect(open).toHaveBeenCalledWith(ANSWERED.turns[0]!.sentences[0]!.citations[0], KICKOFF);
    // So does the source's row; the note's opens at its passage.
    await userEvent.click(within(sources).getByRole('button', { name: /Supplier notes/ }));
    expect(open).toHaveBeenLastCalledWith(ANSWERED.turns[0]!.sentences[1]!.citations[0], SUPPLIERS);

    // Kept: listed on the right with its scope.
    const rail = screen.getByRole('complementary', { name: 'Conversations' });
    expect(await within(rail).findByText('When does Atlas ship?')).toBeVisible();
  });

  it('asks a follow-up in the open conversation, in its scope', async () => {
    core.conversations = [ANSWERED];
    renderAsk();
    await userEvent.click(await screen.findByRole('button', { name: /^When does Atlas ship\?/ }));
    await visible(screen.findByText('The launch moved to May.'));
    // The scope of a conversation is its own: no picker.
    expect(screen.queryByRole('button', { name: /What to search/ })).toBeNull();
    expect(screen.getByText('Atlas', { selector: '.ask-scope' })).toBeVisible();

    await typeQuestion('And the budget?');
    expect(commands('ask_question')[0]?.args).toEqual({
      conversationId: 'c1',
      projectId: null,
      question: 'And the budget?',
    });
    expect(screen.getByRole('textbox', { name: 'Question' })).toHaveValue('');
  });

  it('lets a question go when it is cancelled, and keeps nothing', async () => {
    renderAsk();
    await typeQuestion('Who owns the printer?');
    await userEvent.click(await screen.findByRole('button', { name: 'Cancel' }));
    expect(commands('cancel_question')).toHaveLength(1);
    expect(screen.queryByText('Searching your meetings, notes and documents…')).toBeNull();
    expect(screen.queryByText('Who owns the printer?')).toBeNull();
    // The cancelled call ends later: nothing of it is shown.
    await act(async () => core.held!({ error: 'cancelled' }));
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('says when nothing was found and no model was asked, and when the sources do not say', async () => {
    const base = ANSWERED.turns[0]!;
    core.conversations = [
      {
        ...ANSWERED,
        turns: [
          {
            ...base,
            id: 'nothing',
            question: 'zebra?',
            answered: false,
            sentences: [],
            sources: [],
            leftOut: 0,
            nothingFound: true,
          },
          {
            ...base,
            id: 'nothing-close',
            question: 'giraffe?',
            answered: false,
            sentences: [],
            sources: [],
            leftOut: 0,
            nothingFound: true,
            searchedByMeaning: true,
          },
          {
            ...base,
            id: 'silent',
            question: 'Who pays?',
            answered: false,
            sentences: [],
            sources: [],
            leftOut: 0,
          },
          {
            ...base,
            id: 'uncited',
            question: 'Why May?',
            answered: false,
            sentences: [],
            sources: [],
            leftOut: 2,
          },
        ],
      },
    ];
    renderAsk();
    await userEvent.click(await screen.findByRole('button', { name: /^When does Atlas ship\?/ }));
    await visible(
      screen.findByText(/Nothing in your meetings, notes and documents matches this question/),
    );
    // Searched by meaning too: other words would not help, so it does not say to try them.
    const close = screen.getByText(/Nothing in your meetings, notes and documents is close/);
    expect(close).toBeVisible();
    expect(close).not.toHaveTextContent(/other words/);
    expect(screen.getByText('Your meetings, notes and documents don’t say.')).toBeVisible();
    expect(screen.getByText(/none of its 2 statements pointed to your sources/)).toBeVisible();
  });

  it('says why a question was not answered, and asks it again', async () => {
    core.error = 'rate_limited';
    renderAsk();
    await typeQuestion('When does Atlas ship?');
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent(/./);
    expect(screen.getByText('When does Atlas ship?')).toBeVisible();

    core.error = null;
    core.reply = ANSWERED;
    await userEvent.click(within(alert).getByRole('button', { name: 'Try again' }));
    await visible(screen.findByText('The launch moved to May.'));
    expect(commands('ask_question')).toHaveLength(2);
  });

  it('asks for a model for answers before the first question', async () => {
    core.hasModel = false;
    renderAsk();
    await visible(screen.findByText('Choose a model for answers'));
    expect(screen.queryByRole('textbox', { name: 'Question' })).toBeNull();
  });

  it('says there is nothing to ask about in an empty library', async () => {
    core.sources = 0;
    renderAsk();
    await visible(screen.findByText('Nothing to ask about yet'));
  });

  it('can be asked when the library holds only documents', async () => {
    core.sources = 0;
    core.documents = 1;
    renderAsk();
    await visible(screen.findByRole('textbox', { name: 'Question' }));
    expect(screen.queryByText('Nothing to ask about yet')).toBeNull();
  });

  it('opens a kept conversation again, and deletes it for good after a confirmation', async () => {
    core.conversations = [ANSWERED];
    // As after a restart: nothing remembered, the conversation read from the library.
    renderAsk();
    const rail = await screen.findByRole('complementary', { name: 'Conversations' });
    await userEvent.click(within(rail).getByRole('button', { name: /^When does Atlas ship\?/ }));
    await visible(screen.findByText('The launch moved to May.'));

    await userEvent.click(
      within(rail).getByRole('button', { name: 'Delete “When does Atlas ship?”' }),
    );
    const dialog = await screen.findByRole('alertdialog');
    await userEvent.click(within(dialog).getByRole('button', { name: 'Delete' }));
    await waitFor(() => expect(commands('delete_conversation')).toHaveLength(1));
    expect(commands('delete_conversation')[0]?.args).toEqual({ id: 'c1' });
    await waitFor(() => expect(screen.queryByText('The launch moved to May.')).toBeNull());
  });
});
