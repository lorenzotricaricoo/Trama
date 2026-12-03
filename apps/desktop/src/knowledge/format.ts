import { useCallback, useMemo, useSyncExternalStore } from 'react';
import { useI18n } from '../i18n/I18nProvider';
import type { Translate } from '../i18n/catalogs';
import type { SourceRow } from '../notes/api';
import { formatClock } from '../recording/format';
import type { Citation, Item, Person, ProjectLists, ProjectPage } from './api';

/** A calendar date (`YYYY-MM-DD`) as a local timestamp, so it is not shifted by the zone. */
export function calendarDate(date: string): number {
  const [year = 1970, month = 1, day = 1] = date.split('-').map(Number);
  return new Date(year, month - 1, day).getTime();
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
    (at: number | string, now?: number) => {
      const time = typeof at === 'string' ? calendarDate(at) : at;
      return new Date(time).getFullYear() === new Date(now ?? today).getFullYear()
        ? formats.short.format(time)
        : formats.long.format(time);
    },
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

/** The marks that start a heading or a list item, after the quote markers. */
const BULLET_MARK = /^(?:#{1,6}\s+|[-*+]\s+(?:\[[ xX]\]\s+)?)/;
const LIST_MARK = /^(?:#{1,6}\s+|[-*+]\s+(?:\[[ xX]\]\s+)?|\d+[.)]\s+)/;

/** A line of a note without its Markdown marks. The number of a numbered item goes only
 * when the line is one (`numbered`): inside a paragraph, `2024. Then more` keeps its year. */
function plainLine(line: string, numbered: boolean): string {
  return line
    .replace(/^\s*(?:>\s*)*/, '')
    .replace(numbered ? LIST_MARK : BULLET_MARK, '')
    .replace(/!?\[\[([^\]]*)\]\]/g, '$1')
    .replace(/!?\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/(\*\*|__|~~)(.+?)\1/g, '$2')
    .replace(/(?<![\w*])\*(?!\s)(.+?)(?<!\s)\*(?![\w*])/g, '$1')
    .replace(/(?<![\w_])_(?!\s)(.+?)(?<!\s)_(?![\w_])/g, '$1')
    .replace(/`([^`]*)`/g, '$1')
    .replace(/\s+/g, ' ')
    .trim();
}

/** Text that ends a sentence or a clause: what follows needs no separator. */
const ENDS_CLAUSE = /[.,;:!?…]["'”’)\]]*$/;

/** A line that starts a block of its own wherever it is: a heading, a bulleted item. */
const STARTS_BLOCK = /^\s*(?:>\s*)*(?:#{1,6}\s|[-*+]\s)/;
/** A line that looks like a numbered item. It is one at the start of a block, in a list, or
 * as item 1; inside a paragraph it is text (CommonMark's rule). */
const NUMBERED = /^\s*(?:>\s*)*\d+[.)]\s/;
const FIRST_NUMBERED = /^\s*(?:>\s*)*0*1[.)]\s/;
/** A heading: the line after it starts a new block even without a blank line. */
const HEADING = /^\s*(?:>\s*)*#{1,6}\s/;
/** A line inside a block quote. */
const QUOTED = /^\s*>/;
/** Lines that show no text: a code fence, a rule, a setext heading's underline. Each ends
 * the block before it. */
const NO_TEXT = /^\s*(?:>\s*)*(?:`{3,}.*|~{3,}.*|([-*_])(?:\s*\1){2,}\s*|=+\s*|-+\s*)$/;

/**
 * A quote from a note as plain text: the Markdown marks (emphasis, code, headings, list and
 * quote markers, links, images, code fences, rules) are dropped and the lines run together
 * on one. Between two blocks (after a blank line, a heading or a rule, before a heading or a
 * list item, into or out of a block quote) goes `separator`, so a heading and the list
 * under it don't read as one sentence; not after a block that ends a sentence or a clause.
 * A paragraph wrapped on several lines goes on after a space, as Markdown shows it. Display
 * only: the stored quote is left as it is, so it still matches the source it is opened in.
 */
export function plainQuote(quote: string, separator = ' · '): string {
  let text = '';
  // The next line starts a block: the first one, or after a blank line, a heading, a rule.
  let blockStart = true;
  let inList = false;
  let quoted = false;
  for (const raw of quote.split(/\r\n?|\n/)) {
    if (NO_TEXT.test(raw)) {
      blockStart = true;
      inList = false;
      continue;
    }
    const inQuote = QUOTED.test(raw);
    const numbered: boolean =
      NUMBERED.test(raw) &&
      (blockStart || inList || inQuote !== quoted || FIRST_NUMBERED.test(raw));
    const line = plainLine(raw, numbered);
    if (!line) {
      blockStart = true;
      inList = false;
      continue;
    }
    const heading = HEADING.test(raw);
    const item: boolean = numbered || (STARTS_BLOCK.test(raw) && !heading);
    if (text) {
      const boundary = blockStart || item || heading || inQuote !== quoted;
      text += boundary && !ENDS_CLAUSE.test(text) ? separator : ' ';
    }
    text += line;
    blockStart = heading;
    // A wrapped line of an item stays in the list: the next number is an item too.
    inList = item || (inList && !heading);
    quoted = inQuote;
  }
  return text;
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

/** The lists of a project page, the core's ids resolved to its items. */
export function projectLists(
  page: ProjectPage,
): Record<keyof ProjectLists, { sure: Item[]; unsure: Item[] }> {
  const items = new Map(page.items.map((item) => [item.id, item]));
  const pick = (ids: readonly string[]) =>
    ids.map((id) => items.get(id)).filter((item): item is Item => item !== undefined);
  const split = ({ sure, unsure }: ProjectLists[keyof ProjectLists]) => ({
    sure: pick(sure),
    unsure: pick(unsure),
  });
  return {
    decisions: split(page.lists.decisions),
    requirements: split(page.lists.requirements),
    actions: split(page.lists.actions),
    questions: split(page.lists.questions),
  };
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
