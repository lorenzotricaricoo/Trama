import { clearMocks, mockIPC } from '@tauri-apps/api/mocks';
import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { createBundle, createTranslate, SUPPORTED_LOCALES } from '../i18n/catalogs';
import { I18nProvider } from '../i18n/I18nProvider';
import { visible } from '../test/dom';
import type {
  AppSettings,
  Budget,
  LibrarySettings,
  ModelStatus,
  Provider,
  ProviderModel,
  StartedOver,
  StartOverState,
} from './api';
import { useNavigation } from '../shell/navigation';
import { formatShortcut, shortcutFromEvent } from '../shell/shortcuts';
import { resetEmbeddingsCheck } from './EmbeddingsCheck';
import { SettingsScreen } from './SettingsScreen';
import { StartedOverContext } from './useStartedOver';

// A made-up key: tests never talk to a real provider.
const FAKE_KEY = 'sk-test-not-a-real-key';

const appSettings: AppSettings = {
  interfaceLanguage: null,
  theme: 'system',
  accent: 'lime',
  reduceTransparency: false,
  reduceMotion: false,
  notifyDoubts: true,
  agentsReadLibrary: false,
  microphone: null,
  globalShortcut: 'Alt+Super+KeyR',
  defaultGlobalShortcut: 'Alt+Super+KeyR',
  globalShortcutError: null,
  logDirectory: '/tmp/test-logs',
  library: {
    current: '/Users/test/Library/Application Support/Trama',
    next: '/Users/test/Library/Application Support/Trama',
    default: '/Users/test/Library/Application Support/Trama',
    overridden: false,
    restartRequired: false,
  },
};

const librarySettings: LibrarySettings = {
  meetingLanguage: 'en',
  audioRetention: 'never',
  currency: 'USD',
  monthlyBudgetMicros: null,
  warnPercent: 80,
  enforceBudget: false,
};

const budget: Budget = {
  periodStart: 0,
  requests: 0,
  inputTokens: 0,
  outputTokens: 0,
  spentMicros: 0,
  unpricedRequests: 0,
  budgetMicros: null,
  warnPercent: 80,
  enforce: false,
  state: 'no_budget',
};

const startOverState: StartOverState = {
  sources: 42,
  sourcesInTrash: 3,
  projects: 5,
  people: 12,
  items: 180,
  doubts: 7,
  busy: null,
  library: '/Users/test/Library/Application Support/Trama/Library',
};

const modelStatus: ModelStatus = {
  state: 'missing',
  downloadedBytes: 0,
  totalBytes: 2_500_000_000,
  errorCode: null,
  progress: null,
};

type Calls = { cmd: string; args: Record<string, unknown> }[];

/** Mocks the shell's commands; `overrides` answers (or rejects) some of them. */
function mockShell(overrides: Record<string, (args: Record<string, unknown>) => unknown> = {}) {
  const calls: Calls = [];
  const providers: Provider[] = [];
  mockIPC((cmd, payload) => {
    const args = (payload ?? {}) as Record<string, unknown>;
    calls.push({ cmd, args });
    const override = overrides[cmd];
    if (override) return override(args);
    switch (cmd) {
      case 'app_settings':
        return appSettings;
      case 'library_settings':
        return librarySettings;
      case 'set_library_settings':
        return args.settings;
      case 'audio_retention_impact':
        return { deleteNow: 0, deleteLater: 0, days: null };
      case 'held_audio':
        return { count: 0, impact: { deleteNow: 0, deleteLater: 0, days: 0 } };
      case 'budget_status':
        return budget;
      case 'list_providers':
        return providers;
      case 'task_models':
        return [];
      case 'recommended_models':
        return [
          { task: 'extraction', modelId: 'claude-haiku-5-5' },
          { task: 'page_writing', modelId: 'claude-sonnet-5-5' },
        ];
      case 'model_status':
        return modelStatus;
      case 'startup_notices':
        return [];
      case 'input_devices':
        return { devices: [{ id: 'mic-1', name: 'Built-in Microphone' }], defaultId: 'mic-1' };
      case 'get_profile':
        return {
          id: 'me',
          name: 'Giulia Conti',
          role: 'Product lead',
          isMe: true,
          aliases: ['Giuli'],
        };
      case 'update_profile_details':
        return 'change-1';
      case 'open_at_login':
        return false;
      case 'start_over_state':
        return startOverState;
      case 'plugin:event|listen':
        return 1;
      default:
        return null;
    }
  });
  return calls;
}

function renderSettings(onStartedOver: (done: StartedOver) => void = () => {}) {
  const user = userEvent.setup();
  render(
    <I18nProvider locale="en">
      <StartedOverContext.Provider value={onStartedOver}>
        <SettingsScreen />
      </StartedOverContext.Provider>
    </I18nProvider>,
  );
  return user;
}

/** The section list, once its tabs are there: React Aria fills it in a second render. */
async function sections() {
  const list = await screen.findByRole('tablist', { name: 'Settings sections' });
  await within(list).findAllByRole('tab');
  return list;
}

/**
 * Waits until `element` is visible. The body of Settings rises in from opacity 0 on its
 * first animation frames: an element found as soon as it is in the page can still be
 * transparent when the frames come late, as in a loaded full run, where a one-off
 * `toBeVisible` failed now and then.
 */
afterEach(() => {
  clearMocks();
  resetEmbeddingsCheck();
});

