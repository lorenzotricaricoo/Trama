import { invoke, isTauri } from '@tauri-apps/api/core';
import { useEffect, useState } from 'react';
import type { Job } from './useJobs';

/**
 * How far the curator got through the sources the library had before it (#87), as sent
 * by the core's `curator_backlog_progress` (see `src-tauri/src/backlog.rs`).
 */
export interface CuratorBacklog {
  /** The phase 2 welcome was answered or skipped, so the backlog may run. */
  started: boolean;
  /** Sources from before the curator, those in the trash left out. */
  total: number;
  /** Read by the curator. */
  done: number;
  /** Given up on (failed for good or cancelled); they can be retried from the source. */
  failed: number;
  /** Still to read. */
  remaining: number;
  /** The backlog job queued or running, to tell it from the other jobs. */
  jobId: string | null;
  /** Why it waits: the monthly budget is reached, or the curator has no model. */
  paused: 'budget' | 'model' | null;
  /** When a budget pause ends on its own (the next month), in milliseconds. */
  resumesAt: number | null;
}

/** Started, with sources still to read. */
export function isBacklogRunning(backlog: CuratorBacklog | null): backlog is CuratorBacklog {
  return backlog !== null && backlog.started && backlog.remaining > 0;
}

/** Sources the backlog is over with: read, or given up on. */
export function backlogProcessed(backlog: CuratorBacklog): number {
  return backlog.done + backlog.failed;
}

/** What changes when the backlog may have moved: the curate jobs and their states. */
function curateKey(jobs: readonly Job[]): string {
  return jobs
    .filter((job) => job.kind === 'curate')
    .map((job) => `${job.id}:${job.state}:${job.errorCode ?? ''}`)
    .join(',');
}

/**
 * The curator's backlog, read again whenever a `curate` job of `jobs` (from `useJobs`)
 * changes state, starts or ends. Outside the app (a plain browser, tests without Tauri)
 * it stays `null`.
 */
export function useCuratorBacklog(jobs: readonly Job[]): CuratorBacklog | null {
  const [backlog, setBacklog] = useState<CuratorBacklog | null>(null);
  const key = curateKey(jobs);

  useEffect(() => {
    if (!isTauri()) return;
    let active = true;
    invoke<CuratorBacklog>('curator_backlog_progress')
      .then((next) => {
        if (active) setBacklog(next);
      })
      .catch((error: unknown) => {
        console.error('Cannot load the curator backlog', error);
      });
    return () => {
      active = false;
    };
  }, [key]);

  return backlog;
}
