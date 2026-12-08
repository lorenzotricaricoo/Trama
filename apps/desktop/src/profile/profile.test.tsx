import { clearMocks, mockIPC } from '@tauri-apps/api/mocks';
import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '../i18n/I18nProvider';
import type { Person } from '../knowledge/api';
import type { Provider, ProviderModel, Task, TaskModel } from '../settings/api';
import { ProfileSection } from '../settings/ProfileSection';
import { cleanProfile, sameProfile } from './api';
import { CuratorWelcome, proposedModel } from './CuratorWelcome';

// Invented people and providers: nothing here is real, and no provider is called.
const unnamed: Person = { id: 'me', name: '', role: '', isMe: true, aliases: [] };
const giulia: Person = {
  id: 'me',
  name: 'Giulia Conti',
  role: 'Product lead',
  isMe: true,
  aliases: ['Giuli'],
};

// What the core says of these ids (`curator::thresholds`), gateway decorations included.
const RECOMMENDED_FOR: Record<string, Task[]> = {
  'claude-haiku-5-5': ['extraction'],
  'claude-haiku-5-5*': ['extraction'],
  'claude-sonnet-5-5': ['page_writing'],
  'claude-sonnet-5-5*': ['page_writing'],
};

const model = (modelId: string): ProviderModel => ({
  modelId,
  listed: true,
  catalogContextTokens: null,
  catalogMaxOutputTokens: null,
  contextTokensOverride: null,
  maxOutputTokensOverride: null,
  inputPriceMicros: null,
  outputPriceMicros: null,
  reasoningEffort: null,
  calibrated: modelId in RECOMMENDED_FOR,
  recommendedFor: RECOMMENDED_FOR[modelId] ?? [],
});

const provider = (id: string, models: string[], change: Partial<Provider> = {}): Provider => ({
  id,
  name: id === 'cloud' ? 'Cloud' : 'Local',
  baseUrl: 'https://api.example.com/v1',
  needsKey: true,
  hasKey: true,
  catalogFetchedAt: null,
  models: models.map(model),
  ...change,
});

type Calls = { cmd: string; args: Record<string, unknown> }[];

interface Shell {
  person?: Person;
  providers?: Provider[];
  tasks?: TaskModel[];
}

function mockShell(shell: Shell = {}) {
  const calls: Calls = [];
  let person = shell.person ?? unnamed;
  mockIPC((cmd, payload) => {
    const args = (payload ?? {}) as Record<string, unknown>;
    calls.push({ cmd, args });
    switch (cmd) {
      case 'get_profile':
        return person;
      case 'update_profile_details':
        person = { ...person, ...(args as Partial<Person>) };
        return 'change-1';
      case 'list_providers':
        return shell.providers ?? [];
      case 'task_models':
        return shell.tasks ?? [];
      case 'plugin:event|listen':
        return 1;
      default:
        return null;
    }
  });
  return calls;
}

const commands = (calls: Calls, cmd: string) => calls.filter((call) => call.cmd === cmd);

afterEach(() => {
  clearMocks();
});

describe('the profile', () => {
  it('saves names on one line, without blank or repeated other names', () => {
    expect(
      cleanProfile({
        name: '  Giulia   Conti ',
        role: ' ',
        aliases: ['Giuli', 'giuli', ' ', 'GIULIA conti'],
      }),
    ).toEqual({ name: 'Giulia Conti', role: '', aliases: ['Giuli'] });
    expect(
      sameProfile(
        { name: 'Giulia', role: '', aliases: ['A', 'B'] },
        { name: 'Giulia ', role: '', aliases: ['b', 'a'] },
      ),
    ).toBe(true);
  });
});

describe('ProfileSection', () => {
  function renderSection() {
    const user = userEvent.setup();
    render(
      <I18nProvider locale="en">
        <ProfileSection />
      </I18nProvider>,
    );
    return user;
  }

  it('saves the name, role and other names as one change', async () => {
    const calls = mockShell({ person: giulia });
    const user = renderSection();
    const name = await screen.findByRole('textbox', { name: 'Name' });
    expect(name).toHaveValue('Giulia Conti');
    const save = screen.getByRole('button', { name: 'Save' });
    expect(save).toBeDisabled();

    await user.clear(screen.getByRole('textbox', { name: 'Role' }));
    await user.type(screen.getByRole('textbox', { name: 'Role' }), 'Head of product');
    await user.type(screen.getByRole('textbox', { name: 'New other name' }), 'GC{Enter}');
    const names = screen.getByRole('grid', { name: 'Other names' });
    await user.click(within(names).getByRole('button', { name: 'Remove Giuli' }));
    expect(save).toBeEnabled();
    await user.click(save);

    await waitFor(() =>
      expect(commands(calls, 'update_profile_details').map((call) => call.args)).toEqual([
        { name: 'Giulia Conti', role: 'Head of product', aliases: ['GC'] },
      ]),
    );
    expect(await screen.findByText('Saved')).toBeInTheDocument();
    expect(save).toBeDisabled();
  });

  it('discards the changes not saved', async () => {
    const calls = mockShell({ person: giulia });
    const user = renderSection();
    const name = await screen.findByRole('textbox', { name: 'Name' });
    await user.type(name, ' Rossi');
    await user.click(screen.getByRole('button', { name: 'Discard changes' }));
    expect(name).toHaveValue('Giulia Conti');
    expect(commands(calls, 'update_profile_details')).toEqual([]);
  });
});

