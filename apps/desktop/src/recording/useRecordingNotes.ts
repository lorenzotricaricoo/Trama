import { useEffect, useRef, useState } from 'react';
import { READ_ONCE, useCoreQuery } from '../knowledge/useCoreQuery';
import {
  deleteRecordingNote,
  recordingNotes,
  undoDeleteRecordingNote,
  updateRecordingNote,
  type RecordingNote,
} from './api';
import { errorCode } from './errors';

/** A note being edited, with the text as typed so far. */
export interface NoteEdit {
  id: string;
  text: string;
}

/** A change of a note: the one running, or the one that failed last. */
export interface NoteChange {
  kind: 'edit' | 'delete' | 'undo';
  id: string;
}

/** The id of the field of a note being edited, to give it the focus back. */
export const editFieldId = (id: string) => `rec-edit-${id}`;

/** In the order of the meeting page and of the core: by moment, then by id. */
function byTime(a: RecordingNote, b: RecordingNote): number {
  if (a.atMs !== b.atMs) return a.atMs - b.atMs;
  return a.id < b.id ? -1 : a.id > b.id ? 1 : 0;
}

/**
 * The notes read when the window opened, under what this window did meanwhile: a note
 * added, changed or deleted here is newer than the read.
 */
function merge(
  stored: readonly RecordingNote[],
  current: readonly RecordingNote[],
  gone: ReadonlySet<string>,
): RecordingNote[] {
  const notes = new Map(stored.filter((note) => !gone.has(note.id)).map((note) => [note.id, note]));
  for (const note of current) notes.set(note.id, note);
  return [...notes.values()].sort(byTime);
}

/** What the window knows of the notes of one meeting. */
interface State {
  /** The meeting they belong to. */
  meetingId: string | undefined;
  /** The read made when the window opened, once merged. */
  seen: RecordingNote[] | null;
  notes: RecordingNote[];
  /** Deleted here: a read that started before the deletion doesn't bring them back. */
  gone: ReadonlySet<string>;
  editing: NoteEdit | null;
  deleted: RecordingNote | null;
  problem: NoteChange | null;
}

const fresh = (meetingId: string | undefined): State => ({
  meetingId,
  seen: null,
  notes: [],
  gone: new Set(),
  editing: null,
  deleted: null,
  problem: null,
});

/**
 * The notes of the recording window and their changes: edited in place, deleted with
 * *Undo* until the recording stops. One change at a time, and none while the recording
 * stops (`stopping`) or when there is no recording; a change that fails says so next to its
 * note and keeps what was typed. `settled` runs after each change that went through, with
 * the note still being edited if any, to give the focus back (to that note, else to the
 * field for a new note).
 *
 * The notes already taken are read once, when the window opens (`READ_ONCE`): nothing
 * read later takes the place of a note being edited. Everything is of one meeting: another
 * recording in the same window starts afresh.
 */
