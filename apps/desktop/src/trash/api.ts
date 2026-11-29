import { invoke } from '@tauri-apps/api/core';
import type { SourceRow } from '../notes/api';

/** A source in the trash (see `src-tauri/src/trash.rs`). */
export interface TrashedSource extends SourceRow {
  /** When it was moved to the trash. */
  deletedAt: number;
  /** When it goes for good, unless restored first. */
  expiresAt: number;
}

/**
 * Moves a meeting or a note to the trash. Rejects with `source_recording` or
 * `source_transcribing` for a meeting that is not done.
 */
export const trashSource = (id: string) => invoke<void>('trash_source', { id });

/** Takes a source out of the trash. */
export const restoreSource = (id: string) => invoke<void>('restore_source', { id });

/** Deletes a source in the trash for good, now. It can't be undone. */
export const deleteSourceForGood = (id: string) => invoke<void>('delete_source_for_good', { id });

/** The sources in the trash, most recently moved first. */
export const listTrash = () => invoke<TrashedSource[]>('list_trash');
