import { useCallback, useState } from 'react';

/** What the pages remember while the app runs, by key; nothing is written to disk. */
const memory = new Map<string, unknown>();

/**
 * A value of a page kept while the app runs (#356): which tiles of a project are folded,
 * which of its actions are shown. Leaving the page and coming back finds it as it was; the
 * next start of the app starts afresh. Another `key` reads its own value.
 */
export function useRemembered<T>(key: string, initial: T): [T, (next: T) => void] {
  const recall = (of: string) => (memory.has(of) ? (memory.get(of) as T) : initial);
  const [state, setState] = useState(() => ({ key, value: recall(key) }));
  let value = state.value;
  if (state.key !== key) {
    value = recall(key);
    setState({ key, value });
  }
  const remember = useCallback(
    (next: T) => {
      memory.set(key, next);
      setState({ key, value: next });
    },
    [key],
  );
  return [value, remember];
}

/** Forgets every remembered value: each test starts as the app does. */
export function forgetRemembered() {
  memory.clear();
}
