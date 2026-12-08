import { isTauri } from '@tauri-apps/api/core';
import { useEffect, useId, useRef, useState, type ReactNode } from 'react';
import { Button } from 'react-aria-components';
import { formatPercent } from '../i18n/dates';
import { useI18n } from '../i18n/I18nProvider';
import { useSourceFormat } from '../screens/sources';
import { ReadFailed } from '../ui/ReadFailed';
import { jobTargets, type JobTarget } from './api';
import { JobAction } from './JobAction';
import { canCancel, type Job, type JobKind } from './useJobs';
import './jobs.css';

/**
 * What the jobs of `ids` work on, read again when the set changes or on `retry`. Empty
 * outside the app and while it is read; `failed` when the last read failed, so the list
 * says so above its rows, named by their task alone, which can still be cancelled.
 */
function useJobTargets(ids: readonly string[]) {
  const key = [...new Set(ids)].sort().join(',');
  const [targets, setTargets] = useState<ReadonlyMap<string, JobTarget>>(new Map());
  const [failed, setFailed] = useState(false);
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    if (!isTauri() || key === '') return;
    let current = true;
    jobTargets(key.split(','))
      .then((read) => {
        if (!current) return;
        setTargets(new Map(read.map((target) => [target.id, target])));
        setFailed(false);
      })
      .catch((error: unknown) => {
        console.error('Cannot read what the jobs work on', error);
        if (current) setFailed(true);
      });
    return () => {
      current = false;
    };
  }, [key, attempt]);
  return { targets, failed, retry: () => setAttempt((n) => n + 1) };
}

/**
 * How a row names its job: the task and what it works on ("Transcribing · Design review"),
 * and, given `onOpen`, a button that opens it. Also Home's "Needs you" band (#387).
 */
export function useJobNames(jobs: readonly Job[], onOpen?: (target: JobTarget) => void) {
  const { t } = useI18n();
  const format = useSourceFormat();
  const { targets, failed, retry } = useJobTargets(
    jobs.flatMap((job) => (job.targetId === null ? [] : [job.targetId])),
  );
  const task = (kind: JobKind) => t(`activity-task-${kind}`);
  const nameOf = (target: JobTarget | undefined) => {
    if (target?.source) return format.name(target.source);
    if (target?.page) return target.page.name || t('activity-page-untitled');
    return null;
  };
  const labelOf = (job: Job) => {
    const what = nameOf(job.targetId === null ? undefined : targets.get(job.targetId));
    return what === null ? task(job.kind) : `${task(job.kind)} · ${what}`;
  };
  const labelCell = (job: Job, label: string): ReactNode => {
    const target = job.targetId === null ? undefined : targets.get(job.targetId);
    if (!onOpen || !target || (!target.source && !target.page)) {
      return <span className="act-label">{label}</span>;
    }
    return (
      <Button className="act-label act-open" onPress={() => onOpen(target)}>
        {label}
      </Button>
    );
  };
  return { labelOf, labelCell, failed, retry };
}

/** Running first, then in the order they were queued. */
function rowsOf(jobs: readonly Job[]) {
  const active = jobs.filter(canCancel);
  return [
    ...active.filter((job) => job.state === 'running'),
    ...active.filter((job) => job.state !== 'running'),
  ];
}

/**
 * The background work the user can stop (#200): one row per queued or running
 * transcription, summary, curator read or page being written, naming the task and what it
 * works on, with how far it got and *Cancel* at its trailing edge. Shown on Home and in
 * Settings.
 *
 * Cancelling a row removes it once the core says the job is cancelled; the focus moves
 * to the *Cancel* of the row that takes its place, else of the row above, else to the
 * list's heading, never to a row that came after the press; also when the cancel was refused because the job had just finished and
 * its row goes all the same. With `hideWhenEmpty` the list is not shown while nothing
 * runs, except after the user emptied it here, so the focus has somewhere to go: until
 * another job comes, or the focus leaves the list.
 */
