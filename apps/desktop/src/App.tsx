import { AnimatePresence, MotionConfig, motion, type Variants } from 'motion/react';
import { useCallback, useEffect, useRef, useState } from 'react';
import { useI18n } from './i18n/I18nProvider';
import { onboardingApi } from './onboarding/api';
import { Onboarding } from './onboarding/Onboarding';
import type { Step } from './onboarding/steps';
import { CuratorWelcome } from './profile/CuratorWelcome';
import { useModelStatus } from './settings/TranscriptionSection';
import { useCuratorBacklog } from './jobs/useCuratorBacklog';
import type { JobTarget } from './jobs/api';
import { JobsContext, useJobs } from './jobs/useJobs';
import { updateProject } from './knowledge/api';
import { useChangeNotice } from './knowledge/useChangeNotice';
import { useProjects } from './knowledge/useProjects';
import { duration, ease } from './motion';
import { getMeeting } from './meetings/api';
import { getDocument } from './documents/api';
import { getNote } from './notes/api';
import { Screen, citationOpener, itemOpener, trashFromPage } from './screens/screens';
import { useSourceFormat } from './screens/sources';
import { useMoveToTrash, type TrashTarget } from './trash/useTrash';
import { useStartupNotices } from './settings/useStartupNotices';
import type { StartedOver } from './settings/api';
import { StartedOverContext } from './settings/useStartedOver';
import { CommandBar, useCommandBar, type Command } from './shell/CommandBar';
import {
  NAV_ITEMS,
  navItemOf,
  OpenSettingsContext,
  sourceScreen,
  useNavigation,
  type Direction,
  type SettingsSection,
} from './shell/navigation';
import { DropOverlay } from './notes/DropOverlay';
import { useFlushBeforeQuit } from './notes/flush';
import { importMessage, useNoteImport } from './notes/importNotes';
import { showRecordingPanel, startRecording, stopRecording } from './recording/api';
import { errorCode, recordingErrorMessage, recordingErrorPane } from './recording/errors';
import { useElapsed, useRecordingState } from './recording/useRecordingState';
import { Notice, useNotice } from './shell/Notice';
import { StartupNotices } from './shell/StartupNotices';
import {
  COMMAND_BAR_ACTIONS,
  enabledActions,
  useMenuState,
  useShellActions,
} from './shell/actions';
import { useRecordShortcutLabel } from './shell/recordShortcut';
import { SHORTCUTS } from './shell/shortcuts';
import { drawsWindowTop } from './platform';
import { Sidebar } from './shell/Sidebar';
import { TopBar } from './shell/TopBar';
import { useShellEvents } from './shell/useShellEvents';
import { useSidebarCollapsed } from './shell/useSidebarCollapsed';
import {
  ArrowBendUpLeftIcon,
  ArrowBendUpRightIcon,
  CheckCircleIcon,
  DownloadSimpleIcon,
  NotePencilIcon,
  RecordIcon,
  SidebarSimpleIcon,
  TrashIcon,
  WrenchIcon,
} from './ui/icons';
import { useAppearance } from './appearance';
import { useThemeClasses } from './useThemeClasses';
import { useDoubtCount } from './doubts/useDoubtCount';
import { useOverdueCount } from './knowledge/useOverdueCount';
import { formatClock, useDateFormats, type DateFormats } from './i18n/dates';

// Screens leave quickly towards where they came from and enter from the direction of travel.
const stage: Variants = {
  enter: (direction: Direction) => ({ opacity: 0, y: direction === 'down' ? 14 : -14 }),
  center: { opacity: 1, y: 0, transition: { duration: duration.d4, ease: ease.out } },
  exit: (direction: Direction) => ({
    opacity: 0,
    y: direction === 'down' ? -8 : 8,
    transition: { duration: duration.d1, ease: ease.in },
  }),
};