describe('SettingsScreen', () => {
  it('shows the sections, without Claude (MCP) where agents cannot read the library', async () => {
    mockShell();
    const user = renderSettings();
    const tabs = within(await sections()).getAllByRole('tab');
    expect(tabs.map((tab) => tab.textContent)).toEqual([
      'Profile',
      'Providers and models',
      'Transcription',
      'Recording',
      'Data and privacy',
      'Appearance',
      'General',
    ]);
    expect(screen.queryByRole('tab', { name: 'Claude (MCP)' })).not.toBeInTheDocument();

    await user.click(screen.getByRole('tab', { name: 'Data and privacy' }));
    await visible(screen.findByRole('radiogroup', { name: 'Keep meeting audio' }));
    expect(screen.getByText(appSettings.library.current)).toBeInTheDocument();

    await user.click(screen.getByRole('tab', { name: 'Transcription' }));
    expect(await screen.findByText('Not downloaded')).toBeInTheDocument();

    await user.click(screen.getByRole('tab', { name: 'Recording' }));
    expect(await screen.findByText('⌥⌘R')).toBeInTheDocument();
  });

  it('shows the diagnostics path and asks Finder to open that directory', async () => {
    const calls = mockShell();
    const user = renderSettings();
    await user.click(await screen.findByRole('tab', { name: 'Data and privacy' }));

    const path = await screen.findByText('/tmp/test-logs');
    const row = path.closest<HTMLElement>('.set-pathbox')!;
    await user.click(within(row).getByRole('button', { name: 'Show in Finder' }));
    expect(calls).toContainEqual({ cmd: 'reveal_logs', args: {} });
  });

  it('saves the theme and the audio retention', async () => {
    const calls = mockShell();
    const user = renderSettings();
    await sections();

    await user.click(screen.getByRole('tab', { name: 'Appearance' }));
    await user.click(await screen.findByRole('radio', { name: 'Dark' }));
    await waitFor(() =>
      expect(calls).toContainEqual({
        cmd: 'set_appearance',
        args: { theme: 'dark', accent: 'lime' },
      }),
    );
    expect(screen.getByRole('radio', { name: 'Dark' })).toBeChecked();

    await user.click(screen.getByRole('tab', { name: 'Data and privacy' }));
    await user.click(await screen.findByRole('radio', { name: /^30 days/ }));
    await waitFor(() =>
      expect(calls).toContainEqual({
        cmd: 'set_library_settings',
        args: {
          settings: { ...librarySettings, audioRetention: '30_days' },
          confirmAudioDeletion: null,
        },
      }),
    );
  });

  it('asks before a retention change deletes existing audio, and Cancel keeps it', async () => {
    const calls = mockShell({
      audio_retention_impact: () => ({ deleteNow: 3, deleteLater: 1, days: 7 }),
    });
    const user = renderSettings();
    await sections();

    await user.click(screen.getByRole('tab', { name: 'Data and privacy' }));
    await user.click(await screen.findByRole('radio', { name: /^7 days/ }));
    const dialog = await screen.findByRole('alertdialog', {
      name: 'Delete audio you already have?',
    });
    expect(calls).toContainEqual({ cmd: 'audio_retention_impact', args: { retention: '7_days' } });
    expect(
      within(dialog).getByText('The audio of 3 recordings will be deleted now.'),
    ).toBeVisible();
    expect(
      within(dialog).getByText(
        'The audio of 1 recording will be deleted 7 days after its transcription.',
      ),
    ).toBeVisible();
    expect(within(dialog).getByText(/this can't be undone/)).toBeVisible();

    await user.click(within(dialog).getByRole('button', { name: 'Cancel' }));
    await waitFor(() => expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument());
    expect(calls.some((call) => call.cmd === 'set_library_settings')).toBe(false);
    expect(screen.getByRole('radio', { name: /^Never/ })).toBeChecked();
  });

  it('saves a retention change that deletes audio once confirmed', async () => {
    const calls = mockShell({
      library_settings: () => ({ ...librarySettings, audioRetention: 'always' }),
      audio_retention_impact: () => ({ deleteNow: 2, deleteLater: 0, days: 0 }),
    });
    const user = renderSettings();
    await sections();

    await user.click(screen.getByRole('tab', { name: 'Data and privacy' }));
    await user.click(await screen.findByRole('radio', { name: /^Never/ }));
    const dialog = await screen.findByRole('alertdialog');
    expect(
      within(dialog).getByText('The audio of 2 recordings will be deleted now.'),
    ).toBeVisible();
    await user.click(within(dialog).getByRole('button', { name: 'Delete audio' }));

    await waitFor(() =>
      expect(calls).toContainEqual({
        cmd: 'set_library_settings',
        args: {
          settings: { ...librarySettings, audioRetention: 'never' },
          confirmAudioDeletion: true,
        },
      }),
    );
    expect(screen.getByRole('radio', { name: /^Never/ })).toBeChecked();
  });

  it('saves a retention change that deletes nothing without asking', async () => {
    const calls = mockShell();
    const user = renderSettings();
    await sections();

    await user.click(screen.getByRole('tab', { name: 'Data and privacy' }));
    await user.click(await screen.findByRole('radio', { name: /^Always/ }));
    await waitFor(() =>
      expect(calls).toContainEqual({
        cmd: 'set_library_settings',
        args: {
          settings: { ...librarySettings, audioRetention: 'always' },
          confirmAudioDeletion: null,
        },
      }),
    );
    expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument();
  });

  it('keeps audio from before the update until the user applies the setting to it', async () => {
    let held = 4;
    const calls = mockShell({
      held_audio: () => ({
        count: held,
        impact: { deleteNow: held, deleteLater: 0, days: 0 },
      }),
      apply_retention_to_held_audio: () => {
        held = 0;
        return { count: 0, impact: { deleteNow: 0, deleteLater: 0, days: 0 } };
      },
    });
    const user = renderSettings();
    await sections();

    await user.click(screen.getByRole('tab', { name: 'Data and privacy' }));
    await visible(
      screen.findByText(/^4 recordings from before this update still have their audio/),
    );
    await user.click(screen.getByRole('button', { name: 'Apply the setting to them' }));
    const dialog = await screen.findByRole('alertdialog');
    expect(
      within(dialog).getByText('The audio of 4 recordings will be deleted now.'),
    ).toBeVisible();

    // Cancel: nothing is applied.
    await user.click(within(dialog).getByRole('button', { name: 'Cancel' }));
    await waitFor(() => expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument());
    expect(calls.some((call) => call.cmd === 'apply_retention_to_held_audio')).toBe(false);

    await user.click(screen.getByRole('button', { name: 'Apply the setting to them' }));
    await user.click(
      within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Delete audio' }),
    );
    await waitFor(() =>
      expect(calls).toContainEqual({ cmd: 'apply_retention_to_held_audio', args: {} }),
    );
    await waitFor(() =>
      expect(screen.queryByText(/recordings from before this update/)).not.toBeInTheDocument(),
    );
  });

  it('says nothing about audio from before the update that the setting keeps', async () => {
    mockShell({
      held_audio: () => ({ count: 2, impact: { deleteNow: 0, deleteLater: 0, days: null } }),
    });
    const user = renderSettings();
    await sections();
    await user.click(screen.getByRole('tab', { name: 'Data and privacy' }));
    await screen.findByRole('radiogroup', { name: 'Keep meeting audio' });
    expect(screen.queryByText(/from before this update/)).not.toBeInTheDocument();
  });

  it('saves Reduce transparency and makes the window opaque', async () => {
    const calls = mockShell();
    const user = renderSettings();
    await sections();

    await user.click(screen.getByRole('tab', { name: 'Appearance' }));
    const toggle = await screen.findByRole('switch', { name: /Reduce transparency/ });
    expect(toggle).not.toBeChecked();
    await user.click(toggle);
    await waitFor(() =>
      expect(calls).toContainEqual({ cmd: 'set_reduce_transparency', args: { enabled: true } }),
    );
    expect(toggle).toBeChecked();
  });

  it('saves Reduce motion and calms the interface', async () => {
    const calls = mockShell();
    const user = renderSettings();
    await sections();

    await user.click(screen.getByRole('tab', { name: 'Appearance' }));
    const toggle = await screen.findByRole('switch', { name: /Reduce motion/ });
    expect(toggle).not.toBeChecked();
    await user.click(toggle);
    await waitFor(() =>
      expect(calls).toContainEqual({ cmd: 'set_reduce_motion', args: { enabled: true } }),
    );
    expect(toggle).toBeChecked();
  });

  it('translates an error code and undoes the change', async () => {
    mockShell({
      set_appearance: () => {
        throw 'unknown_appearance';
      },
    });
    const user = renderSettings();
    await sections();

    await user.click(screen.getByRole('tab', { name: 'Appearance' }));
    await user.click(await screen.findByRole('radio', { name: 'Light' }));
    expect(await screen.findByRole('alert')).toHaveTextContent("This appearance isn't available.");
    expect(screen.getByRole('radio', { name: 'System' })).toBeChecked();
  });

  it('adds a provider and never shows its key again', async () => {
    const calls = mockShell({
      add_provider: (args) => {
        const input = args.input as { name: string; baseUrl: string; needsKey: boolean };
        return {
          id: '0190b1c2-0000-7000-8000-000000000001',
          name: input.name,
          baseUrl: input.baseUrl,
          needsKey: input.needsKey,
          hasKey: true,
          catalogFetchedAt: null,
          models: [],
        } satisfies Provider;
      },
    });
    const user = renderSettings();
    await user.click(await screen.findByRole('tab', { name: 'Providers and models' }));
    await user.click(await screen.findByRole('button', { name: 'Add provider' }));

    const dialog = await screen.findByRole('dialog', { name: 'Add a provider' });
    await user.type(within(dialog).getByLabelText('Name'), 'Local server');
    await user.type(within(dialog).getByLabelText('Address'), 'http://localhost:11434/v1');
    const key = within(dialog).getByLabelText('API key');
    expect(key).toHaveAttribute('type', 'password');
    await user.type(key, FAKE_KEY);
    await user.click(within(dialog).getByRole('button', { name: 'Add' }));

    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    expect(calls).toContainEqual({
      cmd: 'add_provider',
      args: {
        input: {
          name: 'Local server',
          baseUrl: 'http://localhost:11434/v1',
          needsKey: true,
          apiKey: FAKE_KEY,
        },
      },
    });
    expect(await screen.findByText('Local server')).toBeInTheDocument();
    expect(screen.getByText('Key in the Keychain')).toBeInTheDocument();
    expect(document.body.innerHTML).not.toContain(FAKE_KEY);

    // Editing shows an empty key field: the saved key is never read back.
    await user.click(screen.getByRole('button', { name: 'Edit Local server' }));
    const edit = await screen.findByRole('dialog', { name: 'Edit Local server' });
    expect(within(edit).getByLabelText('API key')).toHaveValue('');
    expect(document.body.innerHTML).not.toContain(FAKE_KEY);
  });

  it('shows the error state when the settings cannot be read', async () => {
    mockShell({
      app_settings: () => {
        throw 'storage';
      },
    });
    renderSettings();
    expect(await screen.findByRole('alert')).toHaveTextContent(
      "Trama couldn't read or save the settings in the library.",
    );
  });
});

describe('Starting over', () => {
  async function openLibrary(user: ReturnType<typeof userEvent.setup>) {
    await sections();
    await user.click(screen.getByRole('tab', { name: 'Data and privacy' }));
    return screen.findByRole('region', { name: 'Library' });
  }

  it('offers both actions in the Library group, each asking first', async () => {
    const calls = mockShell({ clear_curator_knowledge: () => 42 });
    const done: StartedOver[] = [];
    const user = renderSettings((value) => done.push(value));
    const library = await openLibrary(user);
    const clear = within(library).getByRole('button', { name: 'Clear what the curator knows…' });
    await waitFor(() => expect(clear).toBeEnabled());
    expect(within(library).getByRole('button', { name: 'Delete the library…' })).toBeEnabled();

    await user.click(clear);
    const dialog = await screen.findByRole('alertdialog', {
      name: 'Clear what the curator knows?',
    });
    expect(
      within(dialog).getByText(/^5 projects, 12 people and 7 doubts, with every decision/),
    ).toBeVisible();
    // The sources stay, those in the trash counted apart: only the 42 others are read.
    expect(
      within(dialog).getByText(
        '42 sources with their audio and summaries (and 3 in the trash); your profile; the settings.',
      ),
    ).toBeVisible();
    // Each source takes calls to the provider: the confirmation says how many sources.
    expect(
      within(dialog).getByText(
        /reads the 42 sources again, one at a time, oldest first; those in the trash are not read\. Each source takes several calls to the provider/,
      ),
    ).toBeVisible();
    // The destructive choice is not the one Return would press.
    expect(within(dialog).getByRole('button', { name: 'Cancel' })).toHaveFocus();
    expect(within(dialog).getByRole('button', { name: 'Clear and read again' })).not.toHaveFocus();

    await user.click(within(dialog).getByRole('button', { name: 'Cancel' }));
    await waitFor(() => expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument());
    expect(calls.some((call) => call.cmd === 'clear_curator_knowledge')).toBe(false);

    await user.click(clear);
    await user.click(
      within(await screen.findByRole('alertdialog')).getByRole('button', {
        name: 'Clear and read again',
      }),
    );
    await waitFor(() => expect(done).toEqual([{ kind: 'cleared', sources: 42 }]));
    expect(calls.filter((call) => call.cmd === 'clear_curator_knowledge')).toHaveLength(1);
  });

  it('moves the library to the Trash once confirmed, saying what goes and what stays', async () => {
    const calls = mockShell({ delete_library: () => '/Users/test/.Trash/Library' });
    const done: StartedOver[] = [];
    const user = renderSettings((value) => done.push(value));
    const library = await openLibrary(user);
    const remove = within(library).getByRole('button', { name: 'Delete the library…' });
    await waitFor(() => expect(remove).toBeEnabled());

    await user.click(remove);
    const dialog = await screen.findByRole('alertdialog', { name: 'Delete the library?' });
    expect(within(dialog).getByText(startOverState.library)).toBeVisible();
    expect(
      within(dialog).getByText(
        '42 sources with their audio (and 3 in the trash), 5 projects, 12 people, 7 doubts: everything in the library.',
      ),
    ).toBeVisible();
    expect(within(dialog).getByText(/^Your profile, the settings, the providers/)).toBeVisible();
    expect(within(dialog).getByRole('button', { name: 'Cancel' })).toHaveFocus();

    await user.click(within(dialog).getByRole('button', { name: 'Move to Trash' }));
    await waitFor(() => expect(done).toEqual([{ kind: 'deleted' }]));
    expect(calls.filter((call) => call.cmd === 'delete_library')).toHaveLength(1);
    expect(calls.some((call) => call.cmd === 'clear_curator_knowledge')).toBe(false);
  });

  it.each([
    ['library_recording', 'Not while a meeting is being recorded: stop the recording first.'],
    [
      'library_transcribing',
      'Not while a meeting is being transcribed: wait for it to finish, or cancel it.',
    ],
  ] as const)('is disabled with the reason while %s', async (busy, reason) => {
    const calls = mockShell({ start_over_state: () => ({ ...startOverState, busy }) });
    const user = renderSettings();
    const library = await openLibrary(user);
    await visible(within(library).findByText(reason));
    expect(
      within(library).getByRole('button', { name: 'Clear what the curator knows…' }),
    ).toBeDisabled();
    expect(within(library).getByRole('button', { name: 'Delete the library…' })).toBeDisabled();
    expect(calls.some((call) => call.cmd === 'delete_library')).toBe(false);
  });

  it('does not ask when a recording started meanwhile, and says what went wrong', async () => {
    let busy: StartOverState['busy'] = null;
    mockShell({
      start_over_state: () => ({ ...startOverState, busy }),
      delete_library: () => Promise.reject('trash_failed'),
    });
    const user = renderSettings();
    const library = await openLibrary(user);
    const remove = within(library).getByRole('button', { name: 'Delete the library…' });
    await waitFor(() => expect(remove).toBeEnabled());

    await user.click(remove);
    await user.click(
      within(await screen.findByRole('alertdialog')).getByRole('button', {
        name: 'Move to Trash',
      }),
    );
    await visible(
      within(library).findByText(
        "The library couldn't be moved to the Trash. Nothing was deleted.",
      ),
    );

    // A recording started since the section was read: no confirmation, the reason instead.
    busy = 'library_recording';
    await user.click(
      within(library).getByRole('button', { name: 'Clear what the curator knows…' }),
    );
    await visible(
      within(library).findByText(
        'Not while a meeting is being recorded: stop the recording first.',
      ),
    );
    expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument();
  });

  it('keeps saying why when the library is left closed', async () => {
    let closed = false;
    const calls = mockShell({
      start_over_state: () => (closed ? Promise.reject('storage') : startOverState),
      delete_library: () => {
        closed = true;
        return Promise.reject('trash_failed_closed');
      },
    });
    const reads = () => calls.filter((call) => call.cmd === 'start_over_state').length;
    const user = renderSettings();
    const library = await openLibrary(user);
    const remove = within(library).getByRole('button', { name: 'Delete the library…' });
    await waitFor(() => expect(remove).toBeEnabled());

    await user.click(remove);
    const before = reads();
    await user.click(
      within(await screen.findByRole('alertdialog')).getByRole('button', {
        name: 'Move to Trash',
      }),
    );
    // The library is read again after the failure, and that fails too: the reason stays.
    await waitFor(() => expect(reads()).toBeGreaterThan(before));
    await waitFor(() =>
      expect(within(library).getByRole('alert')).toHaveTextContent(
        "The library couldn't be moved to the Trash, and nothing was deleted, but it couldn't be opened again. Quit Trama and open it again.",
      ),
    );
  });
});

describe('SettingsScreen safeguards', () => {
  it('shows what went wrong at start, even without a library', async () => {
    mockShell({
      startup_notices: () => [
        { code: 'library_failed', path: '/Volumes/Gone/Trama' },
        { code: 'settings_reset', path: '/Users/test/settings.json' },
      ],
      app_settings: () => {
        throw 'storage';
      },
    });
    renderSettings();
    expect(
      await screen.findByText(/No library could be opened in .*\/Volumes\/Gone\/Trama/),
    ).toBeInTheDocument();
    expect(screen.getByText(/settings\.json\.corrupt/)).toBeInTheDocument();
  });

  it('warns that an enforced budget refuses models without a price', async () => {
    const provider: Provider = {
      id: '0190b1c2-0000-7000-8000-000000000002',
      name: 'Gateway',
      baseUrl: 'https://gateway.example.com/v1',
      needsKey: true,
      hasKey: true,
      catalogFetchedAt: null,
      models: [
        {
          modelId: 'small-model',
          listed: true,
          catalogContextTokens: 128_000,
          catalogMaxOutputTokens: 4096,
          contextTokensOverride: null,
          maxOutputTokensOverride: null,
          inputPriceMicros: 150_000,
          outputPriceMicros: null,
          reasoningEffort: null,
          calibrated: false,
          recommendedFor: [],
        },
      ],
    };
    mockShell({
      library_settings: () => ({
        ...librarySettings,
        monthlyBudgetMicros: 5_000_000,
        enforceBudget: true,
      }),
      list_providers: () => [provider],
      task_models: () => [{ task: 'summary', providerId: provider.id, modelId: 'small-model' }],
    });
    const user = renderSettings();
    await user.click(await screen.findByRole('tab', { name: 'Providers and models' }));
    expect(
      await screen.findByText(/small-model has no price, so with the limit on/),
    ).toBeInTheDocument();
  });

  it('offers the curator task, recommends its model and flags an uncalibrated one', async () => {
    // What the core says of each model: a gateway lists Haiku with a trailing `*`.
    const model = (modelId: string, calibrated: boolean): ProviderModel => ({
      modelId,
      listed: true,
      catalogContextTokens: 200_000,
      catalogMaxOutputTokens: 8192,
      contextTokensOverride: null,
      maxOutputTokensOverride: null,
      inputPriceMicros: null,
      outputPriceMicros: null,
      reasoningEffort: null,
      calibrated,
      recommendedFor: calibrated ? ['extraction'] : [],
    });
    const provider: Provider = {
      id: '0190b1c2-0000-7000-8000-000000000003',
      name: 'Gateway',
      baseUrl: 'https://gateway.example.com/v1',
      needsKey: true,
      hasKey: true,
      catalogFetchedAt: null,
      models: [model('claude-haiku-5-5*', true), model('other-model', false)],
    };
    const calls = mockShell({
      list_providers: () => [provider],
      task_models: () => [{ task: 'extraction', providerId: provider.id, modelId: 'other-model' }],
    });
    const user = renderSettings();
    await user.click(await screen.findByRole('tab', { name: 'Providers and models' }));
    expect(await screen.findByText('Curator')).toBeInTheDocument();
    expect(await screen.findByText(/claude-haiku-5-5 is recommended/)).toBeInTheDocument();
    expect(
      await screen.findByText(/other-model is not calibrated for the curator/),
    ).toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: /other-model/ }));
    await user.click(await screen.findByRole('option', { name: 'Gateway › claude-haiku-5-5*' }));
    await waitFor(() =>
      expect(calls.find((call) => call.cmd === 'set_task_model')?.args).toEqual({
        task: 'extraction',
        choice: { task: 'extraction', providerId: provider.id, modelId: 'claude-haiku-5-5*' },
      }),
    );
    await waitFor(() =>
      expect(screen.queryByText(/is not calibrated for the curator/)).not.toBeInTheDocument(),
    );
  });

  it('says in the row of a model how much it is asked to reason, when it is', async () => {
    const model = (modelId: string, reasoningEffort: string | null): ProviderModel => ({
      modelId,
      listed: true,
      catalogContextTokens: 131_072,
      catalogMaxOutputTokens: null,
      contextTokensOverride: null,
      maxOutputTokensOverride: null,
      inputPriceMicros: null,
      outputPriceMicros: null,
      reasoningEffort,
      calibrated: false,
      recommendedFor: [],
    });
    const provider: Provider = {
      id: '0190b1c2-0000-7000-8000-000000000005',
      name: 'Local',
      baseUrl: 'http://127.0.0.1:8080/v1',
      needsKey: false,
      hasKey: false,
      catalogFetchedAt: null,
      models: [model('thinker', 'low'), model('plain', null)],
    };
    mockShell({ list_providers: () => [provider] });
    const user = renderSettings();
    await user.click(await screen.findByRole('tab', { name: 'Providers and models' }));
    await user.click(await screen.findByRole('button', { name: '2 models' }));
    const row = (id: string) => screen.getByText(id).closest('li') as HTMLElement;
    expect(within(row('thinker')).getByText('Reasoning low')).toBeInTheDocument();
    expect(within(row('plain')).queryByText(/Reasoning/)).not.toBeInTheDocument();
  });

  it('chooses the model that writes the pages of projects and people', async () => {
    const provider: Provider = {
      id: '0190b1c2-0000-7000-8000-000000000004',
      name: 'Local',
      baseUrl: 'http://127.0.0.1:8080/v1',
      needsKey: false,
      hasKey: false,
      catalogFetchedAt: null,
      models: [
        {
          modelId: 'strong-model',
          listed: true,
          catalogContextTokens: 200_000,
          catalogMaxOutputTokens: 8192,
          contextTokensOverride: null,
          maxOutputTokensOverride: null,
          inputPriceMicros: null,
          outputPriceMicros: null,
          reasoningEffort: null,
          calibrated: false,
          recommendedFor: [],
        },
      ],
    };
    const calls = mockShell({ list_providers: () => [provider], task_models: () => [] });
    const user = renderSettings();
    await user.click(await screen.findByRole('tab', { name: 'Providers and models' }));
    expect(await screen.findByText('Pages')).toBeInTheDocument();
    expect(
      await screen.findByText(
        /A stronger model writes better pages\. claude-sonnet-5-5 is recommended\./,
      ),
    ).toBeInTheDocument();
    const pages = screen.getAllByRole('button', { name: /Pages/ }).at(-1);
    if (!pages) throw new Error('no Pages field');
    await user.click(pages);
    await user.click(await screen.findByRole('option', { name: 'Local › strong-model' }));
    await waitFor(() =>
      expect(calls.find((call) => call.cmd === 'set_task_model')?.args).toEqual({
        task: 'page_writing',
        choice: { task: 'page_writing', providerId: provider.id, modelId: 'strong-model' },
      }),
    );
  });

  it('checks a model for embeddings as soon as it is chosen, and says whether it works', async () => {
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
      calibrated: false,
      recommendedFor: [],
    });
    const provider: Provider = {
      id: '0190b1c2-0000-7000-8000-000000000006',
      name: 'Local',
      baseUrl: 'http://127.0.0.1:11434/v1',
      needsKey: false,
      hasKey: false,
      catalogFetchedAt: null,
      models: [model('embed-small'), model('chat-model')],
    };
    const calls = mockShell({
      list_providers: () => [provider],
      task_models: () => [],
      check_embeddings: () => {
        const chosen = calls.filter((call) => call.cmd === 'set_task_model').at(-1);
        const choice = chosen?.args.choice as { modelId: string } | undefined;
        if (choice?.modelId === 'chat-model') throw 'not_embedding_model';
        return { dimensions: 768 };
      },
      embedding_progress: () => ({
        pieces: 12,
        embedded: 5,
        stale: 0,
        active: true,
        errorCode: null,
      }),
    });
    const user = renderSettings();
    await user.click(await screen.findByRole('tab', { name: 'Providers and models' }));
    expect(
      await screen.findByText(/The text of your whole library is sent to this model/),
    ).toBeInTheDocument();
    const field = () => {
      const button = screen.getAllByRole('button', { name: /Embeddings/ }).at(-1);
      if (!button) throw new Error('no Embeddings field');
      return button;
    };

    await user.click(field());
    await user.click(await screen.findByRole('option', { name: 'Local › embed-small' }));
    expect(
      await screen.findByText('embed-small makes embeddings: vectors of 768 numbers.'),
    ).toBeInTheDocument();
    expect(calls.filter((call) => call.cmd === 'check_embeddings')).toHaveLength(1);
    // How far the library is indexed, in the background.
    expect(
      await screen.findByText('Indexing your library in the background: 5 of 12 pieces.'),
    ).toBeInTheDocument();

    await user.click(field());
    await user.click(await screen.findByRole('option', { name: 'Local › chat-model' }));
    expect(
      await screen.findByText("This model doesn't make embeddings. Choose an embedding model."),
    ).toBeInTheDocument();
    expect(screen.queryByText(/makes embeddings: vectors/)).toBeNull();
    // No estimate, no confirmation: the other tasks' check is not offered here.
    expect(calls.some((call) => call.cmd === 'model_check_estimate')).toBe(false);
    expect(screen.getByRole('button', { name: 'Check again' })).toBeInTheDocument();
  });

  it('says no task has "No model" when the providers could not be read', async () => {
    const quiet = vi.spyOn(console, 'error').mockImplementation(() => {});
    let fail = true;
    mockShell({
      list_providers: () => {
        if (fail) throw 'storage';
        return [];
      },
    });
    const user = renderSettings();
    await user.click(await screen.findByRole('tab', { name: 'Providers and models' }));
    const alert = await screen.findByRole('alert');
    // One read, one line, one Try again.
    expect(alert).toHaveTextContent(
      'Couldn’t read the providers and the models chosen for each task.',
    );
    expect(screen.getAllByRole('button', { name: 'Try again' })).toHaveLength(1);
    expect(screen.queryByText('Model per task')).toBeNull();
    expect(screen.queryByText('No model')).toBeNull();
    expect(screen.queryByText('Curator')).toBeNull();

    fail = false;
    await user.click(within(alert).getByRole('button', { name: 'Try again' }));
    expect(await screen.findByText('Curator')).toBeInTheDocument();
    expect(screen.getAllByText('No model').length).toBeGreaterThan(0);
    expect(screen.queryByRole('alert')).toBeNull();
    quiet.mockRestore();
  });

  it('ignores an older answer that arrives after a newer change', async () => {
    const answers: ((value: unknown) => void)[] = [];
    mockShell({
      set_library_settings: () =>
        new Promise((resolve) => {
          answers.push(resolve);
        }),
    });
    const user = renderSettings();
    await user.click(await screen.findByRole('tab', { name: 'Data and privacy' }));
    await user.click(await screen.findByRole('radio', { name: /^7 days/ }));
    await user.click(screen.getByRole('radio', { name: /^Always/ }));
    await waitFor(() => expect(answers).toHaveLength(2));
    answers[1]?.({ ...librarySettings, audioRetention: 'always' });
    answers[0]?.({ ...librarySettings, audioRetention: '7_days' });
    await waitFor(() => expect(screen.getByRole('radio', { name: /^Always/ })).toBeChecked());
  });

  it('lets Tab leave the shortcut recorder', async () => {
    const calls = mockShell();
    const user = renderSettings();
    await user.click(await screen.findByRole('tab', { name: 'Recording' }));
    await user.click(await screen.findByRole('button', { name: /^Change shortcut/ }));
    expect(screen.getByText(/Press the new shortcut/)).toBeInTheDocument();
    await user.tab();
    expect(screen.queryByText(/Press the new shortcut/)).not.toBeInTheDocument();
    expect(calls.some((call) => call.cmd === 'set_global_shortcut')).toBe(false);
  });
});

