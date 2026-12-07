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

  it('counts the less certain items beside a count: feminine, masculine for requirements', () => {
    // #336
    const t = createTranslate(createBundle('it'));
    expect(t('less-certain-count', { count: 14 })).toBe('+14 meno certe');
    expect(t('less-certain-count-requirements', { count: 14 })).toBe('+14 meno certi');
    // One: "meno certa" (decisione, azione, domanda), "meno certo" (requisito).
    expect(t('less-certain-count', { count: 1 })).toBe('+1 meno certa');
    expect(t('less-certain-count-requirements', { count: 1 })).toBe('+1 meno certo');
    const en = createTranslate(createBundle('en'));
    expect(en('less-certain-count', { count: 14 })).toBe('+14 less certain');
  });

  it('makes the failures of the trash agree with a meeting or a note in Italian', () => {
    const t = createTranslate(createBundle('it'));
    expect(t('trash-failed', { kind: 'meeting', code: 'io' })).toBe(
      'Non riesco a spostarlo nel cestino (io).',
    );
    expect(t('trash-failed', { kind: 'note', code: 'io' })).toBe(
      'Non riesco a spostarla nel cestino (io).',
    );
    expect(t('trash-restore-failed', { kind: 'meeting', code: 'io' })).toBe(
      'Non riesco a ripristinarlo (io).',
    );
    expect(t('trash-restore-failed', { kind: 'note', code: 'io' })).toBe(
      'Non riesco a ripristinarla (io).',
    );
    expect(t('trash-delete-failed', { kind: 'meeting', code: 'io' })).toBe(
      'Non riesco a eliminarlo (io).',
    );
    expect(t('trash-delete-failed', { kind: 'note', code: 'io' })).toBe(
      'Non riesco a eliminarla (io).',
    );
  });

  it('says how long the trash keeps a source, or that it keeps it a while', () => {
    for (const locale of ['en', 'it'] as const) {
      const t = createTranslate(createBundle(locale));
      expect(t('sources-trash-note', { days: 1 })).toMatch(
        locale === 'en' ? /for 1 day,/ : /1 giorno,/,
      );
      expect(t('sources-trash-note', { days: 14 })).toMatch(
        locale === 'en' ? /for 14 days,/ : /14 giorni,/,
      );
      expect(t('sources-trash-note-unknown')).not.toMatch(/\d/);
    }
  });

  it('gives a task its description and recommended model in one message', () => {
    const description = 'Writes the pages.';
    expect(
      createTranslate(createBundle('en'))('settings-task-recommended', {
        description,
        model: 'claude-sonnet-5-5',
      }),
    ).toBe('Writes the pages. claude-sonnet-5-5 is recommended.');
    expect(
      createTranslate(createBundle('it'))('settings-task-recommended', {
        description: 'Scrive le pagine.',
        model: 'claude-sonnet-5-5',
      }),
    ).toBe('Scrive le pagine. Si consiglia claude-sonnet-5-5.');
  });

  it('returns the id of a missing message and reports it', () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    const t = createTranslate(createBundle('en'));
    expect(t('no-such-message')).toBe('no-such-message');
    expect(error).toHaveBeenCalledOnce();
    error.mockRestore();
  });
});
