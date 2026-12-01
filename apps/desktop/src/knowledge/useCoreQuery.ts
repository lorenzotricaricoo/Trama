import {
  useCallback,
  useEffect,
  useMemo,
  useReducer,
  useRef,
  useState,
  type DependencyList,
} from 'react';
import {
  knowledgeListener,
  useKnowledgeRevision,
  type KnowledgeKind,
} from './useKnowledgeRevision';

type Result<T> = { status: 'ready'; data: T } | { status: 'failed'; error: unknown };

export interface CoreQueryOptions {
  /** The read models the query shows: it reads again when one of them changes. All by default. */
  kinds?: readonly KnowledgeKind[];
}

export interface CoreQuery<T> {
  status: 'loading' | 'ready' | 'failed';
  /**
   * What the last read of these `deps` returned. Kept while a change of the knowledge is
   * read again; gone when `deps` change, and while the last read failed.
   */
  data: T | undefined;
  /** Why the read failed, while `status` is `failed`. */
  error: unknown;
  /** Reads again. */
  retry: () => void;
}

/** The reads of one query: whether one is in flight, and the one queued after it. */
interface Reads<R> {
  /** The deps the reads are for: another `read` starts afresh. */
  read: unknown;
  busy: boolean;
  /** The latest request that came while a read was in flight. */
  next: R | null;
  /** Bumped when the deps change or the component goes: reads in flight are then dropped. */
  generation: number;
}

/**
 * Reads from the core with `fn`, and again when `deps` change, when the knowledge of
 * `kinds` changes (the `knowledge` event), or on `retry`. The first read waits for the
 * event listener, so no change falls between them.
 *
 * At most one read is in flight, with one queued after it: the changes that come while a
 * read runs are read once, when it returns, and that later read is the one shown. A burst
 * of events costs at most two reads. A change of `deps` reads at once and drops the reads
 * of the old ones.
 */
export function useCoreQuery<T>(
  fn: () => Promise<T>,
  deps: DependencyList,
  { kinds }: CoreQueryOptions = {},
): CoreQuery<T> {
  const revision = useKnowledgeRevision(kinds);
  const [attempt, retry] = useReducer((value: number) => value + 1, 0);
  // The caller supplies the closure's complete dependency list, just as for useEffect.
  // eslint-disable-next-line react-hooks/exhaustive-deps, react-hooks/use-memo
  const read = useCallback(() => fn(), deps);
  const request = useMemo(() => ({ read, revision, attempt }), [read, revision, attempt]);
  type Request = typeof request;
  const [settled, setSettled] = useState<{ request: Request; result: Result<T> }>();
  const reads = useRef<Reads<Request>>({
    read: undefined,
    busy: false,
    next: null,
    generation: 0,
  });

  useEffect(() => {
    const state = reads.current;
    const start = (current: Request) => {
      state.busy = true;
      const generation = state.generation;
      const settle = (result: Result<T>) => {
        if (generation !== state.generation) return;
        state.busy = false;
        const next = state.next;
        if (next) {
          // A newer request came meanwhile: its read is the one shown.
          state.next = null;
          start(next);
          return;
        }
        if (result.status === 'failed') console.error('A read from the core failed', result.error);
        setSettled({ request: current, result });
      };
      void knowledgeListener()
        .then(() => current.read())
        .then(
          (data) => settle({ status: 'ready', data }),
          (error: unknown) => settle({ status: 'failed', error }),
        );
    };
    if (state.read !== request.read) {
      state.generation += 1;
      state.read = request.read;
      state.busy = false;
      state.next = null;
    }
    if (state.busy) state.next = request;
    else start(request);
  }, [request]);

  useEffect(() => {
    const state = reads.current;
    return () => {
      // Gone: what is in flight is dropped, and a remount starts afresh.
      state.generation += 1;
      state.read = undefined;
      state.busy = false;
      state.next = null;
    };
  }, []);

  const current = settled?.request === request ? settled.result : undefined;
  // The same deps: a reload after a change keeps what was read, unless that failed.
  const kept =
    settled?.request.read === read && settled.result.status === 'ready'
      ? settled.result.data
      : undefined;
  return {
    status: current?.status ?? 'loading',
    data: kept,
    error: current?.status === 'failed' ? current.error : undefined,
    retry,
  };
}