describe('global shortcut and startup', () => {
  it('says when the stored shortcut is not listening, until another is saved', async () => {
    const calls = mockShell({
      app_settings: () => ({ ...appSettings, globalShortcutError: 'shortcut_taken' }),
    });
    const user = renderSettings();
    await user.click(await screen.findByRole('tab', { name: 'Recording' }));
    expect(await screen.findByRole('alert')).toHaveTextContent(/another app may be using it/);
    await user.click(screen.getByRole('button', { name: /^Change shortcut/ }));
    await user.keyboard('{Control>}{Alt>}m{/Alt}{/Control}');
    await waitFor(() =>
      expect(calls.find((call) => call.cmd === 'set_global_shortcut')?.args).toEqual({
        shortcut: 'Control+Alt+KeyM',
      }),
    );
    await waitFor(() => expect(screen.queryByRole('alert')).not.toBeInTheDocument());
    expect(screen.getByRole('button', { name: /^Change shortcut: ⌃⌥M/ })).toBeInTheDocument();
  });

  it('keeps the shortcut when macOS or Trama already uses the new one', async () => {
    mockShell({
      // Commands reject with a code.
      set_global_shortcut: () => {
        throw 'shortcut_reserved';
      },
    });
    const user = renderSettings();
    await user.click(await screen.findByRole('tab', { name: 'Recording' }));
    await user.click(await screen.findByRole('button', { name: /^Change shortcut/ }));
    await user.keyboard('{Meta>}n{/Meta}');
    expect(await screen.findByRole('alert')).toHaveTextContent(/already uses this shortcut/);
    expect(screen.getByRole('button', { name: /^Change shortcut: ⌥⌘R/ })).toBeInTheDocument();
  });

  it('turns opening at login on and off', async () => {
    const calls = mockShell();
    const user = renderSettings();
    await user.click(await screen.findByRole('tab', { name: 'General' }));
    const toggle = await screen.findByRole('switch', { name: /Open at login/ });
    await waitFor(() => expect(toggle).toBeEnabled());
    expect(toggle).not.toBeChecked();
    await user.click(toggle);
    await waitFor(() => expect(toggle).toBeChecked());
    expect(calls.find((call) => call.cmd === 'set_open_at_login')?.args).toEqual({
      enabled: true,
    });
  });

  it('turns the notification of new doubts off', async () => {
    const calls = mockShell();
    const user = renderSettings();
    await user.click(await screen.findByRole('tab', { name: 'General' }));
    const toggle = await screen.findByRole('switch', { name: /Tell me about new doubts/ });
    expect(toggle).toBeChecked();
    await user.click(toggle);
    await waitFor(() => expect(toggle).not.toBeChecked());
    expect(calls.find((call) => call.cmd === 'set_notify_doubts')?.args).toEqual({
      enabled: false,
    });
  });

  it('says when opening at login cannot change', async () => {
    mockShell({
      set_open_at_login: () => {
        throw 'login_item_failed';
      },
    });
    const user = renderSettings();
    await user.click(await screen.findByRole('tab', { name: 'General' }));
    const toggle = await screen.findByRole('switch', { name: /Open at login/ });
    await waitFor(() => expect(toggle).toBeEnabled());
    await user.click(toggle);
    expect(await screen.findByRole('alert')).toHaveTextContent(/Login Items/);
    expect(toggle).not.toBeChecked();
  });
});

