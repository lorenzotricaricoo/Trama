import { motion } from 'motion/react';
import { useState } from 'react';
import { Button, Dialog, DialogTrigger, Popover } from 'react-aria-components';
import { formatPercent } from '../i18n/dates';
import { useI18n } from '../i18n/I18nProvider';
import { ActivityList, FailedList } from '../jobs/ActivityList';
import type { JobTarget } from '../jobs/api';
import { backlogProcessed, isBacklogRunning, type CuratorBacklog } from '../jobs/useCuratorBacklog';
import type { Job } from '../jobs/useJobs';
import { spring } from '../motion';
import { WarningIcon } from '../ui/icons';
import { useOpenSettings, type SettingsSection } from './navigation';

/** A job waits in the queue until its task gets a model (`JOB_ERROR_NO_MODEL` in the core). */
const NO_MODEL = 'no_model_for_task';

/**
 * Pill in the top bar while the core works in the background: what it is doing and how
 * far it got, or why it waits (the curator without a model, the budget reached), with a
 * warning mark once something failed (in this session, or before a restart and not tried
 * again since, #380).
 *
 * The pill is the one place for background work (#353): pressed, it opens what runs and
 * waits (the activity list) and what failed, each with *Try again*; a row
 * opens its source with `onOpenTarget`. While the curator waits for a model or the budget,
 * pressing it opens the section of Settings that fixes it instead. Its text is a live
 * region, so a screen reader hears what changes.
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
  onOpenTarget,
}: {
  jobs: readonly Job[];
  backlog?: CuratorBacklog | null;
  /** The backlog could not be read: a pill says so, with *Try again* (FE-08). */
  backlogFailed?: boolean;
  onRetryBacklog?: () => void;
  /** Opens what a job works on: a meeting, a note, a project's or a person's page. */
  onOpenTarget?: (target: JobTarget) => void;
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
      <JobPill jobs={jobs} backlog={backlog} onOpenTarget={onOpenTarget} />
    </>
  );
}

/** What the pill says, how far the work got, and the section of Settings that unblocks it. */
interface PillState {
  label: string;
  progress: number | null;
  percent: string | null;
  paused: boolean;
  more: number;
  fixIn: SettingsSection | null;
}

function JobPill({
  jobs,
  backlog,
  onOpenTarget,
}: {
  jobs: readonly Job[];
  backlog: CuratorBacklog | null;
  onOpenTarget?: (target: JobTarget) => void;
}) {
  const { t, locale } = useI18n();
  const openSettings = useOpenSettings();
  const [open, setOpen] = useState(false);
  const active = jobs.filter((job) => job.state === 'running' || job.state === 'queued');
  const failed = jobs.filter((job) => job.state === 'failed');
  const [first] = [...active].sort(
    (a, b) => Number(b.state === 'running') - Number(a.state === 'running'),
  );
  const reading = isBacklogRunning(backlog) ? backlog : null;
  // The backlog is shown when its job is the one in front, and between two of its jobs.
  const showsBacklog = reading !== null && (!first || first.id === reading.jobId);

  let state: PillState;
  if (reading && showsBacklog) {
    const counts = { done: backlogProcessed(reading), total: reading.total };
    const paused = reading.paused !== null;
    state = {
      label:
        reading.paused === 'budget'
          ? t('job-backlog-paused-budget', counts)
          : reading.paused === 'model'
            ? t('job-waiting-curator-model')
            : t('job-backlog', counts),
      progress: paused || reading.total === 0 ? null : counts.done / reading.total,
      percent: null,
      paused,
      more: first ? active.length - 1 : 0,
      fixIn: paused ? 'providers' : null,
    };
  } else if (first) {
    const waitsForModel = first.kind === 'curate' && first.errorCode === NO_MODEL;
    state = {
      label: t(
        first.state === 'running'
          ? `job-${first.kind}`
          : waitsForModel
            ? 'job-waiting-curator-model'
            : 'job-queued',
      ),
      progress: first.progress,
      percent: first.progress === null ? null : formatPercent(locale, first.progress),
      paused: false,
      more: active.length - 1,
      fixIn: first.state !== 'running' && waitsForModel ? 'providers' : null,
    };
  } else if (failed.length > 0) {
    // Nothing runs, but something failed, now or before a restart: the pill stays to
    // reach it.
    state = {
      label: t('job-failed-count', { count: failed.length }),
      progress: null,
      percent: null,
      paused: true,
      more: 0,
      fixIn: null,
    };
  } else {
    return null;
  }

  const fixIn = openSettings === null ? null : state.fixIn;
  const hasFailed = failed.length > 0;
  const onlyFailed = hasFailed && !first && !(reading && showsBacklog);
  const openTarget = (target: JobTarget) => {
    setOpen(false);
    onOpenTarget?.(target);
  };

  return (
    <motion.div
      className="job-live"
      role="status"
      initial={{ opacity: 0, scale: 0.5 }}
      animate={{ opacity: 1, scale: 1 }}
      transition={spring.pop}
    >
      <DialogTrigger
        isOpen={open}
        onOpenChange={(opening) => {
          // While the work waits for something only Settings gives, the pill goes there.
          if (opening && fixIn !== null && openSettings !== null) {
            openSettings(fixIn);
            return;
          }
          setOpen(opening);
        }}
      >
        <Button className="job job-btn" data-failed={hasFailed || undefined}>
          {hasFailed ? (
            <WarningIcon className="job-warn" aria-hidden />
          ) : (
            <span
              className={state.paused ? 'job-pulse job-pulse-paused' : 'job-pulse'}
              aria-hidden
            />
          )}
          <span>{state.label}</span>
          {state.progress !== null && (
            <span className="bar bar-live" aria-hidden>
              <span className="bar-fill" style={{ transform: `scaleX(${state.progress})` }} />
            </span>
          )}
          {state.percent !== null && <span className="job-pct">{state.percent}</span>}
          {state.more > 0 && <span className="kbd">{t('job-more', { count: state.more })}</span>}
          {hasFailed && !onlyFailed && (
            <span className="visually-hidden">
              {t('job-failed-count', { count: failed.length })}
            </span>
          )}
        </Button>
        <Popover className="set-popover job-pop" placement="bottom end" offset={6}>
          <Dialog className="job-pop-dialog" aria-label={t('job-pop-title')}>
            <ActivityList jobs={jobs} onOpen={openTarget} />
            {hasFailed && <FailedList jobs={failed} onOpen={openTarget} />}
          </Dialog>
        </Popover>
      </DialogTrigger>
    </motion.div>
  );
}
