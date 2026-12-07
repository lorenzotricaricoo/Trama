import { Button } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { useOpenSettings } from '../shell/navigation';
import { FIX_LABELS, fixSection, type FailureFix } from './failures';
import './jobs.css';

/**
 * The button that fixes a failure in Settings: *Open Providers and models*, *Download the
 * model*, *Raise the budget* (#353). Nothing for a failure that *Try again* fixes, or
 * outside the shell, which is what opens Settings.
 */
export function FailureFixButton({ fix }: { fix: FailureFix }) {
  const { t } = useI18n();
  const openSettings = useOpenSettings();
  const section = fixSection(fix);
  if (section === null || openSettings === null) return null;
  return (
    <Button className="btn" data-fix={fix} onPress={() => openSettings(section)}>
      {t(FIX_LABELS[fix])}
    </Button>
  );
}

/** The technical code of a failure, quietly under its message: for a bug report, not a sentence. */
export function FailureCode({ code }: { code: string | null }) {
  const { t } = useI18n();
  if (code === null || code === '') return null;
  return <span className="fail-code">{t('failure-code', { code })}</span>;
}
