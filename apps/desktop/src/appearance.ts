import { isTauri } from '@tauri-apps/api/core';
import { useSyncExternalStore } from 'react';
import { commands, type Accent, type Theme } from './bindings';
import { allValues } from './lib/values';

export type { Accent, Theme } from './bindings';

/** Themes of Settings › General; `system` follows macOS. */
export const THEMES = allValues<Theme>()(['system', 'light', 'dark']);

/** Accents of the visual direction (`.acc-<name>` in docs/design/tokens.css). */
export const ACCENTS = allValues<Accent>()([
  'lime',
  'blue',
  'purple',
  'pink',
  'red',
  'orange',
  'yellow',
  'green',
  'graphite',
]);

export interface Appearance {
  theme: Theme;
  accent: Accent;
  /** Opaque window even when macOS keeps transparency on. */
  reduceTransparency: boolean;
  /** No transitions even when macOS keeps motion on. */
  reduceMotion: boolean;
}

const DEFAULT: Appearance = {
  theme: 'system',
  accent: 'lime',
  reduceTransparency: false,
  reduceMotion: false,
};

let current: Appearance = DEFAULT;
const listeners = new Set<() => void>();

function isTheme(value: unknown): value is Theme {
  return (THEMES as readonly unknown[]).includes(value);
}

function isAccent(value: unknown): value is Accent {
  return (ACCENTS as readonly unknown[]).includes(value);
}

/** Puts the accent class on <html>, where the theme classes are, replacing the old one. */
function applyAccent(accent: Accent) {
  const root = document.documentElement;
  for (const name of ACCENTS) root.classList.remove(`acc-${name}`);
  root.classList.add(`acc-${accent}`);
}

function publish(next: Appearance) {
  current = next;
  applyAccent(next.accent);
  for (const listener of listeners) listener();
}

/** Shows a change at once; the caller saves it in the core. */
export function setAppearance(change: Partial<Appearance>) {
  publish({ ...current, ...change });
}

/** The appearance shown now, for undoing a change that could not be saved. */
export function currentAppearance(): Appearance {
  return current;
}

/** Reads the saved appearance before the first render, so the window opens with it. */
export async function loadAppearance(): Promise<void> {
  if (!isTauri()) {
    publish(DEFAULT);
    return;
  }
  try {
    // Checked again here: a value the core no longer knows must not reach the classes.
    const saved = await commands.appSettings();
    publish({
      theme: isTheme(saved.theme) ? saved.theme : DEFAULT.theme,
      accent: isAccent(saved.accent) ? saved.accent : DEFAULT.accent,
      reduceTransparency: saved.reduceTransparency === true,
      reduceMotion: saved.reduceMotion === true,
    });
  } catch (error) {
    console.error('Cannot read the appearance, using the defaults', error);
    publish(DEFAULT);
  }
}

function subscribe(onChange: () => void) {
  listeners.add(onChange);
  return () => listeners.delete(onChange);
}

/** The appearance chosen in Settings. */
export function useAppearance(): Appearance {
  return useSyncExternalStore(subscribe, () => current);
}
