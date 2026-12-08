import { act, renderHook, waitFor } from '@testing-library/react';
import { createElement, type ReactNode } from 'react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

import {
  applyJob,
  JOB_EVENT,
  JOBS_CHANGED_EVENT,
  JobsContext,
  reloadJobs,
  SOURCE_IN_TRASH,
  useFailedJobCode,
  useJobs,
  type Job,
} from './useJobs';

type Handler = (event: { payload: Job }) => void;

const tauri = vi.hoisted(() => ({
  handlers: new Map<string, (event: { payload: unknown }) => void>(),
  invoke: vi.fn(),
  isTauri: vi.fn(() => true),
  unlisten: vi.fn(),
}));

// Not the shared fake core (`test/core.ts`): each test sets the answers on the `invoke` spy
// (`mockResolvedValueOnce`) and checks the spy and `unlisten`.
vi.mock('@tauri-apps/api/core', () => ({ invoke: tauri.invoke, isTauri: tauri.isTauri }));
vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn((name: string, handler: Handler) => {
    tauri.handlers.set(name, handler as (event: { payload: unknown }) => void);
    return Promise.resolve(tauri.unlisten);
  }),
}));

function job(overrides: Partial<Job> = {}): Job {
  return {
    id: 'job-1',
    kind: 'transcribe',
    targetId: 'meeting-1',
    state: 'queued',
    attempts: 0,
    maxAttempts: 5,
    errorCode: null,
    progress: null,
    ...overrides,
  };
}

function emit(payload: Job) {
  act(() => {
    tauri.handlers.get(JOB_EVENT)?.({ payload });
  });
}

beforeEach(() => {
  tauri.handlers.clear();
  tauri.invoke.mockReset();
  tauri.isTauri.mockReturnValue(true);
  tauri.unlisten.mockReset();
});

describe('applyJob', () => {
  it('keeps the progress of a running job across state-only updates', () => {
    const running = applyJob([], job({ state: 'running', progress: 0.62 }));
    expect(applyJob(running, job({ state: 'running', attempts: 1 }))[0]?.progress).toBe(0.62);
  });

  it('drops finished jobs but keeps failed and cancelled ones', () => {
    const list = [job()];
    expect(applyJob(list, job({ state: 'done' }))).toEqual([]);
    expect(applyJob(list, job({ state: 'cancelled' }))).toEqual([job({ state: 'cancelled' })]);
    expect(applyJob(list, job({ state: 'failed', errorCode: 'model_missing' }))).toHaveLength(1);
  });

  // #200: the core sends a job's start and progress without the library lock, so one can
  // arrive just after the cancel; it must not show the job running again.
  it('ignores the start or progress of a job after its cancel, until it is retried', () => {
    const cancelled = applyJob(
      [job({ state: 'running', progress: 0.4 })],
      job({ state: 'cancelled' }),
    );
    expect(cancelled).toEqual([job({ state: 'cancelled' })]);
    const late = [
      job({ state: 'running', progress: 0 }),
      job({ state: 'running', progress: 0.5 }),
    ].reduce(applyJob, cancelled);
    expect(late).toEqual([job({ state: 'cancelled' })]);

    const retried = applyJob(late, job({ state: 'queued' }));
    expect(retried).toEqual([job({ state: 'queued' })]);
    expect(applyJob(retried, job({ state: 'running', progress: 0 }))).toEqual([
      job({ state: 'running', progress: 0 }),
    ]);
  });

  it('drops a cancelled job once another one does the same work', () => {
    const list = [job({ state: 'cancelled', kind: 'summarize' })];
    const other = job({ id: 'job-2', kind: 'transcribe', state: 'queued' });
    expect(applyJob(list, other)).toEqual([...list, other]);
    const again = job({ id: 'job-3', kind: 'summarize', state: 'queued' });
    expect(applyJob(list, again)).toEqual([again]);
  });

  it('keeps a cancelled job across a reload of the active jobs', () => {
    const list = [job({ state: 'cancelled' }), job({ id: 'job-2', state: 'running' })];
    expect(reloadJobs(list, [], new Set())).toEqual([job({ state: 'cancelled' })]);
  });

  it('drops a job that waits for its source in the trash', () => {
    expect(applyJob([job()], job({ errorCode: SOURCE_IN_TRASH }))).toEqual([]);
  });
});

describe('reloadJobs', () => {
  it('takes the active jobs read, keeps failed ones and what events said since', () => {
    const failed = job({ id: 'failed', state: 'failed', errorCode: 'model_missing' });
    const gone = job({ id: 'gone' });
    const running = job({ id: 'running', state: 'running', attempts: 1, progress: 0.4 });
    const changed = job({ id: 'changed', state: 'running', attempts: 1, progress: 0.1 });
    const back = job({ id: 'back' });
    const list = reloadJobs(
      [failed, gone, running, changed],
      [{ ...running, progress: null }, { ...changed, state: 'queued' }, back],
      new Set(['changed']),
    );
    expect(list).toEqual([failed, changed, running, back]);
  });
});

