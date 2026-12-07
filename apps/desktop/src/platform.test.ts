import { afterEach, describe, expect, it } from 'vitest';
import { applyPlatform, onMac, platform } from './platform';

const userAgent = navigator.userAgent;

function system(platformName: string, agent = userAgent) {
  Object.defineProperty(navigator, 'platform', { configurable: true, value: platformName });
  Object.defineProperty(navigator, 'userAgent', { configurable: true, value: agent });
}

afterEach(() => {
  delete document.documentElement.dataset.platform;
  Object.defineProperty(navigator, 'userAgent', { configurable: true, value: userAgent });
});

describe('platform', () => {
  it('tells macOS, Windows and Linux', () => {
    system('MacIntel');
    expect([platform(), onMac()]).toEqual(['macos', true]);
    system('Win32');
    expect([platform(), onMac()]).toEqual(['windows', false]);
    system('Linux x86_64', 'Mozilla/5.0 (X11; Linux x86_64)');
    expect([platform(), onMac()]).toEqual(['linux', false]);
  });

  it('goes by the user agent when the platform says nothing', () => {
    system('', 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) Chrome/120');
    expect(platform()).toBe('windows');
    system('', 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)');
    expect(platform()).toBe('macos');
  });

  it('puts the platform on the root element, for the styles', () => {
    system('MacIntel');
    applyPlatform();
    expect(document.documentElement).toHaveAttribute('data-platform', 'macos');
    system('Win32');
    applyPlatform();
    expect(document.documentElement).toHaveAttribute('data-platform', 'windows');
  });
});
