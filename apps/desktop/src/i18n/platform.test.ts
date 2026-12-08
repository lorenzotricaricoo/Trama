import { afterEach, describe, expect, it } from 'vitest';
import baselineJson from '../../../../locales/macos-baseline.json?raw';
import { platformKeys } from '../shell/keyLabels';
import { createBundle, createTranslate, SUPPORTED_LOCALES, type Locale } from './catalogs';

/** The messages that name the Mac, with what they said on the Mac before the other systems. */
type Baseline = Record<
  string,
  Record<string, { args: Record<string, string | number>; text: string }[]>
>;
const baseline = JSON.parse(baselineJson) as Baseline;

function system(platform: string) {
  Object.defineProperty(navigator, 'platform', { configurable: true, value: platform });
}

function translate(locale: Locale) {
  return createTranslate(createBundle(locale));
}

afterEach(() => system('MacIntel'));

describe('$platform', () => {
  it('is the system of the window, for every message', () => {
    system('MacIntel');
    expect(platformKeys().platform).toBe('macos');
    system('Win32');
    expect(platformKeys().platform).toBe('windows');
    system('Linux x86_64');
    expect(platformKeys().platform).toBe('linux');
  });
});

describe('the wording of the Mac', () => {
  it.each(SUPPORTED_LOCALES)('is what it was before the other systems (%s)', (locale) => {
    system('MacIntel');
    const t = translate(locale);
    const pinned = Object.entries(baseline[locale] ?? {});
    expect(pinned.length).toBeGreaterThan(40);
    for (const [id, cases] of pinned) {
      for (const { args, text } of cases) {
        expect(t(id, args), id).toBe(text);
      }
    }
  });

  it('is also what Linux reads, until it has words of its own', () => {
    system('Linux x86_64');
    const t = translate('en');
    expect(t('settings-library-reveal')).toBe('Show in Finder');
  });
});

describe('the wording of Windows', () => {
  it('names the Credential Manager, the File Explorer and the Recycle Bin', () => {
    system('Win32');
    const en = translate('en');
    expect(en('settings-key-stored')).toBe('Key in the Credential Manager');
    expect(en('provider-error-keychain')).toContain('Windows Credential Manager');
    expect(en('settings-library-reveal')).toBe('Show in File Explorer');
    expect(en('settings-delete-confirm')).toBe('Move to Recycle Bin');
    const it = translate('it');
    expect(it('settings-key-stored')).toBe('Chiave in Gestione credenziali');
    expect(it('settings-library-reveal')).toBe('Mostra in Esplora file');
    // The Italian name is the same on both systems.
    expect(it('settings-delete-confirm')).toBe('Sposta nel Cestino');
  });

  it('says the computer where the Mac was named', () => {
    system('Win32');
    expect(translate('en')('onboarding-welcome-local')).toBe('Transcribed on this computer');
    expect(translate('it')('onboarding-welcome-local')).toBe('Trascritto su questo computer');
  });

  it('points to the Settings app and the notification area', () => {
    system('Win32');
    const en = translate('en');
    expect(en('onboarding-mic-denied')).toContain('Settings › Privacy & security › Microphone');
    expect(en('onboarding-open-settings')).toBe('Open Settings');
    expect(en('onboarding-step-everyday')).toBe('Notification area');
    expect(translate('it')('onboarding-step-everyday')).toBe('Area di notifica');
  });

  it('asks for no permission for system audio, and leaves out the Mac keys', () => {
    system('Win32');
    const en = translate('en');
    expect(en('onboarding-system-desc')).toContain('Windows asks for no permission');
    expect(en('onboarding-permissions-desc')).not.toContain('macOS');
    expect(en('onboarding-everyday-desc')).not.toContain('⌘');
    expect(translate('it')('onboarding-everyday-desc')).not.toContain('⌘');
  });

  it('names nothing of the Mac in any message that was branched', () => {
    system('Win32');
    const words =
      /Mac|macOS|Finder|Keychain|Portachiavi|System Settings|Impostazioni di Sistema|menu bar|barra dei menu|⌘|⌥/;
    for (const locale of SUPPORTED_LOCALES) {
      const t = translate(locale);
      for (const [id, cases] of Object.entries(baseline[locale] ?? {})) {
        for (const { args } of cases) {
          expect(t(id, args), `${locale}/${id}`).not.toMatch(words);
        }
      }
    }
  });
});
