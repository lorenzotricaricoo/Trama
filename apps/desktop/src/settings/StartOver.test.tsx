import { clearMocks, mockIPC } from '@tauri-apps/api/mocks';
import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it } from 'vitest';
import { App } from '../App';
import { I18nProvider } from '../i18n/I18nProvider';
import type { AppSettings, LibrarySettings, StartOverState } from './api';

const appSettings: AppSettings = {
  interfaceLanguage: null,
  theme: 'system',
  accent: 'lime',
  reduceTransparency: false,
  reduceMotion: false,
  notifyDoubts: true,
  microphone: null,
  globalShortcut: 'Alt+Super+KeyR',
  defaultGlobalShortcut: 'Alt+Super+KeyR',
  globalShortcutError: null,
  logDirectory: '/Users/test/Library/Logs/Trama',
  library: {
    current: '/Users/test/Library/Application Support/Trama/Library',
    next: '/Users/test/Library/Application Support/Trama/Library',
    default: '/Users/test/Library/Application Support/Trama/Library',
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

const startOverState: StartOverState = {
  sources: 2,
  sourcesInTrash: 0,
  projects: 1,
  people: 1,
  items: 3,
  doubts: 1,
  busy: null,
  library: appSettings.library.current,
};

/** The commands the shell and Settings use; the others answer nothing. */
function mockShell() {
  const calls: string[] = [];
  mockIPC((cmd) => {
    calls.push(cmd);
    switch (cmd) {
      case 'app_settings':
        return appSettings;
      case 'library_settings':
        return librarySettings;
      case 'held_audio':
        return { count: 0, impact: { deleteNow: 0, deleteLater: 0, days: 0 } };
      case 'start_over_state':
        return startOverState;
      case 'clear_curator_knowledge':
        return 2;
      case 'delete_library':
        return '/Users/test/.Trash/Library';
      case 'get_profile':
        return { id: 'me', name: '', role: '', isMe: true, aliases: [] };
      case 'list_providers':
      case 'task_models':
      case 'startup_notices':
      case 'active_jobs':
        return [];
      case 'plugin:event|listen':
        return 1;
      default:
        return null;
    }
  });
  return calls;
}

function renderApp() {
  const user = userEvent.setup();
  render(
    <I18nProvider locale="en">
      <App />
    </I18nProvider>,
  );
  return user;
}

const nav = () => screen.getByRole('navigation', { name: 'Main' });

// Home comes in with a fade (motion's entrance starts at opacity 0): what is on it is
// visible once that is over, and under load the animation frames come late.
async function visible(element: HTMLElement | Promise<HTMLElement>) {
  const found = await element;
  await waitFor(() => expect(found).toBeVisible());
}

afterEach(() => {
  clearMocks();
});

describe('Starting over, in the window', () => {
  it.each([
    [
      'Clear what the curator knows…',
      'Clear and read again',
      'What the curator knew is cleared: it is reading your 2 sources again.',
    ],
    ['Delete the library…', 'Move to Trash', 'The old library is in the Trash. This one is new.'],
  ])('builds the shell again on Home after %s, and says so', async (action, confirm, notice) => {
    const calls = mockShell();
    const user = renderApp();
    await user.click(within(nav()).getByRole('link', { name: 'Settings' }));
    await user.click(await screen.findByRole('tab', { name: 'Data and privacy' }));
    const button = await screen.findByRole('button', { name: action });
    await waitFor(() => expect(button).toBeEnabled());
    await user.click(button);
    await user.click(
      within(await screen.findByRole('alertdialog')).getByRole('button', { name: confirm }),
    );

    await visible(screen.findByText(notice));
    await visible(screen.findByRole('heading', { level: 1, name: 'Overview' }));
    expect(within(nav()).getByRole('link', { name: 'Home' })).toHaveAttribute(
      'aria-current',
      'page',
    );
    // A new shell, not a step back to Home: there is no history to go back through.
    expect(screen.getByRole('button', { name: 'Back' })).toHaveAttribute('aria-disabled', 'true');
    expect(calls).toContain(
      action.startsWith('Clear') ? 'clear_curator_knowledge' : 'delete_library',
    );
  });

  it('is not offered from the command bar', async () => {
    mockShell();
    const user = renderApp();
    await user.keyboard('{Meta>}k{/Meta}');
    const bar = await screen.findByRole('dialog', { name: 'Command bar' });
    // The search does find commands: Settings is one.
    await user.keyboard('sett');
    expect(within(bar).getAllByRole('menuitem')).toHaveLength(1);
    await user.keyboard('{Backspace}'.repeat(4));
    for (const word of ['library', 'curator', 'trash', 'start over']) {
      await user.keyboard(word);
      expect(within(bar).queryByRole('menuitem', { name: /delete|clear|start over/i })).toBeNull();
      await user.keyboard('{Backspace}'.repeat(word.length));
    }
  });
});
