import { lazy, Suspense } from 'react';
import type { Job } from '../jobs/useJobs';
import type { OpenCitation } from '../knowledge/Citations';
import { ProjectsScreen } from '../knowledge/ProjectsScreen';
import type { Projects } from '../knowledge/useProjects';
import type { SourceRow } from '../notes/api';
import type { Step } from '../onboarding/steps';
import type { ItemPlace } from '../knowledge/api';
import type { ItemHit } from '../search/api';
import { type Navigation, type ScreenId, sourceScreen } from '../shell/navigation';
import type { ShowNotice } from '../shell/Notice';
import { SettingsScreen } from '../settings/SettingsScreen';
import type { MoveToTrash, TrashTarget } from '../trash/useTrash';
import { HomeScreen } from './HomeScreen';
import { SourcesScreen } from './SourcesScreen';

// The editor (CodeMirror) loads with the first note, not with the app.
const NoteScreen = lazy(() => import('../notes/NoteScreen'));
const MeetingScreen = lazy(() => import('../meetings/MeetingScreen'));
const ProjectScreen = lazy(() => import('../knowledge/ProjectScreen'));
const PeopleScreen = lazy(() => import('../knowledge/PeopleScreen'));
const ActionsScreen = lazy(() => import('../knowledge/ActionsScreen'));
const DoubtsScreen = lazy(() => import('../doubts/DoubtsScreen'));
const AskScreen = lazy(() => import('../ask/AskScreen'));
const DocumentScreen = lazy(() => import('../documents/DocumentScreen'));

/** Opens a source from a list: a meeting from its start, a note or a document at its top. */
function openSource(nav: Navigation, source: Pick<SourceRow, 'id' | 'kind'>) {
  nav.navigate(sourceScreen(source.kind), source.id);
}

/** Opens a citation: a meeting at the minute, a note or a document at the passage. */
export function citationOpener(nav: Navigation): OpenCitation {
  return (citation, source) => {
    if (source.kind === 'meeting') {
      nav.navigate('meeting', source.id, citation.atMs ?? undefined);
    } else {
      nav.navigate(sourceScreen(source.kind), source.id, {
        quote: citation.quote,
        start: citation.charStart,
        end: citation.charEnd,
      });
    }
  };
}

/**
 * Shows an item found by the command bar: highlighted on its project's page or its
 * owner's page, else at its quote in the source it was found in.
 */
export function itemOpener(nav: Navigation, openCitation: OpenCitation): (hit: ItemHit) => void {
  const open = placeOpener(nav, openCitation);
  return ({ item, opens }) => open(opens, item.id);
}

/**
 * Opens a page where the core says something is shown: a project's or a person's, at the
 * item highlighted when there is one (the command bar, Home's changes, #387), else a
 * source at the quote.
 */
function placeOpener(nav: Navigation, openCitation: OpenCitation) {
  return (opens: ItemPlace, itemId?: string) => {
    const at = itemId === undefined ? undefined : { itemId };
    if (opens.page === 'project') nav.navigate('project', opens.id, at);
    else if (opens.page === 'person') nav.navigate('people', opens.id, at);
    else openCitation(opens.citation, opens.source);
  };
}

/**
 * Moves the source of a page to the trash, then leaves the page (Back, else Sources);
 * *Undo* opens it again.
 */
export function trashFromPage(nav: Navigation, moveToTrash: MoveToTrash) {
  return (target: TrashTarget) => {
    const reopen = () => nav.navigate(sourceScreen(target.kind), target.id);
    void moveToTrash(target, { onRestored: reopen }).then((moved) => {
      if (!moved) return;
      if (nav.canGoBack) nav.back();
      else nav.navigate('sources');
    });
  };
}

