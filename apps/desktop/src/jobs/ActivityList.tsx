import { isTauri } from '@tauri-apps/api/core';
import { useEffect, useId, useMemo, useRef, useState } from 'react';
import { useI18n } from '../i18n/I18nProvider';
import { useSourceFormat } from '../screens/sources';
import { jobTargets, type JobTarget } from './api';
import { JobAction } from './JobAction';
import { canCancel, type CancellableKind, type Job } from './useJobs';
import './jobs.css';

/**
 * What the jobs of `ids` work on, read again when the set changes. Empty outside the app
 * and while it is read; a failed read leaves the rows named by their task alone.
 */
function useJobTargets(ids: readonly string[]): ReadonlyMap<string, JobTarget> {
  const key = [...new Set(ids)].sort().join(',');
  const [targets, setTargets] = useState<ReadonlyMap<string, JobTarget>>(new Map());
  useEffect(() => {
    if (!isTauri() || key === '') return;
    let current = true;
    jobTargets(key.split(','))
      .then((read) => {
        if (current) setTargets(new Map(read.map((target) => [target.id, target])));
      })
      .catch((error: unknown) => {
        console.error('Cannot read what the jobs work on', error);
      });
    return () => {
      current = false;
    };
  }, [key]);
  return targets;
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
 * list's heading. With `hideWhenEmpty` the list is not shown while nothing runs, except
 * after the user emptied it here, so the focus has somewhere to go.
 */
export function ActivityList({
  jobs,
  hideWhenEmpty = false,
}: {
  jobs: readonly Job[];
  hideWhenEmpty?: boolean;
}) {
  const { t, locale } = useI18n();
  const format = useSourceFormat();
  const headingId = useId();
  const rows = rowsOf(jobs);
  const targets = useJobTargets(rows.map((job) => job.targetId));
  const percent = useMemo(() => new Intl.NumberFormat(locale, { style: 'percent' }), [locale]);
  const heading = useRef<HTMLHeadingElement>(null);
  const buttons = useRef(new Map<string, HTMLButtonElement>());
  // The row whose *Cancel* had the focus, and where it was, until the row goes.
  const leaving = useRef<{ id: string; index: number } | null>(null);
  const [emptiedHere, setEmptiedHere] = useState(false);

  const rowIds = rows.map((job) => job.id).join(',');
  useEffect(() => {
    const left = leaving.current;
    if (!left || rowIds.split(',').includes(left.id)) return;
    leaving.current = null;
    const ids = rowIds === '' ? [] : rowIds.split(',');
    const next = ids[Math.min(left.index, ids.length - 1)];
    const target = next === undefined ? heading.current : buttons.current.get(next);
    target?.focus();
  }, [rowIds]);

  if (hideWhenEmpty && rows.length === 0 && !emptiedHere) return null;

  const task = (kind: CancellableKind) => t(`activity-task-${kind}`);
  const name = (job: Job & { targetId: string }) => {
    const target = targets.get(job.targetId);
    if (target?.source) return format.name(target.source);
    if (target?.page) return target.page.name || t('activity-page-untitled');
    return null;
  };

  return (
    <section className="mt-tile act" aria-labelledby={headingId}>
      <h2 className="mt-th" id={headingId} ref={heading} tabIndex={-1}>
        <span>{t('activity-title')}</span>
      </h2>
      {rows.length === 0 ? (
        <p className="home-none">{t('activity-empty')}</p>
      ) : (
        <ul className="act-list">
          {rows.map((job, index) => {
            const what = name(job);
            const label = what === null ? task(job.kind) : `${task(job.kind)} · ${what}`;
            const progress = job.state === 'running' && job.progress !== null ? job.progress : null;
            return (
              <li key={job.id} className="act-row" data-state={job.state}>
                <span className="act-label">{label}</span>
                <span className="act-meta">
                  {job.state === 'queued'
                    ? t('activity-queued')
                    : progress === null
                      ? t('activity-running')
                      : percent.format(progress)}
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
                    leaving.current = { id: job.id, index };
                    if (rows.length === 1) setEmptiedHere(true);
                  }}
                  onFailed={() => {
                    if (leaving.current?.id === job.id) leaving.current = null;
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
