import {
  commands,
  type ExportPayload,
  type ExportProgressPayload,
  type SpeakerLabels,
} from '../bindings';

/**
 * Taking the knowledge out as files (#388; see `src-tauri/src/export.rs`): a page saved as
 * Markdown, and the export of the whole library. The shell asks where in the system's own
 * panel; the frontend never names a path. Every failure rejects with an error code.
 */

/** A finished export of the library: where it is, and what it holds. */
export type LibraryExport = ExportPayload;
/** How far the export of the library is. */
export type ExportProgress = ExportProgressPayload;
/** What a transcript calls who spoke. */
export type { SpeakerLabels };

/** The event that tells how far the export of the library is. */
export const EXPORT_EVENT = 'export-progress';

/** What can be saved as Markdown. */
export type MarkdownPage = 'meeting' | 'note' | 'project' | 'person';

/**
 * Saves a page as Markdown where the user chooses: the name of the file written, `null`
 * when the panel is cancelled. `title` and `filter` are the panel's.
 */
export function saveMarkdown(
  page: MarkdownPage,
  id: string,
  labels: SpeakerLabels,
  title: string,
  filter: string,
): Promise<string | null> {
  switch (page) {
    case 'meeting':
      return commands.saveMeetingMarkdown(id, labels, title, filter);
    case 'note':
      return commands.saveNoteMarkdown(id, labels, title, filter);
    case 'project':
      return commands.saveProjectMarkdown(id, title, filter);
    case 'person':
      return commands.savePersonMarkdown(id, title, filter);
  }
}

export const exportLibrary = (title: string, labels: SpeakerLabels) =>
  commands.exportLibrary(title, labels);

export const cancelExport = () => commands.cancelExport();

export const revealExport = () => commands.revealExport();
