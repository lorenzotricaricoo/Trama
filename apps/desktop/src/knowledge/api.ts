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

export const ITEM_STATES = ['open', 'done', 'dropped', 'active', 'replaced', 'answered'] as const;
export type ItemState = (typeof ITEM_STATES)[number];

/** A decision, an action, a requirement or an open question. */
export interface Item {
  id: string;
  kind: ItemKind;
  text: string;
  /** Actions: open, done, dropped; decisions: active, replaced; requirements: active,
   * dropped; open questions: open, answered. */
  state: ItemState;
  projectId: string | null;
  ownerId: string | null;
  /** Calendar dates, YYYY-MM-DD. */
  dueOn: string | null;
  decidedOn: string | null;
  closedBy: 'curator' | 'user' | null;
  createdAt: number;
  citations: Citation[];
  /** Whether the item is confident (ADR 0010): the curator recorded it at or above its
   * threshold, or the user wrote or edited it. Lists fold the others as less certain. */
  confident: boolean;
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
  /** What the note is about: the page, or one of its items. */
  targetKind: 'project' | 'person' | 'item';
  targetId: string;
  text: string;
  createdAt: number;
  updatedAt: number;
}

/** A sentence of a written overview, with what backs it. */
export interface OverviewSentence {
  text: string;
  citations: Citation[];
}

/** What an overview is about (`overview-empty-<subject>`). */
export const OVERVIEW_SUBJECTS = ['project', 'person'] as const;

/** A part of an overview: a project's goal and state; a person's role, work and actions. */
export interface OverviewSection {
  key: 'goal' | 'state' | 'role' | 'work' | 'actions';
  sentences: OverviewSentence[];
}

/**
 * A version of the overview the page writer keeps for a project or a person (#86). Every
 * statement cites the items or quotes it comes from.
 */
export interface Overview {
  pageId: string;
  versionId: string;
  /** From 1, in the order they were written. */
  number: number;
  /** How many versions the page has. */
  versions: number;
  writtenAt: number;
  /** The language it is written in, such as `it`. */
  language: string;
  model: string;
  /** Something changed since: a newer version is on its way. */
  stale: boolean;
  sections: OverviewSection[];
  /** Every statement, in reading order. */
  sentences: OverviewSentence[];
}

/**
 * Why a page shows no overview: `no_model` when no model writes pages, `writing` while the
 * next version is on its way, `empty` when there is nothing cited to write about yet.
 */
export type OverviewStatus = 'ready' | 'no_model' | 'writing' | 'empty';

/** The versions of a page that shows no overview: how to open them. */
export interface OverviewVersions {
  pageId: string;
  /** The newest version, the one with nothing left to say. */
  versionId: string;
  versions: number;
}

/** A row of the version list of a page. */
export interface PageVersionRow {
  id: string;
  number: number;
  writtenAt: number;
  model: string;
  language: string;
  /** How many statements it has. */
  sentences: number;
}

/** A version of a page with the sources it cites, oldest first. */
export interface PageVersion {
  overview: Overview;
  sources: SourceRow[];
}

/** Everything the project page shows. */
export interface ProjectPage {
  project: Project;
  overview: Overview | null;
  overviewStatus: OverviewStatus;
  /** With no overview to show: the versions the page had, `null` when it never had one. */
  overviewVersions?: OverviewVersions | null;
  /** Oldest first: a citation shows its source's position in this list. */
  sources: SourceRow[];
  items: Item[];
  people: Person[];
  notes: CuratorNote[];
  /** How many changes the page's history holds. */
  history: number;
  /** The items in force in each list, as ids of `items` (see `knowledge/views/pages.rs`). */
  lists: ProjectLists;
  /** The counts of the tiles: the confident items in force. */
  counts: ProjectCounts;
}

/** The items of a list in force: the confident ones, and the less certain ones folded under
 * them (ADR 0010), oldest first, by id. */
export interface ConfidenceSplit {
  sure: string[];
  unsure: string[];
}

/** The lists of a project page: decisions not replaced, requirements not dropped, open
 * questions not answered, every action. */
export interface ProjectLists {
  decisions: ConfidenceSplit;
  requirements: ConfidenceSplit;
  actions: ConfidenceSplit;
  questions: ConfidenceSplit;
}

export interface ProjectCounts {
  decisions: number;
  requirements: number;
  openActions: number;
  closedActions: number;
  questions: number;
}

/** The versions of a page, the newest first. */
export const listPageVersions = (pageId: string) =>
  invoke<PageVersionRow[]>('list_page_versions', { pageId });

/** A version of a page, current or past. */
export const getPageVersion = (versionId: string) =>
  invoke<PageVersion>('get_page_version', { versionId });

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
  overview: Overview | null;
  overviewStatus: OverviewStatus;
  /** With no overview to show: the versions the page had, `null` when it never had one. */
  overviewVersions?: OverviewVersions | null;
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

export const HISTORY_FIELD_KEYS = [
  'text',
  'state',
  'owner',
  'project',
  'dueOn',
  'decidedOn',
  'name',
  'role',
  'description',
  'icon',
  'color',
  'aliases',
  'mergedInto',
  'replacedBy',
  'closedBy',
] as const;

/** One field a change changed, as the history shows it (ids read as names). */
export interface HistoryField {
  key: (typeof HISTORY_FIELD_KEYS)[number];
  before: string | null;
  after: string | null;
}

