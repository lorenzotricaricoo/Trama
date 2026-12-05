import { act, render, renderHook, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { useCoreQuery } from './useCoreQuery';
import { useKnowledgeRevision, type KnowledgeKind } from './useKnowledgeRevision';

/** The `knowledge` listener: in place once `ready` runs, and how to send it an event. */
const bridge = vi.hoisted(() => ({
  listening: false,
  ready: () => {},
  handler: undefined as
    undefined | ((event: { payload: { revision: number; kinds: string[] } }) => void),
  revision: 0,
}));

// Not the shared fake core (`test/core.ts`): the tests decide when `listen` is in place, to
// see what the hook does before it listens and after it stops.
vi.mock('@tauri-apps/api/core', () => ({ isTauri: () => true }));
vi.mock('@tauri-apps/api/event', () => ({
  listen: (_name: string, handler: typeof bridge.handler) =>
    new Promise<() => void>((resolve) => {
      bridge.ready = () => {
        bridge.listening = true;
        bridge.handler = handler;
        resolve(() => {
          bridge.listening = false;
          bridge.handler = undefined;
        });
      };
    }),
}));

function changed(...kinds: KnowledgeKind[]) {
  act(() => bridge.handler?.({ payload: { revision: ++bridge.revision, kinds } }));
}

/** A read that resolves or rejects when the test says. */
function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
}

beforeEach(() => {
  bridge.listening = false;
  bridge.handler = undefined;
  bridge.ready = () => {};
  bridge.revision = 0;
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe('useCoreQuery', () => {
  it('reads only once the listener is in place, called alone', async () => {
    const read = vi.fn(() => Promise.resolve(bridge.listening));
    const { result } = renderHook(() => useCoreQuery(read, []));
    await act(async () => {});
    expect(read).not.toHaveBeenCalled();
    act(() => bridge.ready());
    await waitFor(() => expect(result.current.status).toBe('ready'));
    expect(result.current.data).toBe(true);
  });

  it('reads only once the listener is in place, before useKnowledgeRevision', async () => {
    const read = vi.fn(() => Promise.resolve(bridge.listening));
    const { result } = renderHook(() => {
      const query = useCoreQuery(read, []);
      useKnowledgeRevision(['trash']);
      return query;
    });
    await act(async () => {});
    expect(read).not.toHaveBeenCalled();
    act(() => bridge.ready());
    await waitFor(() => expect(result.current.data).toBe(true));
  });

  it('shows no data of the old deps while the new ones are read', async () => {
    const reads = new Map([
      ['a', deferred<string>()],
      ['b', deferred<string>()],
    ]);
    const { result, rerender } = renderHook(
      ({ id }) => useCoreQuery(() => reads.get(id)!.promise, [id]),
      { initialProps: { id: 'a' } },
    );
    act(() => bridge.ready());
    await act(async () => reads.get('a')!.resolve('page a'));
    expect(result.current).toMatchObject({ status: 'ready', data: 'page a' });

    rerender({ id: 'b' });
    expect(result.current).toMatchObject({ status: 'loading', data: undefined });
    await act(async () => reads.get('b')!.resolve('page b'));
    expect(result.current).toMatchObject({ status: 'ready', data: 'page b' });
  });

  it('keeps the data while a change of its kinds is read again, and ignores other kinds', async () => {
    let next = deferred<string>();
    const read = vi.fn(() => next.promise);
    const { result } = renderHook(() => useCoreQuery(read, [], { kinds: ['items'] }));
    act(() => bridge.ready());
    await act(async () => next.resolve('first'));
    expect(result.current.data).toBe('first');

    changed('trash');
    await act(async () => {});
    expect(read).toHaveBeenCalledTimes(1);

    next = deferred<string>();
    changed('items');
    expect(result.current).toMatchObject({ status: 'loading', data: 'first' });
    await act(async () => next.resolve('second'));
    expect(result.current).toMatchObject({ status: 'ready', data: 'second' });
    expect(read).toHaveBeenCalledTimes(2);
  });

  it('reads a burst of changes twice, and shows the latest', async () => {
    const pending: { resolve: (value: string) => void }[] = [];
    const read = vi.fn(() => {
      const held = deferred<string>();
      pending.push(held);
      return held.promise;
    });
    const { result } = renderHook(() => useCoreQuery(read, [], { kinds: ['items'] }));
    act(() => bridge.ready());
    await act(async () => {});
    await act(async () => pending[0]!.resolve('first'));
    expect(result.current.data).toBe('first');

    // Ten changes while the read of the first one is held.
    for (let event = 0; event < 10; event++) {
      changed('items');
      await act(async () => {});
    }
    expect(read).toHaveBeenCalledTimes(2);
    await act(async () => pending[1]!.resolve('stale'));
    expect(read).toHaveBeenCalledTimes(3);
    expect(result.current).toMatchObject({ status: 'loading', data: 'first' });
    await act(async () => pending[2]!.resolve('latest'));
    expect(result.current).toMatchObject({ status: 'ready', data: 'latest' });
    expect(read).toHaveBeenCalledTimes(3);
  });

  it('shows no old data after a failure, while it reads again', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    let next = deferred<string>();
    const { result } = renderHook(() => useCoreQuery(() => next.promise, []));
    act(() => bridge.ready());
    await act(async () => next.resolve('first'));

    next = deferred<string>();
    changed('items');
    await act(async () => next.reject('storage'));
    expect(result.current).toMatchObject({ status: 'failed', data: undefined, error: 'storage' });

    next = deferred<string>();
    act(() => result.current.retry());
    expect(result.current).toMatchObject({ status: 'loading', data: undefined });
    changed('items');
    expect(result.current.data).toBeUndefined();
    await act(async () => next.resolve('again'));
    expect(result.current).toMatchObject({ status: 'ready', data: 'again' });
  });

  it('logs a failed read only while it is the current one', async () => {
    const logged = vi.spyOn(console, 'error').mockImplementation(() => {});
    const first = deferred<string>();
    const second = deferred<string>();
    const { rerender, unmount } = renderHook(
      ({ id }) => useCoreQuery(() => (id === 1 ? first.promise : second.promise), [id]),
      { initialProps: { id: 1 } },
    );
    act(() => bridge.ready());
    await act(async () => {});
    rerender({ id: 2 });
    await act(async () => first.reject('storage'));
    expect(logged).not.toHaveBeenCalled();

    unmount();
    await act(async () => second.reject('storage'));
    expect(logged).not.toHaveBeenCalled();
  });

  it('renders the read in a component', async () => {
    function Probe() {
      const query = useCoreQuery(() => Promise.resolve('hello'), []);
      return <p>{query.data ?? query.status}</p>;
    }
    render(<Probe />);
    expect(screen.getByText('loading')).toBeInTheDocument();
    act(() => bridge.ready());
    expect(await screen.findByText('hello')).toBeInTheDocument();
  });
});
