import { beforeEach, describe, expect, it, vi } from 'vitest';
import { createBundle, createTranslate } from '../i18n/catalogs';
import { findPassage } from '../notes/NoteScreen';
import { citationOpener } from '../screens/screens';
import type { Navigation } from '../shell/navigation';
import { projectBrief } from './brief';
import { core, isoDay, KICKOFF, page, ROLES } from './projects.fixtures';

// Not the shared `eventModule`: here the listener goes away when the screen stops listening,
// and the tests see whether a screen still listens.
vi.mock('@tauri-apps/api/event', () => ({
  listen: async (name: string, handler: typeof core.knowledge) => {
    if (name === 'knowledge') core.knowledge = handler;
    return () => {
      if (core.knowledge === handler) core.knowledge = undefined;
    };
  },
}));

vi.mock('@tauri-apps/api/core', () => import('../test/core').then((m) => m.coreModule));

beforeEach(() => {
  core.calls = [];
  core.page = page();
  core.pageFails = null;
  core.hold = null;
  core.versions = [];
  core.version = {};
  core.projects = [];
});

describe('Opening citations', () => {
  it('opens a meeting at the minute and a note at the passage', () => {
    const navigate = vi.fn();
    const open = citationOpener({ navigate } as unknown as Navigation);
    open(
      {
        sourceId: 'kickoff',
        role: 'opened',
        atMs: 764_000,
        quote: 'x',
        charStart: null,
        charEnd: null,
        page: null,
      },
      KICKOFF,
    );
    expect(navigate).toHaveBeenCalledWith('meeting', 'kickoff', 764_000);
    open(
      {
        sourceId: 'roles',
        role: 'opened',
        atMs: null,
        quote: 'groups',
        charStart: 4,
        charEnd: 10,
        page: null,
      },
      ROLES,
    );
    expect(navigate).toHaveBeenLastCalledWith('note', 'roles', {
      quote: 'groups',
      start: 4,
      end: 10,
    });
  });

  it('finds the passage of a note, even after the text moved', () => {
    const body = 'Intro. The provider puts the groups in the token.';
    expect(findPassage(body, { quote: 'groups in the token', start: 0, end: 5 })).toEqual({
      from: 29,
      to: 48,
    });
    expect(findPassage(body, { quote: 'gone', start: 0, end: 6 })).toEqual({ from: 0, to: 6 });
    expect(findPassage(body, { quote: 'gone', start: 0, end: 900 })).toBeUndefined();
  });

  it('reads the stretch of a quote no longer found in characters, not UTF-16 units (X-12)', () => {
    // The core counts Unicode scalars; the editor counts UTF-16 units: 😀 is one, then two.
    expect(findPassage('😀 changed', { quote: 'old', start: 2, end: 5 })).toEqual({
      from: 3,
      to: 6,
    });
    expect(findPassage('😀', { quote: 'old', start: 1, end: 2 })).toBeUndefined();
  });

  it('finds the passage of a note imported with Windows line ends where the editor has it', () => {
    // The core counts the `\r` of each line end; the editor has one `\n` there.
    expect(findPassage('a\r\nb\r\nchanged text', { quote: 'old', start: 6, end: 13 })).toEqual({
      from: 4,
      to: 11,
    });
    expect(findPassage('a\rb\rchanged text', { quote: 'old', start: 4, end: 11 })).toEqual({
      from: 4,
      to: 11,
    });
    // A quote over two lines, with the line end it was quoted with.
    expect(
      findPassage('x\r\n- one\r\n- two', { quote: '- one\r\n- two', start: null, end: null }),
    ).toEqual({ from: 2, to: 13 });
  });
});

describe('Brief', () => {
  it('lists the items in force, the people and the numbered sources', () => {
    const t = createTranslate(createBundle('it'));
    const text = projectBrief(page(), {
      t,
      sourceName: (source) => source.title,
      day: (at) => (typeof at === 'string' ? at : isoDay(at)),
    });
    expect(text).toBe(
      [
        '# Atlas',
        '',
        'Customer portal with company SSO.',
        '',
        'Chiamato anche: Portal',
        '',
        '## Decisioni',
        '',
        '- OAuth for the SSO (2026-11-27) [1 · 12:44]',
        '',
        '## Requisiti',
        '',
        '- Roles come from the provider groups [2]',
        '',
        '## Azioni',
        '',
        '- [ ] Send the test keys — Giulia Rossi',
        '- [x] Share the API spec',
        '',
        '## Domande aperte',
        '',
        '- Which roles do we need?',
        '',
        '## Persone',
        '',
        '- Giulia Rossi — Acme',
        '',
        '## Fonti',
        '',
        '1. Atlas kickoff — meeting, 2026-11-12',
        '2. Notes on roles — nota, 2026-11-20',
        '',
      ].join('\n'),
    );
  });
});
