import { isTauri } from '@tauri-apps/api/core';
import { useCoreQuery } from '../knowledge/useCoreQuery';
import type { KnowledgeKind } from '../knowledge/useKnowledgeRevision';
import { doubtCount } from './api';

const DOUBTS: readonly KnowledgeKind[] = ['doubts'];

/**
 * How many doubts are waiting, open or skipped, for the sidebar and Home: read again when
 * the doubts change (the curator asks one, an answer, a skip). Zero until it is read; a
 * count that can't be read shows none.
 */
export function useDoubtCount(): number {
  const query = useCoreQuery(() => (isTauri() ? doubtCount() : Promise.resolve(0)), [], {
    kinds: DOUBTS,
  });
  return query.data ?? 0;
}
