import { createContext, useCallback, useContext, useState } from 'react';
import type { SourceKind } from '../bindings';
import {
  ChatCircleIcon,
  CheckCircleIcon,
  FoldersIcon,
  GearIcon,
  HouseIcon,
  SealQuestionIcon,
  StackIcon,
  UsersIcon,
  type Icon,
} from '../ui/icons';

/**
 * Screens of the app (see docs/design/information-architecture.md). Phase 2 adds Projects
 * and the page of each project, People (a list with the page of the person picked) and
 * Doubts (the review queue); Actions (#377) lists the actions across projects. Ask (#432)
 * answers a question with its sources, second after Home.
 * A note is opened from Sources or with ⌘N, a meeting from Sources or when its recording
 * stops, a document from Sources or when it is imported (#433); none from the sidebar. A project page opens from Projects or from the projects
 * listed in the sidebar.
 */
export type ScreenId =
  | 'home'
  | 'ask'
  | 'sources'
  | 'projects'
  | 'actions'
  | 'people'
  | 'doubts'
  | 'settings'
  | 'note'
  | 'meeting'
  | 'document'
  | 'project';

/** Screens that show one record, just below their list in the sidebar. */
const DETAIL_SCREENS: readonly ScreenId[] = ['note', 'meeting', 'document', 'project'];

/** A passage of a note or a document to open at: the quote, and where it was when quoted. */
export interface NotePassage {
  quote: string;
  start: number | null;
  end: number | null;
}

/** An item to show highlighted on a project or person page, found by the command bar. */
interface ItemFocus {
  itemId: string;
}

/** The sections of Settings, in display order (see `SettingsScreen`). */
export type SettingsSection =
  | 'profile'
  | 'providers'
  | 'transcription'
  | 'recording'
  | 'data'
  | 'appearance'
  | 'claude'
  | 'general';

/**
 * Opens Settings at a section, from wherever a failure says how to fix it (#353). Given by
 * the shell; outside it (a screen tested on its own) there is none, and the buttons that
 * would open Settings are not shown.
 */
export const OpenSettingsContext = createContext<((section: SettingsSection) => void) | null>(null);

/** The way to open Settings at a section, if the shell gives one. */
export function useOpenSettings() {
  return useContext(OpenSettingsContext);
}

/** A section of Settings to open at: where a failure is fixed, a model downloaded. */
interface SettingsPlace {
  section: SettingsSection;
}

/** Whose actions the Actions screen shows: the user's or everyone's. */
export type ActionsWhose = 'mine' | 'everyone';

/** The screen that shows a source of this kind. */
export function sourceScreen(kind: SourceKind): 'meeting' | 'note' | 'document' {
  return kind;
}

/** The actions to open the Actions screen on: Home's count is of everyone's (#377). */
interface ActionsPlace {
  whose: ActionsWhose;
}

/** The kind of source to open Sources on: Home's count of the week's meetings (#387). */
interface SourcesPlace {
  kind: 'meeting' | 'note';
}

/**
 * Where a screen opens: a meeting's moment, a note's passage, a page's item, a section of
 * Settings, whose actions, the kind of sources.
 */
type Place = number | NotePassage | ItemFocus | SettingsPlace | ActionsPlace | SourcesPlace;

export interface NavItem {
  id: Exclude<ScreenId, 'note' | 'meeting' | 'document' | 'project'>;
  /** Message id of the label in the catalogs. */
  label: string;
  icon: Icon;
  /** Message id of the label with the item's count, `nav-count` ("3 waiting") by default. */
  countLabel?: string;
  /** The count is of something late: amber, as an overdue date. */
  countTone?: 'late';
  /** Where the item sits: the main list or the bottom of the sidebar. */
  place: 'main' | 'bottom';
}

