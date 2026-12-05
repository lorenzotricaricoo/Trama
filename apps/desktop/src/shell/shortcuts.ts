import { useEffect, useRef } from 'react';
import type { Translate } from '../i18n/catalogs';

/** Keyboard shortcuts of the shell. Labels use the macOS symbols, which are not translated. */
export type ShortcutId =
  'commandBar' | 'toggleSidebar' | 'settings' | 'back' | 'record' | 'newNote' | 'importNotes';

interface Shortcut {
  /** Shown in hint chips. */
  label: string;
  matches: (event: KeyboardEvent) => boolean;
}

/** Whether the app runs on macOS, where the shortcuts use ⌘. */
export function onMac(): boolean {
  return /Mac/.test(navigator.platform) || /Mac OS X/.test(navigator.userAgent);
}

/** Keys the labels show with their macOS symbol. */
export const KEY_SYMBOLS = { return: '↵', backspace: '⌫' } as const;

/**
 * Whether the app's modifier is held: ⌘ on macOS, Ctrl elsewhere. On macOS Ctrl is left
 * alone: Ctrl+K, Ctrl+[ and the like are standard text-editing keys there.
 */
export function modPressed(event: Pick<KeyboardEvent, 'metaKey' | 'ctrlKey'>): boolean {
  return onMac() ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey;
}

/**
 * Whether ↵ submits a form rather than starting a line or choosing a row: ⌘ or Ctrl held,
 * on every system. Looser than {@link modPressed}, which the app's own shortcuts use.
 */
export function submitPressed(event: Pick<KeyboardEvent, 'key' | 'metaKey' | 'ctrlKey'>) {
  return event.key === 'Enter' && (event.metaKey || event.ctrlKey);
}

/** Whether ⌘, Ctrl or ⌥ is held: the key is not one of a screen's single-key shortcuts. */
export function modifierHeld(event: Pick<KeyboardEvent, 'metaKey' | 'ctrlKey' | 'altKey'>) {
  return event.metaKey || event.ctrlKey || event.altKey;
}

/** The label of the app's modifier with a key: `⌘↵` on macOS, `Ctrl ↵` elsewhere. */
export function modShortcut(key: string): string {
  return onMac() ? `⌘${key}` : `Ctrl ${key}`;
}

export const SHORTCUTS: Record<ShortcutId, Shortcut> = {
  commandBar: {
    label: '⌘K',
    matches: (e) => modPressed(e) && !e.altKey && e.key.toLowerCase() === 'k',
  },
  toggleSidebar: {
    label: '⌘\\',
    matches: (e) => modPressed(e) && !e.altKey && (e.code === 'Backslash' || e.key === '\\'),
  },
  settings: {
    label: '⌘,',
    matches: (e) => modPressed(e) && !e.altKey && e.key === ',',
  },
  back: {
    label: '⌘[',
    // The physical key too: on some layouts (Italian) [ needs ⌥.
    matches: (e) => modPressed(e) && !e.altKey && (e.key === '[' || e.code === 'BracketLeft'),
  },
  record: {
    label: '⌥⌘R',
    // The physical key: with ⌥ held, macOS turns R into another character.
    matches: (e) => modPressed(e) && e.altKey && e.code === 'KeyR',
  },
  newNote: {
    label: '⌘N',
    // ⌘N has no editing meaning in text fields, so it acts there too, the editor included.
    // The physical key too, for layouts without Latin letters (Cyrillic, Greek…), but not
    // where another Latin letter sits on it (Dvorak's B).
    matches: (e) =>
      modPressed(e) &&
      !e.altKey &&
      !e.shiftKey &&
      (e.key.toLowerCase() === 'n' || (e.code === 'KeyN' && !/^[a-z]$/i.test(e.key))),
  },
  importNotes: {
    label: '⌘O',
    // Like ⌘N: no editing meaning in text fields, and the physical key on non-Latin layouts.
    matches: (e) =>
      modPressed(e) &&
      !e.altKey &&
      !e.shiftKey &&
      (e.key.toLowerCase() === 'o' || (e.code === 'KeyO' && !/^[a-z]$/i.test(e.key))),
  },
};