describe('global shortcut', () => {
  const key = (code: string, mods: Partial<KeyboardEventInit> = {}) =>
    new KeyboardEvent('keydown', { code, ...mods });
  const t = createTranslate(createBundle('en'));

  it('reads a key event as the core stores it', () => {
    expect(shortcutFromEvent(key('KeyR', { altKey: true, metaKey: true }))).toBe('Alt+Super+KeyR');
    expect(shortcutFromEvent(key('Digit1', { ctrlKey: true, shiftKey: true }))).toBe(
      'Control+Shift+Digit1',
    );
    expect(shortcutFromEvent(key('Space', { metaKey: true }))).toBe('Super+Space');
    // A lone modifier is not a shortcut yet.
    expect(shortcutFromEvent(key('MetaLeft', { metaKey: true }))).toBeNull();
  });

  it('writes a shortcut with the macOS symbols', () => {
    expect(formatShortcut('Alt+Super+KeyR', t)).toBe('⌥⌘R');
    expect(formatShortcut('Control+Shift+Digit1', t)).toBe('⌃⇧1');
    expect(formatShortcut('Super+Slash', t)).toBe('⌘/');
    expect(formatShortcut('Super+Space', t)).toBe('⌘Space');
  });
});

/**
 * Codes the shell's settings commands return (see `trama_core::config::config_error`,
 * `storage::provider_input_error`, `models::ModelError::code`, `capture::error_code` and
 * `src-tauri/src/settings.rs`). Each needs a message in every language.
 */
