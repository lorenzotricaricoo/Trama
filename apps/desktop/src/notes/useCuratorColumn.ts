import { useCallback, useState } from 'react';

const KEY = 'trama.note.curator';

/** Below this window width the column starts closed, so the editor keeps its room. */
const WIDE = 1000;

function load(): boolean {
  try {
    const stored = localStorage.getItem(KEY);
    if (stored === 'open') return true;
    if (stored === 'closed') return false;
  } catch {
    // Storage unavailable: decide from the window.
  }
  return typeof window === 'undefined' || window.innerWidth >= WIDE;
}

function save(open: boolean) {
  try {
    localStorage.setItem(KEY, open ? 'open' : 'closed');
  } catch {
    // Storage unavailable: the column opens as the window allows next time.
  }
}

/**
 * Whether the note page shows the curator's column beside the editor. The user's choice is
 * remembered across notes and launches; until they make one, it opens in a wide window.
 */
export function useCuratorColumn(): [boolean, (open: boolean) => void] {
  const [open, setOpen] = useState(load);
  const change = useCallback((next: boolean) => {
    save(next);
    setOpen(next);
  }, []);
  return [open, change];
}
