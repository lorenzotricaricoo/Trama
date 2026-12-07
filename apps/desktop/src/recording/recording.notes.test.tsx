import { act, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { App } from '../App';
import { I18nProvider } from '../i18n/I18nProvider';
import { RecordingPanel } from './RecordingPanel';
import { commands, emit } from '../test/core';
import { core, meeting, MEETING_ID, renderWith, resetCore } from './recording.fixtures';

vi.mock('@tauri-apps/api/core', () => import('../test/core').then((m) => m.coreModule));
vi.mock('@tauri-apps/api/event', () => import('../test/core').then((m) => m.eventModule));

beforeEach(resetCore);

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
});
