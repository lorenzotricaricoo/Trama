import { isTauri } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { useSyncExternalStore } from 'react';

/** The read models a `knowledge` event names (see `docs/architecture/data-model.md`). */
export type KnowledgeKind =
  'sources' | 'items' | 'people' | 'projects' | 'pages' | 'doubts' | 'trash';

interface KnowledgeEvent {
  revision: number;
  kinds: KnowledgeKind[];
}

const listeners = new Set<() => void>();
const revisions = new Map<KnowledgeKind, number>();
let pending: Promise<() => void> | undefined;

/**
 * Starts listening for `knowledge` events, once for the whole window, and resolves when
 * the listener is in place. A read that waits for it can't miss a commit made between
 * the read and the listener.
 */
export function knowledgeListener(): Promise<unknown> {
  if (!pending && isTauri()) {
    pending = listen<KnowledgeEvent>('knowledge', ({ payload }) => {
      for (const kind of payload.kinds) {
        revisions.set(kind, Math.max(revisions.get(kind) ?? 0, payload.revision));
      }
      for (const listener of listeners) listener();
    }).catch((error: unknown) => {
      console.error('Cannot listen for knowledge changes', error);
      return () => {};
    });
  }
  return pending ?? Promise.resolve();
}

function subscribe(update: () => void) {
  listeners.add(update);
  void knowledgeListener();
  return () => {
    listeners.delete(update);
    if (listeners.size === 0) {
      void pending?.then((stop) => stop());
      pending = undefined;
      revisions.clear();
    }
  };
}

/**
 * The latest revision of the knowledge among `kinds` (all of them when omitted): it
 * changes when one of them changes. Screens read through `useCoreQuery`, which uses it;
 * this is for what must react to a change without reading.
 */
export function useKnowledgeRevision(kinds?: readonly KnowledgeKind[]): number {
  return useSyncExternalStore(subscribe, () =>
    Math.max(0, ...(kinds ? kinds.map((kind) => revisions.get(kind) ?? 0) : revisions.values())),
  );
}