const SETTINGS_CODES = [
  'internal',
  'storage',
  'invalid_setting',
  'config_write',
  'unsupported_language',
  'unknown_appearance',
  'invalid_shortcut',
  'shortcut_reserved',
  'shortcut_taken',
  'login_item_failed',
  'library_not_absolute',
  'library_not_a_folder',
  'library_folder_not_empty',
  'library_synced',
  'name_required',
  'url_scheme',
  'url_invalid',
  'url_insecure',
  'model_not_enough_space',
  'model_network',
  'model_http_status',
  'model_size_mismatch',
  'model_checksum_mismatch',
  'model_cancelled',
  'model_io',
  'model_panicked',
  'capture_no_input_device',
  'capture_device_open_failed',
  'library_not_writable',
  'audio_deletion_unconfirmed',
  'library_recording',
  'library_transcribing',
  'library_other_files',
  'trash_failed',
  'library_not_recreated',
  'library_is_link',
  'trash_failed_closed',
  'library_put_back',
  'library_put_back_closed',
  'backup_running',
  'backup_damaged',
  'backup_failed',
  'restore_not_found',
  'restore_damaged',
  'restore_other_library',
  'restore_newer',
  'restore_job_running',
  'restore_unknown_library',
  'restore_failed',
  'restore_failed_closed',
];
const WARNINGS = ['library_maybe_synced', 'library_exists'];
const NOTICES = [
  'settings_reset',
  'settings_unreadable',
  'library_unavailable',
  'library_failed',
  'library_newer',
  'library_locked',
  'library_backup_failed',
  'library_damaged',
];

