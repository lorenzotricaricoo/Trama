import {
  commands,
  type DoubtCardView,
  type DoubtOptionView,
  type DoubtSubjectView,
  type OtherAnswerInput,
  type ProjectOverridesInput,
  type ProjectSideView,
  type ProposedProjectView,
} from '../bindings';
import type { KnowledgeKind } from '../knowledge/useKnowledgeRevision';

/**
 * The doubts commands (see `src-tauri/src/doubts.rs`). The types are generated from Rust
 * (`src/bindings.ts`); the names below are the ones the screens use.
 */

export type { DoubtKind } from '../bindings';

/** A project as a doubt proposes it. */
export type ProposedProject = ProposedProjectView;
/** One of two projects that may be the same, with the quotes from its own sources. */
export type ProjectSide = ProjectSideView;
/** What a doubt is about (see `crates/core/src/knowledge/views/doubts.rs`). */
export type DoubtSubject = DoubtSubjectView;
/** An answer a card offers. */
export type DoubtOption = DoubtOptionView;
/** A card of the Doubts screen. */
export type DoubtCard = DoubtCardView;

/** "Yes, but": another name, icon or colour for a new project; what is left out stays. */
export type ProjectOverrides = {
  [K in keyof ProjectOverridesInput]?: NonNullable<ProjectOverridesInput[K]>;
};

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
  return commands.listDoubts();
}

export function doubtCount(): Promise<number> {
  return commands.doubtCount();
}

/** The key of the answer naming another person or project than those proposed (#148). */
export const OTHER_OPTION = 'other';

/** Another person or project: existing ones by id, and the name of one to create. */
export type OtherAnswer = Required<OtherAnswerInput>;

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
  return commands.answerDoubt(
    id,
    option,
    project
      ? { name: project.name ?? null, icon: project.icon ?? null, color: project.color ?? null }
      : null,
    other ?? null,
  );
}

export function skipDoubt(id: string): Promise<null> {
  return commands.skipDoubt(id);
}

export function reopenDoubt(id: string): Promise<null> {
  return commands.reopenDoubt(id);
}

/** Takes an answer back; resolves with the doubts open again: this one, then those
 * answered with it. */
export function unanswerDoubt(id: string): Promise<string[]> {
  return commands.unanswerDoubt(id);
}
