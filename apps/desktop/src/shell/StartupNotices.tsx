import { useState } from 'react';
import { Button } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { api, errorCode, type StartupNotice } from '../settings/api';
import { useStartedOver } from '../settings/useStartedOver';
import { ErrorText, useNoticeText } from '../settings/ui';
import { ConfirmDialog } from '../ui/Dialog';
import { IconButton } from '../ui/IconButton';
import { InfoIcon, WarningIcon, XIcon } from '../ui/icons';

/**
 * The problems found at start, above the screens until the user closes them: unlike a
 * notice at the bottom, they don't go away by themselves, nor make room for the next one.
 * Each says what happened and what to do; a damaged library with a backup offers to
 * restore the newest one (#404).
 */
export function StartupNotices({
  notices,
  onDismiss,
}: {
  notices: readonly StartupNotice[];
  onDismiss: () => void;
}) {
  const { t } = useI18n();
  const noticeText = useNoticeText();
  if (notices.length === 0) return null;
  return (
    <div className="startup-notices" role="alert">
      <WarningIcon className="startup-notices-ic" aria-hidden />
      <div className="startup-notices-list">
        {notices.map((notice) => (
          <div key={notice.code}>
            <p>{noticeText(notice)}</p>
            {notice.code === 'library_damaged' && notice.backup !== null && (
              <RestoreNewest backup={notice.backup} />
            )}
          </div>
        ))}
      </div>
      <IconButton icon={XIcon} label={t('notice-close')} onPress={onDismiss} />
    </div>
  );
}

/**
 * Restores the newest backup, `backup`, over the damaged library Trama did not open, once
 * the user confirmed. The window then builds the shell again on the library restored.
 */
function RestoreNewest({ backup }: { backup: string }) {
  const { t } = useI18n();
  const startedOver = useStartedOver();
  const [asking, setAsking] = useState(false);
  const [restoring, setRestoring] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const restore = async () => {
    setAsking(false);
    setError(null);
    setRestoring(true);
    try {
      const restored = await api.restoreDamagedLibrary(backup);
      startedOver({ kind: 'restored', takenAt: restored.takenAt, setAside: restored.setAside });
    } catch (err) {
      setError(errorCode(err));
    } finally {
      setRestoring(false);
    }
  };

  return (
    <>
      <Button
        className="set-btn"
        isDisabled={restoring}
        isPending={restoring}
        onPress={() => setAsking(true)}
      >
        {t('settings-restore-damaged')}
      </Button>
      <ErrorText code={error} />
      <ConfirmDialog
        isOpen={asking}
        title={t('settings-restore-damaged-title')}
        body={
          <>
            <p>{t('settings-restore-damaged-body', { backup })}</p>
            <p className="set-warn">
              <InfoIcon aria-hidden />
              <span>{t('settings-restore-damaged-kept')}</span>
            </p>
          </>
        }
        confirm={t('settings-restore-confirm')}
        destructive
        onConfirm={() => void restore()}
        onCancel={() => setAsking(false)}
      />
    </>
  );
}
