import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '../i18n/I18nProvider';
import { createBundle, createTranslate } from '../i18n/catalogs';
import type { SourceRow } from '../notes/api';
import { Sidebar } from '../shell/Sidebar';
import type { DoubtCard } from './api';
import { choices, dragOutcome, question } from './choices';
import DoubtsScreen from './DoubtsScreen';

/** A core in memory, behind the same commands as `doubts.rs`. */
const core = vi.hoisted(() => ({
  calls: [] as { cmd: string; args: Record<string, unknown> }[],
  doubts: [] as unknown[],
}));

vi.mock('@tauri-apps/api/core', () => ({
  isTauri: () => false,
  invoke: vi.fn((cmd: string, args: Record<string, unknown> = {}) => {
    core.calls.push({ cmd, args });
    switch (cmd) {
      case 'list_doubts':
        return Promise.resolve(core.doubts);
      case 'answer_doubt':
      case 'skip_doubt':
      case 'reopen_doubt':
      case 'unanswer_doubt':
        return Promise.resolve();
      default:
        return Promise.reject(new Error(`unexpected command ${cmd}`));
    }
  }),
}));

const commands = (cmd: string) => core.calls.filter((call) => call.cmd === cmd);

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
};

function doubt(overrides: Partial<DoubtCard> & Pick<DoubtCard, 'id' | 'kind'>): DoubtCard {
  return {
    state: 'open',
    createdAt: 1,
    confidence: 0.6,
    source: SYNC,
    quotes: [],
    proposal: 'yes',
    options: [
      { key: 'yes', person: null },
      { key: 'no', person: null },
    ],
    subject: { text: null, other: null, itemKind: null, updates: false, project: null },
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
    text: null,
    other: null,
    itemKind: null,
    updates: false,
    project: { name: 'Contract renewals', description: '', icon: 'book-open', color: 'pc4' },
  },
});

const SAME_PERSON = doubt({
  id: 'd2',
  kind: 'samePerson',
  proposal: 'person:marco',
  options: [
    { key: 'person:marco', person: 'Marco Bassi' },
    { key: 'no', person: null },
  ],
  subject: {
    text: 'Marco B.',
    other: 'Marco Bassi',
    itemKind: null,
    updates: false,
    project: null,
  },
});

function renderScreen() {
  const onCountChange = vi.fn();
  const onOpenCitation = vi.fn();
  const onOpenSource = vi.fn();
  const onNotice = vi.fn();
  const user = userEvent.setup();
  render(
    <I18nProvider locale="en">
      <DoubtsScreen
        onNotice={onNotice}
        onCountChange={onCountChange}
        onOpenSource={onOpenSource}
        onOpenCitation={onOpenCitation}
      />
    </I18nProvider>,
  );
  return { user, onCountChange, onOpenCitation, onOpenSource, onNotice };
}

const heading = (name: string | RegExp) => screen.findByRole('heading', { level: 2, name });

beforeEach(() => {
  core.calls = [];
  core.doubts = [NEW_PROJECT, SAME_PERSON];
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
    const { user, onCountChange } = renderScreen();
    await heading(/Create the project/);
    await user.keyboard('{ArrowRight}');
    expect(await heading('Are “Marco B.” and “Marco Bassi” the same person?')).toBeInTheDocument();
    await waitFor(() => expect(commands('answer_doubt')).toHaveLength(1));
    expect(commands('answer_doubt')[0]?.args).toEqual({ id: 'd1', option: 'yes', project: null });
    await waitFor(() => expect(onCountChange).toHaveBeenCalled());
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
    core.doubts = [NEW_PROJECT, other, SAME_PERSON];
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
        { key: 'person:a', person: 'Marco Bassi' },
        { key: 'person:b', person: 'Marco Bianchi' },
        { key: 'no', person: null },
      ],
    });
    expect(question(t, many)).toBe('Is “Marco B.” someone you already know?');
    expect(choices(t, many).map((choice) => choice.label)).toEqual([
      "Yes, it's Marco Bassi",
      "Yes, it's Marco Bianchi",
      'No, someone new',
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
