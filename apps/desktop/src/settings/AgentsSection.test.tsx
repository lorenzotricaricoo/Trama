import { clearMocks, mockIPC } from '@tauri-apps/api/mocks';
import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '../i18n/I18nProvider';
import { addServerLine, shellQuote, windowsQuote } from './AgentsSection';
import type { AgentServer, AppSettings, LibrarySettings } from './api';
import { SettingsScreen } from './SettingsScreen';

const BUNDLED = '/Applications/Trama Dev.app/Contents/MacOS/trama-mcp';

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
  logDirectory: null,
  library: {
    current: '/tmp/test-library',
    next: '/tmp/test-library',
    default: '/tmp/test-library',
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

type Calls = { cmd: string; args: Record<string, unknown> }[];

/** The shell, with `agent_server` answering `server` (`null`: not on this platform). */
function mockShell(
  server: AgentServer | null,
  overrides: Record<string, (args: Record<string, unknown>) => unknown> = {},
) {
  const calls: Calls = [];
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
      case 'agent_server':
        return server;
      case 'startup_notices':
        return [];
      // The first tab, open before Claude (MCP) is chosen.
      case 'get_profile':
        return { id: 'me', name: 'Test User', role: '', isMe: true, aliases: [] };
      case 'plugin:event|listen':
        return 1;
      default:
        return null;
    }
  });
  return calls;
}

async function openClaude() {
  const user = userEvent.setup();
  render(
    <I18nProvider locale="en">
      <SettingsScreen />
    </I18nProvider>,
  );
  await user.click(await screen.findByRole('tab', { name: 'Claude (MCP)' }));
  return user;
}

afterEach(() => {
  clearMocks();
  vi.restoreAllMocks();
});

describe('shellQuote', () => {
  it('leaves a plain word as it is and quotes anything else', () => {
    expect(shellQuote('/usr/local/bin/trama-mcp')).toBe('/usr/local/bin/trama-mcp');
    expect(shellQuote('/Applications/Trama Dev.app')).toBe("'/Applications/Trama Dev.app'");
    expect(shellQuote("/Users/o'brien/$HOME/`x`")).toBe("'/Users/o'\\''brien/$HOME/`x`'");
    expect(shellQuote('')).toBe("''");
  });
});

describe('windowsQuote', () => {
  it('leaves a plain path as it is and puts anything else in double quotes', () => {
    expect(windowsQuote(String.raw`C:\Trama\trama-mcp.exe`)).toBe(
      String.raw`C:\Trama\trama-mcp.exe`,
    );
    expect(windowsQuote(String.raw`C:\Program Files\Trama\trama-mcp.exe`)).toBe(
      String.raw`"C:\Program Files\Trama\trama-mcp.exe"`,
    );
    expect(windowsQuote(String.raw`D:\o'brien & co`)).toBe(String.raw`"D:\o'brien & co"`);
    expect(windowsQuote('')).toBe('""');
  });
});

describe('addServerLine', () => {
  it('adds the bundled server, naming the library only when it must', () => {
    expect(
      addServerLine({ command: '/Applications/Trama.app/Contents/MacOS/trama-mcp', library: null }),
    ).toBe('claude mcp add trama -- /Applications/Trama.app/Contents/MacOS/trama-mcp');
    expect(addServerLine({ command: BUNDLED, library: '/Users/me/My Library' })).toBe(
      `claude mcp add trama -e 'TRAMA_LIBRARY=/Users/me/My Library' -- '${BUNDLED}'`,
    );
  });

  it('quotes for PowerShell and the Command Prompt on Windows', () => {
    const installed = String.raw`C:\Program Files\Trama\trama-mcp.exe`;
    expect(addServerLine({ command: installed, library: null }, 'windows')).toBe(
      `claude mcp add trama -- "${installed}"`,
    );
    const library = String.raw`D:\Notes\My Library`;
    expect(addServerLine({ command: installed, library }, 'windows')).toBe(
      `claude mcp add trama -e "TRAMA_LIBRARY=${library}" -- "${installed}"`,
    );
    // The same server on macOS is quoted for a POSIX shell.
    expect(addServerLine({ command: BUNDLED, library: null }, 'macos')).toBe(
      `claude mcp add trama -- '${BUNDLED}'`,
    );
  });
});

