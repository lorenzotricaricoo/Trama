import { listProjects, type ProjectRow } from './api';
import { useCoreQuery, useLastRead } from './useCoreQuery';
import type { KnowledgeKind } from './useKnowledgeRevision';

/** The projects, shared by the sidebar and the screens. */
export interface Projects {
  /**
   * Null while the first read runs, and when it failed. A read again that fails keeps
   * the last list, with `failed` set.
   */
  list: ProjectRow[] | null;
  /** The last read failed: the sidebar and the Projects list say so, with *Try again*. */
  failed: boolean;
  retry: () => void;
}

/**
 * What a row reads: the project, the counts of its items, and of its sources out of the
 * trash (a source moved to the trash or back changes the `trash` kind; linking one to a
 * project changes `projects`).
 */
const PROJECT_ROWS: readonly KnowledgeKind[] = ['projects', 'items', 'trash'];

export function useProjects(): Projects {
  const query = useCoreQuery(
    () => listProjects(),
    [],
    { kinds: PROJECT_ROWS, fallback: [] },
  );
  const list = useLastRead(query, 'projects') ?? null;
  return { list, failed: query.status === 'failed', retry: query.retry };
}
