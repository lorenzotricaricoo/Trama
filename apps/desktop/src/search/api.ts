import { invoke } from '@tauri-apps/api/core';
import type { Citation, Item, Person, Project } from '../knowledge/api';
import type { SourceRow } from '../notes/api';

/** A project found by its name or another name (see `src-tauri/src/search.rs`). */
export interface ProjectHit {
  project: Project;
  field: 'name' | 'alias';
  /** The name or other name that matched; each match sits between U+0002 and U+0003. */
  excerpt: string;
}

/** A person found by their name or another name. */
export interface PersonHit {
  person: Person;
  field: 'name' | 'alias';
  excerpt: string;
}

/** Where an item found by a search is shown. */
export type ItemPlace =
  | { page: 'project'; id: string }
  | { page: 'person'; id: string }
  | { page: 'source'; source: SourceRow; citation: Citation };

/** A decision, an action, a requirement or an open question found by its text. */
export interface ItemHit {
  item: Item;
  /** The text around the match. */
  excerpt: string;
  project: Project | null;
  /** What opening it shows: its project's page, its owner's page, or its source. */
  opens: ItemPlace;
}

export interface KnowledgeResults {
  projects: ProjectHit[];
  people: PersonHit[];
  items: ItemHit[];
}

/**
 * Projects, people and items whose name, other name or text contains every word typed,
 * ignoring case and accents, best first, at most `limit` of each kind.
 */
export const searchKnowledge = (query: string, options: { limit?: number } = {}) =>
  invoke<KnowledgeResults>('search_knowledge', { query, limit: options.limit ?? null });
