import { useCallback, useState } from 'react';

/**
 * The rows of a list whose request is in flight, each on its own: a row stays busy until
 * its own request ends, whatever happens to the others meanwhile.
 */
export function useBusyRows() {
  const [busy, setBusy] = useState<ReadonlySet<string>>(() => new Set());
  const run = useCallback((id: string, work: () => Promise<unknown>) => {
    setBusy((current) => new Set(current).add(id));
    void work().finally(() =>
      setBusy((current) => {
        const next = new Set(current);
        next.delete(id);
        return next;
      }),
    );
  }, []);
  return { busy, run };
}
