import { useRef, useState } from 'react';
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

/** A change of a note that failed, shown next to the note (or to *Undo*). */
export interface NoteProblem {
  kind: 'edit' | 'delete' | 'undo';
  id: string;
}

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

/**
 * The notes of the recording window and their changes: edited in place, deleted with
 * *Undo* until the recording stops. One change at a time; a change that fails says so
 * next to its note and keeps what was typed. `settled` runs after each change that went
 * through, to give the focus back to the field for a new note.
 *
 * The notes already taken are read once, when the window opens (`READ_ONCE`): nothing
 * read later takes the place of a note being edited.
 */
export function useRecordingNotes(meetingId: string | undefined, settled: () => void) {
  const stored = useCoreQuery(
    () => (meetingId ? recordingNotes(meetingId) : Promise.resolve(null)),
    [meetingId],
    { kinds: READ_ONCE },
  ).data;
  const [seen, setSeen] = useState<RecordingNote[] | null>(null);
  const [notes, setNotes] = useState<RecordingNote[]>([]);
  /** Deleted here: a read that started before the deletion doesn't bring them back. */
  const [gone, setGone] = useState<ReadonlySet<string>>(() => new Set());
  const [editing, setEditing] = useState<NoteEdit | null>(null);
  const [deleted, setDeleted] = useState<RecordingNote | null>(null);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<NoteProblem | null>(null);
  const running = useRef(false);

  if (stored && stored !== seen) {
    setSeen(stored);
    setNotes((current) => merge(stored, current, gone));
  }

  /** Runs one change of a note; a second one waits for the first to end. */
  const change = (failure: NoteProblem, run: () => Promise<void>) => {
    if (running.current) return;
    running.current = true;
    setBusy(true);
    setProblem(null);
    run()
      .then(settled, (error: unknown) => {
        // A code only: the text of a note never goes to the log.
        console.error('Cannot change a recording note', errorCode(error));
        setProblem(failure);
      })
      .finally(() => {
        running.current = false;
        setBusy(false);
      });
  };

  /** A note saved by the field for a new note. */
  const added = (note: RecordingNote) => setNotes((current) => [...current, note].sort(byTime));

  const edit = (note: RecordingNote) => {
    setProblem(null);
    setEditing({ id: note.id, text: note.text });
  };

  /** Types in the note being edited; on one line, like the field for a new note. */
  const type = (text: string) =>
    setEditing((current) => current && { ...current, text: text.replace(/\r?\n/g, ' ') });

  const cancel = () => {
    setEditing(null);
    setProblem(null);
    settled();
  };

  /**
   * Saves the note being edited. An empty text is refused (the note has its own *Delete*,
   * with *Undo*): the field stays open. The same text closes it with no write.
   */
  const save = () => {
    if (!editing) return;
    const text = editing.text.trim();
    if (!text) return;
    if (notes.find((note) => note.id === editing.id)?.text === text) {
      cancel();
      return;
    }
    change({ kind: 'edit', id: editing.id }, async () => {
      const saved = await updateRecordingNote(editing.id, text);
      setNotes((current) => current.map((note) => (note.id === saved.id ? saved : note)));
      setEditing(null);
    });
  };

  const remove = (note: RecordingNote) =>
    change({ kind: 'delete', id: note.id }, async () => {
      await deleteRecordingNote(note.id);
      setNotes((current) => current.filter((value) => value.id !== note.id));
      setGone((current) => new Set(current).add(note.id));
      setDeleted(note);
    });

  /** Brings back the note deleted last, in its place. */
  const undo = () => {
    if (!deleted) return;
    change({ kind: 'undo', id: deleted.id }, async () => {
      const restored = await undoDeleteRecordingNote(deleted.id);
      setNotes((current) =>
        [...current.filter((note) => note.id !== restored.id), restored].sort(byTime),
      );
      setGone((current) => {
        const next = new Set(current);
        next.delete(restored.id);
        return next;
      });
      setDeleted(null);
    });
  };

  return { notes, editing, deleted, busy, problem, added, edit, type, cancel, save, remove, undo };
}