describe('proposedModel', () => {
  const haiku = 'claude-haiku-5-5';

  it('proposes the calibrated model when a configured provider offers it', () => {
    const providers = [provider('local', ['qwen']), provider('cloud', ['big', haiku])];
    expect(proposedModel('extraction', providers, [])).toBe(`cloud\n${haiku}`);
  });

  it('keeps a model already chosen, and proposes nothing it cannot call', () => {
    const chosen: TaskModel = { task: 'extraction', providerId: 'local', modelId: 'qwen' };
    const keyless = provider('cloud', [haiku], { hasKey: false });
    expect(proposedModel('extraction', [keyless], [chosen])).toBe('local\nqwen');
    expect(proposedModel('extraction', [keyless], [])).toBe('');
    expect(proposedModel('page_writing', [provider('cloud', [haiku])], [])).toBe('');
  });

  it('proposes the models a gateway lists with a trailing asterisk', () => {
    const gateway = [provider('cloud', ['gpt-6-luna', 'claude-haiku-5-5*', 'claude-sonnet-5-5*'])];
    expect(proposedModel('extraction', gateway, [])).toBe('cloud\nclaude-haiku-5-5*');
    expect(proposedModel('page_writing', gateway, [])).toBe('cloud\nclaude-sonnet-5-5*');
  });
});

describe('CuratorWelcome', () => {
  function renderWelcome() {
    const user = userEvent.setup();
    const onClose = vi.fn();
    render(
      <I18nProvider locale="en">
        <CuratorWelcome isOpen onClose={onClose} />
      </I18nProvider>,
    );
    return { user, onClose };
  }

  it('saves the name and the proposed model, then lets the backlog start', async () => {
    const calls = mockShell({ providers: [provider('cloud', ['claude-haiku-5-5', 'big'])] });
    const { user, onClose } = renderWelcome();
    const dialog = await screen.findByRole('dialog', { name: 'Meet the curator' });
    expect(await within(dialog).findByText(/claude-haiku-5-5 proposed/)).toBeInTheDocument();

    await user.type(within(dialog).getByRole('textbox', { name: 'Name' }), 'Giulia Conti');
    await user.click(within(dialog).getByRole('button', { name: 'Start the curator' }));

    await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
    expect(commands(calls, 'update_profile_details').map((call) => call.args)).toEqual([
      { name: 'Giulia Conti', role: '', aliases: [] },
    ]);
    expect(commands(calls, 'set_task_model').map((call) => call.args)).toEqual([
      {
        task: 'extraction',
        choice: { task: 'extraction', providerId: 'cloud', modelId: 'claude-haiku-5-5' },
      },
    ]);
    // Last: only once the answers are stored.
    expect(calls.at(-1)?.cmd).toBe('finish_curator_welcome');
  });

  it('proposes Haiku and Sonnet as a gateway lists them, and saves those ids', async () => {
    const calls = mockShell({
      providers: [provider('cloud', ['gpt-6-luna', 'claude-haiku-5-5*', 'claude-sonnet-5-5*'])],
    });
    const { user, onClose } = renderWelcome();
    const dialog = await screen.findByRole('dialog', { name: 'Meet the curator' });
    expect(
      await within(dialog).findByText(/claude-haiku-5-5\* proposed: it is the one calibrated/),
    ).toBeInTheDocument();
    expect(
      within(dialog).getByText(
        /claude-sonnet-5-5\* proposed: it is the one recommended for the pages/,
      ),
    ).toBeInTheDocument();

    await user.click(within(dialog).getByRole('button', { name: 'Start the curator' }));
    await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
    expect(commands(calls, 'set_task_model').map((call) => call.args)).toEqual([
      {
        task: 'extraction',
        choice: { task: 'extraction', providerId: 'cloud', modelId: 'claude-haiku-5-5*' },
      },
      {
        task: 'page_writing',
        choice: { task: 'page_writing', providerId: 'cloud', modelId: 'claude-sonnet-5-5*' },
      },
    ]);
  });

  it('can be skipped: the sources then wait for a model', async () => {
    const calls = mockShell();
    const { user, onClose } = renderWelcome();
    const dialog = await screen.findByRole('dialog', { name: 'Meet the curator' });
    expect(await within(dialog).findByText(/Add a provider in Settings/)).toBeInTheDocument();
    expect(within(dialog).getByText(/your sources wait/)).toBeInTheDocument();

    await user.click(within(dialog).getByRole('button', { name: 'Not now' }));
    await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
    expect(commands(calls, 'finish_curator_welcome')).toHaveLength(1);
    expect(commands(calls, 'update_profile_details')).toEqual([]);
    expect(commands(calls, 'set_task_model')).toEqual([]);
  });
});
