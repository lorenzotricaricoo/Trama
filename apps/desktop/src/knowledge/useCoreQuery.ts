import { useCallback, useEffect, useMemo, useReducer, useState, type DependencyList } from 'react';
import { knowledgeListenerReady } from './useKnowledgeRevision';

type Result<T> = { status: 'ready'; data: T } | { status: 'failed'; data?: T; error: unknown };

/** Reads again when a dependency changes or retry is requested. Older reads never win. */
export function useCoreQuery<T>(fn: () => Promise<T>, deps: DependencyList) {
  const [attempt, retry] = useReducer((value: number) => value + 1, 0);
  // The caller supplies the closure's complete dependency list, just as for useEffect.
  // eslint-disable-next-line react-hooks/exhaustive-deps, react-hooks/use-memo
  const read = useCallback(() => fn(), deps);
  const request = useMemo(() => ({ read, attempt }), [read, attempt]);
  const [settled, setSettled] = useState<{ request: typeof request; result: Result<T> }>();
  useEffect(() => {
    let active = true;
    void Promise.resolve(knowledgeListenerReady())
      .then(() => request.read())
      .then((data) => {
        if (active) setSettled({ request, result: { status: 'ready', data } });
      })
      .catch((error: unknown) => {
        console.error('A read from the core failed', error);
        if (active) {
          setSettled((previous) => ({
            request,
            result: { status: 'failed', error, data: previous?.result.data },
          }));
        }
      });
    return () => {
      active = false;
    };
  }, [request]);
  const result = settled?.result;
  return {
    status: settled?.request === request ? settled.result.status : ('loading' as const),
    data: result?.data,
    error: result?.status === 'failed' && settled?.request === request ? result.error : undefined,
    retry,
  };
}
