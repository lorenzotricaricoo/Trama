import { invoke } from '@tauri-apps/api/core';
import type { SourceRow } from '../notes/api';

/** One of the six project colours (`docs/design/tokens.css`). */
export type ProjectColor = 'pc1' | 'pc2' | 'pc3' | 'pc4' | 'pc5' | 'pc6';

export const PROJECT_COLORS: readonly ProjectColor[] = ['pc1', 'pc2', 'pc3', 'pc4', 'pc5', 'pc6'];

/** A project as the core sends it (see `src-tauri/src/knowledge.rs`). */
export interface Project {
  id: string;
  name: string;
  description: string;
  /** A Phosphor icon name, for example `globe-hemisphere-west`. */
  icon: string | null;
  color: ProjectColor | null;
  aliases: string[];
  archived: boolean;
  createdAt: number;
  updatedAt: number;
}

/** A card of the Projects list. */
export interface ProjectRow extends Project {
  /** Decisions in force. */
  decisions: number;
  openActions: number;
  sources: number;
}

/** Where a statement was said: a meeting at a moment, or a passage of a note. */
export interface Citation {
  sourceId: string;
  role: 'opened' | 'updated' | 'closed' | 'mentioned';
  /** For a meeting: where the quote is, from the start. */
  atMs: number | null;
  quote: string;
  /** For a note: the stretch quoted, in characters. */
  charStart: number | null;
  charEnd: number | null;
}

export type ItemKind = 'decision' | 'action' | 'requirement' | 'openQuestion';

/** A decision, an action, a requirement or an open question. */
export interface Item {
  id: string;
  kind: ItemKind;
  text: string;
  /** Actions: open, done, dropped; decisions: active, replaced; requirements: active,
   * dropped; open questions: open, answered. */
  state: 'open' | 'done' | 'dropped' | 'active' | 'replaced' | 'answered';
  projectId: string | null;
  ownerId: string | null;
  /** Calendar dates, YYYY-MM-DD. */
  dueOn: string | null;
  decidedOn: string | null;
  closedBy: 'curator' | 'user' | null;
  createdAt: number;
  citations: Citation[];
}

/** A person, as lists show them. */
export interface Person {
  id: string;
  /** Empty only for the user before they give a name. */
  name: string;
  role: string;
  isMe: boolean;
  aliases: string[];
}

/** A note the user wrote to the curator. */
export interface CuratorNote {
  id: string;
  text: string;
  createdAt: number;
  updatedAt: number;
}

/** A sentence of a written overview, with what backs it. */
export interface OverviewSentence {
  text: string;
  citations: Citation[];
}

/** The overview the page writer keeps for a project (#86); absent until it writes one. */
export interface Overview {
  sentences: OverviewSentence[];
  writtenAt: number;
}

/** Everything the project page shows. */
export interface ProjectPage {
  project: Project;
  overview?: Overview | null;
  /** Oldest first: a citation shows its source's position in this list. */
  sources: SourceRow[];
  items: Item[];
  people: Person[];
  notes: CuratorNote[];
  /** How many changes the page's history holds. */
  history: number;
}

export const listProjects = () => invoke<ProjectRow[]>('list_projects');

export const getProjectPage = (id: string) => invoke<ProjectPage>('get_project_page', { id });

/**
 * Renames a project or changes its icon or colour. Resolves to the change to undo, or
 * null when nothing changed.
 */
export const updateProject = (
  id: string,
  changes: { name?: string; icon?: string; color?: ProjectColor },
) =>
  invoke<string | null>('update_project_details', {
    id,
    name: changes.name ?? null,
    icon: changes.icon ?? null,
    color: changes.color ?? null,
  });

/** Merges a project into another one; resolves to the change to undo. */
export const mergeProjects = (id: string, into: string) =>
  invoke<string>('merge_projects', { id, into });

/** Undoes a change made by the user, and the changes that depend on it. */
export const undoChange = (changeId: string) => invoke<void>('undo_change', { changeId });

/** A row of the People list. */
export interface PersonRow extends Person {
  openActions: number;
  /** Quotes that mention them. */
  mentions: number;
}

/** Everything the page of a person shows. */
export interface PersonPage {
  person: Person;
  /** Projects of their actions and of the sources that mention them, by name. */
  projects: Project[];
  /** The actions they own, open and closed. */
  actions: Item[];
  /** Quotes that mention them, the most recent source first. */
  mentions: Citation[];
  /** The sources of the mentions and of the actions' citations, oldest first. */
  sources: SourceRow[];
  /** The meetings among those sources. */
  meetings: number;
  notes: CuratorNote[];
  history: number;
}

export const listPeople = () => invoke<PersonRow[]>('list_people');

export const getPersonPage = (id: string) => invoke<PersonPage>('get_person_page', { id });

/** Renames a person; resolves to the change to undo, or null when nothing changed. */
export const renamePerson = (id: string, name: string) =>
  invoke<string | null>('update_person_details', { id, name, role: null });

/** Adds another name of a person; resolves to the change to undo, or null if known. */
export const addPersonAlias = (id: string, alias: string) =>
  invoke<string | null>('add_person_name', { id, alias });

/** Merges a person into another one; resolves to the change to undo. */
export const mergePeople = (id: string, into: string) =>
  invoke<string>('merge_people', { id, into });
