import { isTauri } from '@tauri-apps/api/core';
import { useEffect, useState } from 'react';
import { Button, GridList, GridListItem } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { errorCode } from '../recording/errors';
import { useBusyRows } from '../knowledge/useBusyRows';
import { useSourceFormat } from '../screens/sources';
import { ConfirmDialog } from '../settings/ui';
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
import { deleteSourceForGood, listTrash, restoreSource, type TrashedSource } from './api';
import './trash.css';

const DAY_MS = 24 * 60 * 60 * 1000;
/** Days left from which the date it goes for good is shown as a warning. */
const SOON_DAYS = 3;

/** Whole days left before `expiresAt`, never below zero. */
export function daysLeft(expiresAt: number, now = Date.now()): number {
  return Math.max(0, Math.ceil((expiresAt - now) / DAY_MS));
}

/**
 * The Trash filter of Sources: what was moved to the trash, when, and when it goes for good
 * (30 days later). Each source can be restored, or deleted for good after a confirmation
 * that says it can't be undone. `onChanged` runs after either, so the counts read again.
 */
export function TrashList({
  revision = 0,
  onNotice,
  onChanged,
}: {
  /** Changes when the trash changes elsewhere: the list reads again. */
  revision?: number;
  onNotice: ShowNotice;
  onChanged: () => void;
}) {
  const { t } = useI18n();
  const format = useSourceFormat();
  const [rows, setRows] = useState<TrashedSource[] | null>(() => (isTauri() ? null : []));
  const [reads, setReads] = useState(0);
  // The source the confirmation is about; kept while the dialog closes.
  const [deleting, setDeleting] = useState<TrashedSource | null>(null);
  const [confirming, setConfirming] = useState(false);
  const [failed, setFailed] = useState(false);
  const { busy, run } = useBusyRows();

  useEffect(() => {
    if (!isTauri()) return;
    let active = true;
    listTrash()
      .then((list) => {
        if (!active) return;
        setRows(list);
        setFailed(false);
      })
      .catch((error: unknown) => {
        console.error('Cannot list the trash', error);
        if (active) setFailed(true);
      });
    return () => {
      active = false;
    };
  }, [revision, reads]);

  const changed = () => {
    setReads((current) => current + 1);
    onChanged();
  };

  const restore = (row: TrashedSource) => {
    const args = { name: format.name(row), kind: row.kind };
    run(row.id, () =>
      restoreSource(row.id)
        .then(() => {
          changed();
          onNotice(t('trash-restored', args));
        })
        .catch((error: unknown) => {
          console.error('Cannot restore the source', error);
          onNotice(t('trash-restore-failed', { code: errorCode(error) }));
        }),
    );
  };

  const remove = (row: TrashedSource) => {
    setConfirming(false);
    const args = { name: format.name(row), kind: row.kind };
    run(row.id, () =>
      deleteSourceForGood(row.id)
        .then(() => {
          changed();
          onNotice(t('trash-deleted', args));
        })
        .catch((error: unknown) => {
          console.error('Cannot delete the source for good', error);
          onNotice(t('trash-delete-failed', { code: errorCode(error) }));
        }),
    );
  };

  return (
    <>
      <p className="trash-note">
        <InfoIcon aria-hidden />
        <span>{t('sources-trash-note')}</span>
      </p>
      <div className="trash-head" aria-hidden>
        <span />
        <span>{t('sources-column-title')}</span>
        <span>{t('sources-trash-column-moved')}</span>
        <span>{t('sources-trash-column-goes')}</span>
        <span />
      </div>
      {failed && (
        <div className="src-empty" role="alert">
          <span className="empty-ic" aria-hidden>
            <WarningIcon />
          </span>
          <span className="empty-title">{t('sources-trash-failed')}</span>
          <Button className="btn" onPress={() => setReads((current) => current + 1)}>
            {t('sources-trash-retry')}
          </Button>
        </div>
      )}
      {rows !== null && !failed && (
        <GridList
          className="src-list"
          aria-label={t('sources-trash-label')}
          items={rows}
          dependencies={[busy]}
          renderEmptyState={() => (
            <div className="src-empty">
              <span className="empty-ic" aria-hidden>
                <TrashIcon />
              </span>
              <span className="empty-title">{t('sources-trash-empty')}</span>
            </div>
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
