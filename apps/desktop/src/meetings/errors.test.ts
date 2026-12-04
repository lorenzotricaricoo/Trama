import { describe, expect, it } from 'vitest';

import { isMissingError } from './errors';

describe('isMissingError', () => {
  it('reads the codes for a record that is not there as missing', () => {
    expect(isMissingError('not_found')).toBe(true);
    expect(isMissingError('invalid_id')).toBe(true);
  });

  it('leaves any other failure to be tried again', () => {
    expect(isMissingError('storage')).toBe(false);
    expect(isMissingError('internal')).toBe(false);
    expect(isMissingError(new Error('not_found'))).toBe(false);
    expect(isMissingError(undefined)).toBe(false);
  });
});
