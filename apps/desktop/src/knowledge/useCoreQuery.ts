import { useCallback, useEffect, useMemo, useReducer, useState, type DependencyList } from 'react';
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

/**
 * Reads from the core with `fn`, and again when `deps` change, when the knowledge of
 * `kinds` changes (the `knowledge` event), or on `retry`. The first read waits for the
 * event listener, so no change falls between them. Older reads never win.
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
  const [settled, setSettled] = useState<{ request: typeof request; result: Result<T> }>();
  useEffect(() => {
    let active = true;
    void knowledgeListener()
      .then(() => request.read())
      .then((data) => {
        if (active) setSettled({ request, result: { status: 'ready', data } });
      })
      .catch((error: unknown) => {
        if (!active) return;
        console.error('A read from the core failed', error);
        setSettled({ request, result: { status: 'failed', error } });
      });
    return () => {
      active = false;
    };
  }, [request]);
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
