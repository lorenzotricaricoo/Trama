import { useCallback, useMemo, useRef, useState } from 'react';
import type { ShowNotice } from '../shell/Notice';
import type { Item } from './api';
import type { Composer, ComposerDraft, CuratorNotesHandle } from './CuratorNotes';
import { useChangeNotice, useUndoRedo } from './useChangeNotice';
import { useCoreQuery } from './useCoreQuery';
import type { KnowledgeKind } from './useKnowledgeRevision';

/**
 * What a project or person page shows (FE-06): its subject, items, people, sources and
 * overview. It reads again when one of them changes.
 */
export const PAGE_KINDS: readonly KnowledgeKind[] = [
  'projects',
  'items',
  'people',
  'sources',
  'pages',
];

/**
 * What the project and person pages share (FE-06): the page read through `useCoreQuery`
 * (data kept while a change is read again, failed with *Try again*), the curator notes'
 * composer, the history drawer, and the notices of a change with *Undo* and *Redo*.
 * `read` must be a stable function (a command of `api.ts`).
 */
export function useKnowledgePage<T>(
  read: (id: string) => Promise<T>,
  id: string,
  onNotice: ShowNotice,
) {
  const query = useCoreQuery(() => read(id), [read, id], { kinds: PAGE_KINDS });
  const notes = useRef<CuratorNotesHandle>(null);
  // The note being written lives here, above the page a failed read replaces: it is
  // there again after *Try again*. Another page starts with none.
  const [composer, setComposer] = useState<Composer | null>(null);
  const [composerOf, setComposerOf] = useState(id);
  if (composerOf !== id) {
    setComposerOf(id);
    setComposer(null);
  }
  const draft: ComposerDraft = useMemo(() => ({ composer, setComposer }), [composer]);
  const [history, setHistory] = useState(false);
  const announce = useChangeNotice(onNotice);
  const { undo, redo } = useUndoRedo(onNotice);
  /** Opens the notes' composer on an item of the page. */
  const noteOn = useCallback((item: Item) => {
    notes.current?.write({ kind: 'item', id: item.id, text: item.text, itemKind: item.kind });
  }, []);
  return { query, notes, draft, history, setHistory, announce, undo, redo, noteOn };
}
