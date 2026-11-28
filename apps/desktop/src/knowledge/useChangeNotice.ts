import { useCallback } from 'react';
import { useI18n } from '../i18n/I18nProvider';
import type { ShowNotice } from '../shell/Notice';
import { undoChange } from './api';

/**
 * Announces a change the user just made, with *Undo*: undoing it reverts the change (and
 * what depends on it) through the core, then reads the knowledge again.
 */
export function useChangeNotice(show: ShowNotice, reload: () => void) {
  const { t } = useI18n();
  return useCallback(
    (text: string, changeId: string | null) => {
      if (changeId === null) {
        reload();
        return;
      }
      reload();
      show(text, {
        label: t('change-undo'),
        run: () => {
          undoChange(changeId)
            .then(() => {
              reload();
              show(t('change-undone'));
            })
            .catch((error: unknown) => {
              console.error('Cannot undo the change', error);
              show(t('change-undo-failed'));
            });
        },
      });
    },
    [show, reload, t],
  );
}
