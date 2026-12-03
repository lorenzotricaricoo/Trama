import type { Translate } from '../i18n/catalogs';
import { OTHER_OPTION, type DoubtCard } from './api';

/** An answer on a card: one of the doubt's options, or "yes, but" for a new project. */
export interface Choice {
  /** The option it answers with. */
  option: string;
  label: string;
  /** The curator's proposal. */
  proposal: boolean;
  /** "Yes, but": opens the editor of the new project before answering. */
  edit: boolean;
  /** "It's someone else…", "Another project…": opens the picker before answering. */
  pick: boolean;
}

/** What the picker of another answer chooses among, and whether several at once. */
export interface PickKind {
  records: 'person' | 'project';
  multiple: boolean;
}

/**
 * Whether a card can be answered with another person or project than those proposed
 * (#148): two people or two projects that may be the same take one, an assignment or a
 * new project one or more projects.
 */
export function pickKind(card: DoubtCard): PickKind | null {
  switch (card.kind) {
    case 'samePerson':
      return { records: 'person', multiple: false };
    case 'sameProject':
      return { records: 'project', multiple: false };
    case 'assignment':
    case 'newProject':
      return { records: 'project', multiple: true };
    default:
      return null;
  }
}

const q = (text: string | null) => text ?? '';

/** The question a card asks, from its kind and what it is about. */
export function question(t: Translate, card: DoubtCard): string {
  const { subject } = card;
  switch (card.kind) {
    case 'newProject':
      return t('doubt-q-new-project', { name: q(subject.project?.name ?? null) });
    case 'assignment':
      return subject.project
        ? t('doubt-q-assignment', { project: subject.project.name })
        : t('doubt-q-generic');
    case 'samePerson': {
      const people = card.options.filter((option) => option.person !== null);
      if (!subject.text) return t('doubt-q-generic');
      return people.length > 1
        ? t('doubt-q-same-person-many', { name: subject.text })
        : t('doubt-q-same-person', { name: subject.text, other: q(people[0]?.person ?? null) });
    }
    case 'sameProject':
      return subject.text && subject.other
        ? t('doubt-q-same-project', { name: subject.text, other: subject.other })
        : t('doubt-q-generic');
    case 'item':
      if (!subject.text) return t('doubt-q-generic');
      return subject.updates && subject.other
        ? t('doubt-q-item-update', { text: subject.text, other: subject.other })
        : t('doubt-q-item', { kind: subject.itemKind ?? 'decision', text: subject.text });
    case 'closeAction':
      if (!subject.text) return t('doubt-q-generic');
      return subject.stale
        ? t('doubt-q-stale-action', { text: subject.text })
        : t('doubt-q-close-action', { text: subject.text });
    case 'replaceDecision':
      return subject.text && subject.other
        ? t('doubt-q-replace', { text: subject.text, other: subject.other })
        : t('doubt-q-generic');
  }
}

/** The answers to a stale action ("is it still open?"), by option key. */
const STALE_LABELS: Record<string, string> = {
  open: 'doubt-a-still-open',
  done: 'doubt-a-done',
  dropped: 'doubt-a-dropped',
};

function optionLabel(t: Translate, card: DoubtCard, key: string, many: boolean): string {
  const option = card.options.find((candidate) => candidate.key === key);
  const person = option?.person;
  const yes = key === 'yes';
  switch (card.kind) {
    case 'newProject':
      return yes ? t('doubt-a-create') : t('doubt-a-not-project');
    case 'assignment':
      return yes
        ? t('doubt-a-assign', { project: q(card.subject.project?.name ?? null) })
        : t('doubt-a-not-assign');
    case 'samePerson':
      if (person) return many ? t('doubt-a-is-person', { name: person }) : t('doubt-a-merge');
      return many ? t('doubt-a-new-person') : t('doubt-a-two-people');
    case 'sameProject':
      return option?.project
        ? t('doubt-a-merge-project', { name: option.project })
        : t('doubt-a-two-projects');
    case 'item':
      if (card.subject.updates) return yes ? t('doubt-a-update') : t('doubt-a-keep-both-items');
      return yes ? t('doubt-a-add') : t('doubt-a-skip-item');
    case 'closeAction': {
      const stale = card.subject.stale ? STALE_LABELS[key] : undefined;
      if (stale) return t(stale);
      return yes ? t('doubt-a-close') : t('doubt-a-keep-open');
    }
    case 'replaceDecision':
      return yes ? t('doubt-a-replace') : t('doubt-a-keep-both');
  }
}

/**
 * The answers a card offers, in order (keys 1 to 5): the doubt's options, the proposal
 * first as the curator sends it; a new project also offers "yes, but" right after "yes".
 * A doubt about people or projects ends with "someone else" or "another project".
 */
export function choices(t: Translate, card: DoubtCard): Choice[] {
  const many = card.options.filter((option) => option.person !== null).length > 1;
  const list: Choice[] = [];
  for (const option of card.options) {
    list.push({
      option: option.key,
      label: optionLabel(t, card, option.key, many),
      proposal: option.key === card.proposal,
      edit: false,
      pick: false,
    });
    if (card.kind === 'newProject' && option.key === 'yes') {
      list.push({
        option: 'yes',
        label: t('doubt-a-yes-but'),
        proposal: false,
        edit: true,
        pick: false,
      });
    }
  }
  const pick = pickKind(card);
  if (pick) {
    list.push({
      option: OTHER_OPTION,
      label: t(pick.records === 'person' ? 'doubt-a-someone-else' : 'doubt-a-other-project'),
      proposal: false,
      edit: false,
      pick: true,
    });
  }
  return list;
}

/** Where the proposal sits among the choices. */
export function proposalIndex(list: readonly Choice[]): number {
  return Math.max(
    0,
    list.findIndex((choice) => choice.proposal),
  );
}

/** How far a card is dragged, or how fast, to count as an answer (the prototype's). */
const DRAG_DISTANCE = 110;
const DRAG_FLICK_SPEED = 600;
const DRAG_FLICK_DISTANCE = 30;

/**
 * What letting go of a dragged card does, from how far it moved and how fast (pixels per
 * second): right accepts the proposal, left skips, otherwise it goes back.
 */
export function dragOutcome(dx: number, vx: number): 'accept' | 'skip' | 'stay' {
  if (dx > DRAG_DISTANCE || (vx > DRAG_FLICK_SPEED && dx > DRAG_FLICK_DISTANCE)) return 'accept';
  if (dx < -DRAG_DISTANCE || (vx < -DRAG_FLICK_SPEED && dx < -DRAG_FLICK_DISTANCE)) return 'skip';
  return 'stay';
}

/** A project name as the core compares them: lower case, words only. */
export const folded = (name: string) =>
  name
    .split(/[^\p{L}\p{N}]+/u)
    .filter((word) => word !== '')
    .map((word) => word.toLowerCase())
    .join(' ');

/**
 * The cards among `ids` that the core answers together with `card`: new-project doubts
 * proposing the same project for other sources, so one answer settles them all.
 */
export function answeredWith(
  card: DoubtCard,
  ids: readonly string[],
  cards: ReadonlyMap<string, DoubtCard>,
): string[] {
  const proposed = card.kind === 'newProject' ? card.subject.project : null;
  const name = proposed ? folded(proposed.name) : '';
  if (name === '') return [];
  return ids.filter((id) => {
    const other = cards.get(id);
    return (
      id !== card.id &&
      other?.kind === 'newProject' &&
      other.subject.project !== null &&
      folded(other.subject.project.name) === name
    );
  });
}
