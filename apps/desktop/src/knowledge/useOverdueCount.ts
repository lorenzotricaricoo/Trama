import { useLocalDay } from '../i18n/dates';
import { listActions } from './api';
import { isOverdue } from './due';
import { useCoreQuery, useLastRead } from './useCoreQuery';
import type { KnowledgeKind } from './useKnowledgeRevision';

/** What the user's actions show: their items, and the projects and sources they cite. */
export const ACTION_KINDS: readonly KnowledgeKind[] = ['items', 'projects', 'people', 'sources'];

/**
 * How many of the user's open actions are past their date, for the sidebar (#377): the
 * confident ones, as Home counts. Read again when the actions change and at midnight;
 * undefined until it is read, and a read again that fails keeps the last count.
 */
export function useOverdueCount(): number | undefined {
  const query = useCoreQuery(() => listActions({ kind: 'mine' }, false), [], {
    kinds: ACTION_KINDS,
    fallback: null,
  });
  const today = useLocalDay();
  const view = useLastRead(query, 'mine');
  if (view === undefined) return undefined;
  if (view === null) return 0;
  return view.actions.filter((action) => action.confident && isOverdue(action, today)).length;
}