/**
 * The window: the onboarding at first launch (or when reopened), otherwise the shell.
 * `onboarding` is the step it starts at, read before the first render; `curatorWelcome`
 * shows the phase 2 welcome over the shell (a library upgraded from 0.1.0).
 */
export function App({
  onboarding: initial = null,
  curatorWelcome = false,
}: {
  onboarding?: Step | null;
  curatorWelcome?: boolean;
}) {
  const [onboarding, setOnboarding] = useState<Step | null>(initial);
  // The onboarding asks the same things: once it ran, the welcome is not needed.
  const [welcome, setWelcome] = useState(curatorWelcome && initial === null);
  // Starting over (#153) builds the shell again, so every screen reads the library afresh.
  const [startedOver, setStartedOver] = useState<{ done: StartedOver; epoch: number } | null>(null);
  const startOver = useCallback((done: StartedOver) => {
    setStartedOver((current) => ({ done, epoch: (current?.epoch ?? 0) + 1 }));
  }, []);
  if (onboarding !== null) {
    return <Onboarding initialStep={onboarding} onFinish={() => setOnboarding(null)} />;
  }
  return (
    <StartedOverContext.Provider value={startOver}>
      <Shell
        key={startedOver?.epoch ?? 0}
        onSetup={setOnboarding}
        startedOver={startedOver?.done ?? null}
      />
      {welcome && <CuratorWelcome isOpen onClose={() => setWelcome(false)} />}
    </StartedOverContext.Provider>
  );
}

/** What the window says once the library started over. */
function startedOverMessage(
  t: ReturnType<typeof useI18n>['t'],
  formats: DateFormats,
  done: StartedOver,
): string {
  switch (done.kind) {
    case 'cleared':
      return t('settings-cleared-notice', { sources: done.sources });
    case 'deleted':
      return t('settings-deleted-notice');
    case 'restored': {
      const date = formats.dateTime.format(done.takenAt);
      return done.setAside === null
        ? t('settings-restored-notice', { date })
        : t('settings-restored-damaged-notice', { date, folder: done.setAside });
    }
  }
}