export function useRecordingNotes(
  meetingId: string | undefined,
  stopping: boolean,
  settled: (editing: string | null) => void,
) {
  const stored = useCoreQuery(
    () => (meetingId ? recordingNotes(meetingId) : Promise.resolve(null)),
    [meetingId],
    { kinds: READ_ONCE },
  ).data;
  const [state, setState] = useState<State>(() => fresh(meetingId));
  const [pending, setPending] = useState<NoteChange | null>(null);
  const running = useRef(false);
  /** The meeting of the window now, for the changes that end after another one started. */
  const current = useRef(meetingId);
  /** The recording stops: a change that ends now is of no use, the window is closing. */
  const closing = useRef(stopping);
  useEffect(() => {
    current.current = meetingId;
    closing.current = stopping;
  }, [meetingId, stopping]);

  // Another meeting: nothing of the previous one stays. A stop (no meeting) keeps what is
  // shown, with no change possible.
  if (meetingId && meetingId !== state.meetingId) setState(fresh(meetingId));
  if (stored && stored !== state.seen && meetingId === state.meetingId) {
    setState((now) => ({ ...now, seen: stored, notes: merge(stored, now.notes, now.gone) }));
  }

  const { notes, editing, deleted, problem } = state;
  const locked = pending !== null || stopping || !meetingId;
  const update = (meeting: string | undefined, change: (now: State) => Partial<State>) =>
    setState((now) => (now.meetingId === meeting ? { ...now, ...change(now) } : now));

  /**
   * Runs one change of a note; resolves to whether it went through. Nothing runs while
   * another change does, or once the recording stops: a write that can only fail is not
   * sent. A `quiet` change doesn't say it failed (the window is about to close).
   */
  const change = (
    what: NoteChange,
    run: () => Promise<(now: State) => Partial<State>>,
    focus: string | null = null,
    quiet = false,
  ): Promise<boolean> => {
    if (running.current || locked) return Promise.resolve(false);
    const meeting = meetingId;
    running.current = true;
    setPending(what);
    update(meeting, () => ({ problem: null }));
    return run()
      .then(
        (apply) => {
          if (closing.current) return false;
          update(meeting, apply);
          if (current.current === meeting) settled(focus);
          return true;
        },
        (error: unknown) => {
          // A code only: the text of a note never goes to the log.
          console.error('Cannot change a recording note', errorCode(error));
          if (!quiet && !closing.current) update(meeting, () => ({ problem: what }));
          return false;
        },
      )
      .finally(() => {
        running.current = false;
        setPending(null);
      });
  };

  /** A note saved by the field for a new note. */
  const added = (note: RecordingNote) =>
    update(note.meetingId, (now) => ({ notes: [...now.notes, note].sort(byTime) }));

  const edit = (note: RecordingNote) => {
    if (locked) return;
    update(meetingId, () => ({ problem: null, editing: { id: note.id, text: note.text } }));
  };

  /** Types in the note being edited; on one line, like the field for a new note. */
  const type = (text: string) =>
    update(meetingId, (now) => ({
      editing: now.editing && { ...now.editing, text: text.replace(/\r?\n/g, ' ') },
    }));

  /** Leaves the note as it was; not while its change is saved (the text would be lost). */
  const cancel = () => {
    if (running.current) return;
    update(meetingId, () => ({ editing: null, problem: null }));
    settled(null);
  };

  /**
   * Saves the note being edited; resolves to whether nothing is left to save. An empty text
   * is refused (the note has its own *Delete*, with *Undo*): the field stays open. The same
   * text closes it with no write.
   */
  const save = (quiet = false): Promise<boolean> => {
    if (!editing || locked) return Promise.resolve(!editing);
    const text = editing.text.trim();
    if (!text) return Promise.resolve(false);
    if (notes.find((note) => note.id === editing.id)?.text === text) {
      cancel();
      return Promise.resolve(true);
    }
    return change(
      { kind: 'edit', id: editing.id },
      async () => {
        const saved = await updateRecordingNote(editing.id, text);
        return (now) => ({
          notes: now.notes.map((note) => (note.id === saved.id ? saved : note)),
          editing: null,
        });
      },
      null,
      quiet,
    );
  };

  /**
   * Before the window's own Stop: tries to save a note being edited, so the change isn't
   * lost; resolves when that is over, either way. An empty text, or a change already
   * running, has nothing to wait for. The stop goes on whatever this does.
   */
  const saveBeforeStop = (): Promise<boolean> =>
    !editing?.text.trim() || running.current ? Promise.resolve(true) : save(true);

  const remove = (note: RecordingNote) =>
    void change({ kind: 'delete', id: note.id }, async () => {
      await deleteRecordingNote(note.id);
      return (now) => ({
        notes: now.notes.filter((value) => value.id !== note.id),
        gone: new Set(now.gone).add(note.id),
        deleted: note,
      });
    });

  /** Brings back the note deleted last, in its place. A note being edited stays so. */
  const undo = () => {
    if (!deleted) return;
    void change(
      { kind: 'undo', id: deleted.id },
      async () => {
        const restored = await undoDeleteRecordingNote(deleted.id);
        return (now) => {
          const gone = new Set(now.gone);
          gone.delete(restored.id);
          return {
            notes: [...now.notes.filter((note) => note.id !== restored.id), restored].sort(byTime),
            gone,
            deleted: null,
          };
        };
      },
      editing?.id ?? null,
    );
  };

  return {
    notes,
    editing,
    deleted,
    problem,
    pending,
    locked,
    added,
    edit,
    type,
    cancel,
    save,
    saveBeforeStop,
    remove,
    undo,
  };
}
