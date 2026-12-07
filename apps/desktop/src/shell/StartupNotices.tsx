import { useI18n } from '../i18n/I18nProvider';
import type { StartupNotice } from '../settings/api';
import { useNoticeText } from '../settings/ui';
import { IconButton } from '../ui/IconButton';
import { WarningIcon, XIcon } from '../ui/icons';

/**
 * The problems found at start, above the screens until the user closes them: unlike a
 * notice at the bottom, they don't go away by themselves, nor make room for the next one.
 * Each says what happened and what to do.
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
          <p key={notice.code}>{noticeText(notice)}</p>
        ))}
      </div>
      <IconButton icon={XIcon} label={t('notice-close')} onPress={onDismiss} />
    </div>
  );
}
