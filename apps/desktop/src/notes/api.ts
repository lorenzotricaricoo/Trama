import {
  commands,
  type CursorPayload,
  type HitPayload,
  type NotePayload,
  type SavedPayload,
  type SearchResultPayload,
  type SourceKind,
  type SourcePagePayload,
} from '../bindings';

/**
 * The notes and sources commands (see `src-tauri/src/notes.rs`). The types are generated
 * from Rust (`src/bindings.ts`); the names below are the ones the screens use.
 */

export type { SourceCounts, SourceRow, TrashBlock } from '../bindings';

/** A note with the text of its current version. */
export type Note = NotePayload;
/** What a save stored. */
export type Saved = SavedPayload;
/** Where a search found the words, in a source. */
export type SearchHit = HitPayload;
/** A source found by a search, with its best hits. */
export type SearchResult = SearchResultPayload;
/** Where a page of sources ends: pass it as `before` to get the next page. */
export type SourceCursor = CursorPayload;
/** A page of the Sources list. */
export type SourcePage = SourcePagePayload;

/** Which sources a list keeps by project: those of one project, or those of none. */
export type ProjectFilter = { project: string } | 'without';

/** Creates a note with the title and text typed so far; an empty title is left to the summary. */
export const createNote = (title: string, body: string) => commands.createNote(title, body);

/** Renames a note; an empty title goes back to the summary. Resolves to the title kept. */
export const setNoteTitle = (id: string, title: string) => commands.setNoteTitle(id, title);

/** Opens a web or mail link of the preview in the default app. */
export const openLink = (url: string) => commands.openLink(url);

/** Saves the text of a note; resolves once the core has committed it. */
export const saveNote = (id: string, body: string) => commands.saveNote(id, body);

/** A note with the text of its current version. */
export const getNote = (id: string) => commands.getNote(id);

/**
 * A page of sources not in the trash, newest first, optionally of one kind and of one
 * project (or of none), each with its projects.
 */
export const listSources = (
  options: {
    kind?: SourceKind;
    project?: ProjectFilter;
    before?: SourceCursor;
    limit?: number;
  } = {},
) =>
  commands.listSources(
    options.kind ?? null,
    options.before ?? null,
    options.limit ?? null,
    typeof options.project === 'object' ? options.project.project : null,
    options.project === 'without',
  );

/** Sources containing every word typed, best first, optionally of one kind. */
export const searchSources = (query: string, options: { kind?: SourceKind; limit?: number } = {}) =>
  commands.searchSources(query, options.kind ?? null, options.limit ?? null);

/**
 * How many meetings and notes are not in the trash (of one project, when given), and how
 * many sources belong to no project.
 */
export const sourceCounts = (project?: string) => commands.sourceCounts(project ?? null);
