import { useCallback } from 'react';
import { useI18n } from '../i18n/I18nProvider';
import type { SourceRow } from '../notes/api';
import { getNote } from '../notes/api';
import { flushAll } from '../notes/flush';
import { errorCode } from '../recording/errors';
import type { ShowNotice } from '../shell/Notice';
import { restoreSource, trashSource } from './api';

/** What the trash needs to know of a source: which one, its kind and its name as shown. */
export interface TrashTarget {
  id: string;
  kind: SourceRow['kind'];
  /** How the notice names it; for a note left out, its name once its edits are saved. */
  name?: string;
  /**
   * The name the page has for a note left unnamed (its title as typed, else the name the
   * core gave it when the page read it): the notice uses it if the saved note can't be
   * read. A name is never a reason not to move it.
   */
  shownName?: string | null;
}

/** Error codes of a meeting that can't go to the trash (see `src-tauri/src/trash.rs`). */
const REFUSED: Record<string, string> = {
  source_recording: 'trash-refused-recording',
  source_transcribing: 'trash-refused-transcribing',
};

/** Moves a source to the trash; resolves to whether it went. `onRestored` runs after an
 * undo, for example to open the source again. */
export type MoveToTrash = (
  target: TrashTarget,
  options?: { onRestored?: () => void },
) => Promise<boolean>;

/**
 * A note named after its saved title or text, as the core names it; if the note can't be
 * read, the name the page has.
 */
async function savedName(target: TrashTarget): Promise<string | null> {
  try {
    return (await getNote(target.id)).name;
  } catch (error: unknown) {
    console.error('Cannot read the name of the note', error);
    return target.shownName ?? null;
  }
}

/**
 * Moves a source to the trash and says so, with *Undo* (= restore). Pending edits are
 * saved first, so a note goes with its last words. The lists read again on the
 * `knowledge` event the move and the undo send.
 */
export function useMoveToTrash(show: ShowNotice): MoveToTrash {
  const { t } = useI18n();
  return useCallback(
    async (target, options): Promise<boolean> => {
      const args = { name: target.name ?? '', kind: target.kind };
      try {
        await flushAll();
        args.name = target.name ?? (await savedName(target)) ?? t('note-untitled');
        await trashSource(target.id);
      } catch (error: unknown) {
        const code = errorCode(error);
        console.error('Cannot move the source to the trash', error);
        show(t(REFUSED[code] ?? 'trash-failed', { code, kind: target.kind }));
        return false;
      }
      const undo = () => {
        restoreSource(target.id)
          .then(() => {
            options?.onRestored?.();
            show(t('trash-restored', args));
          })
          .catch((error: unknown) => {
            console.error('Cannot restore the source', error);
            show(t('trash-restore-failed', { code: errorCode(error), kind: target.kind }));
          });
      };
      show(t('trash-moved', args), { label: t('trash-undo'), run: undo });
      return true;
    },
    [show, t],
  );
}
