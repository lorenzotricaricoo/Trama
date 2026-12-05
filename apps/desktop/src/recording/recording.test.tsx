import { act, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { App } from '../App';
import { I18nProvider } from '../i18n/I18nProvider';
import type { Job } from '../jobs/useJobs';
import type { Meeting } from '../meetings/api';
import type { RecordingFailure, RecordingNote, RecordingState, RecordingStatus } from './api';
import { meterFill } from './format';
import { RecordingPanel } from './RecordingPanel';
import { formatClock } from '../i18n/dates';

/** A core in memory, behind the same commands as `src-tauri/src/recording.rs`. */
const core = vi.hoisted(() => ({
  calls: [] as { cmd: string; args: Record<string, unknown> }[],
  handlers: new Map<string, (event: { payload: unknown }) => void>(),
  status: null as RecordingStatus | null,
  /** The error code the next start fails with. */
  startError: null as string | null,
  meeting: null as Meeting | null,
  notes: [] as RecordingNote[],
  /** The failure the core keeps for a panel that loads after it (`recording_failure`). */
  failure: null as RecordingFailure | null,
  /** `recording_failure` answers after the status, as a slow read would. */
  failureLate: false,
  deleted: null as RecordingNote | null,
  /** The note commands fail while set. */
  failChange: false,
  /** Holds the read of the notes back, with the notes as they were when it was asked. */
  notesRead: null as Promise<void> | null,
  /** What the held read returns instead, as a read made long before would. */
  notesPayload: null as RecordingNote[] | null,
  /** Holds the note commands back while set. */
  hold: null as Promise<void> | null,
  /** The stop never ends while set: the window stays in the middle of it. */
  stopHangs: false,
}));

const MEETING_ID = 'meeting-1';

function emit(name: string, payload: unknown) {
  act(() => core.handlers.get(name)?.({ payload }));
}

vi.mock('@tauri-apps/api/core', () => ({
  isTauri: () => true,
  invoke: vi.fn((cmd: string, args: Record<string, unknown> = {}) => {
    core.calls.push({ cmd, args });
    switch (cmd) {
      case 'active_jobs':
        return Promise.resolve([]);
      case 'set_menu_state':
        return Promise.resolve(null);
      case 'recording_status':
        return Promise.resolve(core.status);
      case 'start_recording': {
        if (core.startError) return Promise.reject(core.startError);
        core.status = { meetingId: MEETING_ID, startedAt: 0, elapsedMs: 0 };
        return Promise.resolve(core.status);
      }
      case 'stop_recording': {
        if (core.stopHangs) return new Promise(() => {});
        core.status = null;
        const state: RecordingState = { recording: null, stoppedMeetingId: MEETING_ID };
        // The event reaches every window, as the shell sends it.
        setTimeout(() => emit('recording-state', state), 0);
        return Promise.resolve(MEETING_ID);
      }
      case 'get_meeting':
        return core.meeting ? Promise.resolve(core.meeting) : Promise.reject(new Error('missing'));
      case 'source_summary':
        return Promise.resolve(null);
      case 'recording_notes': {
        const notes = core.notes.filter((note) => note.meetingId === args.meetingId);
        return core.notesRead
          ? core.notesRead.then(() => core.notesPayload ?? notes)
          : Promise.resolve(notes);
      }
      case 'recording_failure':
        return core.failureLate
          ? new Promise((resolve) => setTimeout(() => resolve(core.failure), 10))
          : Promise.resolve(core.failure);
      case 'add_recording_note': {
        const note = {
          id: `n${core.notes.length + 1}`,
          meetingId: core.status?.meetingId ?? MEETING_ID,
          // A minute apart: 01:05, 02:05…
          atMs: 65_000 + core.notes.length * 60_000,
          text: String(args.text),
        };
        core.notes.push(note);
        return Promise.resolve(note);
      }
      case 'update_recording_note':
      case 'delete_recording_note':
      case 'undo_delete_recording_note':
        if (core.hold) {
          const held = core.hold;
          core.hold = null;
          return held.then(() => noteCommand(cmd, args));
        }
        return noteCommand(cmd, args);
      case 'set_recording_panel_compact':
      case 'show_recording_panel':
      case 'close_recording_panel':
        return Promise.resolve(null);
      default:
        return Promise.reject(new Error(`unexpected command ${cmd}`));
    }
  }),
}));

/** The note commands of the core in memory. */
function noteCommand(cmd: string, args: Record<string, unknown>): Promise<unknown> {
  switch (cmd) {
    case 'update_recording_note': {
      if (core.failChange) return Promise.reject('storage_failed');
      const note = core.notes.find((value) => value.id === args.id);
      if (!note) return Promise.reject('storage_failed');
      note.text = String(args.text);
      return Promise.resolve({ ...note });
    }
    case 'delete_recording_note': {
      if (core.failChange) return Promise.reject('storage_failed');
      const index = core.notes.findIndex((note) => note.id === args.id);
      if (index < 0) return Promise.reject('storage_failed');
      core.deleted = core.notes.splice(index, 1)[0] ?? null;
      return Promise.resolve(null);
    }
    case 'undo_delete_recording_note': {
      const restored = core.deleted;
      if (core.failChange || !restored || restored.id !== args.id) {
        return Promise.reject('storage_failed');
      }
      core.notes = [...core.notes, restored].sort((x, y) => x.atMs - y.atMs);
      core.deleted = null;
      return Promise.resolve({ ...restored });
    }
    default:
      return Promise.reject(new Error(`unexpected command ${cmd}`));
  }
}

vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn((name: string, handler: (event: { payload: unknown }) => void) => {
    core.handlers.set(name, handler);
    return Promise.resolve(() => {});
  }),
}));

