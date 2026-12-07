import { afterEach, describe, expect, it, vi } from 'vitest';
import { keepActions } from './ActionFilters';
import type { Item } from './api';
import { dueState, isOverdue, localDay, orderActions } from './due';

/** A moment of the local day, in the zone the test runs in. */
const at = (year: number, month: number, day: number, hour = 12, minute = 0, second = 0) =>
  new Date(year, month - 1, day, hour, minute, second).getTime();

describe('dueState: an action against the user’s day (#356)', () => {
  it('is overdue the day after its date, due today on it, later before it', () => {
    const now = at(2026, 12, 7);
    expect(dueState('2026-12-06', now)).toBe('overdue');
    expect(dueState('2026-12-07', now)).toBe('today');
    expect(dueState('2026-12-08', now)).toBe('later');
    // Across a month and a year, as calendar days.
    expect(dueState('2026-11-30', now)).toBe('overdue');
    expect(dueState('2027-01-01', now)).toBe('later');
    expect(dueState('2025-12-31', at(2026, 1, 1, 0, 0, 0))).toBe('overdue');
  });

  it('turns from today to overdue at the local midnight, not before', () => {
    expect(dueState('2026-12-07', at(2026, 12, 7, 0, 0, 0))).toBe('today');
    expect(dueState('2026-12-07', at(2026, 12, 7, 23, 59, 59))).toBe('today');
    expect(dueState('2026-12-07', at(2026, 12, 8, 0, 0, 0))).toBe('overdue');
    expect(dueState('2026-12-08', at(2026, 12, 7, 23, 59, 59))).toBe('later');
  });

  describe('across time zones', () => {
    afterEach(() => {
      vi.unstubAllEnvs();
    });

    // 2026-12-07 23:30 in UTC: already the 8th in Rome and Auckland, still the 7th in New York.
    const instant = Date.UTC(2026, 11, 7, 23, 30);

    it.each([
      ['UTC', '2026-12-07', 'today'],
      ['Europe/Rome', '2026-12-08', 'overdue'],
      ['Pacific/Auckland', '2026-12-08', 'overdue'],
      ['America/New_York', '2026-12-07', 'today'],
    ])('reads the day where the user is (%s)', (tz, day, state) => {
      vi.stubEnv('TZ', tz);
      expect(localDay(instant)).toBe(day);
      expect(dueState('2026-12-07', instant)).toBe(state);
    });

    it('keeps the day whole across a change of daylight saving time', () => {
      vi.stubEnv('TZ', 'Europe/Rome');
      // 29 March 2026: the clocks skip from 02:00 to 03:00; the day is still the 29th.
      expect(localDay(at(2026, 3, 29, 0, 30))).toBe('2026-03-29');
      expect(localDay(at(2026, 3, 29, 23, 30))).toBe('2026-03-29');
      expect(dueState('2026-03-28', at(2026, 3, 29, 0, 0, 0))).toBe('overdue');
    });
  });
});

type Action = { id: string; state: 'open' | 'done' | 'dropped'; dueOn: string | null };
const action = (id: string, dueOn: string | null, state: Action['state'] = 'open'): Action => ({
  id,
  state,
  dueOn,
});

describe('orderActions', () => {
  it('puts the open ones by due date, then those with no date, and the closed apart', () => {
    const { open, closed } = orderActions([
      action('a', null),
      action('b', '2026-12-20'),
      action('c', '2026-12-01', 'done'),
      action('d', '2026-12-03'),
      action('e', null),
      action('f', '2026-12-20'),
      action('g', '2026-11-28'),
      action('h', null, 'dropped'),
    ]);
    // Two due the same day, and those with no date, keep the order they came in.
    expect(open.map((item) => item.id)).toEqual(['g', 'd', 'b', 'f', 'a', 'e']);
    expect(closed.map((item) => item.id)).toEqual(['c', 'h']);
  });

  it('says an open action past its date is overdue, never a closed one', () => {
    const now = at(2026, 12, 7);
    expect(isOverdue(action('a', '2026-12-06'), now)).toBe(true);
    expect(isOverdue(action('a', '2026-12-07'), now)).toBe(false);
    expect(isOverdue(action('a', null), now)).toBe(false);
    expect(isOverdue(action('a', '2026-12-06', 'done'), now)).toBe(false);
  });
});

describe('keepActions', () => {
  const now = at(2026, 12, 7);
  // Only what the filters read of an action.
  const items = [
    { ...action('mine-late', '2026-12-01'), ownerId: 'me' },
    { ...action('hers', '2026-12-20'), ownerId: 'giulia' },
    { ...action('nobody-late', '2026-12-02'), ownerId: null },
    { ...action('mine-closed', '2026-12-01', 'done'), ownerId: 'me' },
  ] as Item[];
  const kept = (keep: ((item: Item) => boolean) | undefined) =>
    keep ? items.filter(keep).map((item) => item.id) : 'all';

  it('keeps all, the user’s, the overdue, or one person’s', () => {
    expect(kept(keepActions({ kind: 'all' }, 'me', now))).toBe('all');
    expect(kept(keepActions({ kind: 'mine' }, 'me', now))).toEqual(['mine-late', 'mine-closed']);
    expect(kept(keepActions({ kind: 'overdue' }, 'me', now))).toEqual(['mine-late', 'nobody-late']);
    expect(kept(keepActions({ kind: 'owner', ownerId: 'giulia' }, 'me', now))).toEqual(['hers']);
  });

  it('keeps nothing as the user’s while the user is unknown', () => {
    expect(kept(keepActions({ kind: 'mine' }, null, now))).toEqual([]);
  });
});
