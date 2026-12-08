import { useState } from 'react';
import { Button } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { useDateFormats } from '../i18n/dates';
import { useCoreQuery } from '../knowledge/useCoreQuery';
import { InfoIcon } from '../ui/icons';
import { ReadFailed } from '../ui/ReadFailed';
import { ConfirmDialog } from '../ui/Dialog';
import { Group, Row } from '../ui/Fields';
import { api, errorCode, type Backup } from './api';
import { useStartedOver } from './useStartedOver';
import { ErrorText } from './ui';
import './settings.css';
import '../ui/controls.css';

/**
 * Backups of the library (#345), in Settings › Data and privacy: when the last copy was
 * taken and how many are kept, the copies themselves, and *Back up now*. The core takes
 * one each day and one before an update changes the library; this group shows them,
 * takes one when asked, and restores one (#404) once the user confirmed what it means.
 * A copy that can't be taken or restored says why (a recording, a job, another copy being
 * written, a check that failed, a full disk).
 */
export function BackupsGroup() {
  const { t, locale } = useI18n();
  const formats = useDateFormats();
  const startedOver = useStartedOver();
  const read = useCoreQuery(() => api.listBackups(), []);
  const [running, setRunning] = useState(false);
  const [asking, setAsking] = useState<Backup | null>(null);
  const [restoring, setRestoring] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const backups: Backup[] = read.data ?? [];
  const last = backups[0];
  // "No copy yet" only once the folder was read and holds none: not while it is read,
  // nor when reading it failed.
  const none = read.status === 'ready' && last === undefined;
  const busy = running || restoring !== null;

  const size = (bytes: number) =>
    new Intl.NumberFormat(locale, {
      style: 'unit',
      unit: 'megabyte',
      maximumFractionDigits: 1,
    }).format(bytes / 1e6);

  const backUpNow = async () => {
    setError(null);
    setRunning(true);
    try {
      await api.backupNow();
    } catch (err) {
      setError(errorCode(err));
    } finally {
      setRunning(false);
      read.retry();
    }
  };

  const ask = (backup: Backup) => {
    setError(null);
    setAsking(backup);
  };

  // Once restored the window builds the shell again, so every screen reads the library
  // of that moment; this group goes with it.
  const restore = async () => {
    const backup = asking;
    setAsking(null);
    if (backup === null) return;
    setRestoring(backup.fileName);
    try {
      const restored = await api.restoreBackup(backup.fileName);
      startedOver({ kind: 'restored', takenAt: restored.takenAt, setAside: restored.setAside });
    } catch (err) {
      setError(errorCode(err));
      read.retry();
    } finally {
      setRestoring(null);
    }
  };

  const askedDate = asking ? formats.dateTime.format(asking.takenAt) : '';

  return (
    <Group title={t('settings-group-backups')} description={t('settings-backups-desc')}>
      <Row
        label={
          last
            ? t('settings-backups-last', { date: formats.dateTime.format(last.takenAt) })
            : none && t('settings-backups-none')
        }
        description={
          last
            ? t('settings-backups-count', { count: backups.length })
            : none && t('settings-backups-empty')
        }
      >
        <Button
          className="set-btn"
          isDisabled={busy}
          isPending={running}
          onPress={() => void backUpNow()}
        >
          {t('settings-backups-now')}
        </Button>
      </Row>
      {backups.length > 0 && (
        <dl className="set-table" aria-label={t('settings-backups-list')}>
          {backups.map((backup) => {
            const date = formats.dateTime.format(backup.takenAt);
            return (
              <div key={backup.fileName} className="set-table-row" data-action>
                <dt>{date}</dt>
                <dd>
                  {t('settings-backups-item', {
                    reason: t(`settings-backups-reason-${backup.reason.replace(/_/g, '-')}`),
                    size: size(backup.size),
                  })}
                </dd>
                <dd>
                  <Button
                    className="set-btn"
                    aria-label={t('settings-backups-restore-label', { date })}
                    isDisabled={busy}
                    isPending={restoring === backup.fileName}
                    onPress={() => ask(backup)}
                  >
                    {t('settings-backups-restore')}
                  </Button>
                </dd>
              </div>
            );
          })}
        </dl>
      )}
      <div className="set-callout">
        <InfoIcon aria-hidden />
        <p>{t('settings-backups-rule')}</p>
      </div>
      <ErrorText code={error} />
      {read.status === 'failed' && (
        <ReadFailed variant="line" title={t('settings-backups-failed')} onRetry={read.retry} />
      )}

      <ConfirmDialog
        isOpen={asking !== null}
        title={t('settings-restore-confirm-title', { date: askedDate })}
        body={
          <>
            <p>{t('settings-restore-confirm-body', { date: askedDate })}</p>
            <p className="set-warn">
              <InfoIcon aria-hidden />
              <span>{t('settings-restore-confirm-kept')}</span>
            </p>
          </>
        }
        confirm={t('settings-restore-confirm')}
        destructive
        onConfirm={() => void restore()}
        onCancel={() => setAsking(null)}
      />
    </Group>
  );
}
