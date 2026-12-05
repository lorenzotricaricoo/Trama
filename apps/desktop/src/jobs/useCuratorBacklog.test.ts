import { act, renderHook, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

import {
  backlogProcessed,
  isBacklogRunning,
  useCuratorBacklog,
  type CuratorBacklog,
} from './useCuratorBacklog';
import type { Job } from './useJobs';

const tauri = vi.hoisted(() => ({
  invoke: vi.fn(),
  isTauri: vi.fn(() => true),
}));

// Not the shared fake core (`test/core.ts`): each test sets the answers on the `invoke` spy
// (`mockResolvedValueOnce`) and switches `isTauri`.
vi.mock('@tauri-apps/api/core', () => ({ invoke: tauri.invoke, isTauri: tauri.isTauri }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn(() => Promise.resolve(() => {})) }));

function backlog(change: Partial<CuratorBacklog> = {}): CuratorBacklog {
  return {
    started: true,
    total: 120,
    done: 33,
    failed: 1,
    remaining: 86,
    jobId: 'job-1',
    paused: null,
    resumesAt: null,
    ...change,
  };
}

function job(change: Partial<Job>): Job {
  return {
    id: 'job-1',
    kind: 'curate',
    targetId: 'meeting-1',
    state: 'running',
    attempts: 1,
    maxAttempts: 5,
    errorCode: null,
    progress: null,
    ...change,
  };
}

beforeEach(() => {
  tauri.invoke.mockReset();
  tauri.isTauri.mockReturnValue(true);
});

describe('backlog helpers', () => {
  it('runs once started, while sources are left', () => {
    expect(isBacklogRunning(null)).toBe(false);
    expect(isBacklogRunning(backlog({ started: false }))).toBe(false);
    expect(isBacklogRunning(backlog({ remaining: 0 }))).toBe(false);
    expect(isBacklogRunning(backlog())).toBe(true);
  });

  it('counts the sources given up on as processed', () => {
    expect(backlogProcessed(backlog())).toBe(34);
  });
});

describe('useCuratorBacklog', () => {
  it('loads the progress, and again when a curate job changes state or ends', async () => {
    tauri.invoke.mockResolvedValueOnce(backlog());
    const { result, rerender } = renderHook(({ jobs }) => useCuratorBacklog(jobs), {
      initialProps: { jobs: [job({})] },
    });
    await waitFor(() => {
      expect(result.current.backlog?.done).toBe(33);
    });
    expect(tauri.invoke).toHaveBeenCalledWith('curator_backlog_progress', undefined, undefined);

    // Progress steps and other kinds of jobs don't change it.
    rerender({ jobs: [job({ progress: 0.4 }), job({ id: 'job-2', kind: 'summarize' })] });
    expect(tauri.invoke).toHaveBeenCalledTimes(1);

    // The job is over and the next source is queued.
    tauri.invoke.mockResolvedValueOnce(backlog({ done: 34, remaining: 85, jobId: 'job-3' }));
    rerender({ jobs: [job({ id: 'job-3', state: 'queued' })] });
    await waitFor(() => {
      expect(result.current.backlog?.done).toBe(34);
    });
    expect(tauri.invoke).toHaveBeenCalledTimes(2);
  });

  it('says when the progress cannot be read, and reads it again on retry (FE-08)', async () => {
    tauri.invoke.mockRejectedValueOnce(new Error('storage'));
    const { result } = renderHook(() => useCuratorBacklog([]));
    await waitFor(() => {
      expect(result.current.failed).toBe(true);
    });
    expect(result.current.backlog).toBeNull();

    tauri.invoke.mockResolvedValueOnce(backlog());
    act(() => {
      result.current.retry();
    });
    await waitFor(() => {
      expect(result.current.backlog?.done).toBe(33);
    });
    expect(result.current.failed).toBe(false);
  });

  it('stays empty outside the app', () => {
    tauri.isTauri.mockReturnValue(false);
    const { result } = renderHook(() => useCuratorBacklog([]));
    expect(result.current.backlog).toBeNull();
    expect(tauri.invoke).not.toHaveBeenCalled();
  });
});
