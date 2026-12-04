import { invoke } from '@tauri-apps/api/core';
import type { Citation, ItemKind, ProjectColor } from '../knowledge/api';
import type { KnowledgeKind } from '../knowledge/useKnowledgeRevision';
import type { SourceRow } from '../notes/api';

export type DoubtKind =
  | 'newProject'
  | 'assignment'
  | 'samePerson'
  | 'sameProject'
  | 'item'
  | 'closeAction'
  | 'replaceDecision';

/** A project as a doubt proposes it. */
export interface ProposedProject {
  name: string;
  description: string;
  icon: string | null;
  color: ProjectColor | null;
}

/** One of two projects that may be the same, with the quotes from its own sources. */
export interface ProjectSide extends ProposedProject {
  id: string;
  quotes: Citation[];
}

/** What a doubt is about (see `crates/core/src/knowledge/views/doubts.rs`). */
export interface DoubtSubject {
  /** The statement, the person or the action the question is about. */
  text: string | null;
  /** The known item it updates or replaces, the new statement, the known person. */
  other: string | null;
  itemKind: ItemKind | null;
  /** For an item: the proposal updates a known item. */
  updates: boolean;
  project: ProposedProject | null;
  /** For `sameProject`: the project that would be merged, then the one it would join. */
  projects: ProjectSide[];
  /** For `closeAction`: asked by the maintenance pass because nobody mentions the action
   * any more ("is it still open?"), not because a source says it is done. */
  stale: boolean;
  /** For a stale action: when the newest source quoting it happened. */
  quietSince: number | null;
  /** For a stale action: whole days since then, at least one. */
  quietDays: number | null;
  /**
   * The people or projects the picker of another answer leaves out: those the question is
   * about, and the projects the source already belongs to.
   */
  excluded: string[];
  /** The projects the picker starts with ticked: for an assignment, the proposed one. */
  preselected: string[];
}

export interface DoubtOption {
  /** `yes`, `no`, `person:<id>`, `project:<id>`, or for a stale action `open`, `done` and
   * `dropped`. */
  key: string;
  /** For `person:<id>`: their name. */
  person: string | null;
  /** For `project:<id>`: its name. */
  project: string | null;
}

/** A card of the Doubts screen. */
export interface DoubtCard {
  id: string;
  kind: DoubtKind;
  state: 'open' | 'skipped';
  createdAt: number;
  confidence: number | null;
  source: SourceRow | null;
  quotes: Citation[];
  /** The sources of the quotes: several for a doubt of the maintenance pass. */
  sources: SourceRow[];
  /** The key of the option the curator proposes. */
  proposal: string;
  options: DoubtOption[];
  subject: DoubtSubject;
  /**
   * The other waiting cards an answer to this one settles too, as the core says (the same
   * new project proposed for other sources).
   */
  together: string[];
}

/** "Yes, but": another name, icon or colour for a new project. */
export interface ProjectOverrides {
  name?: string;
  icon?: string;
  color?: ProjectColor;
}

/**
 * What `list_doubts` reads: the doubts, and the sources, quotes, people and projects a
 * card shows.
 */
export const DOUBT_KINDS: readonly KnowledgeKind[] = [
  'doubts',
  'people',
  'projects',
  'sources',
  'items',
];

export function listDoubts(): Promise<DoubtCard[]> {
  return invoke<DoubtCard[]>('list_doubts');
}

export function doubtCount(): Promise<number> {
  return invoke<number>('doubt_count');
}

/** The key of the answer naming another person or project than those proposed (#148). */
export const OTHER_OPTION = 'other';

/** Another person or project: existing ones by id, and the name of one to create. */
export interface OtherAnswer {
  ids: string[];
  newName: string | null;
}

/**
 * What `answer_doubt` says when the card is out of date: the doubt was answered, no longer
 * applies, or a record chosen is gone. The list is read again.
 */
export const DOUBT_CHANGED = 'doubt_changed';
/** What `answer_doubt` says when the name of a new person or project is someone's. */
export const NAME_TAKEN = 'name_taken';

/** Why an answer naming other records came back to the picker. */
export interface PickRetry {
  answer: OtherAnswer;
  reason: 'failed' | 'nameTaken';
}

/**
 * Answers a doubt; resolves with the doubts the core answered: this one, then those
 * answered with it (the same new project, proposed for other sources).
 */
export function answerDoubt(
  id: string,
  option: string,
  project?: ProjectOverrides,
  other?: OtherAnswer,
): Promise<string[]> {
  return invoke<string[]>('answer_doubt', {
    id,
    option,
    project: project ?? null,
    other: other ?? null,
  });
}

export function skipDoubt(id: string): Promise<void> {
  return invoke('skip_doubt', { id });
}

export function reopenDoubt(id: string): Promise<void> {
  return invoke('reopen_doubt', { id });
}

/** Takes an answer back; resolves with the doubts open again: this one, then those
 * answered with it. */
export function unanswerDoubt(id: string): Promise<string[]> {
  return invoke<string[]>('unanswer_doubt', { id });
}
