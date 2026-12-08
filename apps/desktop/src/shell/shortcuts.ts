import { useEffect, useRef } from 'react';
import type { Translate } from '../i18n/catalogs';
import { onMac } from '../platform';
import { keyCombo, MODIFIER_ORDER, type Modifier } from './keyLabels';

/** Keyboard shortcuts of the shell. Labels are key names, which are not translated. */
export type ShortcutId =
  | 'commandBar'
  | 'toggleSidebar'
  | 'settings'
  | 'back'
  | 'forward'
  | 'record'
  | 'newNote'
  | 'importNotes';

interface Shortcut {
  /** Shown in hint chips. */
  label: string;
  matches: (event: KeyboardEvent) => boolean;
}

/** Keys the labels show with their macOS symbol. */
export const KEY_SYMBOLS = { return: '↵', backspace: '⌫' } as const;

/**
 * Whether the app's modifier is held: ⌘ on macOS, Ctrl elsewhere. On macOS Ctrl is left
 * alone: Ctrl+K, Ctrl+[ and the like are standard text-editing keys there.
 */
function modPressed(event: Pick<KeyboardEvent, 'metaKey' | 'ctrlKey'>): boolean {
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

/** The modifier of the app's own shortcuts: ⌘ (`Super`) on macOS, Ctrl elsewhere. */
function appModifier(): Modifier {
  return onMac() ? 'Super' : 'Control';
}

/** The label of the app's modifier with a key: `⌘↵` on macOS, `Ctrl+↵` elsewhere. */
export function modShortcut(key: string, ...more: Modifier[]): string {
  return keyCombo([appModifier(), ...more], key);
}

/** A shortcut of the shell: the app's modifier, maybe ⌥, and a key; its label follows the system. */
function shortcut(key: string, matches: Shortcut['matches'], ...more: Modifier[]): Shortcut {
  return {
    get label() {
      return modShortcut(key, ...more);
    },
    matches,
  };
}

/**
 * ⌥← and ⌥→ outside macOS, where they are Back and Forward in every browser. On macOS ⌥← moves
 * the cursor by a word, so the pair there is only ⌘[ and ⌘].
 */
function altArrow(event: KeyboardEvent, key: 'ArrowLeft' | 'ArrowRight'): boolean {
  return (
    !onMac() &&
    event.altKey &&
    !event.ctrlKey &&
    !event.metaKey &&
    !event.shiftKey &&
    event.key === key
  );
}

export const SHORTCUTS: Record<ShortcutId, Shortcut> = {
  commandBar: shortcut('K', (e) => modPressed(e) && !e.altKey && e.key.toLowerCase() === 'k'),
  toggleSidebar: shortcut(
    '\\',
    (e) => modPressed(e) && !e.altKey && (e.code === 'Backslash' || e.key === '\\'),
  ),
  settings: shortcut(',', (e) => modPressed(e) && !e.altKey && e.key === ','),
  back: shortcut(
    '[',
    // The physical key too: on some layouts (Italian) [ needs ⌥.
    (e) =>
      (modPressed(e) && !e.altKey && (e.key === '[' || e.code === 'BracketLeft')) ||
      altArrow(e, 'ArrowLeft'),
  ),
  forward: shortcut(
    ']',
    // The physical key too, as for Back: on some layouts ] needs ⌥.
    (e) =>
      (modPressed(e) && !e.altKey && (e.key === ']' || e.code === 'BracketRight')) ||
      altArrow(e, 'ArrowRight'),
  ),
  record: shortcut(
    'R',
    // The physical key: with ⌥ held, macOS turns R into another character.
    (e) => modPressed(e) && e.altKey && e.code === 'KeyR',
    'Alt',
  ),
  newNote: shortcut(
    'N',
    // ⌘N has no editing meaning in text fields, so it acts there too, the editor included.
    // The physical key too, for layouts without Latin letters (Cyrillic, Greek…), but not
    // where another Latin letter sits on it (Dvorak's B).
    (e) =>
      modPressed(e) &&
      !e.altKey &&
      !e.shiftKey &&
      (e.key.toLowerCase() === 'n' || (e.code === 'KeyN' && !/^[a-z]$/i.test(e.key))),
  ),
  importNotes: shortcut(
    'O',
    // Like ⌘N: no editing meaning in text fields, and the physical key on non-Latin layouts.
    (e) =>
      modPressed(e) &&
      !e.altKey &&
      !e.shiftKey &&
      (e.key.toLowerCase() === 'o' || (e.code === 'KeyO' && !/^[a-z]$/i.test(e.key))),
  ),
};

/** Text fields where ⌘[ and ⌘] keep their editing meaning (indenting). */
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
      if ((id === 'back' || id === 'forward') && isTextField(event.target)) return;
      event.preventDefault();
      current[id]();
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, []);
}

/** Whether each modifier of a stored shortcut is held in a key event. */
const PRESSED: Record<Modifier, (e: KeyboardEvent) => boolean> = {
  Control: (e) => e.ctrlKey,
  Alt: (e) => e.altKey,
  Shift: (e) => e.shiftKey,
  Super: (e) => e.metaKey,
};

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
  const modifiers = MODIFIER_ORDER.filter((m) => PRESSED[m](event));
  return [...modifiers, code].join('+');
}

/** A stored shortcut as the keys of this system name it: ⌥⌘R on macOS, Ctrl+Alt+R elsewhere. */
export function formatShortcut(shortcut: string, t: Translate): string {
  const parts = shortcut.split('+');
  const key = parts.pop() ?? '';
  const modifiers = MODIFIER_ORDER.filter((m) => parts.includes(m));
  const label =
    key.match(/^Key([A-Z])$/)?.[1] ??
    key.match(/^Digit([0-9])$/)?.[1] ??
    PUNCTUATION[key] ??
    (key === 'Space' ? t('settings-key-space') : key);
  return keyCombo(modifiers, label);
}
