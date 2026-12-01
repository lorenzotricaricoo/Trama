import { useCallback, useEffect, useMemo, useState } from 'react';
import { useI18n } from '../i18n/I18nProvider';
import type { Translate } from '../i18n/catalogs';
import type { SourceRow } from '../notes/api';
import { formatClock } from '../recording/format';
import type { Citation, Item, Person } from './api';

/** A calendar date (`YYYY-MM-DD`) as a local timestamp, so it is not shifted by the zone. */
export function calendarDate(date: string): number {
  const [year = 1970, month = 1, day = 1] = date.split('-').map(Number);
  return new Date(year, month - 1, day).getTime();
}

const localDay = () => new Date().toDateString();

/**
 * Today in the local calendar, as a key that changes at local midnight. Labels that depend
 * on today ("yesterday", the weekday, the year) are memoised on it, so a window left open
 * past midnight does not keep yesterday's. The timer may fire late after the Mac slept, so
 * the day is also read again when the window is shown or focused.
 */
export function useLocalDay(): string {
  const [day, setDay] = useState(localDay);
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const update = () => {
      setDay(localDay());
      schedule();
    };
    const schedule = () => {
      clearTimeout(timer);
      timer = setTimeout(update, Math.max(1, localMidnight(Date.now(), 1) - Date.now()));
    };
    schedule();
    window.addEventListener('focus', update);
    document.addEventListener('visibilitychange', update);
    return () => {
      clearTimeout(timer);
      window.removeEventListener('focus', update);
      document.removeEventListener('visibilitychange', update);
    };
  }, []);
  return day;
}

/** Midnight of the local day `days` from the one of `at`: calendar days, so 23 or 25 hours
 * across a change of daylight saving time. */
export function localMidnight(at: number, days = 0): number {
  const date = new Date(at);
  date.setHours(0, 0, 0, 0);
  date.setDate(date.getDate() + days);
  return date.getTime();
}

/** Dates of the knowledge pages: "12 Nov", with the year when it is not this one. */
export function useDay() {
  const { locale } = useI18n();
  const today = useLocalDay();
  const formats = useMemo(
    () => ({
      short: new Intl.DateTimeFormat(locale, { day: 'numeric', month: 'short' }),
      long: new Intl.DateTimeFormat(locale, { day: 'numeric', month: 'short', year: 'numeric' }),
    }),
    [locale],
  );
  return useCallback(
    (at: number | string, now = Date.now()) => {
      const time = typeof at === 'string' ? calendarDate(at) : at;
      return new Date(time).getFullYear() === new Date(now).getFullYear()
        ? formats.short.format(time)
        : formats.long.format(time);
    },
    // A new function on a new day, so what is memoised on it is computed again.
    [formats, today],
  );
}

/** Initials for an avatar: the first letters of the first two words. */
export function initials(name: string): string {
  const words = name.split(/\s+/).filter(Boolean);
  return words
    .slice(0, 2)
    .map((word) => [...word][0]?.toUpperCase() ?? '')
    .join('');
}

/** A person's name, or "You" for the user before they give one. */
export function personName(t: Translate, person: Pick<Person, 'name' | 'isMe'>): string {
  return person.name || (person.isMe ? t('person-me') : '');
}

/** A line of a note without its Markdown marks. */
function plainLine(line: string): string {
  return line
    .replace(/^\s*(?:>\s*)*/, '')
    .replace(/^(?:#{1,6}\s+|[-*+]\s+(?:\[[ xX]\]\s+)?|\d+[.)]\s+)/, '')
    .replace(/!?\[\[([^\]]*)\]\]/g, '$1')
    .replace(/!?\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/(\*\*|__|~~)(.+?)\1/g, '$2')
    .replace(/(?<![\w*])\*(?!\s)(.+?)(?<!\s)\*(?![\w*])/g, '$1')
    .replace(/(?<![\w_])_(?!\s)(.+?)(?<!\s)_(?![\w_])/g, '$1')
    .replace(/`([^`]*)`/g, '$1')
    .replace(/\s+/g, ' ')
    .trim();
}

/** A line that ends a sentence or a clause: the next one follows it after a space. */
const ENDS_CLAUSE = /[.,;:!?…]["'”’)\]]*$/;

/**
 * A quote from a note as plain text: the Markdown marks (emphasis, code, headings, list and
 * quote markers, links, images) are dropped and the lines run together on one, with " · "
 * between two lines unless the first ends a sentence or a clause, so a heading and the list
 * under it don't read as one sentence. Display only: the stored quote is left as it is, so
 * it still matches the source it is opened in.
 */
export function plainQuote(quote: string): string {
  return quote
    .split('\n')
    .map(plainLine)
    .filter(Boolean)
    .reduce(
      (text, line) => (text ? `${text}${ENDS_CLAUSE.test(text) ? ' ' : ' · '}${line}` : line),
      '',
    );
}

/**
 * A quote as it is shown: a note's quote loses its Markdown marks; a meeting's quote is
 * speech and is shown as it is (`2 * 3`, `# 5`, `a > b` are not Markdown there).
 */
export function quoteText(source: Pick<SourceRow, 'kind'> | null | undefined, quote: string) {
  return source?.kind === 'note' ? plainQuote(quote) : quote;
}

/** The number a citation shows: its source's position in the page's list, from 1. */
export function citationNumber(sources: readonly SourceRow[], citation: Citation): number {
  return sources.findIndex((source) => source.id === citation.sourceId) + 1;
}

/** One citation per source, the first said: what an item shows next to its text. */
export function distinctCitations(citations: readonly Citation[]): Citation[] {
  const seen = new Set<string>();
  return citations.filter((citation) => {
    if (seen.has(citation.sourceId)) return false;
    seen.add(citation.sourceId);
    return true;
  });
}

/** Items of a page in force: decisions not replaced, requirements not dropped, open questions
 * not answered; every action, open or closed. */
export function inForce(items: readonly Item[], kind: Item['kind']): Item[] {
  return items.filter((item) => {
    if (item.kind !== kind) return false;
    if (kind === 'decision' || kind === 'requirement') return item.state === 'active';
    if (kind === 'openQuestion') return item.state === 'open';
    return true;
  });
}

/** What a citation opens, for its tooltip: the minute of a meeting, the passage of a note. */
export function citationHint(
  t: Translate,
  sourceName: string,
  source: SourceRow | undefined,
  citation: Citation,
): string {
  if (source?.kind === 'note') return t('cite-opens-passage', { source: sourceName });
  if (citation.atMs !== null)
    return t('cite-opens-at', { source: sourceName, at: formatClock(citation.atMs) });
  return sourceName;
}
