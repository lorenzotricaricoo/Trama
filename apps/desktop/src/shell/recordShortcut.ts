import { isTauri } from '@tauri-apps/api/core';
import { useSyncExternalStore } from 'react';
import { commands } from '../bindings';
import { useI18n } from '../i18n/I18nProvider';
import { formatShortcut, SHORTCUTS } from './shortcuts';

/**
 * The global shortcut that starts and stops a recording, as the core stores it
 * (`Alt+Super+KeyR`), for the hints that name it. `undefined` until it is read: the hints
 * then show the default one. An empty string is no shortcut at all.
 */
let current: string | undefined;
const listeners = new Set<() => void>();

/** Shows the shortcut at once, for Settings when the user changes it. */
export function setRecordShortcut(shortcut: string) {
  if (shortcut === current) return;
  current = shortcut;
  for (const listener of listeners) listener();
}

/**
 * Reads the shortcut saved in the core, before the first render and again when a window
 * comes back to the front (another window may have changed it). A failure keeps what is shown.
 */
export async function loadRecordShortcut(): Promise<void> {
  if (!isTauri()) return;
  try {
    const saved = await commands.appSettings();
    setRecordShortcut(saved.globalShortcut);
  } catch (error) {
    console.error('Cannot read the recording shortcut', error);
  }
}

function subscribe(onChange: () => void) {
  listeners.add(onChange);
  return () => listeners.delete(onChange);
}

/** Forgets the shortcut, for tests. */
export function resetRecordShortcut() {
  current = undefined;
  for (const listener of listeners) listener();
}

/** The hint of the recording shortcut as the user set it, or `null` when there is none. */
export function useRecordShortcutLabel(): string | null {
  const { t } = useI18n();
  const stored = useSyncExternalStore(subscribe, () => current);
  if (stored === undefined) return SHORTCUTS.record.label;
  return stored === '' ? null : formatShortcut(stored, t);
}
