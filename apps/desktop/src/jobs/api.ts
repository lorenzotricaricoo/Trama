import { invoke } from '@tauri-apps/api/core';
import type { SourceRow } from '../notes/api';
import type { Job } from './useJobs';

/** Cancels a queued or running job; resolves to the job, cancelled (see `src-tauri/src/jobs.rs`). */
export const cancelJob = (id: string) => invoke<Job>('cancel_job', { id });

/** Queues a failed or cancelled job again. */
export const retryJob = (id: string) => invoke<Job>('retry_job', { id });

/** What a job works on (see `JobTargetPayload` in `src-tauri/src/jobs.rs`). */
export interface JobTarget {
  /** The job's `targetId`. */
  id: string;
  /** A meeting or a note. */
  source: SourceRow | null;
  /** The page of a project or a person. */
  page: { subject: 'project' | 'person'; subjectId: string; name: string } | null;
}

/** What the jobs of these targets work on; unknown ones are left out. */
export const jobTargets = (ids: string[]) => invoke<JobTarget[]>('job_targets', { ids });