/** A row of a page's history: an original change, applied or undone. */
export interface HistoryEntry {
  id: string;
  at: number;
  actor: 'curator' | 'user';
  operation: 'create' | 'update' | 'remove' | 'merge' | 'assign' | 'unassign' | 'close' | 'note';
  targetKind: 'project' | 'person' | 'item' | 'assignment' | 'curatorNote';
  targetId: string;
  state: 'applied' | 'undone';
  /** The item's text, the project's or person's name, the note's text, the source's title. */
  subject: string;
  itemKind: ItemKind | null;
  /** For a note about an item: the item's text. */
  about: string | null;
  fields: HistoryField[];
  /** Where the curator read it. */
  citation: Citation | null;
  source: SourceRow | null;
  fromDoubt: boolean;
  /** Why the curator made it when a source changed state, not by reading it. */
  reason?: HistoryReason | null;
  /** For a change with a reason: the name of the source that caused it, also in the
   * trash; null once it is deleted for good. */
  reasonSource?: string | null;
  /** The chip of the row, shown as `history-tag-<tag>` (see `knowledge/views/history.rs`). */
  tag: string;
  /** The keys of `fields` the row lists with their values; the tag says the rest. */
  shownFields: string[];
}

/** Why the curator made a change when a source changed state (`history.rs`). */
export const HISTORY_REASONS = [
  'sourceTrashed',
  'sourceRestored',
  'sourcePurged',
  'sourceEdited',
] as const;
export type HistoryReason = (typeof HISTORY_REASONS)[number];

export const getProjectHistory = (id: string) =>
  invoke<HistoryEntry[]>('get_project_history', { id });

export const getPersonHistory = (id: string) =>
  invoke<HistoryEntry[]>('get_person_history', { id });

/** Redoes an undone change, and what its undo took away. */
export const redoChange = (changeId: string) => invoke<void>('redo_change', { changeId });

/** Closes an action by hand, or opens it again; resolves to the change to undo. */
export const setActionClosed = (id: string, closed: boolean) =>
  invoke<string | null>('set_action_closed', { id, closed });

/** What a note for the curator is about. */
export type NoteTarget = 'project' | 'person' | 'item';

/** Writes a note for the curator; resolves to the change to undo. */
export const addCuratorNote = (targetKind: NoteTarget, targetId: string, text: string) =>
  invoke<string>('add_curator_note', { targetKind, targetId, text });

/** Changes a note's text; resolves to the change to undo, or null when it is the same. */
export const editCuratorNote = (id: string, text: string) =>
  invoke<string | null>('edit_curator_note', { id, text });

/** Removes a note; resolves to the change to undo. */
export const removeCuratorNote = (id: string) => invoke<string>('remove_curator_note', { id });

/** A project a source belongs to, and who linked it. */
export interface LinkedProject extends Project {
  by: 'curator' | 'user';
}

/**
 * Where the curator stands on a source: not read yet, waiting in the queue, reading it,
 * waiting for the user to choose its model, paused by the monthly budget, read in an
 * earlier version, read, or failed.
 */
export const CURATOR_STATES = [
  'none',
  'queued',
  'running',
  'waitingModel',
  'paused',
  'stale',
  'done',
  'failed',
  'cancelled',
] as const;
export type CuratorState = (typeof CURATOR_STATES)[number];

/** What the curator made of a source (see `src-tauri/src/source_knowledge.rs`). */
export interface SourceKnowledge {
  curator: CuratorState;
  /** The curator's latest job on the source: *Cancel* stops it, *Try again* queues it again (#200). */
  curatorJobId: string | null;
  /** By name. */
  projects: LinkedProject[];
  /** The people it mentions and the owners of its actions; not the user. */
  people: Person[];
  /** Items first said in it, oldest first, with their quotes from this source only. */
  items: Item[];
}

export const getSourceKnowledge = (id: string) =>
  invoke<SourceKnowledge>('get_source_knowledge', { id });

/** Links a source to a project; resolves to the change to undo, or null if it was linked. */
export const assignSourceProject = (sourceId: string, projectId: string) =>
  invoke<string | null>('assign_source_project', { sourceId, projectId });

/** Takes a source out of a project; resolves to the change to undo, or null. */
export const unassignSourceProject = (sourceId: string, projectId: string) =>
  invoke<string | null>('unassign_source_project', { sourceId, projectId });

/** A project of the Home tile, with when it last moved and its news of the week. */
export interface HomeProject extends Project {
  lastActivity: number | null;
  /** The curator's changes to its page in the last seven days. */
  news: number;
}

/** A person of the Home tile, with where they were last mentioned. */
export interface HomePerson extends Person {
  mention: Citation;
  source: SourceRow;
}

/** What the phase 2 tiles of Home show (see `src-tauri/src/home.rs`). */
export interface HomeOverview {
  meetingsThisWeek: number;
  openActions: number;
  /** The curator's latest changes in place, newest first, but those about less certain
   * items. */
  changes: HistoryEntry[];
  /** The curator's changes about less certain items in the same stretch of time, newest
   * first: folded under the others. */
  uncertainChanges: HistoryEntry[];
  /** How many there are: only the latest are listed. */
  uncertainCount: number;
  projects: HomeProject[];
  people: HomePerson[];
}

/** The Home tiles; `weekStart` is the start of this week, in the user's zone. */
export const getHome = (weekStart: number) => invoke<HomeOverview>('get_home', { weekStart });
