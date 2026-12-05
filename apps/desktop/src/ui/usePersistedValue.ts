import { useCallback, useState } from 'react';

/**
 * A generic persisted value: reads a value from localStorage once on mount
 * (wrapped in try/catch), holds it in React state, and writes it through to
 * localStorage whenever it is set.
 *
 * - `parse` converts the raw stored string (or null) into `T`. It may throw
 *   (e.g. for malformed/empty input); in that case `fallback` is used.
 * - `serialize` converts a value back into the string persisted to localStorage.
 * - `fallback` is used when storage is unavailable or `parse` throws.
 */
export function usePersistedValue<T>(
  key: string,
  parse: (raw: string | null) => T,
  serialize: (value: T) => string,
  fallback: T | (() => T),
): [T, (next: T) => void] {
  const [value, setValue] = useState<T>(() => {
    let raw: string | null = null;
    try {
      raw = localStorage.getItem(key);
    } catch {
      // Storage unavailable: leave raw as null and let parse/fallback decide.
    }
    try {
      return parse(raw);
    } catch {
      // raw was missing or unparseable: fall back to the default.
      return typeof fallback === 'function' ? (fallback as () => T)() : fallback;
    }
  });

  const set = useCallback(
    (next: T) => {
      setValue(next);
      try {
        localStorage.setItem(key, serialize(next));
      } catch {
        // Storage unavailable: the value persists in memory for this session only.
      }
    },
    [key, serialize],
  );

  return [value, set];
}
