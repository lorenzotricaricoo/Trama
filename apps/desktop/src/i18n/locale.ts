import { isTauri } from '@tauri-apps/api/core';
import { commands } from '../bindings';

/**
 * Locales to negotiate. Inside the app the core decides (system language or the
 * TRAMA_LOCALE override), so the native menus and the interface agree; in a plain
 * browser the browser's languages are used.
 */
export async function requestedLocales(): Promise<string[]> {
  if (isTauri()) {
    try {
      return [await commands.appLocale()];
    } catch (error) {
      console.error('Cannot read the app locale, using the browser languages', error);
    }
  }
  return [...navigator.languages];
}
