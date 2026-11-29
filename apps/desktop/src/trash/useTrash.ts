import { useCallback } from 'react';
import { useI18n } from '../i18n/I18nProvider';
import type { Translate } from '../i18n/catalogs';
import type { SourceRow } from '../notes/api';
import { flushAll } from '../notes/flush';
import { errorCode } from '../recording/errors';
import type { ShowNotice } from '../shell/Notice';
import { restoreSource, trashSource } from './api';

/** What the trash needs to know of a source: which one, its kind and its name as shown. */
export interface TrashTarget {
  id: string;
  kind: SourceRow['kind'];
  name: string;
}

/** Error codes of a meeting that can't go to the trash (see `src-tauri/src/trash.rs`). */
const REFUSED: Record<string, string> = {
  source_recording: 'trash-refused-recording',
  source_transcribing: 'trash-refused-transcribing',
};

/**
 * Why a source can't go to the trash right now, as a message id: a meeting that records or
 * is transcribed. `null` when it can.
 */
export function trashBlocked(status: SourceRow['status'] | undefined): string | null {
  if (status === 'recording') return 'trash-blocked-recording';
  if (status === 'processing') return 'trash-blocked-transcribing';
  return null;
}

/**
 * The name of a note as lists show it: its title, else its first line of text without the
 * Markdown marks that open it, else "Untitled note".
 */
export function noteName(t: Translate, title: string, body: string): string {
  if (title.trim()) return title.trim();
  const line = body
    .split('\n')
    .map((text) => text.replace(/^[\s#>*+-]+/, '').trim())
    .find((text) => text.length > 0);
  return line ?? t('note-untitled');
}

/** Moves a source to the trash; resolves to whether it went. `onRestored` runs after an
 * undo, for example to open the source again. */
export type MoveToTrash = (
  target: TrashTarget,
  options?: { onRestored?: () => void },
) => Promise<boolean>;

/**
 * Moves a source to the trash and says so, with *Undo* (= restore). Pending edits are
 * saved first, so a note goes with its last words. `onChanged` runs after the move and
 * after an undo, so lists read again.
 */
export function useMoveToTrash(show: ShowNotice, onChanged: () => void): MoveToTrash {
  const { t } = useI18n();
  return useCallback(
    async (target, options): Promise<boolean> => {
      const args = { name: target.name, kind: target.kind };
      try {
        await flushAll();
        await trashSource(target.id);
      } catch (error: unknown) {
        const code = errorCode(error);
        console.error('Cannot move the source to the trash', error);
        show(t(REFUSED[code] ?? 'trash-failed', { code }));
        return false;
      }
      onChanged();
      const undo = () => {
        restoreSource(target.id)
          .then(() => {
            onChanged();
            options?.onRestored?.();
            show(t('trash-restored', args));
          })
          .catch((error: unknown) => {
            console.error('Cannot restore the source', error);
            show(t('trash-restore-failed', { code: errorCode(error) }));
          });
      };
      show(t('trash-moved', args), { label: t('trash-undo'), run: undo });
      return true;
    },
    [show, onChanged, t],
  );
}
