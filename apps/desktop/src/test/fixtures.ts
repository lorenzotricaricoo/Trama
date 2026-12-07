import type { PersonRow, Project, ProjectRow } from '../knowledge/api';
import type { SourceRow } from '../notes/api';

/**
 * A row of the Sources list that took place `at` and was not edited since: a ready meeting or
 * a note, with no title, preview or length unless `fields` says so.
 */
export function sourceRow(
  at: number,
  fields: Partial<SourceRow> & Pick<SourceRow, 'id' | 'kind'>,
): SourceRow {
  return {
    title: '',
    occurredAt: at,
    updatedAt: at,
    preview: null,
    status: fields.kind === 'meeting' ? 'ready' : null,
    durationMs: null,
    trashBlocked: null,
    ...fields,
  };
}

/** A row of the People list, of someone other than the user, with no actions or mentions. */
export function personRow(id: string, name: string, role = '', aliases: string[] = []): PersonRow {
  return {
    id,
    name,
    role,
    isMe: false,
    aliases,
    openActions: 0,
    lessCertainOpenActions: 0,
    mentions: 0,
  };
}

/** A project created `at` and not edited since, with no description or aliases. */
export function project(
  at: number,
  fields: Partial<Project> & Pick<Project, 'id' | 'name' | 'icon' | 'color'>,
): Project {
  return {
    description: '',
    aliases: [],
    archived: false,
    createdAt: at,
    updatedAt: at,
    ...fields,
  };
}

/** A card of the Projects list: [`project`] with nothing counted yet. */
export function projectRow(
  at: number,
  fields: Partial<ProjectRow> & Pick<ProjectRow, 'id' | 'name' | 'icon' | 'color'>,
): ProjectRow {
  return {
    ...project(at, fields),
    decisions: 0,
    openActions: 0,
    lessCertainDecisions: 0,
    lessCertainOpenActions: 0,
    sources: 0,
    ...fields,
  };
}
