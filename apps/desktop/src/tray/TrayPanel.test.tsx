import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '../i18n/I18nProvider';
import type { RecordingStatus } from '../recording/api';
import { commands, emit, fakeCore, listener, unexpected, type Call } from '../test/core';
import type { TrayPanelState } from './api';
import { TrayPanel } from './TrayPanel';

vi.mock('@tauri-apps/api/core', () => import('../test/core').then((m) => m.coreModule));
vi.mock('@tauri-apps/api/event', () => import('../test/core').then((m) => m.eventModule));

/** The panel's window: the titles the page gave it. */
const shown = vi.hoisted(() => ({ titles: [] as string[] }));
vi.mock('@tauri-apps/api/window', () => ({
  getCurrentWindow: () => ({
    setTitle: (title: string) => {
      shown.titles.push(title);
      return Promise.resolve();
    },
  }),
}));

const WEEKLY = '0193a1b2-0000-7000-8000-000000000001';
const UNTITLED = '0193a1b2-0000-7000-8000-000000000002';
const OLDER = '0193a1b2-0000-7000-8000-000000000003';

/** 8 December 2026, in the afternoon. */
const RECORDED = new Date(2026, 11, 8, 15, 30).getTime();

/** Nothing being processed, two meetings. */
function idle(): TrayPanelState {
  return {
    locale: 'en',
    shortcut: 'Control+Alt+KeyR',
    processing: [],
    meetings: [
      { id: WEEKLY, title: 'Weekly sync', occurredAt: RECORDED },
      { id: OLDER, title: '', occurredAt: new Date(2025, 2, 3, 9, 0).getTime() },
    ],
  };
}

/** A shell in memory, behind the same commands as `src-tauri/src/tray/panel.rs`. */
const core = {
  calls: [] as Call[],
  state: idle(),
  recording: null as RecordingStatus | null,
  accent: 'lime',
  /** How tall the page says its content is. */
  height: 356,
};

beforeEach(() => {
  core.state = idle();
  core.recording = null;
  core.accent = 'lime';
  core.height = 356;
  shown.titles = [];
  fakeCore(core, (cmd) => {
    switch (cmd) {
      case 'tray_panel_state':
        return Promise.resolve(core.state);
      case 'recording_status':
        return Promise.resolve(core.recording);
      case 'app_settings':
        return Promise.resolve({
          theme: 'dark',
          accent: core.accent,
          reduceTransparency: false,
          reduceMotion: false,
          globalShortcut: 'Control+Alt+KeyR',
        });
      case 'fit_tray_panel':
      case 'close_tray_panel':
      case 'run_tray_panel_entry':
        return Promise.resolve(null);
      default:
        return unexpected(cmd);
    }
  });
  core.calls = [];
  // jsdom lays nothing out: the content is as tall as the test says.
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
    this: HTMLElement,
  ) {
    const height = this.classList.contains('tray-body') ? core.height : 0;
    return {
      x: 0,
      y: 0,
      top: 0,
      left: 0,
      right: 320,
      bottom: height,
      width: 320,
      height,
    } as DOMRect;
  });
});

afterEach(() => {
  vi.restoreAllMocks();
});

function renderPanel() {
  const user = userEvent.setup();
  render(
    <I18nProvider locale="en">
      <TrayPanel />
    </I18nProvider>,
  );
  return user;
}

/** The entries the panel ran, as the shell received them. */
const ran = () => commands('run_tray_panel_entry').map((call) => call.args.entry);

