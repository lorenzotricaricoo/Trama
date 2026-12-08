import type { SourceKind } from '../bindings';
import { FileTextIcon, NoteIcon, WaveformIcon, type Icon } from './icons';

/** The icon of a source of this kind: a meeting's sound, a note, a document's page (#433). */
export function sourceIcon(kind: SourceKind): Icon {
  if (kind === 'meeting') return WaveformIcon;
  return kind === 'document' ? FileTextIcon : NoteIcon;
}
