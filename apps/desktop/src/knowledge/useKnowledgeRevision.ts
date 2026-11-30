import { isTauri } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { useSyncExternalStore } from 'react';

export type KnowledgeKind =
  'sources' | 'items' | 'people' | 'projects' | 'pages' | 'doubts' | 'trash';

interface KnowledgeEvent {
  revision: number;
  kinds: KnowledgeKind[];
}

const listeners = new Set<() => void>();
const revisions = new Map<KnowledgeKind, number>();
let pending: Promise<() => void> | undefined;

function subscribe(update: () => void) {
  listeners.add(update);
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
  return () => {
    listeners.delete(update);
    if (listeners.size === 0) {
      void pending?.then((stop) => stop());
      pending = undefined;
      revisions.clear();
    }
  };
}

/** Initial reads wait for the event subscription so a commit cannot fall between them. */
export function knowledgeListenerReady() {
  return pending;
}

export function useKnowledgeRevision(kinds?: readonly KnowledgeKind[]): number {
  return useSyncExternalStore(subscribe, () =>
    Math.max(0, ...(kinds ? kinds.map((kind) => revisions.get(kind) ?? 0) : revisions.values())),
  );
}