const commands = (cmd: string) => core.calls.filter((call) => call.cmd === cmd);

function renderWith(element: React.ReactElement) {
  const user = userEvent.setup();
  render(<I18nProvider locale="en">{element}</I18nProvider>);
  return user;
}

function meeting(overrides: Partial<Meeting> = {}): Meeting {
  return {
    id: MEETING_ID,
    title: '',
    occurredAt: Date.UTC(2026, 10, 28, 14, 0),
    status: 'processing',
    durationMs: 3 * 60_000,
    errorCode: null,
    segments: [],
    language: null,
    audio: [],
    audioDeleted: false,
    canRetranscribe: false,
    trashBlocked: null,
    ...overrides,
  };
}

function job(overrides: Partial<Job>): Job {
  return {
    id: 'job-1',
    kind: 'transcribe',
    targetId: MEETING_ID,
    state: 'running',
    attempts: 1,
    maxAttempts: 5,
    errorCode: null,
    progress: null,
    ...overrides,
  };
}

beforeEach(() => {
  core.calls.length = 0;
  // The `knowledge` listener is once for the whole window: it outlives each test.
  for (const name of core.handlers.keys()) if (name !== 'knowledge') core.handlers.delete(name);
  core.status = null;
  core.startError = null;
  core.meeting = null;
  core.notes = [];
  core.failure = null;
  core.failureLate = false;
  core.deleted = null;
  core.failChange = false;
  core.notesRead = null;
  core.notesPayload = null;
  core.hold = null;
  core.stopHangs = false;
  localStorage.clear();
});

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
    expect(await screen.findByRole('status')).toHaveTextContent('Trama cannot use the microphone');
    expect(screen.getByRole('button', { name: 'Record meeting' })).toBeInTheDocument();

    // A capture thread failed inside the start: nothing was kept, no panel opened.
    core.startError = 'capture_failed';
    await user.click(screen.getByRole('button', { name: 'Record meeting' }));
    await waitFor(() =>
      expect(screen.getByRole('status')).toHaveTextContent('The recording could not start.'),
    );
    // It failed once started, before the windows were told: the panel says what was saved.
    core.startError = 'stopped_at_start';
    await user.click(screen.getByRole('button', { name: 'Record meeting' }));
    await waitFor(() =>
      expect(screen.getByRole('status')).toHaveTextContent(
        'The recording stopped as soon as it started: the recording window says what was saved.',
      ),
    );

    core.startError = 'something_new';
    await user.click(screen.getByRole('button', { name: 'Record meeting' }));
    await waitFor(() =>
      expect(screen.getByRole('status')).toHaveTextContent('The recording failed (something_new).'),
    );
  });
});

