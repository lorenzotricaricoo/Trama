import { invoke } from '@tauri-apps/api/core';
import type { Citation, ItemKind, ProjectColor } from '../knowledge/api';
import type { SourceRow } from '../notes/api';

/** Sent by the core when the doubts waiting change outside this window's own answers. */
export const DOUBTS_EVENT = 'doubts';

export type DoubtKind =
  'newProject' | 'assignment' | 'samePerson' | 'item' | 'closeAction' | 'replaceDecision';

/** A project as a doubt proposes it. */
export interface ProposedProject {
  name: string;
  description: string;
  icon: string | null;
  color: ProjectColor | null;
}

/** What a doubt is about (see `src-tauri/src/doubts.rs`). */
export interface DoubtSubject {
  /** The statement, the person or the action the question is about. */
  text: string | null;
  /** The known item it updates or replaces, the new statement, the known person. */
  other: string | null;
  itemKind: ItemKind | null;
  /** For an item: the proposal updates a known item. */
  updates: boolean;
  project: ProposedProject | null;
}

export interface DoubtOption {
  /** `yes`, `no` or `person:<id>`. */
  key: string;
  /** For `person:<id>`: their name. */
  person: string | null;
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
  /** The key of the option the curator proposes. */
  proposal: string;
  options: DoubtOption[];
  subject: DoubtSubject;
}

/** "Yes, but": another name, icon or colour for a new project. */
export interface ProjectOverrides {
  name?: string;
  icon?: string;
  color?: ProjectColor;
}

export function listDoubts(): Promise<DoubtCard[]> {
  return invoke<DoubtCard[]>('list_doubts');
}

export function doubtCount(): Promise<number> {
  return invoke<number>('doubt_count');
}

export function answerDoubt(id: string, option: string, project?: ProjectOverrides): Promise<void> {
  return invoke('answer_doubt', { id, option, project: project ?? null });
}

export function skipDoubt(id: string): Promise<void> {
  return invoke('skip_doubt', { id });
}

export function reopenDoubt(id: string): Promise<void> {
  return invoke('reopen_doubt', { id });
}

export function unanswerDoubt(id: string): Promise<void> {
  return invoke('unanswer_doubt', { id });
}
