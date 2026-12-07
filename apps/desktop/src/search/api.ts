import { commands, type KnowledgeHits } from '../bindings';

/**
 * The knowledge search (see `src-tauri/src/search.rs`). The types are generated from Rust
 * (`src/bindings.ts`); the names below are the ones the screens use.
 */

export type { ItemHit, PersonHit, ProjectHit } from '../bindings';

/** What the command bar finds in the knowledge. */
export type KnowledgeResults = KnowledgeHits;

/**
 * Projects, people and items whose name, other name or text contains every word typed,
 * ignoring case and accents, best first, at most `limit` of each kind; when there are
 * none, those with some of the words, with `matched: 'some'`.
 */
export const searchKnowledge = (query: string, options: { limit?: number } = {}) =>
  commands.searchKnowledge(query, options.limit ?? null);