describe('error messages', () => {
  it.each(SUPPORTED_LOCALES)('has a message for every code in %s', (locale) => {
    const bundle = createBundle(locale);
    for (const code of SETTINGS_CODES) {
      expect(bundle.hasMessage(`settings-error-${code.replace(/_/g, '-')}`), code).toBe(true);
    }
    for (const code of NOTICES) {
      expect(bundle.hasMessage(`settings-notice-${code.replace(/_/g, '-')}`), code).toBe(true);
    }
    expect(bundle.hasMessage('provider-error-price-missing')).toBe(true);
    for (const code of WARNINGS) {
      expect(bundle.hasMessage(`settings-warning-${code.replace(/_/g, '-')}`), code).toBe(true);
    }
  });
});

describe('Settings opened at a section (#353)', () => {
  /** Settings in the navigation of the shell, opened from a failure, with Back. */
  function Shell() {
    const nav = useNavigation();
    return (
      <>
        <button onClick={() => nav.navigate('settings', undefined, { section: 'transcription' })}>
          Fix it
        </button>
        <button onClick={() => nav.navigate('sources')}>Sources</button>
        <button onClick={nav.back}>Back</button>
        <output aria-label="Screen">{nav.screen}</output>
        {nav.screen === 'settings' && (
          <SettingsScreen section={nav.settingsSection} onSection={nav.setSettingsSection} />
        )}
      </>
    );
  }

  const selected = async () =>
    within(await sections())
      .getAllByRole('tab')
      .find((tab) => tab.getAttribute('aria-selected') === 'true')?.textContent;

  it('opens on the section asked, and Back returns to the section the user was on', async () => {
    mockShell();
    const user = userEvent.setup();
    render(
      <I18nProvider locale="en">
        <Shell />
      </I18nProvider>,
    );
    await user.click(screen.getByRole('button', { name: 'Fix it' }));
    await waitFor(async () => expect(await selected()).toBe('Transcription'));
    expect(await screen.findByText('Not downloaded')).toBeInTheDocument();

    // The user moves on to another section, then leaves Settings: Back returns there.
    await user.click(screen.getByRole('tab', { name: 'Appearance' }));
    await user.click(screen.getByRole('button', { name: 'Sources' }));
    expect(screen.getByRole('status', { name: 'Screen' })).toHaveTextContent('sources');
    await user.click(screen.getByRole('button', { name: 'Back' }));
    await waitFor(async () => expect(await selected()).toBe('Appearance'));

    // Back again leaves Settings for where the failure was.
    await user.click(screen.getByRole('button', { name: 'Back' }));
    expect(screen.getByRole('status', { name: 'Screen' })).toHaveTextContent('home');
  });

  it('opens on the first section when none is asked', async () => {
    mockShell();
    render(
      <I18nProvider locale="en">
        <SettingsScreen />
      </I18nProvider>,
    );
    await waitFor(async () => expect(await selected()).toBe('Profile'));
  });
});
