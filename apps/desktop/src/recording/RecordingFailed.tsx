import { Button } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import type { RecordingFailure } from './api';
import { recordingFailureMessage } from './errors';
import { formatClock } from '../i18n/dates';

/**
 * The panel after the recording stopped by itself (a capture thread failed, see
 * `stop_after_failure` in `recording.rs`): what happened, when, and what was saved. It
 * stays until the user closes it, so it is not missed in the middle of a call.
 */
export function RecordingFailed({
  failure,
  onClose,
}: {
  failure: RecordingFailure;
  onClose: () => void;
}) {
  const { t } = useI18n();
  const clock = formatClock(failure.elapsedMs);
  return (
    <section className="rec" aria-label={t('record-panel-label')} data-tauri-drag-region>
      <div className="rec-head" data-tauri-drag-region>
        <span className="rec-halted" aria-hidden />
        <span data-tauri-drag-region>{t('record-failed-title')}</span>
      </div>
      <div className="rec-clock" role="timer" data-halted data-tauri-drag-region>
        {clock}
      </div>
      <div className="rec-failed" role="alert">
        <p>{t(recordingFailureMessage(failure.code), { clock, code: failure.code })}</p>
        <p>{t(failure.transcribing ? 'record-failed-saved' : 'record-failed-kept')}</p>
        <p>{t('record-failed-again')}</p>
      </div>
      <div className="rec-acts">
        <Button className="btn" onPress={onClose} autoFocus>
          {t('record-close')}
        </Button>
      </div>
    </section>
  );
}