/** Sidebar items, in display order. */
export const NAV_ITEMS: readonly NavItem[] = [
  { id: 'home', label: 'nav-home', icon: HouseIcon, place: 'main' },
  { id: 'ask', label: 'nav-ask', icon: ChatCircleIcon, place: 'main' },
  { id: 'sources', label: 'nav-sources', icon: StackIcon, place: 'main' },
  { id: 'projects', label: 'nav-projects', icon: FoldersIcon, place: 'main' },
  {
    id: 'actions',
    label: 'nav-actions',
    icon: CheckCircleIcon,
    countLabel: 'nav-count-overdue',
    countTone: 'late',
    place: 'main',
  },
  { id: 'people', label: 'nav-people', icon: UsersIcon, place: 'main' },
  { id: 'doubts', label: 'nav-doubts', icon: SealQuestionIcon, place: 'main' },
  { id: 'settings', label: 'nav-settings', icon: GearIcon, place: 'bottom' },
];

/** The sidebar item a screen belongs to: a note, a meeting or a document is a source. */
export function navItemOf(screen: ScreenId): NavItem['id'] {
  if (screen === 'note' || screen === 'meeting' || screen === 'document') return 'sources';
  if (screen === 'project') return 'projects';
  return screen;
}

/** Position of a screen in the sidebar, used for the direction of the screen transition. */
function order(screen: ScreenId): number {
  const index = NAV_ITEMS.findIndex((item) => item.id === navItemOf(screen));
  // A source sits just below Sources, a project just below Projects.
  return DETAIL_SCREENS.includes(screen) ? index + 0.5 : index;
}

/** Direction of a transition: down when moving further down the sidebar, up otherwise. */
export type Direction = 'down' | 'up';

export interface Navigation {
  screen: ScreenId;
  /** The note shown by the note screen; undefined for a new note not saved yet. */
  noteId: string | undefined;
  /** The meeting shown by the meeting screen. */
  meetingId: string | undefined;
  /** The moment the meeting screen opens at, in milliseconds from the start. */
  meetingAt: number | undefined;
  /** The passage the note screen opens at, from a citation. */
  notePassage: NotePassage | undefined;
  /** The document shown by the document screen. */
  documentId: string | undefined;
  /** The passage the document screen opens at, from a citation. */
  documentPassage: NotePassage | undefined;
  /** The project shown by the project screen. */
  projectId: string | undefined;
  /** The person picked on the People screen; undefined for the first of the list. */
  personId: string | undefined;
  /** The item the project or person page shows highlighted, from the command bar. */
  focusItemId: string | undefined;
  /** The section Settings shows; undefined for the first one. */
  settingsSection: SettingsSection | undefined;
  /** Whose actions the Actions screen opens on; undefined for the one it remembers. */
  actionsWhose: ActionsWhose | undefined;
  /** The kind of source Sources opens on; undefined for every source. */
  sourcesKind: SourcesPlace['kind'] | undefined;
  /** Changes at every navigation, even between two notes: a key for the screen transition. */
  entry: number;
  direction: Direction;
  canGoBack: boolean;
  /** There is a page ahead: the user went back and has not gone anywhere new since. */
  canGoForward: boolean;
  /**
   * Goes to a screen; for the note screen, to a note or (without an id) to a new one,
   * optionally at a passage; for the meeting screen, to a meeting, optionally at a moment
   * (`at`, in milliseconds); for the project screen, to a project; for People, to a
   * person; for these two, optionally at an item; for Settings, optionally at a section;
   * for Actions, optionally on the user's or everyone's; for Sources, optionally on one kind.
   */
  navigate: (screen: ScreenId, id?: string, at?: Place) => void;
  /**
   * After `removedId` was merged into `targetId` (a project or a person): opens the target
   * and takes the page merged away out of the history and of the pages ahead, so neither
   * Back nor Forward opens it.
   */
  mergeTo: (screen: 'project' | 'people', removedId: string, targetId: string) => void;
  back: () => void;
  /** Goes to the page Back came from. */
  forward: () => void;
  /**
   * Records the section of Settings the user picked, in the entry on screen, without a
   * transition or a new step: Back from a page opened from there comes back to it.
   */
  setSettingsSection: (section: SettingsSection) => void;
  /**
   * Records the id of a new note once it is saved, in the navigation entry that created it
   * (on screen or in the history), without a transition.
   */
  setNoteId: (entry: number, noteId: string) => void;
}

