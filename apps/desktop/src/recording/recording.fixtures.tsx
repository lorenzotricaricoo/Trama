import { render } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { I18nProvider } from '../i18n/I18nProvider';
import type { Job } from '../jobs/useJobs';
import type { Meeting } from '../meetings/api';
import type { RecordingFailure, RecordingNote, RecordingState, RecordingStatus } from './api';
import { emit, fakeCore, unexpected } from '../test/core';
/** A core in memory, behind the same commands as `src-tauri/src/recording.rs`. */
export const core = {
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
};

export const MEETING_ID = 'meeting-1';

fakeCore(
  core,
  (cmd, args) => {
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
        return unexpected(cmd);
    }
  },
  { listeners: core.handlers },
);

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

export function renderWith(element: React.ReactElement) {
  const user = userEvent.setup();
  render(<I18nProvider locale="en">{element}</I18nProvider>);
  return user;
}

export function meeting(overrides: Partial<Meeting> = {}): Meeting {
  return {
    id: MEETING_ID,
    title: '',
    occurredAt: new Date(2026, 10, 28, 14, 0).getTime(),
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

export function job(overrides: Partial<Job>): Job {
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

/** Puts the core in memory back as a test finds it: every test file calls it in a `beforeEach`. */
export function resetCore() {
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
}
