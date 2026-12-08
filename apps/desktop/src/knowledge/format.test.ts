import { describe, expect, it } from 'vitest';
import { createBundle, createTranslate } from '../i18n/catalogs';
import { sourceRow } from '../test/fixtures';
import type { Citation } from './api';
import { citationHint, citationPage, plainQuote } from './format';

describe('the page of a citation (#433)', () => {
  const t = createTranslate(createBundle('en'));
  const it_ = createTranslate(createBundle('it'));
  const pdf = sourceRow(0, { id: 'bilancio', kind: 'document', title: 'Bilancio' });
  const note = sourceRow(0, { id: 'appunti', kind: 'note', title: 'Appunti' });
  const citation = (page: number | null): Citation => ({
    sourceId: 'bilancio',
    role: 'opened',
    atMs: null,
    quote: 'Costi fermi',
    charStart: 20,
    charEnd: 31,
    page,
  });

  it('says the page of a PDF, and nothing for a source without pages', () => {
    expect(citationPage(t, citation(3))).toBe('p. 3');
    expect(citationPage(it_, citation(3))).toBe('p. 3');
    expect(citationPage(t, citation(null))).toBeNull();
  });

  it('names the page in the hint of a chip', () => {
    expect(citationHint(t, 'Bilancio', pdf, citation(3))).toBe(
      'Bilancio · opens the quoted passage, page 3',
    );
    expect(citationHint(it_, 'Bilancio', pdf, citation(3))).toBe(
      'Bilancio · apre il passaggio citato, pagina 3',
    );
    expect(citationHint(t, 'Appunti', note, citation(null))).toBe(
      'Appunti · opens the quoted passage',
    );
  });
});

describe('plainQuote', () => {
  it('drops bold, italic, code, strikethrough and heading marks', () => {
    expect(plainQuote('**Anna** and _Luca_ and *Eva* and `x` and ~~y~~')).toBe(
      'Anna and Luca and Eva and x and y',
    );
    expect(plainQuote('## Next steps')).toBe('Next steps');
  });

  it('drops list, task and quote markers', () => {
    expect(plainQuote('- [ ] send it')).toBe('send it');
    expect(plainQuote('* item')).toBe('item');
    expect(plainQuote('3. item')).toBe('item');
    expect(plainQuote('> said so')).toBe('said so');
  });

  it('keeps the text of links and images', () => {
    expect(plainQuote('see [the plan](https://x.test/a_b) now')).toBe('see the plan now');
    expect(plainQuote('![chart](c.png)')).toBe('chart');
    expect(plainQuote('[[Wiki page]]')).toBe('Wiki page');
  });

  it('leaves plain text alone, underscores inside words included', () => {
    expect(plainQuote("I'll prepare snake_case_name for 2 * 3")).toBe(
      "I'll prepare snake_case_name for 2 * 3",
    );
  });

  it('joins lines into one with a separator between two blocks', () => {
    expect(plainQuote('- one\n- two')).toBe('one · two');
    expect(plainQuote('- one\r\n- two')).toBe('one · two');
    expect(
      plainQuote('## Next steps\n**Anna Rossi**: finish the analysis\n- [ ] send the keys'),
    ).toBe('Next steps · Anna Rossi: finish the analysis · send the keys');
    // A blank line ends a paragraph, however many there are.
    expect(plainQuote('Confirm the terms\n\n\nReview them in January')).toBe(
      'Confirm the terms · Review them in January',
    );
    // So do the start and the end of a block quote.
    expect(plainQuote('Intro\n> quoted')).toBe('Intro · quoted');
    expect(plainQuote('> quoted\nafter')).toBe('quoted · after');
  });

  it('runs a paragraph wrapped on several lines on after a space, as Markdown shows it', () => {
    expect(plainQuote('We need to finish\nthe analysis by Friday')).toBe(
      'We need to finish the analysis by Friday',
    );
    expect(plainQuote('> a\n> b')).toBe('a b');
    expect(plainQuote('- send the keys\n  to Giulia')).toBe('send the keys to Giulia');
  });

  it('needs no separator after a block that ends a sentence or a clause', () => {
    expect(plainQuote('We agreed.\n\nAnna sends it')).toBe('We agreed. Anna sends it');
    expect(plainQuote('We agreed.\nAnna sends it')).toBe('We agreed. Anna sends it');
    expect(plainQuote('Two things:\n- one\n- two')).toBe('Two things: one · two');
    expect(plainQuote('## Done?\nYes')).toBe('Done? Yes');
  });

  it('drops code fences, rules and setext underlines, which end the block before them', () => {
    expect(plainQuote('Run it:\n```sh\nnpm test\n```\nThen merge')).toBe(
      'Run it: npm test · Then merge',
    );
    expect(plainQuote('One part\n---\nAnother part')).toBe('One part · Another part');
    expect(plainQuote('Above\n\n* * *\n\nBelow')).toBe('Above · Below');
    expect(plainQuote('Next steps\n==========\nSend the keys')).toBe('Next steps · Send the keys');
    expect(plainQuote('> ~~~\n> code\n> ~~~')).toBe('code');
  });

  it('keeps a number with a dot inside a paragraph, and drops it from a list item', () => {
    expect(plainQuote('We moved the launch to\n2024. Then more came')).toBe(
      'We moved the launch to 2024. Then more came',
    );
    expect(plainQuote('Steps\n1. plan\n2. build\n   it well\n3. ship')).toBe(
      'Steps · plan · build it well · ship',
    );
    expect(plainQuote('Done:\n\n2. build')).toBe('Done: build');
  });

  it('puts the separator asked for between two blocks', () => {
    expect(plainQuote('## Next steps\n- send the keys', ' ')).toBe('Next steps send the keys');
  });
});
