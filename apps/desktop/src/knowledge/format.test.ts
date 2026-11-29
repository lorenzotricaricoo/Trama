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

  it('joins lines into one', () => {
    expect(plainQuote('- one\n- two')).toBe('one two');
  });
});