export function Screen({
  id,
  nav,
  jobs,
  onNotice,
  onRecord,
  recording,
  onSetup,
  projects,
  onTrash,
}: {
  id: ScreenId;
  nav: Navigation;
  jobs: readonly Job[];
  onNotice: ShowNotice;
  /** Starts the recording, or stops it when one is running (as the sidebar button). */
  onRecord: () => void;
  recording: boolean;
  /** The projects, shared with the sidebar. Each screen reads what it shows again on the
   * `knowledge` event (`useCoreQuery`): nothing here reloads it. */
  projects: Projects;
  onSetup?: (step: Step) => void;
  /** Moves a source to the trash, with *Undo*. */
  onTrash: MoveToTrash;
}) {
  const fromPage = trashFromPage(nav, onTrash);
  switch (id) {
    case 'home':
      return (
        <HomeScreen
          jobs={jobs}
          onOpenNote={(noteId) => nav.navigate('note', noteId)}
          onOpenMeeting={(meetingId) => nav.navigate('meeting', meetingId)}
          onOpenDocument={(documentId) => nav.navigate('document', documentId)}
          onSources={() => nav.navigate('sources')}
          onNewNote={() => nav.navigate('note')}
          onRecord={onRecord}
          recording={recording}
          onSetup={onSetup}
          projects={projects.list}
          onNotice={onNotice}
          onOpenProject={(projectId) => nav.navigate('project', projectId)}
          onOpenPerson={(personId) => nav.navigate('people', personId)}
          onOpenCitation={citationOpener(nav)}
          onProjects={() => nav.navigate('projects')}
          onPeople={() => nav.navigate('people')}
          onDoubts={() => nav.navigate('doubts')}
          onActions={() => nav.navigate('actions', undefined, { whose: 'everyone' })}
          onMyActions={() => nav.navigate('actions', undefined, { whose: 'mine' })}
          onMeetings={() => nav.navigate('sources', undefined, { kind: 'meeting' })}
          onOpenPage={placeOpener(nav, citationOpener(nav))}
        />
      );
    case 'ask':
      return (
        <Suspense fallback={null}>
          <AskScreen projects={projects.list ?? []} onOpenCitation={citationOpener(nav)} />
        </Suspense>
      );
    case 'sources':
      return (
        <SourcesScreen
          kind={nav.sourcesKind}
          jobs={jobs}
          onOpenNote={(noteId) => nav.navigate('note', noteId)}
          onOpenMeeting={(meetingId, atMs) => nav.navigate('meeting', meetingId, atMs)}
          onOpenDocument={(documentId) => nav.navigate('document', documentId)}
          onNewNote={() => nav.navigate('note')}
          projects={projects.list}
          onTrash={onTrash}
          onNotice={onNotice}
        />
      );
    case 'projects':
      return (
        <ProjectsScreen
          projects={projects.list}
          failed={projects.failed}
          onRetry={projects.retry}
          onOpenProject={(projectId) => nav.navigate('project', projectId)}
        />
      );
    case 'project':
      return nav.projectId === undefined ? null : (
        <Suspense fallback={null}>
          <ProjectScreen
            projectId={nav.projectId}
            projects={projects.list ?? []}
            onNotice={onNotice}
            onOpenCitation={citationOpener(nav)}
            onOpenSource={(source) => openSource(nav, source)}
            onOpenProject={(projectId, mergedId) =>
              mergedId
                ? nav.mergeTo('project', mergedId, projectId)
                : nav.navigate('project', projectId)
            }
            onOpenPerson={(personId) => nav.navigate('people', personId)}
            focusItemId={nav.focusItemId}
          />
        </Suspense>
      );
    case 'actions':
      return (
        <Suspense fallback={null}>
          <ActionsScreen
            whose={nav.actionsWhose}
            onNotice={onNotice}
            onOpenProject={(projectId) => nav.navigate('project', projectId)}
            onOpenPerson={(personId) => nav.navigate('people', personId)}
            onOpenCitation={citationOpener(nav)}
          />
        </Suspense>
      );
    case 'people':
      return (
        <Suspense fallback={null}>
          <PeopleScreen
            personId={nav.personId}
            onNotice={onNotice}
            onOpenPerson={(personId, mergedId) =>
              mergedId
                ? nav.mergeTo('people', mergedId, personId)
                : nav.navigate('people', personId)
            }
            onOpenProject={(projectId) => nav.navigate('project', projectId)}
            onOpenCitation={citationOpener(nav)}
            focusItemId={nav.focusItemId}
          />
        </Suspense>
      );
    case 'doubts':
      return (
        <Suspense fallback={null}>
          <DoubtsScreen
            onNotice={onNotice}
            onOpenSource={(source) => openSource(nav, source)}
            onOpenCitation={citationOpener(nav)}
          />
        </Suspense>
      );
    case 'settings':
      return (
        <SettingsScreen
          jobs={jobs}
          section={nav.settingsSection}
          onSection={nav.setSettingsSection}
        />
      );
    case 'note':
      return (
        <Suspense fallback={null}>
          <NoteScreen
            noteId={nav.noteId}
            passage={nav.notePassage}
            entry={nav.entry}
            onCreated={nav.setNoteId}
            onNotice={onNotice}
            jobs={jobs}
            projects={projects.list ?? []}
            onOpenProject={(projectId) => nav.navigate('project', projectId)}
            onOpenPerson={(personId) => nav.navigate('people', personId)}
            onTrash={fromPage}
          />
        </Suspense>
      );
    case 'document':
      return nav.documentId === undefined ? null : (
        <Suspense fallback={null}>
          <DocumentScreen
            documentId={nav.documentId}
            passage={nav.documentPassage}
            onNotice={onNotice}
            jobs={jobs}
            projects={projects.list ?? []}
            onOpenProject={(projectId) => nav.navigate('project', projectId)}
            onOpenPerson={(personId) => nav.navigate('people', personId)}
            onTrash={fromPage}
          />
        </Suspense>
      );
    case 'meeting':
      return nav.meetingId === undefined ? null : (
        <Suspense fallback={null}>
          <MeetingScreen
            meetingId={nav.meetingId}
            startAtMs={nav.meetingAt}
            jobs={jobs}
            onNotice={onNotice}
            projects={projects.list ?? []}
            onOpenProject={(projectId) => nav.navigate('project', projectId)}
            onOpenPerson={(personId) => nav.navigate('people', personId)}
            onTrash={fromPage}
          />
        </Suspense>
      );
  }
}
