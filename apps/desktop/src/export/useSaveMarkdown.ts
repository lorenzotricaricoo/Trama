import { useCallback } from 'react';
import { useI18n } from '../i18n/I18nProvider';
import type { ShowNotice } from '../shell/Notice';
import { saveMarkdown, type MarkdownPage, type SpeakerLabels } from './api';

/** The speaker labels of a transcript, as the meeting page shows them. */
export function useSpeakerLabels(): SpeakerLabels {
  const { t } = useI18n();
  return {
    me: t('record-track-me'),
    others: t('record-track-others'),
    note: t('meeting-note'),
  };
}

/**
 * *Save as Markdown…* of a page: asks where in the system's save panel, then says where it
 * went, or that it could not be saved, as a notice. Cancelling the panel says nothing.
 */
export function useSaveMarkdown(page: MarkdownPage, onNotice: ShowNotice) {
  const { t } = useI18n();
  const labels = useSpeakerLabels();
  const { me, others, note } = labels;
  return useCallback(
    (id: string) => {
      saveMarkdown(
        page,
        id,
        { me, others, note },
        t('save-markdown-title'),
        t('save-markdown-filter'),
      )
        .then((name) => {
          if (name !== null) onNotice(t('save-markdown-saved', { name }));
        })
        .catch((error: unknown) => {
          console.error('Cannot save the page as Markdown', error);
          onNotice(t('save-markdown-failed'));
        });
    },
    [page, me, others, note, t, onNotice],
  );
}
