import { describe, expect, it } from 'vitest';
import { createBundle, createTranslate } from '../i18n/catalogs';
import { formatShortcut, modShortcut, SHORTCUTS, type ShortcutId } from './shortcuts';

const t = createTranslate(createBundle('en'));
const italian = createTranslate(createBundle('it'));

function system(platform: string) {
  Object.defineProperty(navigator, 'platform', { configurable: true, value: platform });
}

const LABELS: Record<ShortcutId, { macos: string; windows: string }> = {
  commandBar: { macos: '⌘K', windows: 'Ctrl+K' },
  toggleSidebar: { macos: '⌘\\', windows: 'Ctrl+\\' },
  settings: { macos: '⌘,', windows: 'Ctrl+,' },
  back: { macos: '⌘[', windows: 'Ctrl+[' },
  forward: { macos: '⌘]', windows: 'Ctrl+]' },
  record: { macos: '⌥⌘R', windows: 'Ctrl+Alt+R' },
  newNote: { macos: '⌘N', windows: 'Ctrl+N' },
  importNotes: { macos: '⌘O', windows: 'Ctrl+O' },
};

describe('shortcut labels', () => {
  it('write every shortcut with the symbols of macOS', () => {
    system('MacIntel');
    for (const id of Object.keys(LABELS) as ShortcutId[]) {
      expect(SHORTCUTS[id].label, id).toBe(LABELS[id].macos);
    }
    expect(modShortcut('↵')).toBe('⌘↵');
    expect(modShortcut('B')).toBe('⌘B');
  });

  it('write every shortcut with the key names of Windows', () => {
    system('Win32');
    for (const id of Object.keys(LABELS) as ShortcutId[]) {
      expect(SHORTCUTS[id].label, id).toBe(LABELS[id].windows);
    }
    expect(modShortcut('↵')).toBe('Ctrl+↵');
    expect(modShortcut('I')).toBe('Ctrl+I');
  });

  it('follow the platform when it changes', () => {
    system('Win32');
    expect(SHORTCUTS.commandBar.label).toBe('Ctrl+K');
    system('MacIntel');
    expect(SHORTCUTS.commandBar.label).toBe('⌘K');
  });
});

describe('stored shortcuts', () => {
  it('are written with the symbols on macOS', () => {
    system('MacIntel');
    expect(formatShortcut('Alt+Super+KeyR', t)).toBe('⌥⌘R');
    expect(formatShortcut('Control+Alt+KeyR', t)).toBe('⌃⌥R');
    expect(formatShortcut('Control+Alt+Shift+Super+F5', t)).toBe('⌃⌥⇧⌘F5');
  });

  it('are written with key names on Windows, the Super key being Win', () => {
    system('Win32');
    expect(formatShortcut('Control+Alt+KeyR', t)).toBe('Ctrl+Alt+R');
    expect(formatShortcut('Alt+Super+KeyR', t)).toBe('Alt+Win+R');
    expect(formatShortcut('Control+Shift+Digit1', t)).toBe('Ctrl+Shift+1');
    expect(formatShortcut('Super+Space', t)).toBe('Win+Space');
    expect(formatShortcut('Control+Slash', t)).toBe('Ctrl+/');
  });
});

describe('hints in the catalogs', () => {
  it('name the keys of macOS', () => {
    system('MacIntel');
    expect(t('settings-shortcut-recording')).toContain('at least ⌘, ⌥ or ⌃.');
    expect(t('settings-error-invalid-shortcut')).toBe(
      'Use a key with at least ⌘, ⌥ or ⌃, for example ⌥⌘R.',
    );
  });

  it('name the keys of Windows, in both languages', () => {
    system('Win32');
    expect(t('settings-shortcut-recording')).toContain('at least Win, Alt or Ctrl.');
    expect(t('settings-error-invalid-shortcut')).toContain('for example Ctrl+Alt+R.');
    expect(t('settings-error-shortcut-reserved')).toContain('with Alt or Ctrl.');
    expect(italian('settings-error-invalid-shortcut')).toBe(
      'Usa un tasto con almeno Win, Alt o Ctrl, per esempio Ctrl+Alt+R.',
    );
  });
});
