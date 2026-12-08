import { localMidnight } from '../i18n/dates';
import type { Item } from './api';

/** Where an open action is against its due date: past it, due today, or later. */
export type DueState = 'overdue' | 'today' | 'later';

/** The local calendar day of a moment as `YYYY-MM-DD`, the form of a due date. */
export function localDay(at: number): string {
  const date = new Date(at);
  const two = (n: number) => String(n).padStart(2, '0');
  return `${date.getFullYear()}-${two(date.getMonth() + 1)}-${two(date.getDate())}`;
}

/**
 * Where a due date (`YYYY-MM-DD`, a calendar day with no zone) is against `now`: before the
 * user's local day is overdue, that day is today. Both are calendar days in the same form,
 * so they compare as text.
 */
export function dueState(dueOn: string, now: number): DueState {
  const today = localDay(now);
  if (dueOn < today) return 'overdue';
  return dueOn === today ? 'today' : 'later';
}

/** Whether an action is still open and past its due date. */
export function isOverdue(item: Pick<Item, 'state' | 'dueOn'>, now: number): boolean {
  return item.state === 'open' && item.dueOn !== null && dueState(item.dueOn, now) === 'overdue';
}

/**
 * The actions of a list as it shows them: the open ones by due date, the earliest first,
 * then those with no date; each group keeps the order it came in (the core's, by creation).
 * The closed ones (done or dropped) come apart, in the order they came in.
 */
export function orderActions<T extends Pick<Item, 'state' | 'dueOn'>>(
  items: readonly T[],
): { open: T[]; closed: T[] } {
  const open = items.filter((item) => item.state === 'open');
  const closed = items.filter((item) => item.state !== 'open');
  const dated = open.filter((item) => item.dueOn !== null);
  const undated = open.filter((item) => item.dueOn === null);
  // A stable sort: two actions due the same day keep their order.
  dated.sort((a, b) => ((a.dueOn ?? '') < (b.dueOn ?? '') ? -1 : a.dueOn === b.dueOn ? 0 : 1));
  return { open: [...dated, ...undated], closed };
}

/**
 * The groups of the Actions screen (#377), in the order it shows them: past their date,
 * due from today to the last day of this week, due after it, with no date.
 */
export type DueGroup = 'overdue' | 'week' | 'later' | 'none';

export const DUE_GROUPS: readonly DueGroup[] = ['overdue', 'week', 'later', 'none'];

/**
 * The group of an open action's due date: overdue before the user's day (`now`), this week
 * up to the last day of the week that starts at `week` (its local midnight, as Home
 * computes it), later after it, none without a date.
 */
export function dueGroup(dueOn: string | null, now: number, week: number): DueGroup {
  if (dueOn === null) return 'none';
  if (dueState(dueOn, now) === 'overdue') return 'overdue';
  // The first day of next week, as a calendar day: 7 local days on, across a change of
  // daylight saving time too.
  return dueOn < localDay(localMidnight(week, 7)) ? 'week' : 'later';
}

/**
 * The open actions of a list in their groups, each by due date as {@link orderActions}
 * orders them (the earliest first; the same day, and no date, in the order they came in).
 * Closed actions are left out.
 */
export function groupByDue<T extends Pick<Item, 'state' | 'dueOn'>>(
  items: readonly T[],
  now: number,
  week: number,
): Record<DueGroup, T[]> {
  const groups: Record<DueGroup, T[]> = { overdue: [], week: [], later: [], none: [] };
  for (const item of orderActions(items).open) groups[dueGroup(item.dueOn, now, week)].push(item);
  return groups;
}
