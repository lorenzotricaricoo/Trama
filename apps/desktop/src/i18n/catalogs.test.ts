import { describe, expect, it, vi } from 'vitest';
import { createBundle, createTranslate, negotiateLocale } from './catalogs';

describe('negotiateLocale', () => {
  it('matches regional variants to supported locales', () => {
    expect(negotiateLocale(['it-IT'])).toBe('it');
    expect(negotiateLocale(['de-DE', 'en-GB'])).toBe('en');
  });

  it('falls back to English', () => {
    expect(negotiateLocale(['fr-FR'])).toBe('en');
    expect(negotiateLocale([])).toBe('en');
  });
});

describe('createTranslate', () => {
  it('formats messages with arguments and terms', () => {
    const t = createTranslate(createBundle('it'));
    expect(t('welcome-title')).toBe('Benvenuto in Trama');
    expect(t('job-more', { count: 2 })).toBe('+2');
  });

  it('folds the less certain items in the masculine, the curator changes in the feminine', () => {
    // #213 review: "elementi" are masculine, "modifiche" feminine.
    const t = createTranslate(createBundle('it'));
    expect(t('less-certain-more', { count: 12 })).toBe('Altri 12, meno certi');
    expect(t('less-certain-open', { count: 12 })).toBe('Meno certi · 12');
    expect(t('home-less-certain-more', { count: 12 })).toBe('Altre 12, meno certe');
    expect(t('home-less-certain-more', { count: 1 })).toBe("Un'altra, meno certa");
    expect(t('home-less-certain-only', { count: 6 })).toBe('6 meno certe');
    expect(t('home-less-certain-open', { count: 12 })).toBe('Meno certe · 12');
    expect(t('home-less-certain-listed', { count: 100 })).toBe('Mostrate le 100 più recenti');
  });

  it('returns the id of a missing message and reports it', () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    const t = createTranslate(createBundle('en'));
    expect(t('no-such-message')).toBe('no-such-message');
    expect(error).toHaveBeenCalledOnce();
    error.mockRestore();
  });
});
