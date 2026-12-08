import {
  commands,
  type ActionOwner,
  type CitationView,
  type CuratorNoteView,
  type CuratorState,
  type HistoryFieldKey,
  type HistoryReason,
  type Home,
  type ItemCorrection,
  type ItemState,
  type ItemView,
  type NoteTarget,
  type OverviewSectionView,
  type OverviewVersionsView,
  type OverviewView,
  type PageVersionView,
  type PersonView,
  type ProjectColor,
  type ProjectView,
} from '../bindings';
import { allValues } from '../lib/values';

/**
 * The knowledge commands (see `src-tauri/src/knowledge.rs`, `history.rs`, `home.rs`,
 * `pages.rs` and `source_knowledge.rs`). The types are generated from Rust
 * (`src/bindings.ts`); the names below are the ones the screens use.
 */

export type {
  ActionOwner,
  ActionsView,
  HistoryEntry,
  HistoryReason,
  HomeChange,
  HomePerson,
  HomeProject,
  ItemCorrection,
  ItemKind,
  ItemPlace,
  ItemState,
  MeetingOutcome,
  NoteTarget,
  OverviewStatus,
  PageVersionRow,
  PersonPage,
  PersonRow,
  ProjectColor,
  ProjectLists,
  ProjectPage,
  ProjectRow,
  SourceKnowledge,
  CuratorState,
} from '../bindings';

/** A project as the sidebar and the pages show it. */
export type Project = ProjectView;
/** A person, as lists show them. */
export type Person = PersonView;
/** Where a statement was said: a meeting at a moment, or a passage of a note. */
export type Citation = CitationView;
/** A decision, an action, a requirement or an open question. */
export type Item = ItemView;
/** A note the user wrote to the curator. */
export type CuratorNote = CuratorNoteView;
/** A part of an overview: a project's goal and state; a person's role, work and actions. */
export type OverviewSection = OverviewSectionView;
/** A version of the overview the page writer keeps for a project or a person (#86). */
export type Overview = OverviewView;
/** The versions of a page that shows no overview: how to open them. */
export type OverviewVersions = OverviewVersionsView;
/** A version of a page with the sources it cites, oldest first. */
export type PageVersion = PageVersionView;
/** What the phase 2 tiles of Home show. */
export type HomeOverview = Home;
/** One field a change changed, as the history shows it (ids read as names). */
export type { HistoryField } from '../bindings';

export const PROJECT_COLORS = allValues<ProjectColor>()(['pc1', 'pc2', 'pc3', 'pc4', 'pc5', 'pc6']);

export const ITEM_STATES = allValues<ItemState>()([
  'open',
  'done',
  'dropped',
  'active',
  'replaced',
  'answered',
]);

/** What an overview is about (`overview-empty-<subject>`). */
export const OVERVIEW_SUBJECTS = ['project', 'person'] as const;

/** The versions of a page, the newest first. */
export const listPageVersions = (pageId: string) => commands.listPageVersions(pageId);

/** A version of a page, current or past. */
export const getPageVersion = (versionId: string) => commands.getPageVersion(versionId);

export const listProjects = () => commands.listProjects();

export const getProjectPage = (id: string) => commands.getProjectPage(id);

/**
 * Renames a project or changes its icon or colour. Resolves to the change to undo, or
 * null when nothing changed.
 */
export const updateProject = (
  id: string,
  changes: { name?: string; icon?: string; color?: ProjectColor },
) =>
  commands.updateProjectDetails(
    id,
    changes.name ?? null,
    changes.icon ?? null,
    changes.color ?? null,
  );

/** Merges a project into another one; resolves to the change to undo. */
export const mergeProjects = (id: string, into: string) => commands.mergeProjects(id, into);

/** Undoes a change made by the user, and the changes that depend on it. */
export const undoChange = (changeId: string) => commands.undoChange(changeId);

export const listPeople = () => commands.listPeople();

export const getPersonPage = (id: string) => commands.getPersonPage(id);

/**
 * Renames a person; resolves to the change to undo, or null when nothing changed. The role
 * is sent as null, which leaves it as it is.
 */
export const renamePerson = (id: string, name: string) =>
  commands.updatePersonDetails(id, name, null);

/** Adds another name of a person; resolves to the change to undo, or null if known. */
export const addPersonAlias = (id: string, alias: string) => commands.addPersonName(id, alias);

/** Merges a person into another one; resolves to the change to undo. */
export const mergePeople = (id: string, into: string) => commands.mergePeople(id, into);

export const HISTORY_FIELD_KEYS = allValues<HistoryFieldKey>()([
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
]);

/** Why the curator made a change when a source changed state (`history.rs`). */
export const HISTORY_REASONS = allValues<HistoryReason>()([
  'sourceTrashed',
  'sourceRestored',
  'sourcePurged',
  'sourceEdited',
]);

export const getProjectHistory = (id: string) => commands.getProjectHistory(id);

export const getPersonHistory = (id: string) => commands.getPersonHistory(id);

/** Redoes an undone change, and what its undo took away. */
export const redoChange = (changeId: string) => commands.redoChange(changeId);

/**
 * The actions across projects (#377): `owner`'s, the open ones or the `closed` ones, of
 * every project or of one.
 */
export const listActions = (owner: ActionOwner, closed: boolean, projectId?: string) =>
  commands.listActions(owner, closed, projectId ?? null);

/** Closes an action by hand, or opens it again; resolves to the change to undo. */
export const setActionClosed = (id: string, closed: boolean) =>
  commands.setActionClosed(id, closed);

/**
 * Corrects one field of an item by hand (#386): its text, an action's owner or due date,
 * its project. Resolves to the change to undo; a value that makes no sense is refused with
 * its code (`empty_text`, `invalid_date`, `project_archived`, …).
 */
export const updateItem = (id: string, correction: ItemCorrection) =>
  commands.updateItem(id, correction);

/** Writes a note for the curator; resolves to the change to undo. */
export const addCuratorNote = (targetKind: NoteTarget, targetId: string, text: string) =>
  commands.addCuratorNote(targetKind, targetId, text);

/** Changes a note's text; resolves to the change to undo, or null when it is the same. */
export const editCuratorNote = (id: string, text: string) => commands.editCuratorNote(id, text);

/** Removes a note; resolves to the change to undo. */
export const removeCuratorNote = (id: string) => commands.removeCuratorNote(id);

/**
 * Where the curator stands on a source: not read yet, waiting in the queue, reading it,
 * waiting for the user to choose its model, paused by the monthly budget, read in an
 * earlier version, read, or failed.
 */
export const CURATOR_STATES = allValues<CuratorState>()([
  'none',
  'queued',
  'running',
  'waitingModel',
  'paused',
  'stale',
  'done',
  'failed',
  'cancelled',
]);

export const getSourceKnowledge = (id: string) => commands.getSourceKnowledge(id);

/** Links a source to a project; resolves to the change to undo, or null if it was linked. */
export const assignSourceProject = (sourceId: string, projectId: string) =>
  commands.assignSourceProject(sourceId, projectId);

/** Takes a source out of a project; resolves to the change to undo, or null. */
export const unassignSourceProject = (sourceId: string, projectId: string) =>
  commands.unassignSourceProject(sourceId, projectId);

/** The Home tiles; `weekStart` is the start of this week, in the user's zone. */
export const getHome = (weekStart: number) => commands.getHome(weekStart);
