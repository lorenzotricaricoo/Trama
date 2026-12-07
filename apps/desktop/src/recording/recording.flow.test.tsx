import { screen, waitFor, within } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { App } from '../App';
import { commands, emit } from '../test/core';
import { core, job, meeting, MEETING_ID, renderWith, resetCore } from './recording.fixtures';

vi.mock('@tauri-apps/api/core', () => import('../test/core').then((m) => m.coreModule));
vi.mock('@tauri-apps/api/event', () => import('../test/core').then((m) => m.eventModule));

beforeEach(resetCore);

/** The error notice, if there is one (the curator's progress has an alert of its own). */
function errorNotice(): HTMLElement | null {
  return document.querySelector<HTMLElement>('.notices [role="alert"]');
}

describe('Recording (flow F2)', () => {
  it('records from the sidebar, stops, and opens the meeting as it gets transcribed', async () => {
    const user = renderWith(<App />);
    await user.click(screen.getByRole('button', { name: 'Record meeting' }));
    expect(commands('start_recording')).toHaveLength(1);
    // While recording the button stops, and the top bar shows the time.
    const stop = await screen.findByRole('button', { name: 'Stop recording' });
    expect(stop).toHaveTextContent('Recording · 00:00');
    expect(
      screen.getByRole('button', { name: 'Show the recording window · 00:00' }),
    ).toBeInTheDocument();

    core.meeting = meeting();
    core.notes = [{ id: 'n1', meetingId: MEETING_ID, atMs: 2_000, text: 'Ask about roles' }];
    await user.click(stop);
    expect(commands('stop_recording')).toHaveLength(1);
    expect(
      await screen.findByRole('heading', { level: 1, name: /^Meeting of / }),
    ).toBeInTheDocument();
    expect(screen.getByText('3 minutes', { exact: false })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Record meeting' })).toBeInTheDocument();
    // The notes are there before the transcript.
    expect(screen.getByText('Ask about roles')).toBeInTheDocument();

    // The transcription runs, then the transcript arrives with the note in its place.
    emit('job', job({ progress: 0.42 }));
    expect(await screen.findByRole('progressbar', { name: 'Transcribing' })).toHaveAttribute(
      'aria-valuenow',
      '42',
    );
    core.meeting = meeting({
      status: 'ready',
      title: 'Roadmap sync',
      segments: [
        { id: 1, role: 'others', startMs: 0, endMs: 1_500, text: 'Good morning' },
        { id: 2, role: 'me', startMs: 3_000, endMs: 4_000, text: 'Let us start' },
      ],
    });
    emit('job', job({ state: 'done', progress: 1 }));
    // The transcript is written: a change of the sources, which the page reads again.
    emit('knowledge', { revision: 1, kinds: ['sources'] });
    expect(
      await screen.findByRole('heading', { level: 1, name: 'Roadmap sync' }),
    ).toBeInTheDocument();
    const lines = within(screen.getByRole('list')).getAllByRole('listitem');
    expect(lines.map((line) => line.textContent)).toEqual([
      '00:00OthersGood morning',
      '00:02NoteAsk about roles',
      '00:03MeLet us start',
    ]);
  });

  it('explains why the recording could not start', async () => {
    core.startError = 'microphone_denied';
    const user = renderWith(<App />);
    await user.keyboard('{Meta>}{Alt>}r{/Alt}{/Meta}');
    await waitFor(() => expect(errorNotice()).toHaveTextContent('Trama cannot use the microphone'));
    expect(screen.getByRole('button', { name: 'Record meeting' })).toBeInTheDocument();
    // The permission is granted where the system keeps it: the notice opens that pane.
    await user.click(screen.getByRole('button', { name: 'Open Settings' }));
    expect(commands('open_privacy_settings').at(-1)?.args).toEqual({ pane: 'microphone' });
    await waitFor(() => expect(errorNotice()).toBeNull());

    // A capture thread failed inside the start: nothing was kept, no panel opened.
    core.startError = 'capture_failed';
    await user.click(screen.getByRole('button', { name: 'Record meeting' }));
    await waitFor(() => expect(errorNotice()).toHaveTextContent('The recording could not start.'));
    // It failed once started, before the windows were told: the panel says what was saved.
    core.startError = 'stopped_at_start';
    await user.click(screen.getByRole('button', { name: 'Record meeting' }));
    await waitFor(() =>
      expect(errorNotice()).toHaveTextContent(
        'The recording stopped as soon as it started: the recording window says what was saved.',
      ),
    );

    core.startError = 'something_new';
    await user.click(screen.getByRole('button', { name: 'Record meeting' }));
    await waitFor(() =>
      expect(errorNotice()).toHaveTextContent('The recording failed (something_new).'),
    );
    // A failure stays until it is dismissed, and Escape dismisses it.
    await user.keyboard('{Escape}');
    await waitFor(() => expect(errorNotice()).toBeNull());
  });
});
