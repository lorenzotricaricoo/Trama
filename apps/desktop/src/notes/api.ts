import { invoke } from '@tauri-apps/api/core';

/** A note as the core sends it (see `src-tauri/src/notes.rs`). */
export interface Note {
  id: string;
  /** Empty until a summary or the user gives one. */
  title: string;
  /** Markdown text of the current version. */
  body: string;
  versionNumber: number;
  /** When the note happened: written, or for an imported note its file's last change. */
  occurredAt: number;
  createdAt: number;
  updatedAt: number;
  /** Its name as lists show it: the title, else its first line; null for neither. */
  name: string | null;
}

/** What a save stored. */
export interface Saved {
  versionNumber: number;
  savedAt: number;
}

/** A row of the Sources list. */
export interface SourceRow {
  id: string;
  kind: 'meeting' | 'note';
  title: string;
  occurredAt: number;
  updatedAt: number;
  /** For a note: its first line of text, shown while it has no title. */
  preview: string | null;
  /** For a meeting: where it is in its life. */
  status: 'recording' | 'processing' | 'ready' | 'failed' | null;
  /** For a meeting: its length, once known. */
  durationMs: number | null;
  /** The projects it belongs to, by name; only in the Sources list and its search. */
  projectIds?: string[];
  /** Why it can't go to the trash now: a meeting that records or is transcribed. */
  trashBlocked: TrashBlock | null;
}

/** Why a source can't go to the trash now (see `knowledge/views/mod.rs`). */
export type TrashBlock = 'recording' | 'transcribing';

/** Where a search found the words, in a source. */
export interface SearchHit {
  kind: 'title' | 'transcript' | 'note' | 'recordingNote';
  /** The text around the match; each match sits between U+0002 and U+0003. */
  excerpt: string;
  /** Where it is in a meeting, from its start. */
  atMs: number | null;
}

/** A source found by a search, with its best hits. */
export interface SearchResult {
  source: SourceRow;
  hits: SearchHit[];
}

/** How many sources there are of each kind. */
export interface SourceCounts {
  meetings: number;
  notes: number;
  /** Sources of every kind that belong to no project. */
  withoutProject: number;
  /** Sources in the trash, of every kind and project; unknown in search results. */
  trash?: number;
  /** How many days a source stays in the trash before it goes for good; unknown in search results. */
  trashRetentionDays?: number;
}

/** Which sources a list keeps by project: those of one project, or those of none. */
export type ProjectFilter = { project: string } | 'without';

/** Where a page of sources ends: pass it as `before` to get the next page. */
export interface SourceCursor {
  occurredAt: number;
  id: string;
}

/** A page of the Sources list. */
export interface SourcePage {
  sources: SourceRow[];
  /** The next page's cursor; null on the last page. */
  next: SourceCursor | null;
}

/** Creates a note with the title and text typed so far; an empty title is left to the summary. */
export const createNote = (title: string, body: string) =>
  invoke<Note>('create_note', { title, body });

/** Renames a note; an empty title goes back to the summary. Resolves to the title kept. */
export const setNoteTitle = (id: string, title: string) =>
  invoke<string>('set_note_title', { id, title });

/** Opens a web or mail link of the preview in the default app. */
export const openLink = (url: string) => invoke<void>('open_link', { url });

/** Saves the text of a note; resolves once the core has committed it. */
export const saveNote = (id: string, body: string) => invoke<Saved>('save_note', { id, body });

/** A note with the text of its current version. */
export const getNote = (id: string) => invoke<Note>('get_note', { id });

/**
 * A page of sources not in the trash, newest first, optionally of one kind and of one
 * project (or of none), each with its projects.
 */
export const listSources = (
  options: {
    kind?: SourceRow['kind'];
    project?: ProjectFilter;
    before?: SourceCursor;
    limit?: number;
  } = {},
) =>
  invoke<SourcePage>('list_sources', {
    kind: options.kind ?? null,
    before: options.before ?? null,
    limit: options.limit ?? null,
    project: typeof options.project === 'object' ? options.project.project : null,
    withoutProject: options.project === 'without',
  });

/** Sources containing every word typed, best first, optionally of one kind. */
export const searchSources = (
  query: string,
  options: { kind?: SourceRow['kind']; limit?: number } = {},
) =>
  invoke<SearchResult[]>('search_sources', {
    query,
    kind: options.kind ?? null,
    limit: options.limit ?? null,
  });

/**
 * How many meetings and notes are not in the trash (of one project, when given), and how
 * many sources belong to no project.
 */
export const sourceCounts = (project?: string) =>
  invoke<SourceCounts>('source_counts', { project: project ?? null });
