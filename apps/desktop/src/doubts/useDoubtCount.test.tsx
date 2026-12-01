import { act, renderHook, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { useDoubtCount } from './useDoubtCount';

/** `doubt_count` answers this, or rejects while it is null. */
const core = vi.hoisted(() => ({
  count: 0 as number | null,
  reads: 0,
  handler: undefined as
    undefined | ((event: { payload: { revision: number; kinds: string[] } }) => void),
}));

vi.mock('@tauri-apps/api/core', () => ({
  isTauri: () => true,
  invoke: vi.fn((cmd: string) => {
    if (cmd !== 'doubt_count') return Promise.reject(new Error(`unexpected command ${cmd}`));
    core.reads += 1;
    return core.count === null ? Promise.reject(new Error('storage')) : Promise.resolve(core.count);
  }),
}));

vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn((name: string, handler: typeof core.handler) => {
    if (name === 'knowledge') core.handler = handler;
    return Promise.resolve(() => {});
  }),
}));

let revision = 0;
function changed(kinds: string[]) {
  revision += 1;
  act(() => core.handler?.({ payload: { revision, kinds } }));
}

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
