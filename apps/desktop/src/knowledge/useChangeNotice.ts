import { useCallback, useMemo } from 'react';
import { useI18n } from '../i18n/I18nProvider';
import type { ShowNotice } from '../shell/Notice';
import { redoChange, undoChange } from './api';

/**
 * Undo and redo of a change through the core, each followed by a notice: after an undo,
 * *Redo*; after a redo, *Undo* again. Both read the knowledge again.
 */
export function useUndoRedo(show: ShowNotice, reload: () => void) {
  const { t } = useI18n();
  return useMemo(() => {
    const undo = (changeId: string): Promise<void> =>
      undoChange(changeId)
        .then(() => {
          reload();
          show(t('change-undone'), { label: t('change-redo'), run: () => void redo(changeId) });
        })
        .catch((error: unknown) => {
          console.error('Cannot undo the change', error);
          show(t('change-undo-failed'));
        });
    const redo = (changeId: string): Promise<void> =>
      redoChange(changeId)
        .then(() => {
          reload();
          show(t('change-redone'), { label: t('change-undo'), run: () => void undo(changeId) });
        })
        .catch((error: unknown) => {
          console.error('Cannot redo the change', error);
          show(t('change-redo-failed'));
        });
    return { undo, redo };
  }, [show, reload, t]);
}

/**
 * Announces a change the user just made, with *Undo*: undoing it reverts the change (and
 * what depends on it) through the core, then reads the knowledge again; the notice that
 * follows offers *Redo*.
 */
export function useChangeNotice(show: ShowNotice, reload: () => void) {
  const { t } = useI18n();
  const { undo } = useUndoRedo(show, reload);
  return useCallback(
    (text: string, changeId: string | null) => {
      reload();
      if (changeId === null) return;
      show(text, { label: t('change-undo'), run: () => void undo(changeId) });
    },
    [show, reload, t, undo],
  );
}
