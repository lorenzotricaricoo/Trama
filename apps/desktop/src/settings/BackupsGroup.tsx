import { useState } from 'react';
import { Button } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { useDateFormats } from '../i18n/dates';
import { useCoreQuery } from '../knowledge/useCoreQuery';
import { InfoIcon } from '../ui/icons';
import { ReadFailed } from '../ui/ReadFailed';
import { Group, Row } from '../ui/Fields';
import { api, errorCode, type Backup } from './api';
import { ErrorText } from './ui';
import './settings.css';
import '../ui/controls.css';

/**
 * Backups of the library (#345), in Settings › Data and privacy: when the last copy was
 * taken and how many are kept, the copies themselves, and *Back up now*. The core takes
 * one each day and one before an update changes the library; this group only shows them
 * and takes one when asked. A copy that can't be taken says why (a recording, another
 * copy being written, a check that failed, a full disk).
 */
export function BackupsGroup() {
  const { t, locale } = useI18n();
  const formats = useDateFormats();
  const read = useCoreQuery(() => api.listBackups(), []);
  const [running, setRunning] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const backups: Backup[] = read.data ?? [];
  const last = backups[0];
  // "No copy yet" only once the folder was read and holds none: not while it is read,
  // nor when reading it failed.
  const none = read.status === 'ready' && last === undefined;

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
          isDisabled={running}
          isPending={running}
          onPress={() => void backUpNow()}
        >
          {t('settings-backups-now')}
        </Button>
      </Row>
      {backups.length > 0 && (
        <dl className="set-table" aria-label={t('settings-backups-list')}>
          {backups.map((backup) => (
            <div key={backup.fileName} className="set-table-row">
              <dt>{formats.dateTime.format(backup.takenAt)}</dt>
              <dd>
                {t('settings-backups-item', {
                  reason: t(`settings-backups-reason-${backup.reason.replace(/_/g, '-')}`),
                  size: size(backup.size),
                })}
              </dd>
            </div>
          ))}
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
    </Group>
  );
}
