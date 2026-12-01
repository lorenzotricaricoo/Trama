import { isTauri } from '@tauri-apps/api/core';
import { useCoreQuery, useLastRead } from '../knowledge/useCoreQuery';
import type { KnowledgeKind } from '../knowledge/useKnowledgeRevision';
import { doubtCount } from './api';

const DOUBTS: readonly KnowledgeKind[] = ['doubts'];

/**
 * How many doubts are waiting, open or skipped, for the sidebar: read again when the
 * doubts change (the curator asks one, an answer, a skip). Undefined until it is read; a
 * read again that fails keeps the last count rather than saying there are none.
 */
export function useDoubtCount(): number | undefined {
  const query = useCoreQuery(() => (isTauri() ? doubtCount() : Promise.resolve(0)), [], {
    kinds: DOUBTS,
  });
  return useLastRead(query, 'doubts');
}