describe('Settings › Claude (MCP)', () => {
  it('is hidden where agents cannot read the library', async () => {
    const calls = mockShell(null);
    render(
      <I18nProvider locale="en">
        <SettingsScreen />
      </I18nProvider>,
    );
    const list = await screen.findByRole('tablist', { name: 'Settings sections' });
    await within(list).findAllByRole('tab', { name: 'General' });
    await waitFor(() => expect(calls.some((call) => call.cmd === 'agent_server')).toBe(true));
    expect(screen.queryByRole('tab', { name: 'Claude (MCP)' })).not.toBeInTheDocument();
  });

  it('is off by default and turns on', async () => {
    const calls = mockShell({ command: BUNDLED, library: null });
    const user = await openClaude();
    const toggle = await screen.findByRole('switch', { name: /Let agents read this library/ });
    expect(toggle).not.toBeChecked();
    await user.click(toggle);
    await waitFor(() => expect(toggle).toBeChecked());
    expect(calls.find((call) => call.cmd === 'set_agents_read_library')?.args).toEqual({
      enabled: true,
    });
  });

  it('turns off', async () => {
    const calls = mockShell(
      { command: BUNDLED, library: null },
      {
        app_settings: () => ({ ...appSettings, agentsReadLibrary: true }),
      },
    );
    const user = await openClaude();
    const toggle = await screen.findByRole('switch', { name: /Let agents read this library/ });
    expect(toggle).toBeChecked();
    await user.click(toggle);
    await waitFor(() => expect(toggle).not.toBeChecked());
    expect(calls.find((call) => call.cmd === 'set_agents_read_library')?.args).toEqual({
      enabled: false,
    });
  });

  it('says so and stays off when agents cannot be let in', async () => {
    mockShell(
      { command: BUNDLED, library: null },
      {
        set_agents_read_library: () => {
          throw 'local_api_failed';
        },
      },
    );
    const user = await openClaude();
    const toggle = await screen.findByRole('switch', { name: /Let agents read this library/ });
    await user.click(toggle);
    expect(await screen.findByRole('alert')).toHaveTextContent(
      "Trama couldn't open the connection agents use, so the setting is still off.",
    );
    expect(toggle).not.toBeChecked();
    expect(toggle).toBeEnabled();
  });

  it('shows the line that adds the bundled server and copies it', async () => {
    mockShell({ command: BUNDLED, library: '/tmp/dev library' });
    const user = await openClaude();
    const writeText = vi.spyOn(navigator.clipboard, 'writeText').mockResolvedValue();
    const line = `claude mcp add trama -e 'TRAMA_LIBRARY=/tmp/dev library' -- '${BUNDLED}'`;
    const code = await screen.findByLabelText('Line that adds Trama to Claude Code');
    expect(code).toHaveTextContent(line);
    expect(screen.getByText(/The line names this library/)).toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: 'Copy' }));
    expect(writeText).toHaveBeenCalledWith(line);
    expect(await screen.findByText('Copied. Paste it in a terminal.')).toBeInTheDocument();
  });

  it('says when the line cannot be copied', async () => {
    mockShell({ command: BUNDLED, library: null });
    const user = await openClaude();
    vi.spyOn(console, 'error').mockImplementation(() => {});
    vi.spyOn(navigator.clipboard, 'writeText').mockRejectedValue(new Error('denied'));
    expect(screen.queryByText(/The line names this library/)).not.toBeInTheDocument();
    await user.click(await screen.findByRole('button', { name: 'Copy' }));
    expect(await screen.findByRole('alert')).toHaveTextContent("Couldn't copy the line.");
  });

  it('says when this build has no server next to it', async () => {
    mockShell({ command: null, library: null });
    await openClaude();
    expect(await screen.findByText(/has no trama-mcp next to it/)).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Copy' })).not.toBeInTheDocument();
  });
});
