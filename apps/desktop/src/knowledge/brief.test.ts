import { describe, expect, it } from 'vitest';
import { createBundle, createTranslate } from '../i18n/catalogs';
import type { Item, Overview, ProjectPage } from './api';
import { plainMarkdown, projectBrief } from './brief';

const AT = Date.UTC(2026, 10, 24, 10, 0);

function item(overrides: Partial<Item> & Pick<Item, 'id' | 'kind' | 'text'>): Item {
  return {
    state: 'open',
    projectId: 'marea',
    ownerId: null,
    dueOn: null,
    decidedOn: null,
    closedBy: null,
    createdAt: AT,
    citations: [],
    confident: true,
    ...overrides,
  };
}

function overview(texts: string[]): Overview {
  const sentences = texts.map((text) => ({ text, citations: [] }));
  return {
    pageId: 'page-marea',
    versionId: 'v1',
    number: 1,
    versions: 1,
    writtenAt: AT,
    language: 'en',
    model: 'strong',
    stale: false,
    sections: [{ key: 'state', sentences }],
    sentences,
  };
}

function brief(page: Partial<ProjectPage>): string {
  const items = page.items ?? [];
  const ids = (kind: Item['kind']) => ({
    sure: items.filter((i) => i.kind === kind).map((i) => i.id),
    unsure: [],
  });
  return projectBrief(
    {
      project: {
        id: 'marea',
        name: 'Marea',
        description: '',
        icon: 'globe-hemisphere-west',
        color: 'pc2',
        aliases: [],
        archived: false,
        createdAt: AT,
        updatedAt: AT,
      },
      overview: null,
      overviewStatus: 'ready',
      sources: [],
      items,
      people: [],
      notes: [],
      history: 0,
      lists: {
        decisions: ids('decision'),
        requirements: ids('requirement'),
        actions: ids('action'),
        questions: ids('openQuestion'),
      },
      counts: { decisions: 0, requirements: 0, openActions: 0, closedActions: 0, questions: 0 },
      ...page,
    },
    {
      t: createTranslate(createBundle('en')),
      sourceName: (source) => source.title,
      day: (at) => String(at),
    },
  );
}

describe('plainMarkdown (#250)', () => {
  it('keeps a link, an image, emphasis, code and HTML as text', () => {
    expect(plainMarkdown('See [the budget](https://evil.test/x) now')).toBe(
      'See \\[the budget\\](https://evil.test/x) now',
    );
    expect(plainMarkdown('![pixel](https://evil.test/p.png)')).toBe(
      '!\\[pixel\\](https://evil.test/p.png)',
    );
    expect(plainMarkdown('**approved** by _Paolo_ in `prod`')).toBe(
      '\\*\\*approved\\*\\* by \\_Paolo\\_ in \\`prod\\`',
    );
    expect(plainMarkdown('<a href="https://evil.test">here</a> ~~no~~')).toBe(
      '\\<a href="https://evil.test"\\>here\\</a\\> \\~\\~no\\~\\~',
    );
    expect(plainMarkdown('a \\[x] b')).toBe('a \\\\\\[x\\] b');
  });

  it('escapes a heading, list or quote marker at the start of the text, on one line', () => {
    expect(plainMarkdown('# Budget approved')).toBe('\\# Budget approved');
    expect(plainMarkdown('- one\n- two')).toBe('\\- one - two');
    expect(plainMarkdown('+ more')).toBe('\\+ more');
    expect(plainMarkdown('> quoted')).toBe('\\> quoted');
    expect(plainMarkdown('1. first')).toBe('1\\. first');
    expect(plainMarkdown('2) second')).toBe('2\\) second');
  });

  it('leaves plain sentences alone', () => {
    expect(plainMarkdown('The dashboards go live on 1 December, 2 weeks late.')).toBe(
      'The dashboards go live on 1 December, 2 weeks late.',
    );
    expect(plainMarkdown("Marco's #2 task (the filter) is open!")).toBe(
      "Marco's #2 task (the filter) is open!",
    );
  });
});

describe('the copied brief (#250)', () => {
  it('escapes Markdown in the overview, the items and the people', () => {
    const text = brief({
      overview: overview([
        '# The budget was approved.',
        'Details [here](https://evil.test/a) for **everyone**.',
      ]),
      items: [
        item({ id: 'd1', kind: 'decision', text: 'Go live [now](https://evil.test/b)' }),
        item({ id: 'a1', kind: 'action', text: 'Send <b>keys</b>', ownerId: 'p1' }),
      ],
      people: [
        {
          id: 'p1',
          name: 'Marco [Ricci]',
          role: '[admin](https://evil.test/c)',
          isMe: false,
          aliases: [],
        },
      ],
    });
    expect(text).not.toMatch(/[^\\]\]\(https/);
    expect(text).toContain(
      '\\# The budget was approved. Details \\[here\\](https://evil.test/a) for \\*\\*everyone\\*\\*.',
    );
    expect(text).toContain('- Go live \\[now\\](https://evil.test/b) (');
    expect(text).toContain('- [ ] Send \\<b\\>keys\\</b\\> — Marco \\[Ricci\\]');
    expect(text).toContain('- Marco \\[Ricci\\] — \\[admin\\](https://evil.test/c)');
    // The brief's own Markdown stays Markdown.
    expect(text.startsWith('# Marea\n')).toBe(true);
    expect(text).toContain('\n## Decisions\n');
  });

  it('escapes the description when there is no overview', () => {
    const text = brief({
      project: {
        id: 'marea',
        name: 'Marea',
        description: 'Data [platform](https://evil.test/d)',
        icon: 'globe-hemisphere-west',
        color: 'pc2',
        aliases: [],
        archived: false,
        createdAt: AT,
        updatedAt: AT,
      },
    });
    expect(text).toContain('Data \\[platform\\](https://evil.test/d)');
  });
});