describe('Recording panel', () => {
  beforeEach(() => {
    core.status = { meetingId: MEETING_ID, startedAt: 0, elapsedMs: 61_000 };
  });

  it('pins notes to the minute and shows the levels', async () => {
    const user = renderWith(<RecordingPanel />);
    expect(await screen.findByRole('timer')).toHaveTextContent('01:01');
    const input = screen.getByRole('textbox', { name: 'Note' });
    await user.type(input, '  Decision: OAuth  {Enter}');
    expect(commands('add_recording_note')).toEqual([
      { cmd: 'add_recording_note', args: { text: 'Decision: OAuth' } },
    ]);
    const notes = await screen.findByRole('list', { name: 'Notes' });
    expect(within(notes).getByRole('listitem')).toHaveTextContent('01:05Decision: OAuth');
    expect(input).toHaveValue('');
    // An empty note is not sent.
    await user.type(input, '   {Enter}');
    expect(commands('add_recording_note')).toHaveLength(1);

    await waitFor(() => expect(core.handlers.has('recording-level')).toBe(true));
    emit('recording-level', { source: 'system', peakDb: -6, rmsDb: -30 });
    const meters = document.querySelectorAll<HTMLElement>('.rec-level');
    expect(meters[1]?.style.getPropertyValue('--fill')).toBe('0.5');
  });

  describe('a note already taken', () => {
    const rows = () =>
      within(screen.getByRole('list', { name: 'Notes' }))
        .getAllByRole('listitem')
        .map((row) => row.textContent);
    /** Waits until the change of the note in the field `name` is over, whatever it did. */
    const saveOver = (name: string) =>
      waitFor(() => expect(screen.getByRole('textbox', { name })).not.toHaveAttribute('aria-busy'));
    /** A button of the window once it can be pressed: one change of a note at a time. */
    const button = (name: string) =>
      waitFor(() => {
        const found = screen.getByRole('button', { name });
        expect(found).toBeEnabled();
        return found;
      });

    beforeEach(() => {
      core.notes = [
        { id: 'n1', meetingId: MEETING_ID, atMs: 1_000, text: 'Draft' },
        { id: 'n2', meetingId: MEETING_ID, atMs: 4_000, text: 'Duplicate' },
        { id: 'n3', meetingId: MEETING_ID, atMs: 8_000, text: 'Budget' },
      ];
    });

    it('is edited in place by keyboard, at the moment it was taken', async () => {
      const user = renderWith(<RecordingPanel />);
      const composer = screen.getByRole('textbox', { name: 'Note' });
      (await screen.findByRole('button', { name: 'Edit the note at 00:01' })).focus();
      await user.keyboard('{Enter}');
      const field = screen.getByRole('textbox', { name: 'Note at 00:01' });
      expect(field).toHaveFocus();
      expect(field).toHaveValue('Draft');
      await user.keyboard(' approved{Enter}');
      expect(commands('update_recording_note')).toEqual([
        { cmd: 'update_recording_note', args: { id: 'n1', text: 'Draft approved' } },
      ]);
      await waitFor(() =>
        expect(rows()).toEqual(['00:01Draft approved', '00:04Duplicate', '00:08Budget']),
      );
      // Back to taking notes.
      await waitFor(() => expect(composer).toHaveFocus());

      // Escape leaves it as it was, and so does saving the same text: no write.
      await user.click(await button('Edit the note at 00:04'));
      await user.keyboard(' twice{Escape}');
      await waitFor(() => expect(rows()[1]).toBe('00:04Duplicate'));
      await waitFor(() => expect(composer).toHaveFocus());
      await user.click(await button('Edit the note at 00:04'));
      await user.click(await button('Save the change'));
      expect(commands('update_recording_note')).toHaveLength(1);
      expect(screen.queryByRole('textbox', { name: 'Note at 00:04' })).not.toBeInTheDocument();
    });

    it('cannot be saved empty: Delete is for that', async () => {
      const user = renderWith(<RecordingPanel />);
      await user.click(await screen.findByRole('button', { name: 'Edit the note at 00:01' }));
      const field = screen.getByRole('textbox', { name: 'Note at 00:01' });
      await user.clear(field);
      await user.keyboard('   {Enter}');
      expect(commands('update_recording_note')).toHaveLength(0);
      expect(field).toHaveFocus();
      expect(field).toHaveAttribute('placeholder', 'Esc keeps the old text');
      expect(screen.getByRole('button', { name: 'Save the change' })).toBeDisabled();
      await user.keyboard('{Escape}');
      await waitFor(() => expect(rows()[0]).toBe('00:01Draft'));
    });

    it('is deleted and comes back once, in its place, by pointer or keyboard', async () => {
      const user = renderWith(<RecordingPanel />);
      const composer = screen.getByRole('textbox', { name: 'Note' });
      await user.click(await screen.findByRole('button', { name: 'Delete the note at 00:04' }));
      expect(commands('delete_recording_note')).toEqual([
        { cmd: 'delete_recording_note', args: { id: 'n2' } },
      ]);
      await waitFor(() => expect(rows()).toEqual(['00:01Draft', '00:08Budget']));
      expect(await screen.findByRole('status')).toHaveTextContent('Note at 00:04 deleted');
      await waitFor(() => expect(composer).toHaveFocus());
      // Undo is the next stop after the field.
      await user.tab();
      expect(screen.getByRole('button', { name: 'Undo' })).toHaveFocus();
      await user.keyboard('{Enter}');
      expect(commands('undo_delete_recording_note')).toEqual([
        { cmd: 'undo_delete_recording_note', args: { id: 'n2' } },
      ]);
      expect(await screen.findByText('Duplicate')).toBeInTheDocument();
      await waitFor(() => expect(rows()).toEqual(['00:01Draft', '00:04Duplicate', '00:08Budget']));
      expect(screen.queryByRole('button', { name: 'Undo' })).not.toBeInTheDocument();
      await waitFor(() => expect(composer).toHaveFocus());

      // By keyboard: only the note deleted last comes back.
      (await button('Delete the note at 00:01')).focus();
      await user.keyboard('{Enter}');
      await screen.findByText('Note at 00:01 deleted');
      (await button('Delete the note at 00:08')).focus();
      await user.keyboard('{Enter}');
      expect(await screen.findByText('Note at 00:08 deleted')).toBeInTheDocument();
      await user.click(await button('Undo'));
      expect(await screen.findByText('Budget')).toBeInTheDocument();
      await waitFor(() => expect(rows()).toEqual(['00:04Duplicate', '00:08Budget']));
    });

    it('says when a change fails, and keeps what was typed', async () => {
      const user = renderWith(<RecordingPanel />);
      await user.click(await screen.findByRole('button', { name: 'Edit the note at 00:01' }));
      const field = screen.getByRole('textbox', { name: 'Note at 00:01' });
      core.failChange = true;
      await user.keyboard(' approved{Enter}');
      expect(await screen.findByRole('alert')).toHaveTextContent(
        'Change not saved: your text is still here, try again.',
      );
      // Still open, with the text and the focus: Enter tries again.
      expect(field).toHaveValue('Draft approved');
      expect(field).toHaveFocus();
      expect(field).toHaveAccessibleDescription(
        'Change not saved: your text is still here, try again.',
      );
      core.failChange = false;
      await user.keyboard('{Enter}');
      await waitFor(() => expect(rows()[0]).toBe('00:01Draft approved'));
      expect(screen.queryByRole('alert')).not.toBeInTheDocument();

      core.failChange = true;
      await user.click(await button('Delete the note at 00:04'));
      expect(await screen.findByRole('alert')).toHaveTextContent('Note not deleted, try again.');
      await waitFor(() => expect(rows()[1]).toContain('Duplicate'));
      core.failChange = false;
      await user.click(await button('Delete the note at 00:04'));
      await waitFor(() => expect(screen.queryByRole('alert')).not.toBeInTheDocument());

      core.failChange = true;
      await user.click(await button('Undo'));
      expect(await screen.findByRole('alert')).toHaveTextContent('Note not restored, try again.');
      expect(screen.getByRole('button', { name: 'Undo' })).toBeEnabled();
      core.failChange = false;
      await user.click(await button('Undo'));
      expect(await screen.findByText('Duplicate')).toBeInTheDocument();
      await waitFor(() => expect(rows()).toHaveLength(3));
    });

    it('keeps its text being edited when a note is added, or the first read comes late', async () => {
      let read = () => {};
      core.notesRead = new Promise<void>((resolve) => {
        read = resolve;
      });
      core.notes = [];
      const user = renderWith(<RecordingPanel />);
      const composer = screen.getByRole('textbox', { name: 'Note' });
      await user.type(composer, 'Hire Sam{Enter}');
      await user.click(await screen.findByRole('button', { name: 'Edit the note at 01:05' }));
      await user.keyboard(' in March{Enter}');
      await waitFor(() => expect(rows()).toEqual(['01:05Hire Sam in March']));
      await user.click(composer);
      await user.keyboard('Pricing{Enter}');
      await user.click(await button('Delete the note at 02:05'));
      await screen.findByText('Note at 02:05 deleted');
      // A note opened for editing, then the read asked when the window opened comes in: it
      // has the old text of the first note, and the note deleted here.
      await user.click(await button('Edit the note at 01:05'));
      await user.keyboard(' in April');
      core.notesPayload = [
        { id: 'n1', meetingId: MEETING_ID, atMs: 65_000, text: 'Hire Sam' },
        { id: 'n2', meetingId: MEETING_ID, atMs: 125_000, text: 'Pricing' },
      ];
      await act(async () => {
        read();
        await core.notesRead;
      });
      await waitFor(() => expect(rows()).toHaveLength(1));
      expect(screen.queryByText('Pricing')).not.toBeInTheDocument();
      const field = screen.getByRole('textbox', { name: 'Note at 01:05' });
      expect(field).toHaveValue('Hire Sam in March in April');
      await user.keyboard('{Escape}');
      await waitFor(() => expect(rows()).toEqual(['01:05Hire Sam in March']));
    });

    it('keeps the text and the focus while a change is saved', async () => {
      let release = () => {};
      const hold = () => {
        core.hold = new Promise<void>((resolve) => {
          release = resolve;
        });
      };
      const user = renderWith(<RecordingPanel />);
      await user.click(await screen.findByRole('button', { name: 'Edit the note at 00:01' }));
      const field = screen.getByRole('textbox', { name: 'Note at 00:01' });
      hold();
      core.failChange = true;
      await user.keyboard(' approved{Enter}');
      // Read-only, not disabled: the focus stays, and Escape can't drop the text meanwhile.
      await waitFor(() => expect(field).toHaveAttribute('readonly'));
      expect(field).not.toBeDisabled();
      expect(field).toHaveFocus();
      await user.keyboard('{Escape}');
      expect(field).toBeInTheDocument();
      const save = screen.getByRole('button', { name: 'Save the change' });
      expect(save).not.toBeDisabled();
      expect(save).toHaveAttribute('data-pending');
      await act(async () => release());
      expect(await screen.findByRole('alert')).toHaveTextContent(
        'Change not saved: your text is still here, try again.',
      );
      expect(field).toHaveValue('Draft approved');
      expect(field).not.toHaveAttribute('readonly');
      expect(field).toHaveFocus();
      await user.keyboard('{Escape}');
      await waitFor(() => expect(rows()[0]).toBe('00:01Draft'));
      await waitFor(() => expect(screen.getByRole('textbox', { name: 'Note' })).toHaveFocus());

      // Delete and Undo stay pressable, pending, so a failure leaves the focus on them.
      hold();
      const remove = await button('Delete the note at 00:04');
      await user.click(remove);
      await waitFor(() => expect(remove).toHaveAttribute('data-pending'));
      expect(remove).not.toBeDisabled();
      expect(screen.getByRole('button', { name: 'Delete the note at 00:08' })).toBeDisabled();
      await act(async () => release());
      await screen.findByText('Note not deleted, try again.');
      expect(remove).toHaveFocus();
      core.failChange = false;
      await user.keyboard('{Enter}');
      await screen.findByText('Note at 00:04 deleted');
      core.failChange = true;
      hold();
      const undo = await button('Undo');
      await user.click(undo);
      await waitFor(() => expect(undo).toHaveAttribute('data-pending'));
      expect(undo).not.toBeDisabled();
      await act(async () => release());
      await screen.findByText('Note not restored, try again.');
      expect(undo).toHaveFocus();
    });

    it('gives the focus back to a note being edited after Undo', async () => {
      const user = renderWith(<RecordingPanel />);
      await user.click(await screen.findByRole('button', { name: 'Delete the note at 00:04' }));
      await screen.findByText('Note at 00:04 deleted');
      await user.click(await button('Edit the note at 00:01'));
      await user.keyboard(' approved');
      await user.click(await button('Undo'));
      await screen.findByText('Duplicate');
      const field = screen.getByRole('textbox', { name: 'Note at 00:01' });
      await waitFor(() => expect(field).toHaveFocus());
      expect(field).toHaveValue('Draft approved');
    });

    it('says the first deletion out loud: the status is there before it', async () => {
      const user = renderWith(<RecordingPanel />);
      const status = await screen.findByRole('status');
      expect(status).toBeEmptyDOMElement();
      await user.click(await screen.findByRole('button', { name: 'Delete the note at 00:04' }));
      await waitFor(() => expect(status).toHaveTextContent('Note at 00:04 deleted'));
      expect(screen.getByRole('status')).toBe(status);
    });

    it('starts afresh for another recording in the same window', async () => {
      core.notes.push({ id: 'm1', meetingId: 'meeting-2', atMs: 2_000, text: 'Kickoff' });
      const user = renderWith(<RecordingPanel />);
      await user.click(await screen.findByRole('button', { name: 'Delete the note at 00:04' }));
      await screen.findByText('Note at 00:04 deleted');
      await user.click(await button('Edit the note at 00:01'));
      await user.keyboard(' approved');
      emit('recording-state', {
        recording: { meetingId: 'meeting-2', startedAt: 0, elapsedMs: 0 },
        stoppedMeetingId: null,
      });
      await waitFor(() => expect(rows()).toEqual(['00:02Kickoff']));
      expect(screen.queryByRole('textbox', { name: 'Note at 00:01' })).not.toBeInTheDocument();
      expect(screen.queryByRole('button', { name: 'Undo' })).not.toBeInTheDocument();
      expect(screen.getByRole('status')).toBeEmptyDOMElement();
      await user.click(await button('Edit the note at 00:02'));
      expect(screen.getByRole('textbox', { name: 'Note at 00:02' })).toHaveValue('Kickoff');
    });

    it('saves a note being edited, then stops', async () => {
      const user = renderWith(<RecordingPanel />);
      await user.click(await screen.findByRole('button', { name: 'Edit the note at 00:01' }));
      await user.keyboard(' approved');
      await user.click(await button('Stop'));
      await waitFor(() => expect(commands('stop_recording')).toHaveLength(1));
      const order = core.calls
        .map((call) => call.cmd)
        .filter((cmd) => cmd.endsWith('_recording') || cmd.endsWith('_note'));
      expect(order.slice(-2)).toEqual(['update_recording_note', 'stop_recording']);
      expect(core.notes[0]?.text).toBe('Draft approved');
    });

    it('stops once even when the save of a note being edited fails', async () => {
      const user = renderWith(<RecordingPanel />);
      await user.click(await screen.findByRole('button', { name: 'Edit the note at 00:01' }));
      await user.keyboard(' approved');
      core.failChange = true;
      await user.click(await button('Stop'));
      await waitFor(() => expect(commands('stop_recording')).toHaveLength(1));
      expect(commands('update_recording_note')).toHaveLength(1);
      // The window is closing: no "try again", once the failed save is over.
      await saveOver('Note at 00:01');
      expect(screen.queryByRole('alert')).not.toBeInTheDocument();
      expect(commands('stop_recording')).toHaveLength(1);
    });

    it('stops after a short wait when the save never returns, and ignores it later', async () => {
      vi.useFakeTimers({ shouldAdvanceTime: true, toFake: ['setTimeout', 'clearTimeout'] });
      try {
        let release = () => {};
        const user = renderWith(<RecordingPanel />);
        await user.click(await screen.findByRole('button', { name: 'Edit the note at 00:01' }));
        await user.keyboard(' approved');
        core.hold = new Promise<void>((resolve) => {
          release = resolve;
        });
        core.stopHangs = true;
        await user.click(await button('Stop'));
        const pending = await screen.findByRole('button', { name: 'Stopping…' });
        expect(pending).toHaveAttribute('data-waiting');
        expect(commands('stop_recording')).toHaveLength(0);
        act(() => {
          vi.advanceTimersByTime(1_500);
        });
        await waitFor(() => expect(commands('stop_recording')).toHaveLength(1));
        // The save returns at last, failed: the stop already went, so nothing shows.
        core.failChange = true;
        await act(async () => release());
        await saveOver('Note at 00:01');
        expect(screen.queryByRole('alert')).not.toBeInTheDocument();
        expect(commands('stop_recording')).toHaveLength(1);
      } finally {
        vi.useRealTimers();
      }
    });

    it('stops at once on a second press while the save waits', async () => {
      let release = () => {};
      const user = renderWith(<RecordingPanel />);
      await user.click(await screen.findByRole('button', { name: 'Edit the note at 00:01' }));
      await user.keyboard(' approved');
      core.hold = new Promise<void>((resolve) => {
        release = resolve;
      });
      core.stopHangs = true;
      await user.click(await button('Stop'));
      const pending = await screen.findByRole('button', { name: 'Stopping…' });
      expect(commands('stop_recording')).toHaveLength(0);
      await user.click(pending);
      // Well before the wait is over (waitFor gives up after 1 s).
      await waitFor(() => expect(commands('stop_recording')).toHaveLength(1));
      // The save that comes back afterwards is ignored: the field stays as it was.
      await act(async () => release());
      await saveOver('Note at 00:01');
      expect(screen.getByRole('textbox', { name: 'Note at 00:01' })).toHaveValue('Draft approved');
      expect(screen.queryByRole('alert')).not.toBeInTheDocument();
      expect(commands('stop_recording')).toHaveLength(1);
    });

    it('ignores a change that ends after another recording started', async () => {
      let release = () => {};
      core.notes.push({ id: 'm1', meetingId: 'meeting-2', atMs: 2_000, text: 'Kickoff' });
      const user = renderWith(<RecordingPanel />);
      core.hold = new Promise<void>((resolve) => {
        release = resolve;
      });
      await user.click(await screen.findByRole('button', { name: 'Delete the note at 00:04' }));
      emit('recording-state', {
        recording: { meetingId: 'meeting-2', startedAt: 0, elapsedMs: 0 },
        stoppedMeetingId: null,
      });
      await waitFor(() => expect(rows()).toEqual(['00:02Kickoff']));
      await act(async () => release());
      // Over once the notes of this recording can change again.
      await button('Edit the note at 00:02');
      expect(rows()).toEqual(['00:02Kickoff']);
      expect(screen.queryByRole('button', { name: 'Undo' })).not.toBeInTheDocument();
      expect(screen.getByRole('status')).toBeEmptyDOMElement();
    });

    it('cannot change once the recording stops', async () => {
      const user = renderWith(<RecordingPanel />);
      await user.click(await screen.findByRole('button', { name: 'Delete the note at 00:04' }));
      await screen.findByRole('button', { name: 'Undo' });
      await user.click(await button('Stop'));
      await waitFor(() => expect(screen.getByRole('button', { name: 'Undo' })).toBeDisabled());
      expect(screen.getByRole('button', { name: 'Edit the note at 00:01' })).toBeDisabled();
      expect(screen.getByRole('button', { name: 'Delete the note at 00:01' })).toBeDisabled();
    });

    it('sends no change once it stops: it could only fail', async () => {
      const user = renderWith(<RecordingPanel />);
      await user.click(await screen.findByRole('button', { name: 'Edit the note at 00:01' }));
      // Emptied: nothing to save, so the stop goes on with the field still open.
      const field = screen.getByRole('textbox', { name: 'Note at 00:01' });
      await user.clear(field);
      core.stopHangs = true;
      await user.click(await button('Stop'));
      await waitFor(() => expect(commands('stop_recording')).toHaveLength(1));
      await screen.findByRole('button', { name: 'Stopping…' });
      await user.click(field);
      await user.keyboard('Late{Enter}');
      expect(field).toHaveValue('Late');
      expect(commands('update_recording_note')).toHaveLength(0);
      expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    });

    it('is right on the meeting page once the recording stops', async () => {
      core.meeting = meeting();
      const user = userEvent.setup();
      const panel = render(
        <I18nProvider locale="en">
          <RecordingPanel />
        </I18nProvider>,
      );
      await user.click(await screen.findByRole('button', { name: 'Edit the note at 00:01' }));
      await user.clear(screen.getByRole('textbox', { name: 'Note at 00:01' }));
      await user.keyboard('Approved{Enter}');
      await screen.findByText('Approved');
      await user.click(await button('Delete the note at 00:08'));
      await user.click(await button('Delete the note at 00:04'));
      await user.click(await screen.findByRole('button', { name: 'Undo' }));
      await screen.findByText('Duplicate');
      panel.unmount();

      renderWith(<App />);
      await user.click(await screen.findByRole('button', { name: 'Stop recording' }));
      expect(await screen.findByText('Approved')).toBeInTheDocument();
      const lines = within(screen.getByRole('list')).getAllByRole('listitem');
      expect(lines.map((line) => line.textContent)).toEqual([
        '00:01NoteApproved',
        '00:04NoteDuplicate',
      ]);
    });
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
