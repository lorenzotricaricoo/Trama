import { commands, type DocumentPayload } from '../bindings';

/**
 * The commands of a document's page (see `src-tauri/src/documents.rs`); its title is
 * renamed as a note's (`setNoteTitle`).
 */

/** A document with the text read from its file and the facts of the file. */
export type Document = DocumentPayload;

/** A document with its text and the facts of its file. */
export const getDocument = (id: string) => commands.getDocument(id);

/** Opens the copy of the file Trama keeps, with the system's application for it. */
export const openDocumentOriginal = (id: string) => commands.openDocumentOriginal(id);
