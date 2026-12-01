import { Button } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import type { CuratorBacklog } from '../jobs/useCuratorBacklog';
import type { Job } from '../jobs/useJobs';
import { Hint } from '../ui/Hint';
import { CaretLeftIcon } from '../ui/icons';
import { JobIndicator } from './JobIndicator';
import { SHORTCUTS } from './shortcuts';

interface TopBarProps {
  title: string;
  canGoBack: boolean;
  onBack: () => void;
  jobs: readonly Job[];
  /** The curator's backlog of sources from before it, counted in the indicator. */
  backlog?: CuratorBacklog | null;
  /** The backlog could not be read: the indicator says so. */
  backlogFailed?: boolean;
  onRetryBacklog?: () => void;
  /** The time recorded, while recording: a pill that shows the recording panel. */
  recordingClock?: string;
  onShowRecording: () => void;
}

/** Bar at the top of the sheet: Back, where you are, background work. It also moves the window. */
export function TopBar({
  title,
  canGoBack,
  onBack,
  jobs,
  backlog = null,
  backlogFailed = false,
  onRetryBacklog,
  recordingClock,
  onShowRecording,
}: TopBarProps) {
  const { t } = useI18n();
  return (
    <div className="topbar" data-tauri-drag-region>
      <Hint label={t('back')} shortcut={SHORTCUTS.back.label} placement="bottom">
        {/* aria-disabled rather than disabled: going back to the first screen must not drop
            the focus of the button that was just pressed. */}
        <Button
          className="icon-btn"
          aria-label={t('back')}
          aria-disabled={canGoBack ? undefined : true}
          onPress={() => {
            if (canGoBack) onBack();
          }}
        >
          <CaretLeftIcon aria-hidden />
        </Button>
      </Hint>
      <span className="topbar-title" data-tauri-drag-region>
        {title}
      </span>
      <div className="topbar-end" data-tauri-drag-region>
        <JobIndicator
          jobs={jobs}
          backlog={backlog}
          backlogFailed={backlogFailed}
          onRetryBacklog={onRetryBacklog}
        />
        {recordingClock !== undefined && (
          <Hint label={t('record-show-panel')} placement="bottom">
            <Button
              className="recpill"
              aria-label={`${t('record-show-panel')} · ${recordingClock}`}
              onPress={onShowRecording}
            >
              <span className="rec-live" aria-hidden />
              {recordingClock}
            </Button>
          </Hint>
        )}
      </div>
    </div>
  );
}
