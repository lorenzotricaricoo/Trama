import { describe, expect, it } from 'vitest';
import { plainQuote } from './format';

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

  it('joins lines into one with a separator between them', () => {
    expect(plainQuote('- one\n- two')).toBe('one · two');
    expect(
      plainQuote('## Next steps\n**Anna Rossi**: finish the analysis\n- [ ] send the keys'),
    ).toBe('Next steps · Anna Rossi: finish the analysis · send the keys');
    // Blank lines don't add separators.
    expect(plainQuote('Confirm the terms\n\n\nReview them in January')).toBe(
      'Confirm the terms · Review them in January',
    );
  });

  it('needs no separator after a line that ends a sentence or a clause', () => {
    expect(plainQuote('We agreed.\nAnna sends it')).toBe('We agreed. Anna sends it');
    expect(plainQuote('Two things:\n- one\n- two')).toBe('Two things: one · two');
    expect(plainQuote('**Done?**\nYes')).toBe('Done? Yes');
  });
});
