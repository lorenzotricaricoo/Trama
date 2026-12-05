import { useState } from 'react';
import { Button, GridList, GridListItem } from 'react-aria-components';
import { DAY_MS } from '../i18n/dates';
import { useI18n } from '../i18n/I18nProvider';
import { errorCode } from '../recording/errors';
import { useCoreQuery } from '../knowledge/useCoreQuery';
import { useBusyRows } from '../knowledge/useBusyRows';
import { useSourceFormat } from '../screens/sources';
import '../settings/settings.css';
import type { ShowNotice } from '../shell/Notice';
import {
  ArrowCounterClockwiseIcon,
  InfoIcon,
  NoteIcon,
  TrashIcon,
  WarningIcon,
  WaveformIcon,
} from '../ui/icons';
import { EmptyState } from '../ui/EmptyState';
import { deleteSourceForGood, listTrash, restoreSource, type TrashedSource } from './api';
import './trash.css';
import { ConfirmDialog } from '../ui/Dialog';

/** Days left from which the date it goes for good is shown as a warning. */
const SOON_DAYS = 3;

/** Whole days left before `expiresAt`, never below zero. */
export function daysLeft(expiresAt: number, now = Date.now()): number {
  return Math.max(0, Math.ceil((expiresAt - now) / DAY_MS));
}

/** What the list shows: it reads again when it changes. */
const TRASH = ['trash'] as const;

/**
 * The Trash filter of Sources: what was moved to the trash, when, and when it goes for good
 * (30 days later). Each source can be restored, or deleted for good after a confirmation
 * that says it can't be undone. The list and the counts read again on the `knowledge`
 * event either one sends: one `list_trash` each (FE-19).
 */
export function TrashList({
  onNotice,
  retentionDays,
}: {
  onNotice: ShowNotice;
  /** How many days a source stays in the trash, as the core says; unknown while it is read. */
  retentionDays?: number;
}) {
  const { t } = useI18n();
  const format = useSourceFormat();
  const query = useCoreQuery(() => listTrash(), [], {
    kinds: TRASH,
    fallback: [],
  });
  const rows = query.data;
  // The source the confirmation is about; kept while the dialog closes.
  const [deleting, setDeleting] = useState<TrashedSource | null>(null);
  const [confirming, setConfirming] = useState(false);
  const failed = query.status === 'failed';
  const { busy, run } = useBusyRows();

  const restore = (row: TrashedSource) => {
    const args = { name: format.name(row), kind: row.kind };
    run(row.id, () =>
      restoreSource(row.id)
        .then(() => {
          onNotice(t('trash-restored', args));
        })
        .catch((error: unknown) => {
          console.error('Cannot restore the source', error);
          onNotice(t('trash-restore-failed', { code: errorCode(error), kind: row.kind }));
        }),
    );
  };

  const remove = (row: TrashedSource) => {
    setConfirming(false);
    const args = { name: format.name(row), kind: row.kind };
    run(row.id, () =>
      deleteSourceForGood(row.id)
        .then(() => {
          onNotice(t('trash-deleted', args));
        })
        .catch((error: unknown) => {
          console.error('Cannot delete the source for good', error);
          onNotice(t('trash-delete-failed', { code: errorCode(error), kind: row.kind }));
        }),
    );
  };

  return (
    <>
      <p className="trash-note">
        <InfoIcon aria-hidden />
        <span>
          {retentionDays === undefined
            ? t('sources-trash-note-unknown')
            : t('sources-trash-note', { days: retentionDays })}
        </span>
      </p>
      <div className="trash-head" aria-hidden>
        <span />
        <span>{t('sources-column-title')}</span>
        <span>{t('sources-trash-column-moved')}</span>
        <span>{t('sources-trash-column-goes')}</span>
        <span />
      </div>
      {failed && (
        <EmptyState
          variant="block"
          role="alert"
          icon={<WarningIcon />}
          title={t('sources-trash-failed')}
        >
          <Button className="btn" onPress={query.retry}>
            {t('sources-trash-retry')}
          </Button>
        </EmptyState>
      )}
      {rows !== undefined && !failed && (
        <GridList
          className="src-list"
          aria-label={t('sources-trash-label')}
          items={rows}
          dependencies={[busy, format.when]}
          renderEmptyState={() => (
            <EmptyState variant="block" icon={<TrashIcon />} title={t('sources-trash-empty')} />
          )}
        >
          {(row) => {
            const Icon = row.kind === 'meeting' ? WaveformIcon : NoteIcon;
            const name = format.name(row);
            const days = daysLeft(row.expiresAt);
            const when = format.when(row.deletedAt);
            const goes = t('trash-goes-in', { days });
            return (
              <GridListItem
                id={row.id}
                className="trash-row"
                textValue={name}
                aria-label={t('trash-row-label', { name, when, goes })}
              >
                <Icon className="src-ic" aria-hidden />
                <span className="src-name">
                  <span className="src-title">{name}</span>
                </span>
                <time className="src-date" dateTime={new Date(row.deletedAt).toISOString()}>
                  {when}
                </time>
                <time
                  className="trash-goes"
                  dateTime={new Date(row.expiresAt).toISOString()}
                  data-soon={days <= SOON_DAYS || undefined}
                >
                  {goes}
                </time>
                <span className="trash-acts">
                  <Button
                    className="btn"
                    isDisabled={busy.has(row.id)}
                    aria-label={t('trash-restore-label', { name })}
                    onPress={() => restore(row)}
                  >
                    <ArrowCounterClockwiseIcon aria-hidden />
                    {t('trash-restore')}
                  </Button>
                  <Button
                    className="btn"
                    isDisabled={busy.has(row.id)}
                    aria-label={t('trash-delete-label', { name })}
                    onPress={() => {
                      setDeleting(row);
                      setConfirming(true);
                    }}
                  >
                    <TrashIcon aria-hidden />
                    {t('trash-delete')}
                  </Button>
                </span>
              </GridListItem>
            );
          }}
        </GridList>
      )}
      <ConfirmDialog
        isOpen={confirming && deleting !== null}
        title={deleting ? t('trash-delete-title', { name: format.name(deleting) }) : ''}
        body={<p>{deleting ? t('trash-delete-body', { kind: deleting.kind }) : ''}</p>}
        confirm={t('trash-delete-confirm')}
        destructive
        onConfirm={() => {
          if (deleting) remove(deleting);
        }}
        onCancel={() => setConfirming(false)}
      />
    </>
  );
}
