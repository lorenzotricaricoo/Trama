import { useCallback, useMemo } from 'react';
import { useI18n } from '../i18n/I18nProvider';
import type { ShowNotice } from '../shell/Notice';
import { redoChange, undoChange } from './api';

/**
 * Undo and redo of a change through the core, each followed by a notice: after an undo,
 * *Redo*; after a redo, *Undo* again. The screens read the knowledge again on the
 * `knowledge` event the change sends (`useCoreQuery`), not here.
 */
export function useUndoRedo(show: ShowNotice) {
  const { t } = useI18n();
  return useMemo(() => {
    const undo = (changeId: string): Promise<void> =>
      undoChange(changeId)
        .then(() => {
          show(t('change-undone'), { label: t('change-redo'), run: () => void redo(changeId) });
        })
        .catch((error: unknown) => {
          console.error('Cannot undo the change', error);
          show(t('change-undo-failed'));
        });
    const redo = (changeId: string): Promise<void> =>
      redoChange(changeId)
        .then(() => {
          show(t('change-redone'), { label: t('change-undo'), run: () => void undo(changeId) });
        })
        .catch((error: unknown) => {
          console.error('Cannot redo the change', error);
          show(t('change-redo-failed'));
        });
    return { undo, redo };
  }, [show, t]);
}

/**
 * Announces a change the user just made, with *Undo*: undoing it reverts the change (and
 * what depends on it) through the core; the notice that follows offers *Redo*.
 */
export function useChangeNotice(show: ShowNotice) {
  const { t } = useI18n();
  const { undo } = useUndoRedo(show);
  return useCallback(
    (text: string, changeId: string | null) => {
      if (changeId === null) return;
      show(text, { label: t('change-undo'), run: () => void undo(changeId) });
    },
    [show, t, undo],
  );
}