describe('Panel of the icon in the notification area and in the menu bar', () => {
  it('shows what the menu shows: record, a new note, the latest meetings, open, settings, quit', async () => {
    renderPanel();
    const panel = await screen.findByRole('group', { name: 'Trama quick menu' });
    const entries = within(panel)
      .getAllByRole('button')
      .map((button) => button.textContent);
    expect(entries[0]).toContain('Record meeting');
    // The shortcut the system let Trama have, as the keys of this system name it.
    expect(entries[0]).toContain('⌃⌥R');
    expect(entries[1]).toBe('New note');
    expect(entries[2]).toContain('Weekly sync');
    // A meeting without a title is named by its date, as in the lists of the app.
    expect(entries[3]).toMatch(/^Meeting of .*2025/);
    expect(entries.slice(4)).toEqual(['Open Trama', 'Settings', 'Quit Trama']);
    expect(screen.getByRole('heading', { name: 'Latest meetings' })).toBeInTheDocument();
    // Nothing is being processed: no heading for it.
    expect(screen.queryByRole('heading', { name: 'Processing' })).not.toBeInTheDocument();
  });

  it('says so when there is no meeting yet, and leaves out a shortcut the system refused', async () => {
    core.state = { ...idle(), shortcut: null, meetings: [] };
    const { container } = render(
      <I18nProvider locale="en">
        <TrayPanel />
      </I18nProvider>,
    );
    expect(await screen.findByText('No meetings yet.')).toBeInTheDocument();
    expect(container.querySelector('.kbd')).not.toBeInTheDocument();
  });

  it('lists the meetings being processed with what they are doing and how far they got', async () => {
    core.state = {
      ...idle(),
      processing: [
        {
          meetingId: WEEKLY,
          title: 'Weekly sync',
          occurredAt: RECORDED,
          state: 'transcribing',
          percent: 62,
        },
        {
          meetingId: UNTITLED,
          title: '',
          occurredAt: RECORDED,
          state: 'summarizing',
          percent: null,
        },
        { meetingId: OLDER, title: 'Budget', occurredAt: null, state: 'waiting', percent: null },
        { meetingId: OLDER, title: '', occurredAt: null, state: 'retrying', percent: null },
      ],
    };
    const { container } = render(
      <I18nProvider locale="en">
        <TrayPanel />
      </I18nProvider>,
    );
    expect(await screen.findByRole('heading', { name: 'Processing' })).toBeInTheDocument();
    const rows = Array.from(container.querySelectorAll('.tray-job'));
    expect(rows.map((row) => row.textContent)).toEqual([
      'Weekly syncTranscribing62%',
      expect.stringMatching(/^Meeting of .*2026Summarizing$/),
      'BudgetWaiting',
      // Its date could not be read either.
      'MeetingWill try again',
    ]);
    // A bar only where there is a percentage, filled that far.
    const bars = rows.map((row) => row.querySelector<HTMLElement>('.bar-fill'));
    expect(bars[0]?.style.transform).toBe('scaleX(0.62)');
    expect(bars.slice(1)).toEqual([null, null, null]);
  });

  it('follows what the shell sends while it is open', async () => {
    const { container } = render(
      <I18nProvider locale="en">
        <TrayPanel />
      </I18nProvider>,
    );
    await screen.findByText('Weekly sync');
    const job = {
      meetingId: UNTITLED,
      title: '',
      occurredAt: RECORDED,
      state: 'transcribing' as const,
    };
    emit('tray-panel-state', { ...idle(), processing: [{ ...job, percent: 10 }] });
    const fill = () => container.querySelector<HTMLElement>('.bar-fill')?.style.transform;
    expect(fill()).toBe('scaleX(0.1)');
    emit('tray-panel-state', { ...idle(), processing: [{ ...job, percent: 55 }] });
    expect(fill()).toBe('scaleX(0.55)');
    expect(container.querySelector('.tray-job')).toHaveTextContent('55%');
    // Transcribed: it leaves the list, and its title arrives among the latest meetings.
    emit('tray-panel-state', {
      ...idle(),
      meetings: [{ id: UNTITLED, title: 'Roadmap review', occurredAt: RECORDED }],
    });
    expect(container.querySelector('.tray-job')).not.toBeInTheDocument();
    expect(screen.getByText('Roadmap review')).toBeInTheDocument();
    expect(screen.queryByText('Weekly sync')).not.toBeInTheDocument();
  });

  it('shows Stop with the running clock while recording, in the red of the recording', async () => {
    core.recording = { meetingId: UNTITLED, startedAt: 0, elapsedMs: 61_000 };
    const user = renderPanel();
    const stop = await screen.findByRole('button', { name: 'Stop recording' });
    expect(stop).toHaveAttribute('data-recording');
    expect(stop).toHaveTextContent('Stop recording');
    expect(stop).toHaveTextContent('01:01');
    await user.click(stop);
    expect(ran()).toEqual([{ kind: 'record' }]);
    // Stopped, from anywhere: it records again.
    emit('recording-state', { recording: null, stoppedMeetingId: UNTITLED });
    const record = screen.getByRole('button', { name: /Record meeting/ });
    expect(record).not.toHaveAttribute('data-recording');
    expect(record).not.toHaveTextContent('01:01');
  });

  it('runs the entry that is pressed', async () => {
    const user = renderPanel();
    await user.click(await screen.findByRole('button', { name: /Record meeting/ }));
    await user.click(screen.getByRole('button', { name: 'New note' }));
    await user.click(screen.getByRole('button', { name: /Weekly sync/ }));
    await user.click(screen.getByRole('button', { name: 'Open Trama' }));
    await user.click(screen.getByRole('button', { name: 'Settings' }));
    await user.click(screen.getByRole('button', { name: 'Quit Trama' }));
    expect(ran()).toEqual([
      { kind: 'record' },
      { kind: 'newNote' },
      { kind: 'meeting', id: WEEKLY },
      { kind: 'open' },
      { kind: 'settings' },
      { kind: 'quit' },
    ]);
  });

  it('opens the meeting of a row being processed', async () => {
    core.state = {
      ...idle(),
      processing: [
        { meetingId: UNTITLED, title: '', occurredAt: RECORDED, state: 'transcribing', percent: 5 },
      ],
    };
    const user = renderPanel();
    await user.click(await screen.findByRole('button', { name: /Transcribing/ }));
    expect(ran()).toEqual([{ kind: 'meeting', id: UNTITLED }]);
  });

  it('takes the focus when it opens, and the keyboard moves through it', async () => {
    const user = renderPanel();
    const panel = await screen.findByRole('group');
    await waitFor(() => expect(listener('tray-panel-opened')).toBeDefined());
    emit('tray-panel-opened', null);
    // On the panel itself: no entry looks chosen before a key is pressed.
    expect(panel).toHaveFocus();

    const buttons = within(panel).getAllByRole('button');
    await user.keyboard('{ArrowDown}');
    expect(buttons[0]).toHaveFocus();
    await user.keyboard('{ArrowDown}');
    expect(buttons[1]).toHaveFocus();
    await user.keyboard('{End}');
    expect(buttons.at(-1)).toHaveFocus();
    // Round the end, and back.
    await user.keyboard('{ArrowDown}');
    expect(buttons[0]).toHaveFocus();
    await user.keyboard('{ArrowUp}');
    expect(buttons.at(-1)).toHaveFocus();
    await user.keyboard('{Home}');
    expect(buttons[0]).toHaveFocus();
    // Tab goes on from there, and Enter runs the entry.
    await user.tab();
    expect(buttons[1]).toHaveFocus();
    await user.keyboard('{Enter}');
    expect(ran()).toEqual([{ kind: 'newNote' }]);
  });

  it('goes up from the panel itself to the last entry', async () => {
    const user = renderPanel();
    const panel = await screen.findByRole('group');
    await waitFor(() => expect(listener('tray-panel-opened')).toBeDefined());
    emit('tray-panel-opened', null);
    await user.keyboard('{ArrowUp}');
    expect(within(panel).getAllByRole('button').at(-1)).toHaveFocus();
  });

  it('closes with Esc, from the panel and from an entry', async () => {
    const user = renderPanel();
    await screen.findByRole('group');
    await waitFor(() => expect(listener('tray-panel-opened')).toBeDefined());
    emit('tray-panel-opened', null);
    await user.keyboard('{Escape}');
    expect(commands('close_tray_panel')).toHaveLength(1);
    await user.keyboard('{ArrowDown}{Escape}');
    expect(commands('close_tray_panel')).toHaveLength(2);
    // Esc runs nothing.
    expect(ran()).toEqual([]);
  });

  it('tells the shell how tall it is, once it has something to show and when that changes', async () => {
    renderPanel();
    // Nothing read yet: nothing drawn, and the icon keeps opening its menu.
    expect(screen.queryByRole('group')).not.toBeInTheDocument();
    expect(commands('fit_tray_panel')).toEqual([]);
    await screen.findByRole('group');
    expect(commands('fit_tray_panel').map((call) => call.args)).toEqual([{ height: 356 }]);

    // A meeting starts being processed: the content is taller.
    core.height = 419.2;
    emit('tray-panel-state', {
      ...idle(),
      processing: [
        { meetingId: UNTITLED, title: '', occurredAt: RECORDED, state: 'waiting', percent: null },
      ],
    });
    expect(commands('fit_tray_panel').map((call) => call.args.height)).toEqual([356, 420]);
    // The same height is not told again.
    emit('tray-panel-state', { ...idle(), processing: [] });
    emit('tray-panel-state', idle());
    expect(commands('fit_tray_panel')).toHaveLength(2);
  });

  it('reads the appearance again each time it is shown', async () => {
    renderPanel();
    await screen.findByRole('group');
    await waitFor(() => expect(listener('tray-panel-opened')).toBeDefined());
    expect(commands('app_settings')).toEqual([]);
    // The accent was changed in Settings while the panel was hidden.
    core.accent = 'blue';
    emit('tray-panel-opened', null);
    await waitFor(() => expect(document.documentElement).toHaveClass('acc-blue'));
    expect(document.documentElement).toHaveClass('t-app', 'tray-window');
  });

  it('stays opaque on the Mac, where the other windows are glass', async () => {
    const agent = navigator.userAgent;
    Object.defineProperty(navigator, 'userAgent', {
      configurable: true,
      value: 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)',
    });
    try {
      renderPanel();
      await screen.findByRole('group');
      // Its window shows nothing through: the surface of a menu, whole.
      expect(document.documentElement).toHaveClass('t-app', 't-opaque');
      expect(document.documentElement).not.toHaveClass('t-translucent');
    } finally {
      Object.defineProperty(navigator, 'userAgent', { configurable: true, value: agent });
    }
  });

  it('names its window, and follows the language chosen in the main window', async () => {
    renderPanel();
    await screen.findByRole('group', { name: 'Trama quick menu' });
    expect(shown.titles).toEqual(['Trama quick menu']);
    emit('tray-panel-state', {
      ...idle(),
      locale: 'it',
      processing: [
        { meetingId: UNTITLED, title: '', occurredAt: RECORDED, state: 'retrying', percent: null },
      ],
    });
    const panel = await screen.findByRole('group', { name: 'Menu rapido di Trama' });
    expect(within(panel).getByRole('button', { name: /Registra meeting/ })).toBeInTheDocument();
    expect(within(panel).getByRole('button', { name: 'Esci da Trama' })).toBeInTheDocument();
    expect(within(panel).getByRole('heading', { name: 'In elaborazione' })).toBeInTheDocument();
    expect(within(panel).getByText('Nuovo tentativo più tardi')).toBeInTheDocument();
    await waitFor(() => expect(shown.titles.at(-1)).toBe('Menu rapido di Trama'));
  });
});