const MAX_HISTORY = 40;

interface Route {
  screen: ScreenId;
  /** The source shown by the note or meeting screen. */
  id?: string;
  /** The moment a meeting opens at, the passage a note opens at, or a page's item. */
  at?: Place;
  entry: number;
}

interface NavState extends Route {
  history: Route[];
  /** The pages Back left, the nearest last; going anywhere new empties it, as in a browser. */
  ahead: Route[];
  direction: Direction;
}

/** The page on screen, as the route to come back to. */
function routeOf(current: Route): Route {
  return { screen: current.screen, id: current.id, at: current.at, entry: current.entry };
}

let lastEntry = 0;
const nextEntry = () => ++lastEntry;

/** Whether two routes show the same page at the same place (moment, passage, item). */
function samePlace(a: Route, b: Route): boolean {
  return a.screen === b.screen && a.id === b.id && JSON.stringify(a.at) === JSON.stringify(b.at);
}

function towards(from: ScreenId, to: ScreenId): Direction {
  return order(to) >= order(from) ? 'down' : 'up';
}

/**
 * The routes (oldest first) without the pages merged away. Two pages the removed one
 * separated, now side by side, are one step when they are the same page at the same place;
 * two moments of a meeting, one after the other, stay two steps. `anchor` is the page the
 * routes follow, when they do not start the list.
 */
function withoutMerged(
  routes: readonly Route[],
  removed: (route: Route) => boolean,
  anchor?: Route,
): Route[] {
  const kept: Route[] = [];
  let skipped = false;
  for (const route of routes) {
    if (removed(route)) {
      skipped = true;
      continue;
    }
    const last = kept.at(-1) ?? anchor;
    if (!(skipped && last && samePlace(last, route))) kept.push(route);
    skipped = false;
  }
  return kept;
}

