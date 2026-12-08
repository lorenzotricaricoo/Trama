import { afterEach, describe, expect, it, vi } from 'vitest';
import { keepActions } from './ActionFilters';
import type { Item } from './api';
import { weekStart } from '../i18n/dates';
import { dueGroup, dueState, groupByDue, isOverdue, localDay, orderActions } from './due';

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

describe('dueGroup and groupByDue: the groups of the Actions screen (#377)', () => {
  // Wednesday 9 December 2026; its week runs Monday 7 to Sunday 13 (Italian) or Sunday 6
  // to Saturday 12 (American English).
  const wednesday = at(2026, 12, 9, 15);
  const monday = weekStart('it', new Date(wednesday));
  const sunday = weekStart('en-US', new Date(wednesday));

  it('is overdue before today, this week up to its last day, later after it', () => {
    expect(dueGroup('2026-12-08', wednesday, monday)).toBe('overdue');
    // Earlier this week but before today: overdue, not this week.
    expect(dueGroup('2026-12-07', wednesday, monday)).toBe('overdue');
    expect(dueGroup('2026-12-09', wednesday, monday)).toBe('week');
    expect(dueGroup('2026-12-13', wednesday, monday)).toBe('week');
    expect(dueGroup('2026-12-14', wednesday, monday)).toBe('later');
    expect(dueGroup(null, wednesday, monday)).toBe('none');
  });

  it('follows the first day of the week of the user’s language', () => {
    expect(dueGroup('2026-12-12', wednesday, sunday)).toBe('week');
    expect(dueGroup('2026-12-13', wednesday, sunday)).toBe('later');
    expect(dueGroup('2026-12-13', wednesday, monday)).toBe('week');
  });

  it('has only today in the week on its last day, and starts again the day after', () => {
    const lastDay = at(2026, 12, 13, 23, 59, 59);
    const week = weekStart('it', new Date(lastDay));
    expect(dueGroup('2026-12-13', lastDay, week)).toBe('week');
    expect(dueGroup('2026-12-14', lastDay, week)).toBe('later');
    const nextMonday = at(2026, 12, 14, 0, 0, 0);
    const next = weekStart('it', new Date(nextMonday));
    expect(dueGroup('2026-12-13', nextMonday, next)).toBe('overdue');
    expect(dueGroup('2026-12-20', nextMonday, next)).toBe('week');
    expect(dueGroup('2026-12-21', nextMonday, next)).toBe('later');
  });

  describe('across a change of daylight saving time', () => {
    afterEach(() => {
      vi.unstubAllEnvs();
    });

    it('keeps the week whole', () => {
      vi.stubEnv('TZ', 'Europe/Rome');
      // Sunday 29 March 2026, the last day of the week, skips an hour.
      const friday = at(2026, 3, 27, 12);
      const week = weekStart('it', new Date(friday));
      expect(dueGroup('2026-03-29', friday, week)).toBe('week');
      expect(dueGroup('2026-03-30', friday, week)).toBe('later');
    });
  });

  it('puts the open actions in their groups, each by due date, and leaves the closed out', () => {
    const groups = groupByDue(
      [
        action('later', '2027-01-04'),
        action('none-1', null),
        action('week-late', '2026-12-12'),
        action('overdue', '2026-12-01'),
        action('week-today', '2026-12-09'),
        action('closed', '2026-12-01', 'done'),
        action('none-2', null),
        action('overdue-older', '2026-11-20'),
      ],
      wednesday,
      monday,
    );
    const ids = (key: keyof typeof groups) => groups[key].map((item) => item.id);
    expect(ids('overdue')).toEqual(['overdue-older', 'overdue']);
    expect(ids('week')).toEqual(['week-today', 'week-late']);
    expect(ids('later')).toEqual(['later']);
    expect(ids('none')).toEqual(['none-1', 'none-2']);
  });
});
