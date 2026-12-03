import { useCallback, useEffect, useRef, useState } from 'react';
import { Button } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { cancelJob, retryJob } from './api';
import './jobs.css';

/** What a job button does: cancel a queued or running job, or queue a stopped one again. */
export type JobActionKind = 'cancel' | 'retry';

const ACTIONS: Record<JobActionKind, (id: string) => Promise<unknown>> = {
  cancel: cancelJob,
  retry: retryJob,
};

/**
 * Moves the focus from a *Cancel* that goes away to the *Try again* that takes its place
 * (#200). The cancel arms it when pressed and disarms it when it fails; the button that
 * appears in its place takes the focus while it is armed, then disarms it.
 */
export function useFocusHandoff() {
  const [armed, setArmed] = useState(false);
  const arm = useCallback(() => setArmed(true), []);
  const disarm = useCallback(() => setArmed(false), []);
  return { armed, arm, disarm };
}

/**
 * *Cancel* or *Try again* for a job, at the trailing edge of where the job is shown. While
 * the core answers it is pending and keeps the focus; when it fails it says so beside the
 * button, which stays there to try again. Labelled by `label`; `description` names the
 * task and its source for a screen reader when the button alone would be ambiguous.
 */
export function JobAction({
  jobId,
  action,
  run,
  label,
  description,
  autoFocus = false,
  onFocused,
  onPress,
  onDone,
  onFailed,
  buttonRef,
}: {
  jobId: string;
  action: JobActionKind;
  /** Does the action instead of `cancel_job` or `retry_job` (a transcription queued anew). */
  run?: () => Promise<unknown>;
  /** The visible label; *Cancel* or *Try again* by default. */
  label?: string;
  /** Read after the label by a screen reader: what is cancelled or tried again. */
  description?: string;
  /** Takes the focus when it appears, or as soon as this turns true. */
  autoFocus?: boolean;
  onFocused?: () => void;
  onPress?: () => void;
  onDone?: () => void;
  onFailed?: () => void;
  /** Receives the button, to move the focus to it. */
  buttonRef?: (element: HTMLButtonElement | null) => void;
}) {
  const { t } = useI18n();
  const [pending, setPending] = useState(false);
  const [failed, setFailed] = useState(false);
  const own = useRef<HTMLButtonElement | null>(null);
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  useEffect(() => {
    if (!autoFocus) return;
    own.current?.focus();
    onFocused?.();
  }, [autoFocus, onFocused]);

  const setRefs = useCallback(
    (element: HTMLButtonElement | null) => {
      own.current = element;
      buttonRef?.(element);
    },
    [buttonRef],
  );

  const press = () => {
    onPress?.();
    setPending(true);
    setFailed(false);
    const done = run ? run() : ACTIONS[action](jobId);
    done
      .then(() => {
        onDone?.();
      })
      .catch((error: unknown) => {
        console.error(
          action === 'cancel' ? 'Cannot cancel the job' : 'Cannot retry the job',
          error,
        );
        if (mounted.current) setFailed(true);
        onFailed?.();
      })
      .finally(() => {
        if (mounted.current) setPending(false);
      });
  };

  const errorId = `job-act-error-${action}-${jobId}`;
  return (
    <span className="job-act-wrap">
      {failed && (
        <span className="job-act-error" id={errorId} role="alert">
          {t(action === 'cancel' ? 'job-cancel-failed' : 'job-retry-failed')}
        </span>
      )}
      <Button
        ref={setRefs}
        className="btn job-act"
        data-action={action}
        isPending={pending}
        aria-label={
          description ? `${label ?? t(`job-${action}-label`)}, ${description}` : undefined
        }
        aria-describedby={failed ? errorId : undefined}
        onPress={press}
      >
        {label ?? t(`job-${action}-label`)}
      </Button>
    </span>
  );
}