describe('useFailedJobCode', () => {
  function code(jobs: Job[], jobId: string | null, stored?: string | null) {
    const wrapper = ({ children }: { children: ReactNode }) =>
      createElement(JobsContext.Provider, { value: jobs }, children);
    return renderHook(() => useFailedJobCode(jobId, stored), { wrapper }).result.current;
  }

  it('says the code of a failed job in the list', () => {
    const failed = job({ state: 'failed', errorCode: 'auth_failed' });
    expect(code([failed], 'job-1')).toBe('auth_failed');
    expect(code([failed], 'job-1', 'stored_code')).toBe('auth_failed');
  });

  it('says nothing once the job in the list is tried again, whatever was stored', () => {
    expect(code([job({ state: 'queued' })], 'job-1', 'auth_failed')).toBeNull();
  });

  it('falls back on the stored code for a job the list does not hold (#380)', () => {
    expect(code([], 'job-1', 'auth_failed')).toBe('auth_failed');
    expect(code([], 'job-1')).toBeNull();
    expect(code([], null, null)).toBeNull();
  });
});

describe('useJobs', () => {
  it('keeps a failure of an earlier run read at start, until it is tried again (#380)', async () => {
    const earlier = job({ id: 'job-7', kind: 'curate', state: 'failed', errorCode: 'auth_failed' });
    tauri.invoke.mockResolvedValueOnce([job(), earlier]);
    const { result } = renderHook(() => useJobs());
    await waitFor(() => {
      expect(result.current).toEqual([job(), earlier]);
    });
    // A reload keeps it, read again or not.
    tauri.invoke.mockResolvedValueOnce([]);
    await act(async () => {
      tauri.handlers.get(JOBS_CHANGED_EVENT)?.({ payload: null });
      await Promise.resolve();
    });
    await waitFor(() => {
      expect(result.current).toEqual([earlier]);
    });
    emit({ ...earlier, state: 'queued', errorCode: null });
    expect(result.current).toEqual([{ ...earlier, state: 'queued', errorCode: null }]);
  });

  it('loads active jobs, then follows progress events', async () => {
    tauri.invoke.mockResolvedValue([job()]);
    const { result, unmount } = renderHook(() => useJobs());
    await waitFor(() => {
      expect(result.current).toHaveLength(1);
    });
    expect(tauri.invoke).toHaveBeenCalledWith('active_jobs', undefined, undefined);

    emit(job({ state: 'running', attempts: 1, progress: 0 }));
    emit(job({ state: 'running', attempts: 1, progress: 0.62 }));
    expect(result.current[0]).toMatchObject({ state: 'running', progress: 0.62 });

    emit(job({ state: 'done', attempts: 1 }));
    expect(result.current).toEqual([]);

    unmount();
    await waitFor(() => {
      expect(tauri.unlisten).toHaveBeenCalled();
    });
  });

  it('prefers events received while the list was loading', async () => {
    let resolve: (jobs: Job[]) => void = () => undefined;
    tauri.invoke.mockReturnValue(
      new Promise<Job[]>((done) => {
        resolve = done;
      }),
    );
    const { result } = renderHook(() => useJobs());
    await waitFor(() => {
      expect(tauri.handlers.has(JOB_EVENT)).toBe(true);
    });
    emit(job({ state: 'done' }));
    await act(async () => {
      resolve([job({ state: 'queued' })]);
      await Promise.resolve();
    });
    expect(result.current).toEqual([]);
  });

  it('hides a job that waits for its source in the trash, and shows it once restored', async () => {
    const curate = job({ id: 'job-2', kind: 'curate', targetId: 'note-1' });
    tauri.invoke.mockResolvedValueOnce([job(), curate]);
    const { result } = renderHook(() => useJobs());
    await waitFor(() => {
      expect(result.current).toHaveLength(2);
    });

    // Claimed, then trashed before it read anything: back in the queue, waiting.
    emit({ ...curate, state: 'running', attempts: 1, progress: 0 });
    emit({ ...curate, errorCode: SOURCE_IN_TRASH });
    expect(result.current.map((j) => j.id)).toEqual(['job-1']);

    // Another source goes to the trash with its queued job: read again, it is gone.
    tauri.invoke.mockResolvedValueOnce([]);
    await act(async () => {
      tauri.handlers.get(JOBS_CHANGED_EVENT)?.({ payload: null });
      await Promise.resolve();
    });
    await waitFor(() => {
      expect(result.current).toEqual([]);
    });

    // Restored: the core clears the code, and the read shows the job again.
    tauri.invoke.mockResolvedValueOnce([curate]);
    await act(async () => {
      tauri.handlers.get(JOBS_CHANGED_EVENT)?.({ payload: null });
      await Promise.resolve();
    });
    await waitFor(() => {
      expect(result.current).toEqual([curate]);
    });
  });

  it('stays empty outside the app', () => {
    tauri.isTauri.mockReturnValue(false);
    const { result } = renderHook(() => useJobs());
    expect(result.current).toEqual([]);
    expect(tauri.invoke).not.toHaveBeenCalled();
  });
});
