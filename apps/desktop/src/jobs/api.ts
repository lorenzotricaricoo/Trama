import { commands, type JobTargetPayload } from '../bindings';

/** Cancels a queued or running job; resolves to the job, cancelled (see `src-tauri/src/jobs.rs`). */
export const cancelJob = (id: string) => commands.cancelJob(id);

/** Queues a failed or cancelled job again. */
export const retryJob = (id: string) => commands.retryJob(id);

/** What a job works on: a meeting or a note, or the page of a project or a person. */
export type JobTarget = JobTargetPayload;

/** What the jobs of these targets work on; unknown ones are left out. */
export const jobTargets = (ids: string[]) => commands.jobTargets(ids);
