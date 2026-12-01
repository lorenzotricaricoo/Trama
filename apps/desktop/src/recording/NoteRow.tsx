import { motion } from 'motion/react';
import { useEffect, useLayoutEffect, useRef, type KeyboardEvent } from 'react';
import { Button } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { duration, ease } from '../motion';
import { CheckIcon, PencilSimpleIcon, TrashIcon, XIcon } from '../ui/icons';
import type { RecordingNote } from './api';
import { formatClock } from './format';
import { editFieldId, type NoteChange } from './useRecordingNotes';

/** Longest note the core keeps (`MAX_NOTE_CHARS` in `recording.rs`). */
const MAX_NOTE_CHARS = 2000;

const FAILED: Partial<Record<NoteChange['kind'], string>> = {
  edit: 'record-note-edit-failed',
  delete: 'record-note-delete-failed',
};

/** What a row does with its note (see `useRecordingNotes`). */
interface NoteActions {
  edit: (note: RecordingNote) => void;
  type: (text: string) => void;
  cancel: () => void;
  save: () => unknown;
  remove: (note: RecordingNote) => void;
}

/**
 * A note of the recording window: its moment and its text, with *Edit* and *Delete*
 * (shown on hover and on focus); or, while edited, a field that grows with the text, with
 * *Save* (Enter) and *Cancel* (Escape). The moment never changes.
 */
export function NoteRow({
  note,
  editing,
  problem,
  locked,
  busy,
  pending,
  actions,
}: {
  note: RecordingNote;
  /** The text being typed, while this note is edited. */
  editing: string | null;
  /** The change of this note that failed last. */
  problem: NoteChange['kind'] | null;
  /** No change can start: another one is saved, another note is edited, or it stops. */
  locked: boolean;
  /** A change is being saved. */
  busy: boolean;
  /** The change of this note being saved: its button keeps the focus meanwhile. */
  pending: NoteChange['kind'] | null;
  actions: NoteActions;
}) {
  const { t } = useI18n();
  const at = formatClock(note.atMs);
  const field = useRef<HTMLTextAreaElement>(null);
  const row = useRef<HTMLLIElement>(null);
  const open = editing !== null;
  const failed = problem ? FAILED[problem] : undefined;
  const problemId = `rec-note-problem-${note.id}`;

  // Opened: the caret after the text, to go on writing.
  useEffect(() => {
    const element = field.current;
    if (!open || !element) return;
    element.focus();
    element.setSelectionRange(element.value.length, element.value.length);
  }, [open]);

  // The list scrolls: the note being edited, and what failed, stay in view.
  useEffect(() => {
    if (open || failed) row.current?.scrollIntoView?.({ block: 'nearest' });
  }, [open, failed]);

  // The field grows with the text, up to a few lines (then it scrolls).
  useLayoutEffect(() => {
    const element = field.current;
    if (!element) return;
    element.style.height = 'auto';
    element.style.height = `${element.scrollHeight}px`;
  }, [editing]);

  const onKey = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (event.nativeEvent.isComposing) return;
    if (event.key === 'Enter') {
      event.preventDefault();
      void actions.save();
    } else if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      actions.cancel();
    }
  };

  return (
    <motion.li
      ref={row}
      className="rec-note"
      data-editing={open || undefined}
      initial={{ opacity: 0, y: 6 }}
      animate={{ opacity: 1, y: 0 }}
      transition={{ duration: duration.d2, ease: ease.out }}
    >
      <span className="rec-note-at">{at}</span>
      {open ? (
        <>
          <textarea
            ref={field}
            id={editFieldId(note.id)}
            className="rec-edit"
            rows={1}
            value={editing}
            maxLength={MAX_NOTE_CHARS}
            aria-label={t('record-note-edit-field', { at })}
            aria-describedby={failed ? problemId : undefined}
            aria-invalid={failed ? true : undefined}
            aria-busy={busy || undefined}
            placeholder={t('record-note-edit-empty')}
            data-failed={failed ? true : undefined}
            // Not disabled while saving: the focus and the text stay in the field.
            readOnly={busy}
            onChange={(event) => actions.type(event.target.value)}
            onKeyDown={onKey}
          />
          <span className="rec-note-acts">
            <Button
              className="rec-note-act"
              aria-label={t('record-note-save')}
              // Pending, not disabled, while saved: a press leaves the focus here.
              isDisabled={pending !== 'edit' && (locked || !editing.trim())}
              isPending={pending === 'edit'}
              onPress={() => void actions.save()}
            >
              <CheckIcon aria-hidden />
            </Button>
            <Button
              className="rec-note-act"
              aria-label={t('record-note-cancel')}
              isDisabled={busy}
              onPress={actions.cancel}
            >
              <XIcon aria-hidden />
            </Button>
          </span>
        </>
      ) : (
        <>
          <span className="rec-note-text">{note.text}</span>
          <span className="rec-note-acts">
            <Button
              className="rec-note-act"
              aria-label={t('record-note-edit', { at })}
              isDisabled={locked}
              onPress={() => actions.edit(note)}
            >
              <PencilSimpleIcon aria-hidden />
            </Button>
            <Button
              className="rec-note-act"
              aria-label={t('record-note-delete', { at })}
              aria-describedby={failed ? problemId : undefined}
              isDisabled={pending !== 'delete' && locked}
              isPending={pending === 'delete'}
              onPress={() => actions.remove(note)}
            >
              <TrashIcon aria-hidden />
            </Button>
          </span>
        </>
      )}
      {failed && (
        <p id={problemId} className="rec-warn rec-note-problem" role="alert">
          {t(failed)}
        </p>
      )}
    </motion.li>
  );
}
