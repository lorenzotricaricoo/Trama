import type { Translate } from '../i18n/catalogs';
import type { SourceRow } from '../notes/api';
import { formatClock } from '../recording/format';
import type { Citation, Item, ProjectPage } from './api';
import { citationNumber, distinctCitations, personName, projectLists } from './format';

interface BriefFormat {
  t: Translate;
  /** The name of a source as lists show it. */
  sourceName: (source: SourceRow) => string;
  /** A day, as the page shows it. */
  day: (at: number | string) => string;
}

/** `[2 · 12:44]`: the source's number, and the minute in a meeting. */
function cite(sources: readonly SourceRow[], citation: Citation): string {
  const n = citationNumber(sources, citation);
  if (n === 0) return '';
  return citation.atMs === null ? `[${n}]` : `[${n} · ${formatClock(citation.atMs)}]`;
}

function cites(sources: readonly SourceRow[], citations: readonly Citation[]): string {
  const marks = distinctCitations(citations)
    .map((citation) => cite(sources, citation))
    .filter(Boolean);
  return marks.length === 0 ? '' : ` ${marks.join(' ')}`;
}

/** A Markdown line can't start a heading or a list by accident: keep items on one line. */
const oneLine = (text: string) => text.replace(/\s+/g, ' ').trim();

/**
 * Text written by the curator's model (#250), on one line and as literal Markdown: a link,
 * an image, emphasis, code or HTML in it stays text where the brief is pasted, so a link
 * the model was talked into writing never hides where it points. A heading, list or quote
 * marker at its start is escaped too, for text that opens a line.
 */
export function plainMarkdown(text: string): string {
  return oneLine(text)
    .replace(/[\\`*_[\]<>~]/g, '\\$&')
    .replace(/^([#+-])/, '\\$1')
    .replace(/^(\d+)([.)])/, '$1\\$2');
}

/**
 * The project as Markdown for an assistant such as Claude: the overview, the items in force
 * with their citations, the people and the numbered sources the citations point to. The
 * less certain items come apart, under a title that says so.
 */
export function projectBrief(page: ProjectPage, format: BriefFormat): string {
  const { t, sourceName, day } = format;
  const { project, sources } = page;
  const people = new Map(page.people.map((person) => [person.id, person]));
  const lines: string[] = [`# ${oneLine(project.name)}`, ''];

  const overview = page.overview?.sentences ?? [];
  if (overview.length > 0) {
    lines.push(
      overview
        .map((sentence) => plainMarkdown(sentence.text) + cites(sources, sentence.citations))
        .join(' '),
      '',
    );
  } else if (project.description.trim()) {
    lines.push(plainMarkdown(project.description), '');
  }
  if (project.aliases.length > 0) {
    lines.push(t('brief-aliases', { aliases: project.aliases.join(', ') }), '');
  }

  // The lists in force, as the core gives them; what the curator is less sure of is said
  // apart, as mentioned (ADR 0010).
  const lists = projectLists(page);
  const section = (title: string, items: Item[], line: (item: Item) => string) => {
    if (items.length === 0) return;
    lines.push(`## ${title}`, '');
    for (const item of items) lines.push(line(item) + cites(sources, item.citations));
    lines.push('');
  };
  // One line per item; `kind` names its kind, for the items said apart.
  const line = (item: Item, kind = false) => {
    const label = kind ? `${t('item-kind', { kind: item.kind })}: ` : '';
    const text = label + plainMarkdown(item.text);
    switch (item.kind) {
      case 'decision':
        return `- ${text} (${day(item.decidedOn ?? item.createdAt)})`;
      case 'action': {
        const owner = item.ownerId ? people.get(item.ownerId) : undefined;
        const details = [
          owner ? plainMarkdown(personName(t, owner)) : '',
          item.dueOn ? t('brief-due', { date: day(item.dueOn) }) : '',
          item.state === 'dropped' ? t('action-dropped') : '',
        ].filter(Boolean);
        const box = item.state === 'open' ? '[ ]' : '[x]';
        return `- ${box} ${text}${details.length ? ` — ${details.join(' · ')}` : ''}`;
      }
      default:
        return `- ${text}`;
    }
  };
  const LISTS = ['decisions', 'requirements', 'actions', 'questions'] as const;
  const titles = {
    decisions: 'project-decisions',
    requirements: 'project-requirements',
    actions: 'project-actions',
    questions: 'project-questions',
  } as const;
  for (const key of LISTS) section(t(titles[key]), lists[key].sure, (item) => line(item));
  section(
    t('brief-less-certain'),
    LISTS.flatMap((key) => lists[key].unsure),
    (item) => line(item, true),
  );

  if (page.people.length > 0) {
    lines.push(`## ${t('project-people')}`, '');
    for (const person of page.people) {
      const name = plainMarkdown(personName(t, person));
      lines.push(person.role ? `- ${name} — ${plainMarkdown(person.role)}` : `- ${name}`);
    }
    lines.push('');
  }

  if (sources.length > 0) {
    lines.push(`## ${t('project-sources')}`, '');
    sources.forEach((source, index) => {
      const kind = source.kind === 'meeting' ? t('brief-meeting') : t('brief-note');
      lines.push(
        `${index + 1}. ${oneLine(sourceName(source))} — ${kind}, ${day(source.occurredAt)}`,
      );
    });
    lines.push('');
  }

  return `${lines.join('\n').trimEnd()}\n`;
}