/** Text fields where ⌘[ keeps its editing meaning. */
function isTextField(target: EventTarget | null): boolean {
  return (
    target instanceof HTMLElement &&
    (target.isContentEditable || target.tagName === 'INPUT' || target.tagName === 'TEXTAREA')
  );
}

/**
 * Runs the handler of a shell shortcut pressed anywhere in the window. Only the shortcuts in
 * `enabled` act (all by default); the others are left to the page. `onKey` hears every shell
 * shortcut pressed, whether it acts or not (held down, in a text field, not enabled), so the
 * native menu item with the same shortcut can be told apart (see `actions.ts`).
 */
export function useShortcuts(
  handlers: Record<ShortcutId, () => void>,
  enabled?: readonly ShortcutId[],
  onKey?: (id: ShortcutId) => void,
) {
  // The latest values, so the listener is added once.
  const latest = useRef({ handlers, enabled, onKey });
  useEffect(() => {
    latest.current = { handlers, enabled, onKey };
  });

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      const id = (Object.keys(SHORTCUTS) as ShortcutId[]).find((key) =>
        SHORTCUTS[key].matches(event),
      );
      if (id === undefined) return;
      const { handlers: current, enabled: allowed, onKey: heard } = latest.current;
      heard?.(id);
      // Keys pressed while composing (accents, IME) belong to the text being typed.
      if (event.defaultPrevented || event.repeat || event.isComposing) return;
      if (allowed && !allowed.includes(id)) return;
      if (id === 'back' && isTextField(event.target)) return;
      event.preventDefault();
      current[id]();
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, []);
}

/** Modifiers of a stored shortcut, in order, with their macOS symbols. */
const MODIFIERS = [
  { name: 'Control', symbol: '⌃', pressed: (e: KeyboardEvent) => e.ctrlKey },
  { name: 'Alt', symbol: '⌥', pressed: (e: KeyboardEvent) => e.altKey },
  { name: 'Shift', symbol: '⇧', pressed: (e: KeyboardEvent) => e.shiftKey },
  { name: 'Super', symbol: '⌘', pressed: (e: KeyboardEvent) => e.metaKey },
] as const;

const PUNCTUATION: Record<string, string> = {
  Minus: '-',
  Equal: '=',
  BracketLeft: '[',
  BracketRight: ']',
  Backslash: '\\',
  Semicolon: ';',
  Quote: "'",
  Comma: ',',
  Period: '.',
  Slash: '/',
  Backquote: '`',
};

/** The shortcut of a key event as the core stores it (`Alt+Super+KeyR`), or `null` for a lone modifier. */
export function shortcutFromEvent(event: KeyboardEvent): string | null {
  const code = event.code;
  const isKey =
    /^Key[A-Z]$/.test(code) ||
    /^Digit[0-9]$/.test(code) ||
    /^F([1-9]|1[0-9]|20)$/.test(code) ||
    code === 'Space' ||
    code in PUNCTUATION;
  if (!isKey) return null;
  const modifiers = MODIFIERS.filter((m) => m.pressed(event)).map((m) => m.name);
  return [...modifiers, code].join('+');
}

/** A stored shortcut written with the macOS symbols, for example ⌥⌘R. */
export function formatShortcut(shortcut: string, t: Translate): string {
  const parts = shortcut.split('+');
  const key = parts.pop() ?? '';
  const symbols = MODIFIERS.filter((m) => parts.includes(m.name)).map((m) => m.symbol);
  const label =
    key.match(/^Key([A-Z])$/)?.[1] ??
    key.match(/^Digit([0-9])$/)?.[1] ??
    PUNCTUATION[key] ??
    (key === 'Space' ? t('settings-key-space') : key);
  return [...symbols, label].join('');
}
