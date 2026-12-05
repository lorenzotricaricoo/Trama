import { commands } from '../bindings';

/**
 * The trash commands (see `src-tauri/src/trash.rs`). The types are generated from Rust
 * (`src/bindings.ts`).
 */

export type { TrashedSource } from '../bindings';

/**
 * Moves a meeting or a note to the trash. Rejects with `source_recording` or
 * `source_transcribing` for a meeting that is not done.
 */
export const trashSource = (id: string) => commands.trashSource(id);

/** Takes a source out of the trash. */
export const restoreSource = (id: string) => commands.restoreSource(id);

/** Deletes a source in the trash for good, now. It can't be undone. */
export const deleteSourceForGood = (id: string) => commands.deleteSourceForGood(id);

/** The sources in the trash, most recently moved first. */
export const listTrash = () => commands.listTrash();
