import type { Translate } from '../i18n/catalogs';
import { formatClock } from '../i18n/dates';
import type { SourceRow } from '../notes/api';
import type { Citation, Item, Person, ProjectLists, ProjectPage } from './api';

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

/** “p. 3”: the page of a PDF a citation is on; `null` for a source without pages. */
export function citationPage(t: Translate, citation: Pick<Citation, 'page'>): string | null {
  return citation.page === null ? null : t('cite-page', { page: citation.page });
}

/**
 * What a citation opens, for its tooltip: the minute of a meeting, the passage of a note
 * or a document, with its page for a PDF.
 */
export function citationHint(
  t: Translate,
  sourceName: string,
  source: SourceRow | undefined,
  citation: Citation,
): string {
  if (source?.kind === 'document' && citation.page !== null)
    return t('cite-opens-page', { source: sourceName, page: citation.page });
  if (source?.kind === 'note' || source?.kind === 'document')
    return t('cite-opens-passage', { source: sourceName });
  if (citation.atMs !== null)
    return t('cite-opens-at', { source: sourceName, at: formatClock(citation.atMs) });
  return sourceName;
}
