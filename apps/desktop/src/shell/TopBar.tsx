import { Button } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import type { JobTarget } from '../jobs/api';
import type { CuratorBacklog } from '../jobs/useCuratorBacklog';
import type { Job } from '../jobs/useJobs';
import { Hint } from '../ui/Hint';
import { IconButton } from '../ui/IconButton';
import { CaretLeftIcon, CaretRightIcon } from '../ui/icons';
import { JobIndicator } from './JobIndicator';
import { SHORTCUTS } from './shortcuts';
import { WindowControls } from './WindowControls';

interface TopBarProps {
  title: string;
  canGoBack: boolean;
  onBack: () => void;
  canGoForward: boolean;
  onForward: () => void;
  jobs: readonly Job[];
  /** The curator's backlog of sources from before it, counted in the indicator. */
  backlog?: CuratorBacklog | null;
  /** The backlog could not be read: the indicator says so. */
  backlogFailed?: boolean;
  onRetryBacklog?: () => void;
  /** Opens what a background job works on, from the indicator's list. */
  onOpenJobTarget?: (target: JobTarget) => void;
  /** The time recorded, while recording: a pill that shows the recording panel. */
  recordingClock?: string;
  onShowRecording: () => void;
}

/**
 * Bar at the top of the sheet: Back and Forward, where you are, background work. It also moves
 * the window and, on Windows, ends with the window's own buttons.
 */
export function TopBar({
  title,
  canGoBack,
  onBack,
  canGoForward,
  onForward,
  jobs,
  backlog = null,
  backlogFailed = false,
  onRetryBacklog,
  onOpenJobTarget,
  recordingClock,
  onShowRecording,
}: TopBarProps) {
  const { t } = useI18n();
  return (
    <div className="topbar" data-tauri-drag-region>
      <Hint label={t('back')} shortcut={SHORTCUTS.back.label} placement="bottom">
        {/* aria-disabled rather than disabled: going back to the first screen must not drop
            the focus of the button that was just pressed. */}
        <IconButton
          icon={CaretLeftIcon}
          label={t('back')}
          aria-disabled={canGoBack ? undefined : true}
          onPress={() => {
            if (canGoBack) onBack();
          }}
        />
      </Hint>
      <Hint label={t('forward')} shortcut={SHORTCUTS.forward.label} placement="bottom">
        <IconButton
          icon={CaretRightIcon}
          label={t('forward')}
          aria-disabled={canGoForward ? undefined : true}
          onPress={() => {
            if (canGoForward) onForward();
          }}
        />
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
          onOpenTarget={onOpenJobTarget}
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
      <WindowControls />
    </div>
  );
}
