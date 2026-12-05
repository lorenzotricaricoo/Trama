import { usePersistedValue } from '../ui/usePersistedValue';

const KEY = 'trama.note.curator';

/** Below this window width the column starts closed, so the editor keeps its room. */
const WIDE = 1000;

/**
 * Whether the note page shows the curator's column beside the editor. The user's choice is
 * remembered across notes and launches; until they make one, it opens in a wide window.
 */
export function useCuratorColumn(): [boolean, (open: boolean) => void] {
  return usePersistedValue<boolean>(
    KEY,
    (raw) => {
      if (raw === 'open') return true;
      if (raw === 'closed') return false;
      return typeof window === 'undefined' || window.innerWidth >= WIDE;
    },
    (open) => (open ? 'open' : 'closed'),
    () => typeof window === 'undefined' || window.innerWidth >= WIDE,
  );
}
