import { useReducedMotionConfig } from 'motion/react';
import { useEffect } from 'react';

/** How long an item found by the command bar stays highlighted. */
export const ITEM_FOCUS_MS = 2400;

/**
 * Brings the row of an item (`data-item`) into view once the page has loaded, highlights it
 * for a moment and moves the focus there, so VoiceOver reads it next.
 */
export function useItemFocus(itemId: string | undefined, ready: boolean) {
  const reduced = useReducedMotionConfig() ?? false;
  useEffect(() => {
    if (!itemId || !ready) return;
    const row = document.querySelector<HTMLElement>(`[data-item="${itemId}"]`);
    if (!row) return;
    row.scrollIntoView?.({ block: 'center', behavior: reduced ? 'auto' : 'smooth' });
    row.tabIndex = -1;
    row.focus({ preventScroll: true });
    row.setAttribute('data-found', '');
    const timer = window.setTimeout(() => row.removeAttribute('data-found'), ITEM_FOCUS_MS);
    return () => {
      window.clearTimeout(timer);
      row.removeAttribute('data-found');
    };
  }, [itemId, ready, reduced]);
}
