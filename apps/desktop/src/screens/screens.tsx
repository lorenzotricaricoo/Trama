import { lazy, Suspense } from 'react';
import type { Job } from '../jobs/useJobs';
import type { OpenCitation } from '../knowledge/Citations';
import { ProjectsScreen } from '../knowledge/ProjectsScreen';
import type { Projects } from '../knowledge/useProjects';
import type { SourceRow } from '../notes/api';
import type { Step } from '../onboarding/steps';
import type { Navigation, ScreenId } from '../shell/navigation';
import type { ShowNotice } from '../shell/Notice';
import { SettingsScreen } from '../settings/SettingsScreen';
import { HomeScreen } from './HomeScreen';
import { SourcesScreen } from './SourcesScreen';

// The editor (CodeMirror) loads with the first note, not with the app.
const NoteScreen = lazy(() => import('../notes/NoteScreen'));
const MeetingScreen = lazy(() => import('../meetings/MeetingScreen'));
const ProjectScreen = lazy(() => import('../knowledge/ProjectScreen'));
const PeopleScreen = lazy(() => import('../knowledge/PeopleScreen'));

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

export function Screen({
  id,
  nav,
  jobs,
  onNotice,
  revision = 0,
  onSetup,
  projects,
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
}) {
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
            onOpenProject={(projectId) => nav.navigate('project', projectId)}
            onOpenPerson={(personId) => nav.navigate('people', personId)}
          />
        </Suspense>
      );
    case 'people':
      return (
        <Suspense fallback={null}>
          <PeopleScreen
            personId={nav.personId}
            onNotice={onNotice}
            onOpenPerson={(personId) => nav.navigate('people', personId)}
            onOpenProject={(projectId) => nav.navigate('project', projectId)}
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
          />
        </Suspense>
      );
  }
}
