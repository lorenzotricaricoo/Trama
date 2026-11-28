import { isTauri } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { useCallback, useEffect, useState } from 'react';
import { DOUBTS_EVENT, doubtCount } from './api';

export interface DoubtCount {
  /** Doubts waiting, open or skipped. */
  count: number;
  /** Reads the count again, after an answer. */
  refresh: () => void;
}

/**
 * How many doubts are waiting, for the sidebar: read at start, again when the curator
 * asks new ones (the core sends the count), and when the Doubts screen asks.
 */
export function useDoubtCount(): DoubtCount {
  const [count, setCount] = useState(0);

  const refresh = useCallback(() => {
    if (!isTauri()) return;
    doubtCount()
      .then(setCount)
      .catch((error: unknown) => {
        console.error('Cannot count the doubts', error);
      });
  }, []);

  useEffect(() => {
    if (!isTauri()) return;
    const unlisten = listen<number>(DOUBTS_EVENT, (event) => {
      setCount(event.payload);
    });
    void unlisten.then(refresh);
    return () => {
      void unlisten.then((stop) => {
        stop();
      });
    };
  }, [refresh]);

  return { count, refresh };
}
