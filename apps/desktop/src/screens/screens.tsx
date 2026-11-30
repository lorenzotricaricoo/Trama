import { lazy, Suspense } from 'react';
import type { Job } from '../jobs/useJobs';
import type { OpenCitation } from '../knowledge/Citations';
import { ProjectsScreen } from '../knowledge/ProjectsScreen';
import type { Projects } from '../knowledge/useProjects';
import type { SourceRow } from '../notes/api';
import type { Step } from '../onboarding/steps';
import type { ItemHit } from '../search/api';
import type { Navigation, ScreenId } from '../shell/navigation';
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
const DoubtsScreen = lazy(() => import('../doubts/DoubtsScreen'));

/** Opens a source from a list: a meeting from its start, a note at its top. */
export function openSource(nav: Navigation, source: SourceRow) {
  if (source.kind === 'meeting') nav.navigate('meeting', source.id);
  else nav.navigate('note', source.id);
}

/** Opens a citation: a meeting at the minute, a note at the passage. */
export function citationOpener(nav: Navigation): OpenCitation {
  return (citation, source) => {
    if (source.kind === 'meeting') {
      nav.navigate('meeting', source.id, citation.atMs ?? undefined);
    } else {
      nav.navigate('note', source.id, {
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
  return ({ item, opens }) => {
    if (opens.page === 'project') nav.navigate('project', opens.id, { itemId: item.id });
    else if (opens.page === 'person') nav.navigate('people', opens.id, { itemId: item.id });
    else openCitation(opens.citation, opens.source);
  };
}

/**
 * Moves the source of a page to the trash, then leaves the page (Back, else Sources);
 * *Undo* opens it again.
 */
export function trashFromPage(nav: Navigation, moveToTrash: MoveToTrash) {
  return (target: TrashTarget) => {
    const reopen = () => nav.navigate(target.kind, target.id);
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
  revision = 0,
  onSetup,
  projects,
  onDoubtsChanged,
  doubtCount = 0,
  onTrash,
  onSourcesChanged,
}: {
  id: ScreenId;
  nav: Navigation;
  jobs: readonly Job[];
  onNotice: ShowNotice;
  /** The projects, shared with the sidebar. */
  projects: Projects;
  /** Changes when sources arrive from outside the screen (an import): lists read again. */
  revision?: number;
  onSetup?: (step: Step) => void;
  /** An answer to a doubt: the sidebar counts them again, the projects may change. */
  onDoubtsChanged?: () => void;
  /** Doubts waiting, as the sidebar counts them. */
  doubtCount?: number;
  /** Moves a source to the trash, with *Undo*. */
  onTrash?: MoveToTrash;
  /** Sources changed on a screen (the trash): the other lists read again. */
  onSourcesChanged?: () => void;
}) {
  const fromPage = onTrash ? trashFromPage(nav, onTrash) : undefined;
  switch (id) {
    case 'home':
      return (
        <HomeScreen
          jobs={jobs}
          revision={revision}
          onOpenNote={(noteId) => nav.navigate('note', noteId)}
          onOpenMeeting={(meetingId) => nav.navigate('meeting', meetingId)}
          onSources={() => nav.navigate('sources')}
          onNewNote={() => nav.navigate('note')}
          onSetup={onSetup}
          projects={projects.list}
          projectsRevision={projects.revision}
          doubtCount={doubtCount}
          onNotice={onNotice}
          onOpenProject={(projectId) => nav.navigate('project', projectId)}
          onOpenPerson={(personId) => nav.navigate('people', personId)}
          onOpenCitation={citationOpener(nav)}
          onProjects={() => nav.navigate('projects')}
          onPeople={() => nav.navigate('people')}
          onDoubts={() => nav.navigate('doubts')}
          onKnowledgeChanged={() => {
            onDoubtsChanged?.();
            projects.reload();
          }}
        />
      );
    case 'sources':
      return (
        <SourcesScreen
          jobs={jobs}
          revision={revision}
          onOpenNote={(noteId) => nav.navigate('note', noteId)}
          onOpenMeeting={(meetingId, atMs) => nav.navigate('meeting', meetingId, atMs)}
          onNewNote={() => nav.navigate('note')}
          projects={projects.list}
          onTrash={onTrash}
          onSourcesChanged={onSourcesChanged}
          onNotice={onNotice}
        />
      );
    case 'projects':
      return (
        <ProjectsScreen
          projects={projects.list}
          onOpenProject={(projectId) => nav.navigate('project', projectId)}
        />
      );
    case 'project':
      return nav.projectId === undefined ? null : (
        <Suspense fallback={null}>
          <ProjectScreen
            projectId={nav.projectId}
            revision={projects.revision}
            projects={projects.list ?? []}
            onNotice={onNotice}
            onChanged={projects.reload}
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
            onCountChange={() => {
              onDoubtsChanged?.();
              projects.reload();
            }}
            onOpenSource={(source) => openSource(nav, source)}
            onOpenCitation={citationOpener(nav)}
          />
        </Suspense>
      );
    case 'settings':
      return <SettingsScreen />;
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
            onProjectsChanged={projects.reload}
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
            onProjectsChanged={projects.reload}
            onOpenProject={(projectId) => nav.navigate('project', projectId)}
            onOpenPerson={(personId) => nav.navigate('people', personId)}
            onTrash={fromPage}
          />
        </Suspense>
      );
  }
}
