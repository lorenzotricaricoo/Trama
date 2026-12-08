import { useCallback, useSyncExternalStore } from 'react';
import { useI18n } from './I18nProvider';

/** A day in milliseconds; calendar days are counted with `localMidnight`. */
export const DAY_MS = 24 * 60 * 60 * 1000;

/** The date and time formats the screens show, by name. */
const DATE_FORMATS = {
  /** "12 Nov" */
  dayMonth: { day: 'numeric', month: 'short' },
  /** "12 Nov 2026" */
  date: { day: 'numeric', month: 'short', year: 'numeric' },
  /** "14:05" */
  time: { hour: '2-digit', minute: '2-digit' },
  /** "Thu" */
  weekday: { weekday: 'short' },
  /** "Thursday, 12 November": today, at the top of Home. */
  today: { weekday: 'long', day: 'numeric', month: 'long' },
  /** "12 Nov, 14:05": when a meeting was recorded. */
  dayMonthTime: { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' },
  /** "12 Nov 2026, 14:05": a version of a page, two can be written on the same day. */
  dateTime: { day: 'numeric', month: 'short', year: 'numeric', hour: '2-digit', minute: '2-digit' },
  /** "12 November 2026, 14:05": when a note was written. */
  longDateTime: {
    day: 'numeric',
    month: 'long',
    year: 'numeric',
    hour: '2-digit',
    minute: '2-digit',
  },
  /** The system's medium date and short time: when a provider's catalogue was read. */
  mediumDateTime: { dateStyle: 'medium', timeStyle: 'short' },
} satisfies Record<string, Intl.DateTimeFormatOptions>;

export type DateFormats = Record<keyof typeof DATE_FORMATS, Intl.DateTimeFormat> & {
  /** "yesterday", "in 2 days" */
  relative: Intl.RelativeTimeFormat;
  /** "42%" */
  percent: Intl.NumberFormat;
};

const formatsByLocale = new Map<string, DateFormats>();

/**
 * The formats of a locale, built once: an `Intl` format is costly to build. They keep the
 * time zone the app started in: if the system's zone changes while the app runs, dates show
 * in the old zone (while `localMidnight` follows the new one) until the app starts again.
 * Checking the zone on every call would build a format each time, which is what the cache
 * avoids.
 */
export function dateFormats(locale: string): DateFormats {
  let formats = formatsByLocale.get(locale);
  if (!formats) {
    const dates = Object.fromEntries(
      Object.entries(DATE_FORMATS).map(([name, options]) => [
        name,
        new Intl.DateTimeFormat(locale, options),
      ]),
    ) as Record<keyof typeof DATE_FORMATS, Intl.DateTimeFormat>;
    formats = {
      ...dates,
      relative: new Intl.RelativeTimeFormat(locale, { numeric: 'auto' }),
      percent: new Intl.NumberFormat(locale, { style: 'percent' }),
    };
    formatsByLocale.set(locale, formats);
  }
  return formats;
}

/** The formats of the interface's locale. */
export function useDateFormats(): DateFormats {
  return dateFormats(useI18n().locale);
}

/** A fraction from 0 to 1 as a percent of the locale: "42%". */
export function formatPercent(locale: string, fraction: number): string {
  return dateFormats(locale).percent.format(fraction);
}

/** A duration as a clock: `mm:ss` under an hour, then `h:mm:ss`. */
export function formatClock(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const seconds = total % 60;
  const two = (n: number) => String(n).padStart(2, '0');
  return hours > 0 ? `${hours}:${two(minutes)}:${two(seconds)}` : `${two(minutes)}:${two(seconds)}`;
}

/** A calendar date (`YYYY-MM-DD`) as a local timestamp, so it is not shifted by the zone. */
function calendarDate(date: string): number {
  const [year = 1970, month = 1, day = 1] = date.split('-').map(Number);
  return new Date(year, month - 1, day).getTime();
}

/** Midnight of the local day `days` from the one of `at`: calendar days, so 23 or 25 hours
 * across a change of daylight saving time. On a day whose clocks skip midnight, the first
 * moment it has. */
export function localMidnight(at: number, days = 0): number {
  const date = new Date(at);
  // The day first, then its start: setDate keeps the time of day, so from a start that
  // is not midnight (01:00 on a day the clocks skipped it) it would land at 01:00 on the
  // other day too, an hour after it began.
  date.setDate(date.getDate() + days);
  date.setHours(0, 0, 0, 0);
  return date.getTime();
}

/** The week data of a locale: engines have the `getWeekInfo()` method or the older `weekInfo` property. */
type WeekLocale = Intl.Locale & {
  getWeekInfo?: () => { firstDay: number };
  weekInfo?: { firstDay: number };
};

/** Midnight of the first day of this week in the user's locale (Monday where unknown). */
export function weekStart(locale: string, now = new Date()): number {
  let first = 1;
  try {
    const parsed = new Intl.Locale(locale) as WeekLocale;
    const info = parsed.getWeekInfo?.() ?? parsed.weekInfo;
    if (info) first = info.firstDay % 7;
  } catch {
    // An unknown locale keeps Monday.
  }
  return localMidnight(now.getTime(), -((now.getDay() - first + 7) % 7));
}

/** Longest wait between two readings of the clock: a timer set for midnight can fire late
 * after the Mac slept, even with the window focused all along. */
const MAX_DAY_WAIT_MS = 60 * 60 * 1000;

/** Today's local midnight, shared by every label on screen: one timer for them all. */
const localDay = {
  today: 0,
  timer: undefined as ReturnType<typeof setTimeout> | undefined,
  listeners: new Set<() => void>(),
};

function readLocalDay() {
  const today = localMidnight(Date.now());
  if (today !== localDay.today) {
    localDay.today = today;
    for (const listener of localDay.listeners) listener();
  }
  clearTimeout(localDay.timer);
  const untilMidnight = localMidnight(Date.now(), 1) - Date.now();
  localDay.timer = setTimeout(readLocalDay, Math.min(MAX_DAY_WAIT_MS, Math.max(1, untilMidnight)));
}

function subscribeLocalDay(listener: () => void) {
  localDay.listeners.add(listener);
  if (localDay.listeners.size === 1) {
    localDay.today = localMidnight(Date.now());
    readLocalDay();
    window.addEventListener('focus', readLocalDay);
    document.addEventListener('visibilitychange', readLocalDay);
  }
  return () => {
    localDay.listeners.delete(listener);
    if (localDay.listeners.size > 0) return;
    clearTimeout(localDay.timer);
    localDay.timer = undefined;
    window.removeEventListener('focus', readLocalDay);
    document.removeEventListener('visibilitychange', readLocalDay);
  };
}

function localDaySnapshot() {
  return localDay.listeners.size > 0 ? localDay.today : localMidnight(Date.now());
}

/**
 * Today's local midnight; it changes at the next one. Labels that depend on today
 * ("yesterday", the weekday, the year) are computed from it, so a window left open past
 * midnight does not keep yesterday's. One store for the whole window: the clock is read
 * again at midnight, at least every hour, and when the window is shown or focused.
 */
export function useLocalDay(): number {
  return useSyncExternalStore(subscribeLocalDay, localDaySnapshot);
}

/** Dates of the knowledge pages: "12 Nov", with the year when it is not this one. */
export function useDay() {
  const formats = useDateFormats();
  const today = useLocalDay();
  return useCallback(
    (at: number | string, now?: number) => {
      const time = typeof at === 'string' ? calendarDate(at) : at;
      return new Date(time).getFullYear() === new Date(now ?? today).getFullYear()
        ? formats.dayMonth.format(time)
        : formats.date.format(time);
    },
    [formats, today],
  );
}