/** The current screen, the history behind the Back button and the pages ahead of it. */
export function useNavigation(initial: ScreenId = 'home'): Navigation {
  const [state, setState] = useState<NavState>(() => ({
    screen: initial,
    entry: nextEntry(),
    history: [],
    ahead: [],
    direction: 'down',
  }));

  const navigate = useCallback((screen: ScreenId, id?: string, at?: Place) => {
    setState((current) => {
      // The same source again only moves to a new moment.
      if (current.screen === screen && current.id === id && at === undefined) return current;
      // Settings already at that section stays as it is: no second step for Back.
      if (screen === 'settings' && samePlace(current, { screen, id, at, entry: 0 })) return current;
      const route = routeOf(current);
      return {
        screen,
        id,
        at,
        entry: nextEntry(),
        history: [...current.history, route].slice(-MAX_HISTORY),
        ahead: [],
        direction: towards(current.screen, screen),
      };
    });
  }, []);

  const back = useCallback(() => {
    setState((current) => {
      const previous = current.history.at(-1);
      return previous === undefined
        ? current
        : {
            ...previous,
            history: current.history.slice(0, -1),
            ahead: [...current.ahead, routeOf(current)].slice(-MAX_HISTORY),
            direction: towards(current.screen, previous.screen),
          };
    });
  }, []);

  const forward = useCallback(() => {
    setState((current) => {
      const next = current.ahead.at(-1);
      return next === undefined
        ? current
        : {
            ...next,
            history: [...current.history, routeOf(current)].slice(-MAX_HISTORY),
            ahead: current.ahead.slice(0, -1),
            direction: towards(current.screen, next.screen),
          };
    });
  }, []);

  const mergeTo = useCallback(
    (screen: 'project' | 'people', removedId: string, targetId: string) => {
      setState((current) => {
        const removed = (route: Route) => route.screen === screen && route.id === removedId;
        // The page merged away no longer exists: Back and Forward skip it.
        const history = withoutMerged(current.history, removed);
        // A skip at the end of the history also separates it from the page on screen.
        const lastSkipped = current.history.length > 0 && removed(current.history.at(-1)!);
        // People opened from the sidebar has no id: it shows the first person of the list,
        // who may be the one merged away. The target takes its place there too.
        const onMerged =
          removed(current) || (current.screen === screen && current.id === undefined);
        // The pages ahead, in the order they were visited, without the one merged away.
        const ahead = (anchor: Route) =>
          withoutMerged([...current.ahead].reverse(), removed, anchor).reverse();
        if (!onMerged) {
          // The merge ended after the user went to another page: it stays on screen, and
          // neither Back nor Forward shows it twice in a row.
          const last = history.at(-1);
          if (lastSkipped && last && samePlace(last, current)) history.pop();
          return { ...current, history, ahead: ahead(routeOf(current)) };
        }
        // The page on screen is the one merged away: the target takes its place, and Back
        // does not show the target again right behind it, at any of its items.
        const target: Route = { screen, id: targetId, entry: nextEntry() };
        const last = history.at(-1);
        if (last?.screen === screen && last.id === targetId) history.pop();
        const after = ahead(target);
        if (after.at(-1)?.screen === screen && after.at(-1)?.id === targetId) after.pop();
        return { ...target, history, ahead: after, direction: towards(current.screen, screen) };
      });
    },
    [],
  );

  const setSettingsSection = useCallback((section: SettingsSection) => {
    setState((current) =>
      current.screen === 'settings' ? { ...current, at: { section } } : current,
    );
  }, []);

  const setNoteId = useCallback((entry: number, noteId: string) => {
    const update = <T extends Route>(route: T): T =>
      route.entry === entry && route.screen === 'note' ? { ...route, id: noteId } : route;
    setState((current) => ({
      ...update(current),
      history: current.history.map(update),
      ahead: current.ahead.map(update),
    }));
  }, []);

  return {
    screen: state.screen,
    noteId: state.screen === 'note' ? state.id : undefined,
    meetingId: state.screen === 'meeting' ? state.id : undefined,
    meetingAt: state.screen === 'meeting' && typeof state.at === 'number' ? state.at : undefined,
    notePassage:
      state.screen === 'note' && typeof state.at === 'object' && 'quote' in state.at
        ? state.at
        : undefined,
    documentId: state.screen === 'document' ? state.id : undefined,
    documentPassage:
      state.screen === 'document' && typeof state.at === 'object' && 'quote' in state.at
        ? state.at
        : undefined,
    projectId: state.screen === 'project' ? state.id : undefined,
    personId: state.screen === 'people' ? state.id : undefined,
    focusItemId:
      (state.screen === 'project' || state.screen === 'people') &&
      typeof state.at === 'object' &&
      'itemId' in state.at
        ? state.at.itemId
        : undefined,
    settingsSection:
      state.screen === 'settings' && typeof state.at === 'object' && 'section' in state.at
        ? state.at.section
        : undefined,
    actionsWhose:
      state.screen === 'actions' && typeof state.at === 'object' && 'whose' in state.at
        ? state.at.whose
        : undefined,
    sourcesKind:
      state.screen === 'sources' && typeof state.at === 'object' && 'kind' in state.at
        ? state.at.kind
        : undefined,
    entry: state.entry,
    direction: state.direction,
    canGoBack: state.history.length > 0,
    canGoForward: state.ahead.length > 0,
    navigate,
    mergeTo,
    back,
    forward,
    setSettingsSection,
    setNoteId,
  };
}