export function ActivityList({
  jobs,
  hideWhenEmpty = false,
  onOpen,
}: {
  jobs: readonly Job[];
  hideWhenEmpty?: boolean;
  /** Opens what a row works on, when it is a source or a page (the top bar's pill, #353). */
  onOpen?: (target: JobTarget) => void;
}) {
  const { t, locale } = useI18n();
  const headingId = useId();
  const rows = rowsOf(jobs);
  const { labelOf, labelCell, failed, retry } = useJobNames(rows, onOpen);
  const heading = useRef<HTMLHeadingElement>(null);
  const buttons = useRef(new Map<string, HTMLButtonElement>());
  // The row whose *Cancel* had the focus, and the rows there were then, until it goes.
  const leaving = useRef<{ id: string; before: readonly string[] } | null>(null);
  const section = useRef<HTMLElement>(null);
  // The job of the last row the user cancelled here, while it was the only one.
  const [emptiedBy, setEmptiedBy] = useState<string | null>(null);
  // Another job came: once it goes, the list hides again.
  if (emptiedBy !== null && rows.some((job) => job.id !== emptiedBy)) setEmptiedBy(null);

  const rowIds = rows.map((job) => job.id).join(',');
  useEffect(() => {
    const left = leaving.current;
    if (!left || rowIds.split(',').includes(left.id)) return;
    leaving.current = null;
    // Not if the user has moved on: only the focus the row took with it.
    const focused = document.activeElement;
    if (focused && focused !== document.body && !section.current?.contains(focused)) return;
    // Only to a row that was there when the user pressed: one that came since (the
    // curator's reading queued by a cancelled summary) would be cancelled by a second
    // Return the user meant for nothing.
    const ids = new Set(rowIds === '' ? [] : rowIds.split(','));
    const at = left.before.indexOf(left.id);
    const after = left.before.slice(at + 1).find((id) => ids.has(id));
    const before = left.before
      .slice(0, at)
      .reverse()
      .find((id) => ids.has(id));
    const next = after ?? before;
    const target = next === undefined ? heading.current : buttons.current.get(next);
    target?.focus();
  }, [rowIds]);

  if (hideWhenEmpty && rows.length === 0 && emptiedBy === null) return null;

  return (
    <section
      className="mt-tile act"
      aria-labelledby={headingId}
      ref={section}
      onBlur={(event) => {
        // Only when the focus goes somewhere else: a blur with nowhere to go is the
        // focused button being removed (WebKit says so), before the heading takes it.
        const to = event.relatedTarget;
        if (rows.length === 0 && to instanceof Node && !event.currentTarget.contains(to)) {
          setEmptiedBy(null);
        }
      }}
    >
      <h2 className="mt-th" id={headingId} ref={heading} tabIndex={-1}>
        <span>{t('activity-title')}</span>
      </h2>
      {rows.length > 0 && failed && (
        <ReadFailed variant="line" title={t('activity-load-failed')} onRetry={retry} />
      )}
      {rows.length === 0 ? (
        <p className="home-none">{t('activity-empty')}</p>
      ) : (
        <ul className="act-list">
          {rows.map((job) => {
            const label = labelOf(job);
            const progress = job.state === 'running' && job.progress !== null ? job.progress : null;
            return (
              <li key={job.id} className="act-row" data-state={job.state}>
                {labelCell(job, label)}
                <span className="act-meta">
                  {job.state === 'queued'
                    ? t('activity-queued')
                    : progress === null
                      ? t('activity-running')
                      : formatPercent(locale, progress)}
                </span>
                <JobAction
                  jobId={job.id}
                  action="cancel"
                  description={label}
                  buttonRef={(element) => {
                    if (element) buttons.current.set(job.id, element);
                    else buttons.current.delete(job.id);
                  }}
                  onPress={() => {
                    // Kept when the cancel fails: a job that had just finished goes all
                    // the same, and the focus must not go with its row.
                    leaving.current = { id: job.id, before: rows.map((row) => row.id) };
                    if (rows.length === 1) setEmptiedBy(job.id);
                  }}
                />
              </li>
            );
          })}
        </ul>
      )}
    </section>
  );
}

/**
 * What failed in the background (#353), in this session or before a restart (#380),
 * under the activity list of the top bar's pill: the task and what it works on, which
 * opens it, and *Try again*. A row
 * tried again leaves the list once its job is queued; the focus goes to the row that takes
 * its place, else the one above, else the list's heading.
 */
export function FailedList({
  jobs,
  onOpen,
}: {
  jobs: readonly Job[];
  onOpen?: (target: JobTarget) => void;
}) {
  const { t } = useI18n();
  const headingId = useId();
  const { labelOf, labelCell, failed, retry } = useJobNames(jobs, onOpen);
  const heading = useRef<HTMLHeadingElement>(null);
  const buttons = useRef(new Map<string, HTMLButtonElement>());
  // The row whose *Try again* was pressed, and where it was, until it goes.
  const leaving = useRef<{ id: string; at: number } | null>(null);

  const rowIds = jobs.map((job) => job.id).join(',');
  useEffect(() => {
    const left = leaving.current;
    const ids = rowIds === '' ? [] : rowIds.split(',');
    if (!left || ids.includes(left.id)) return;
    leaving.current = null;
    if (document.activeElement && document.activeElement !== document.body) return;
    const next = ids[Math.min(left.at, ids.length - 1)];
    (next === undefined ? heading.current : buttons.current.get(next))?.focus();
  }, [rowIds]);

  if (jobs.length === 0) return null;
  return (
    <section className="mt-tile act act-failed" aria-labelledby={headingId}>
      <h2 className="mt-th" id={headingId} ref={heading} tabIndex={-1}>
        <span>{t('activity-failed-title')}</span>
      </h2>
      {failed && <ReadFailed variant="line" title={t('activity-load-failed')} onRetry={retry} />}
      <ul className="act-list">
        {jobs.map((job, index) => {
          const label = labelOf(job);
          return (
            <li key={job.id} className="act-row" data-state={job.state}>
              {labelCell(job, label)}
              <span className="act-meta">{t('activity-failed')}</span>
              <JobAction
                jobId={job.id}
                action="retry"
                description={label}
                buttonRef={(element) => {
                  if (element) buttons.current.set(job.id, element);
                  else buttons.current.delete(job.id);
                }}
                onPress={() => {
                  leaving.current = { id: job.id, at: index };
                }}
              />
            </li>
          );
        })}
      </ul>
    </section>
  );
}
