import { act, render, screen, waitFor } from '@testing-library/react';
import { I18nProvider } from '../i18n/I18nProvider';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { meterFill } from './format';
import { RecordingPanel } from './RecordingPanel';
import { commands, emit } from '../test/core';
import { resetRecordShortcut, setRecordShortcut } from '../shell/recordShortcut';
import { formatClock } from '../i18n/dates';
import { core, MEETING_ID, renderWith, resetCore } from './recording.fixtures';

vi.mock('@tauri-apps/api/core', () => import('../test/core').then((m) => m.coreModule));
vi.mock('@tauri-apps/api/event', () => import('../test/core').then((m) => m.eventModule));

beforeEach(resetCore);
beforeEach(resetRecordShortcut);

function renderWithContainer() {
  return render(
    <I18nProvider locale="en">
      <RecordingPanel />
    </I18nProvider>,
  );
}

describe('Recording panel', () => {
  beforeEach(() => {
    core.status = { meetingId: MEETING_ID, startedAt: 0, elapsedMs: 61_000 };
  });

  it('warns about a silent track until it sounds', async () => {
    renderWith(<RecordingPanel />);
    await waitFor(() => expect(core.handlers.has('recording-notice')).toBe(true));
    emit('recording-notice', { source: 'microphone', kind: 'problem', code: 'microphone_silent' });
    expect(await screen.findByText(/No sound from the microphone/)).toBeInTheDocument();
    emit('recording-notice', { source: 'microphone', kind: 'started', code: null });
    await waitFor(() =>
      expect(screen.queryByText(/No sound from the microphone/)).not.toBeInTheDocument(),
    );
  });

  it('names the shortcut the user chose to stop, and follows a change', async () => {
    const { container } = renderWithContainer();
    const hint = () => container.querySelector('.rec-stophint .kbd');
    await screen.findByRole('timer');
    expect(hint()).toHaveTextContent('⌥⌘R');
    act(() => setRecordShortcut('Control+Shift+Digit1'));
    expect(hint()).toHaveTextContent('⌃⇧1');
    act(() => setRecordShortcut(''));
    expect(hint()).not.toBeInTheDocument();
  });

  it('shrinks to a pill and stops', async () => {
    const user = renderWith(<RecordingPanel />);
    await user.click(await screen.findByRole('button', { name: 'Reduce' }));
    expect(commands('set_recording_panel_compact')).toEqual([
      { cmd: 'set_recording_panel_compact', args: { compact: true } },
    ]);
    expect(screen.getByRole('timer')).toHaveTextContent('01:01');
    await user.click(screen.getByRole('button', { name: 'Expand' }));
    expect(commands('set_recording_panel_compact').at(-1)?.args).toEqual({ compact: false });
    await user.keyboard('{Meta>}{Alt>}r{/Alt}{/Meta}');
    expect(commands('stop_recording')).toHaveLength(1);
  });

  /** The recording stops by itself, as `stop_after_failure` in `recording.rs` sends it. */
  function stopsByItself(transcribing: boolean) {
    emit('recording-failed', {
      meetingId: MEETING_ID,
      code: 'capture_failed',
      elapsedMs: 754_000,
      transcribing,
    });
    core.status = null;
    emit('recording-state', { recording: null, stoppedMeetingId: MEETING_ID });
  }

  it('says why the recording stopped by itself and what was saved, until closed', async () => {
    const user = renderWith(<RecordingPanel />);
    // Reduced to a pill, it opens again to say so.
    await user.click(await screen.findByRole('button', { name: 'Reduce' }));
    await waitFor(() => expect(core.handlers.has('recording-failed')).toBe(true));
    stopsByItself(true);

    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent(
      'Something went wrong while saving the audio, so the recording stopped at 12:34.',
    );
    expect(alert).toHaveTextContent(
      'Everything recorded until then is saved, and the meeting is being transcribed.',
    );
    expect(screen.getByText('Recording stopped')).toBeInTheDocument();
    expect(screen.getByRole('timer')).toHaveTextContent('12:34');
    expect(commands('set_recording_panel_compact').at(-1)?.args).toEqual({ compact: false });
    expect(screen.queryByRole('button', { name: 'Stop recording' })).not.toBeInTheDocument();

    // Stopped already: the record shortcut has nothing to stop.
    await user.keyboard('{Meta>}{Alt>}r{/Alt}{/Meta}');
    expect(commands('stop_recording')).toHaveLength(0);

    await user.click(screen.getByRole('button', { name: 'Close' }));
    expect(commands('close_recording_panel')).toHaveLength(1);
  });

  it('gives up a stop waiting for a save when the recording stops by itself', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true, toFake: ['setTimeout', 'clearTimeout'] });
    try {
      let release = () => {};
      core.notes.push({ id: 'n1', meetingId: MEETING_ID, atMs: 1_000, text: 'Draft' });
      core.notes.push({ id: 'm1', meetingId: 'meeting-2', atMs: 2_000, text: 'Kickoff' });
      const user = renderWith(<RecordingPanel />);
      await user.click(await screen.findByRole('button', { name: 'Edit the note at 00:01' }));
      await user.keyboard(' approved');
      // The save never returns: Stop waits for it.
      core.hold = new Promise<void>((resolve) => {
        release = resolve;
      });
      await user.click(screen.getByRole('button', { name: 'Stop' }));
      await screen.findByRole('button', { name: 'Stopping…' });
      expect(commands('stop_recording')).toHaveLength(0);

      // The recording stops by itself during the wait: the panel says so.
      stopsByItself(true);
      expect(await screen.findByRole('alert')).toHaveTextContent(
        'so the recording stopped at 12:34',
      );
      // Another recording starts in the same panel within the wait.
      core.status = { meetingId: 'meeting-2', startedAt: 0, elapsedMs: 0 };
      emit('recording-state', { recording: core.status, stoppedMeetingId: null });
      expect(await screen.findByRole('textbox', { name: 'Note' })).toBeInTheDocument();
      // The wait ends, and the save returns: neither stops the new recording.
      act(() => {
        vi.advanceTimersByTime(2_000);
      });
      await act(async () => release());
      // The save is over once the notes of the new recording can change again.
      await waitFor(() =>
        expect(screen.getByRole('button', { name: 'Edit the note at 00:02' })).toBeEnabled(),
      );
      expect(commands('stop_recording')).toHaveLength(0);
      expect(screen.getByRole('button', { name: 'Stop' })).toBeEnabled();
    } finally {
      vi.useRealTimers();
    }
  });

  it('never covers a running recording with a failure read late', async () => {
    // The failure of the last recording, read after the next one started.
    core.failure = {
      meetingId: 'meeting-0',
      code: 'capture_failed',
      elapsedMs: 2_000,
      transcribing: true,
    };
    core.failureLate = true;
    vi.useFakeTimers({ shouldAdvanceTime: true, toFake: ['setTimeout', 'clearTimeout'] });
    try {
      renderWith(<RecordingPanel />);
      expect(await screen.findByRole('textbox', { name: 'Note' })).toBeInTheDocument();
      await waitFor(() => expect(commands('recording_failure')).toHaveLength(1));
      // The late read lands, and what it starts is over: each async step of the fake
      // clock runs in a task of its own, after the promises queued before it.
      await act(() => vi.advanceTimersByTimeAsync(10));
      await act(() => vi.advanceTimersByTimeAsync(0));
    } finally {
      vi.useRealTimers();
    }
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    expect(screen.getByRole('timer')).toHaveTextContent('01:01');
    // Dropped, not kept for later: it does not show when this recording stops either.
    emit('recording-state', { recording: null, stoppedMeetingId: MEETING_ID });
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  });

  it('says why the recording stopped when the panel opens after it was told', async () => {
    // The recording failed as it started, while this window was still loading.
    core.status = null;
    core.failure = {
      meetingId: MEETING_ID,
      code: 'capture_failed',
      elapsedMs: 2_000,
      transcribing: true,
    };
    renderWith(<RecordingPanel />);
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'Something went wrong while saving the audio, so the recording stopped at 00:02.',
    );
  });

  it('carries nothing of the stopped recording into the next one', async () => {
    const user = renderWith(<RecordingPanel />);
    await waitFor(() => expect(core.handlers.has('recording-failed')).toBe(true));
    emit('recording-notice', { source: 'microphone', kind: 'problem', code: 'microphone_silent' });
    await user.type(screen.getByRole('textbox', { name: 'Note' }), 'Half a thought');
    stopsByItself(true);
    await screen.findByRole('alert');

    emit('recording-state', {
      recording: { meetingId: 'meeting-2', startedAt: 0, elapsedMs: 0 },
      stoppedMeetingId: null,
    });
    // The draft is dropped, not added to the new meeting; the warning was the old track's.
    expect(await screen.findByRole('textbox', { name: 'Note' })).toHaveValue('');
    expect(screen.queryByText(/No sound from the microphone/)).not.toBeInTheDocument();
    expect(commands('add_recording_note')).toHaveLength(0);
  });

  it('points to the meeting page when the stopped recording could not be saved', async () => {
    renderWith(<RecordingPanel />);
    await waitFor(() => expect(core.handlers.has('recording-failed')).toBe(true));
    stopsByItself(false);
    expect(await screen.findByRole('alert')).toHaveTextContent(
      "Everything recorded until then is kept: you can transcribe it from the meeting's page.",
    );

    // A new recording in the same panel leaves the failure behind.
    emit('recording-state', {
      recording: { meetingId: 'meeting-2', startedAt: 0, elapsedMs: 0 },
      stoppedMeetingId: null,
    });
    expect(await screen.findByRole('textbox', { name: 'Note' })).toBeInTheDocument();
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  });
});

describe('Recording format', () => {
  it('shows the time as a clock', () => {
    expect(formatClock(0)).toBe('00:00');
    expect(formatClock(61_999)).toBe('01:01');
    expect(formatClock(3_725_000)).toBe('1:02:05');
  });

  it('maps levels to the meters', () => {
    expect(meterFill(-120)).toBe(0);
    expect(meterFill(-30)).toBe(0.5);
    expect(meterFill(3)).toBe(1);
    expect(meterFill(Number.NaN)).toBe(0);
  });
});