function Shell({
  onSetup,
  startedOver = null,
}: {
  onSetup: (step: Step) => void;
  /** The library just started over: say so once. */
  startedOver?: StartedOver | null;
}) {
  const { t } = useI18n();
  const recordShortcut = useRecordShortcutLabel();
  useThemeClasses();
  const { reduceMotion } = useAppearance();
  const nav = useNavigation();
  const [collapsed, toggleSidebar] = useSidebarCollapsed();
  const bar = useCommandBar();
  const jobs = useJobs();
  const backlog = useCuratorBacklog(jobs);
  const notice = useNotice();
  const projects = useProjects();
  const doubts = useDoubtCount();
  const overdue = useOverdueCount();
  const startupNotices = useStartupNotices();
  const formats = useDateFormats();
  const said = useRef(false);
  useEffect(() => {
    if (startedOver === null || said.current) return;
    said.current = true;
    notice.show(startedOverMessage(t, formats, startedOver));
  }, [startedOver, notice, t, formats]);
  // A note that could not be saved keeps the app open, with a way out.
  useFlushBeforeQuit(() => notice.show(t('quit-unsaved')));

  // Flow F2: record, stop (here or in the panel), then the meeting page follows the
  // transcription and the summary.
  const recording = useRecordingState((meetingId) => nav.navigate('meeting', meetingId));
  const elapsed = useElapsed(recording.status, recording.receivedAt);
  const [busy, setBusy] = useState(false);
  const model = useModelStatus().status;
  const failed = (error: unknown) => {
    const code = errorCode(error);
    // A failure stays until it is dismissed; a missing permission offers the way to grant it.
    const pane = recordingErrorPane(code);
    const action = pane && {
      label: t('record-error-open-settings'),
      run: () => {
        onboardingApi.openPrivacySettings(pane).catch((error: unknown) => {
          console.error('Cannot open the privacy settings', error);
        });
      },
    };
    notice.show(t(recordingErrorMessage(code), { code }), action, 'error');
  };
  const record = () => {
    if (busy) return;
    setBusy(true);
    const action = recording.status
      ? stopRecording().then(() => undefined)
      : startRecording().then((status) => {
          recording.set(status);
          // A missing prerequisite is explained where it matters: recording works, the
          // transcription waits for the model.
          if (model && model.state !== 'ready') notice.show(t('onboarding-record-without-model'));
        });
    action.catch(failed).finally(() => setBusy(false));
  };
  // The menu bar item and the global shortcut act without the window; it shows what failed
  // and opens the meetings chosen there.
  useShellEvents({
    onRecordingError: (code) => failed(code),
    onOpenMeeting: (meetingId) => {
      bar.close();
      nav.navigate('meeting', meetingId);
    },
  });
  const showPanel = () => {
    showRecordingPanel().catch((error: unknown) => {
      console.error('Cannot show the recording panel', error);
    });
  };
  const recordLabel = recording.status ? t('record-stop-meeting') : t('record-meeting');
  const sidebarLabel = collapsed ? t('sidebar-expand') : t('sidebar-collapse');
  // Flow F3: ⌘N opens an empty editor; the note exists once its first text is saved.
  const newNote = () => {
    bar.close();
    nav.navigate('note');
  };

  // Markdown and text files dropped on the window or chosen with ⌘O become notes (#57), Word
  // files documents (#433). One file opens on its page; several show in Sources, which
  // reads its list again on the `knowledge` event.
  const noteImport = useNoteImport({
    t,
    onImported: (result) => {
      notice.show(importMessage(t, result));
      const [first, ...others] = result.imported;
      if (!first) return;
      bar.close();
      if (others.length === 0) nav.navigate(sourceScreen(first.kind), first.id);
      else nav.navigate('sources');
    },
    onFailed: (error) => notice.show(t('import-failed', { code: errorCode(error) })),
  });
  const importNotes = () => {
    bar.close();
    noteImport.choose();
  };

  // The trash (#115): from a page, from Sources and from ⌘K, each with Undo.
  const moveToTrash = useMoveToTrash(notice.show);
  // A new icon or colour from the sidebar, with Undo (FE-11).
  const announce = useChangeNotice(notice.show);
  const format = useSourceFormat();
  const trashCurrent = (kind: TrashTarget['kind'], id: string) => {
    bar.close();
    const target: Promise<TrashTarget> =
      kind === 'meeting'
        ? getMeeting(id).then((meeting) => ({
            id,
            kind,
            name:
              meeting.title ||
              t('meeting-untitled', { date: format.date.format(meeting.occurredAt) }),
          }))
        : kind === 'document'
          ? getDocument(id).then((document) => ({
              id,
              kind,
              name: document.name ?? document.fileName,
            }))
          : getNote(id).then((note) => ({ id, kind, name: note.name ?? t('note-untitled') }));
    target.then(trashFromPage(nav, moveToTrash)).catch((error: unknown) => {
      console.error('Cannot read the source to move to the trash', error);
      notice.show(t('trash-failed', { code: errorCode(error), kind }));
    });
  };

  // Where a failure is fixed (#353), and what a background job works on, from the pill.
  const { close: closeBar } = bar;
  const { navigate } = nav;
  const openSettings = useCallback(
    (section: SettingsSection) => {
      closeBar();
      navigate('settings', undefined, { section });
    },
    [closeBar, navigate],
  );
  const openJobTarget = (target: JobTarget) => {
    if (target.source) nav.navigate(sourceScreen(target.source.kind), target.source.id);
    else if (target.page?.subject === 'project') nav.navigate('project', target.page.subjectId);
    else if (target.page) nav.navigate('people', target.page.subjectId);
  };

  // Shortcuts and the native menu run the same actions, once.
  const goTo = (screen: 'home' | 'sources' | 'settings') => () => {
    bar.close();
    nav.navigate(screen);
  };
  useShellActions(
    {
      commandBar: bar.toggle,
      toggleSidebar,
      settings: goTo('settings'),
      home: goTo('home'),
      sources: goTo('sources'),
      back: nav.back,
      forward: nav.forward,
      record,
      newNote,
      importNotes,
    },
    // Behind the command bar only its own toggle and navigation act.
    bar.state === 'closed' ? undefined : COMMAND_BAR_ACTIONS,
  );
  useMenuState({
    enabled: enabledActions({
      commandBarOpen: bar.state !== 'closed',
      canGoBack: nav.canGoBack,
      canGoForward: nav.canGoForward,
    }),
    recording: recording.status !== null,
    sidebarCollapsed: collapsed,
  });

  const commands: Command[] = [
    ...NAV_ITEMS.map((item): Command => ({
      id: `go-${item.id}`,
      group: 'navigate',
      label: t(item.label),
      icon: item.icon,
      shortcut: item.id === 'settings' ? SHORTCUTS.settings.label : undefined,
      run: () => nav.navigate(item.id),
    })),
    {
      // The user's own actions, by name (#377); "Actions" above opens the last choice.
      id: 'my-actions',
      group: 'navigate',
      label: t('command-my-actions'),
      icon: CheckCircleIcon,
      run: () => nav.navigate('actions', undefined, { whose: 'mine' }),
    },
    {
      id: 'new-note',
      group: 'actions',
      label: t('note-new'),
      icon: NotePencilIcon,
      shortcut: SHORTCUTS.newNote.label,
      run: newNote,
    },
    {
      id: 'import-notes',
      group: 'actions',
      label: t('import-notes'),
      icon: DownloadSimpleIcon,
      shortcut: SHORTCUTS.importNotes.label,
      run: importNotes,
    },
    {
      id: 'record',
      group: 'actions',
      label: recordLabel,
      icon: RecordIcon,
      shortcut: recordShortcut ?? undefined,
      run: record,
    },
    {
      id: 'setup',
      group: 'actions',
      label: t('onboarding-command'),
      icon: WrenchIcon,
      run: () => {
        bar.close();
        onSetup('welcome');
      },
    },
    {
      id: 'toggle-sidebar',
      group: 'actions',
      label: sidebarLabel,
      icon: SidebarSimpleIcon,
      shortcut: SHORTCUTS.toggleSidebar.label,
      run: toggleSidebar,
    },
  ];
  const pageSource =
    nav.screen === 'meeting' && nav.meetingId !== undefined
      ? { kind: 'meeting' as const, id: nav.meetingId }
      : nav.screen === 'note' && nav.noteId !== undefined
        ? { kind: 'note' as const, id: nav.noteId }
        : nav.screen === 'document' && nav.documentId !== undefined
          ? { kind: 'document' as const, id: nav.documentId }
          : null;
  if (pageSource) {
    commands.push({
      id: 'trash-source',
      group: 'actions',
      label: t(`command-trash-${pageSource.kind}`),
      icon: TrashIcon,
      run: () => trashCurrent(pageSource.kind, pageSource.id),
    });
  }
  if (nav.canGoBack) {
    commands.push({
      id: 'back',
      group: 'actions',
      label: t('back'),
      icon: ArrowBendUpLeftIcon,
      shortcut: SHORTCUTS.back.label,
      run: nav.back,
    });
  }
  if (nav.canGoForward) {
    commands.push({
      id: 'forward',
      group: 'actions',
      label: t('forward'),
      icon: ArrowBendUpRightIcon,
      shortcut: SHORTCUTS.forward.label,
      run: nav.forward,
    });
  }

  const current = NAV_ITEMS.find((item) => item.id === nav.screen);
  const title =
    nav.screen === 'note'
      ? t('note-title')
      : nav.screen === 'document'
        ? t('document-title')
        : nav.screen === 'meeting'
          ? t('meeting-title')
          : nav.screen === 'project'
            ? t('project-title')
            : current
              ? t(current.label)
              : '';
  // The sidebar lists the confirmed projects that are not archived.
  const pinned = (projects.list ?? []).filter((project) => !project.archived);

  const view = (
    <MotionConfig reducedMotion={reduceMotion ? 'always' : 'user'}>
      <div className="app" data-collapsed={collapsed || undefined}>
        {/* On macOS the content extends under the transparent title bar, and on Windows the
            window has none: this strip moves the window. Elsewhere the system draws one. */}
        {drawsWindowTop() && <div className="titlebar" data-tauri-drag-region />}
        <Sidebar
          active={navItemOf(nav.screen)}
          activeProjectId={nav.projectId}
          collapsed={collapsed}
          counts={{ doubts, actions: overdue }}
          onNavigate={nav.navigate}
          projects={pinned}
          projectsFailed={projects.failed}
          onRetryProjects={projects.retry}
          onOpenProject={(projectId) => nav.navigate('project', projectId)}
          onProjectStyle={(projectId, changes) => {
            const name = pinned.find((project) => project.id === projectId)?.name ?? '';
            updateProject(projectId, changes)
              .then((change) => announce(t('project-restyled', { name }), change))
              .catch((error: unknown) => {
                console.error('Cannot change the project icon', error);
                notice.show(t('project-edit-failed'));
              });
          }}
          onToggle={toggleSidebar}
          onRecord={record}
          recording={
            recording.status
              ? { label: t('record-in-progress-short', { clock: formatClock(elapsed) }) }
              : undefined
          }
          onCommandBar={bar.open}
        />
        <main className="sheet">
          <TopBar
            title={title}
            canGoBack={nav.canGoBack}
            onBack={nav.back}
            canGoForward={nav.canGoForward}
            onForward={nav.forward}
            jobs={jobs}
            backlog={backlog.backlog}
            backlogFailed={backlog.failed}
            onRetryBacklog={backlog.retry}
            onOpenJobTarget={openJobTarget}
            recordingClock={recording.status ? formatClock(elapsed) : undefined}
            onShowRecording={showPanel}
          />
          <StartupNotices notices={startupNotices.notices} onDismiss={startupNotices.dismiss} />
          <div className="stage">
            <AnimatePresence mode="wait" initial={false} custom={nav.direction}>
              <motion.div
                // Every note gets its own transition, and its own editor.
                key={
                  nav.screen === 'note' || nav.screen === 'meeting' || nav.screen === 'project'
                    ? `${nav.screen}-${nav.entry}`
                    : nav.screen
                }
                className="stage-screen"
                custom={nav.direction}
                variants={stage}
                initial="enter"
                animate="center"
                exit="exit"
              >
                <Screen
                  id={nav.screen}
                  nav={nav}
                  jobs={jobs}
                  onNotice={notice.show}
                  onRecord={record}
                  recording={recording.status !== null}
                  onSetup={onSetup}
                  projects={projects}
                  onTrash={moveToTrash}
                />
              </motion.div>
            </AnimatePresence>
          </div>
          <DropOverlay visible={noteImport.dragging} />
          <Notice notice={notice.notice} onDismiss={notice.dismiss} onHold={notice.hold} />
        </main>
        <CommandBar
          bar={bar}
          commands={commands}
          onOpenSource={(source, atMs) =>
            source.kind === 'meeting'
              ? nav.navigate('meeting', source.id, atMs)
              : nav.navigate(sourceScreen(source.kind), source.id)
          }
          onOpenProject={(projectId) => nav.navigate('project', projectId)}
          onOpenPerson={(personId) => nav.navigate('people', personId)}
          onOpenItem={itemOpener(nav, citationOpener(nav))}
        />
      </div>
    </MotionConfig>
  );
  // A tile names why its job failed, and opens Settings where that is fixed (#353).
  return (
    <JobsContext.Provider value={jobs}>
      <OpenSettingsContext.Provider value={openSettings}>{view}</OpenSettingsContext.Provider>
    </JobsContext.Provider>
  );
}
