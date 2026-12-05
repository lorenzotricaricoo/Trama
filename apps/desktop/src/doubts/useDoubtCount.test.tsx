import { act, renderHook, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { type Call, changed, fakeCore, unexpected } from '../test/core';
import { useDoubtCount } from './useDoubtCount';

vi.mock('@tauri-apps/api/core', () => import('../test/core').then((m) => m.coreModule));
vi.mock('@tauri-apps/api/event', () => import('../test/core').then((m) => m.eventModule));

/** `doubt_count` answers this, or rejects while it is null. */
const core = { calls: [] as Call[], count: 0 as number | null, reads: 0 };
fakeCore(core, (cmd) => {
  if (cmd !== 'doubt_count') return unexpected(cmd);
  core.reads += 1;
  return core.count === null ? Promise.reject(new Error('storage')) : Promise.resolve(core.count);
});

beforeEach(() => {
  core.count = 3;
  core.reads = 0;
});

describe('useDoubtCount', () => {
  it('has no count before the first read, nor when it fails', async () => {
    core.count = null;
    const { result } = renderHook(() => useDoubtCount());
    expect(result.current).toBeUndefined();
    await waitFor(() => expect(core.reads).toBe(1));
    await act(async () => {});
    expect(result.current).toBeUndefined();
  });

  it('keeps the last count when a read again fails, and follows the doubts after', async () => {
    const { result } = renderHook(() => useDoubtCount());
    await waitFor(() => expect(result.current).toBe(3));

    core.count = null;
    changed(['doubts']);
    await waitFor(() => expect(core.reads).toBe(2));
    await act(async () => {});
    expect(result.current).toBe(3);

    core.count = 1;
    changed(['doubts']);
    await waitFor(() => expect(result.current).toBe(1));
  });
});
