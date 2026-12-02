import { invoke, isTauri } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { useEffect, useState } from 'react';

export const JOB_KINDS = [
  'transcribe',
  'summarize',
  'delete_audio',
  'curate',
  'maintain',
  'write_page',
] as const;
export type JobKind = (typeof JOB_KINDS)[number];

/** A background job, as sent by the core (see `src-tauri/src/jobs.rs`). */
export interface Job {
  id: string;
  kind: JobKind;
  /** The source (or page, for `write_page`) the job works on; `null` for the curator's maintenance pass. */
  targetId: string | null;
  state: 'queued' | 'running' | 'done' | 'failed' | 'cancelled';
  attempts: number;
  maxAttempts: number;
  /** Error code, translated by the interface. */
  errorCode: string | null;
  /** Progress of a running job, from 0 to 1, when known. */
  progress: number | null;
}

/** Event the core sends for every job change. */
export const JOB_EVENT = 'job';

/**
 * Event the core sends when the active jobs must be read again: a source went to the
 * trash or came back, and the jobs that wait for it there are hidden or shown.
 */
export const JOBS_CHANGED_EVENT = 'jobs-changed';

/** Code of a job that went back to the queue to wait for its source in the trash. */
export const SOURCE_IN_TRASH = 'source_in_trash';

/** Jobs kept in the list: active ones, and failed ones until retried. A job waiting for its source in the trash is not work to do. */
function isShown(job: Job): boolean {
  if (job.state === 'queued' && job.errorCode === SOURCE_IN_TRASH) return false;
  return job.state === 'queued' || job.state === 'running' || job.state === 'failed';
}

/**
 * The list after the active jobs were read again (`active`): queued and running jobs are
 * those read, failed ones stay until retried, and a job changed by an event since the
 * read started (`updated`) keeps what the event said.
 */
export function reloadJobs(
  jobs: readonly Job[],
  active: readonly Job[],
  updated: ReadonlySet<string>,
): Job[] {
  const kept = jobs.filter(
    (job) => job.state === 'failed' || updated.has(job.id) || active.some((a) => a.id === job.id),
  );
  return active
    .filter((job) => !updated.has(job.id))
    .reduce((list, job) => applyJob(list, job), kept);
}

/** Applies a job change to the list, keeping the last known progress of a running job. */
export function applyJob(jobs: readonly Job[], change: Job): Job[] {
  const previous = jobs.find((job) => job.id === change.id);
  const job: Job =
    change.state === 'running' && change.progress === null && previous
      ? { ...change, progress: previous.progress }
      : change;
  const others = jobs.filter((existing) => existing.id !== change.id);
  return isShown(job) ? [...others, job] : others;
}

/**
 * Background jobs and their progress, kept up to date by the core's events. Outside the
 * app (a plain browser, tests without Tauri) the list stays empty.
 */
export function useJobs(): Job[] {
  const [jobs, setJobs] = useState<Job[]>([]);

  useEffect(() => {
    if (!isTauri()) return;
    let active = true;
    // The jobs changed by an event during each read of the active jobs still running.
    const reads = new Set<Set<string>>();
    // The first read counts every event from the moment the hook listens.
    const first = new Set<string>();
    reads.add(first);
    const unlisten = listen<Job>(JOB_EVENT, (event) => {
      for (const updated of reads) updated.add(event.payload.id);
      setJobs((current) => applyJob(current, event.payload));
    });
    // An event that arrives while the list is read is newer than the list.
    const load = (
      merge: (current: Job[], read: Job[], updated: Set<string>) => Job[],
      updated = new Set<string>(),
    ) => {
      reads.add(updated);
      return invoke<Job[]>('active_jobs')
        .then((read) => {
          if (!active) return;
          setJobs((current) => merge(current, read, updated));
        })
        .finally(() => reads.delete(updated));
    };
    const unlistenChanged = listen(JOBS_CHANGED_EVENT, () => {
      load(reloadJobs).catch((error: unknown) => {
        console.error('Cannot reload the background jobs', error);
      });
    });
    // Listen first, then load.
    void Promise.all([unlisten, unlistenChanged])
      .then(() =>
        load(
          (current, initial, updated) =>
            initial
              .filter((job) => !updated.has(job.id))
              .reduce((list, job) => applyJob(list, job), current),
          first,
        ),
      )
      .catch((error: unknown) => {
        console.error('Cannot load the background jobs', error);
      });
    return () => {
      active = false;
      for (const stopping of [unlisten, unlistenChanged]) {
        void stopping.then((stop) => {
          stop();
        });
      }
    };
  }, []);

  return jobs;
}
