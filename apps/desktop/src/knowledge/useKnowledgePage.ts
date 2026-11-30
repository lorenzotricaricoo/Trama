import { isTauri } from '@tauri-apps/api/core';
import { useCoreQuery } from './useCoreQuery';
import { useKnowledgeRevision } from './useKnowledgeRevision';

/** A page includes linked people, projects, items, sources, and generated text. */
export function useKnowledgePage<T>(
  id: string,
  revision: number,
  load: (id: string) => Promise<T>,
) {
  const changed = useKnowledgeRevision();
  return useCoreQuery(
    async () => (isTauri() ? load(id) : undefined),
    [id, revision, changed, load],
  );
}
