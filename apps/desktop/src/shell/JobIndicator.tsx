import { motion } from 'motion/react';
import { Button } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { backlogProcessed, isBacklogRunning, type CuratorBacklog } from '../jobs/useCuratorBacklog';
import type { Job } from '../jobs/useJobs';
import { spring } from '../motion';
import { WarningIcon } from '../ui/icons';

/** A job waits in the queue until its task gets a model (`JOB_ERROR_NO_MODEL` in the core). */
const NO_MODEL = 'no_model_for_task';

/**
 * Pill in the top bar while the core works in the background: what it is doing and how
 * far it got, or why it waits (the curator without a model, the budget reached). Failed
 * jobs are shown where their source is listed, not here.
 *
 * While the curator reads the sources from before it (the backlog), the pill counts them
 * ("Reading earlier sources: 34 of 120") instead of showing each one; other work, like a
 * meeting just recorded, goes first and is shown as usual.
 */
export function JobIndicator({
  jobs,
  backlog = null,
  backlogFailed = false,
  onRetryBacklog,
}: {
  jobs: readonly Job[];
  backlog?: CuratorBacklog | null;
  /** The backlog could not be read: a pill says so, with *Try again* (FE-08). */
  backlogFailed?: boolean;
  onRetryBacklog?: () => void;
}) {
  const { t } = useI18n();
  return (
    <>
      {backlogFailed && (
        <p className="job job-failed" role="alert">
          <WarningIcon aria-hidden />
          <span>{t('job-backlog-failed')}</span>
          <Button className="home-link" onPress={onRetryBacklog}>
            {t('read-retry')}
          </Button>
        </p>
      )}
      <JobPill jobs={jobs} backlog={backlog} />
    </>
  );
}

function JobPill({ jobs, backlog }: { jobs: readonly Job[]; backlog: CuratorBacklog | null }) {
  const { t, locale } = useI18n();
  const active = jobs.filter((job) => job.state === 'running' || job.state === 'queued');
  const [first] = [...active].sort(
    (a, b) => Number(b.state === 'running') - Number(a.state === 'running'),
  );
  const reading = isBacklogRunning(backlog) ? backlog : null;
  // The backlog is shown when its job is the one in front, and between two of its jobs.
  const showsBacklog = reading !== null && (!first || first.id === reading.jobId);
  if (!first && !reading) return null;

  let label: string;
  let progress: number | null;
  let percent: string | null = null;
  let paused = false;
  if (reading && showsBacklog) {
    const counts = { done: backlogProcessed(reading), total: reading.total };
    paused = reading.paused !== null;
    label =
      reading.paused === 'budget'
        ? t('job-backlog-paused-budget', counts)
        : reading.paused === 'model'
          ? t('job-waiting-curator-model')
          : t('job-backlog', counts);
    progress = paused || reading.total === 0 ? null : counts.done / reading.total;
  } else if (first) {
    label = t(
      first.state === 'running'
        ? `job-${first.kind}`
        : first.kind === 'curate' && first.errorCode === NO_MODEL
          ? 'job-waiting-curator-model'
          : 'job-queued',
    );
    progress = first.progress;
    percent =
      progress === null
        ? null
        : new Intl.NumberFormat(locale, { style: 'percent' }).format(progress);
  } else {
    return null;
  }
  const more = first ? active.length - 1 : 0;

  return (
    <motion.div
      className="job"
      role="status"
      initial={{ opacity: 0, scale: 0.5 }}
      animate={{ opacity: 1, scale: 1 }}
      transition={spring.pop}
    >
      <span className={paused ? 'job-pulse job-pulse-paused' : 'job-pulse'} aria-hidden />
      <span>{label}</span>
      {progress !== null && (
        <span className="bar bar-live" aria-hidden>
          <span className="bar-fill" style={{ transform: `scaleX(${progress})` }} />
        </span>
      )}
      {percent !== null && <span className="job-pct">{percent}</span>}
      {more > 0 && <span className="kbd">{t('job-more', { count: more })}</span>}
    </motion.div>
  );
}
