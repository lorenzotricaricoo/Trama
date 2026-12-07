import { motion, type Variants } from 'motion/react';
import { useCallback, useRef, useState } from 'react';
import { Button, Tab, TabList, TabPanel, Tabs } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { ActivityList } from '../jobs/ActivityList';
import type { Job } from '../jobs/useJobs';
import { READ_ONCE, useCoreQuery } from '../knowledge/useCoreQuery';
import { duration, ease } from '../motion';
import type { SettingsSection } from '../shell/navigation';
import { ReadFailed } from '../ui/ReadFailed';
import {
  MicrophoneIcon,
  PaletteIcon,
  ShieldCheckIcon,
  SlidersHorizontalIcon,
  SparkleIcon,
  UserCircleIcon,
  WarningIcon,
  WaveformIcon,
  type Icon,
} from '../ui/icons';
import { AgentsSection } from './AgentsSection';
import { AppearanceSection } from './AppearanceSection';
import { api, errorCode, type AppSettings, type LibrarySettings } from './api';
import { DataSection } from './DataSection';
import { GeneralSection } from './GeneralSection';
import { ProfileSection } from './ProfileSection';
import { ProvidersSection } from './ProvidersSection';
import { RecordingSection } from './RecordingSection';
import './settings.css';
import { TranscriptionSection } from './TranscriptionSection';
import { ErrorText, useNoticeText } from './ui';
import '../jobs/jobs.css';
import '../ui/controls.css';

type SectionId = SettingsSection;

interface SectionDef {
  id: SectionId;
  label: string;
  icon: Icon;
  /** MVP phase that ships the section; later ones stay hidden. */
  phase: 1 | 2 | 3;
}

/**
 * The phase this build ships. Phase 3 brings the Claude (MCP) section, which shows only
 * where agents can read the library (`agent_server`).
 */
const CURRENT_PHASE = 3;

const SECTIONS: readonly SectionDef[] = [
  { id: 'profile', label: 'settings-section-profile', icon: UserCircleIcon, phase: 2 },
  { id: 'providers', label: 'settings-section-providers', icon: SparkleIcon, phase: 1 },
  { id: 'transcription', label: 'settings-section-transcription', icon: WaveformIcon, phase: 1 },
  { id: 'recording', label: 'settings-section-recording', icon: MicrophoneIcon, phase: 1 },
  { id: 'data', label: 'settings-section-data', icon: ShieldCheckIcon, phase: 1 },
  { id: 'appearance', label: 'settings-section-appearance', icon: PaletteIcon, phase: 1 },
  { id: 'claude', label: 'settings-section-claude', icon: SparkleIcon, phase: 3 },
  { id: 'general', label: 'settings-section-general', icon: SlidersHorizontalIcon, phase: 1 },
];

const VISIBLE_SECTIONS = SECTIONS.filter((section) => section.phase <= CURRENT_PHASE);

const rise: Variants = {
  hide: { opacity: 0, y: 10 },
  show: { opacity: 1, y: 0, transition: { duration: duration.d4, ease: ease.out } },
};

/** Saves a change of the library settings, showing it at once and undoing it on failure. */
/** Saves a change of the library settings; resolves to an error code, or `null`. */
export type UpdateLibrary = (
  change: Partial<LibrarySettings>,
  options?: { confirmAudioDeletion?: boolean },
) => Promise<string | null>;

const NO_JOBS: readonly Job[] = [];

/**
 * Settings: profile, providers and models, transcription, recording, data and privacy,
 * appearance, Claude (MCP) where agents can read the library, general. Above the sections, while the core works in the background, the
 * jobs the user can stop, with *Cancel* (#200).
 *
 * It opens on `section` when given (a failure that is fixed there, #353), else on the
 * first; the section the user picks goes to `onSection`, so Back returns to it.
 */
export function SettingsScreen({
  jobs = NO_JOBS,
  section,
  onSection,
}: {
  jobs?: readonly Job[];
  section?: SettingsSection;
  onSection?: (section: SettingsSection) => void;
} = {}) {
  const { t } = useI18n();
  // The section shown follows `section` each time it changes, and the user's picks between.
  const [picked, setPicked] = useState(section);
  const [asked, setAsked] = useState(section);
  if (section !== asked) {
    setAsked(section);
    setPicked(section);
  }
  const noticeText = useNoticeText();
  const [app, setApp] = useState<AppSettings | null>(null);
  const [library, setLibrary] = useState<LibrarySettings | null>(null);
  // Number of the latest library change: answers to older ones are ignored.
  const libraryRequest = useRef(0);

  // Notices are shown even when the library can't be read.
  const notices = useCoreQuery(() => api.startupNotices(), [], { kinds: READ_ONCE });
  // Settings are read once (and on *Try again*): from then on the sections hold what the
  // user changes, and nothing reads over it.
  const settings = useCoreQuery(() => Promise.all([api.appSettings(), api.librarySettings()]), [], {
    kinds: READ_ONCE,
  });
  const [read, setRead] = useState<[AppSettings, LibrarySettings]>();
  if (settings.data !== undefined && settings.data !== read) {
    setRead(settings.data);
    setApp(settings.data[0]);
    setLibrary(settings.data[1]);
  }
  // Where agents can read the library (not on Windows yet): the Claude section shows then.
  const agentServer = useCoreQuery(() => api.agentServer(), [], { kinds: READ_ONCE });
  const server = agentServer.data ?? null;
  const sections = VISIBLE_SECTIONS.filter((item) => item.id !== 'claude' || server !== null);
  const selected = sections.find((item) => item.id === picked)?.id ?? sections[0]?.id;
  const loadError =
    settings.status === 'failed' && (app === null || library === null)
      ? errorCode(settings.error)
      : null;

  const updateLibrary: UpdateLibrary = useCallback(
    async (change, options) => {
      if (!library) return null;
      const request = ++libraryRequest.current;
      const previous = library;
      const next = { ...library, ...change };
      setLibrary(next);
      try {
        const saved = await api.setLibrarySettings(next, options?.confirmAudioDeletion);
        if (request === libraryRequest.current) setLibrary(saved);
        return null;
      } catch (error) {
        if (request === libraryRequest.current) setLibrary(previous);
        return errorCode(error);
      }
    },
    [library],
  );

  return (
    <motion.div className="screen set-screen" initial="hide" animate="show">
      <motion.header className="screen-top" variants={rise}>
        <h1 className="screen-title">{t('nav-settings')}</h1>
      </motion.header>
      {notices.status === 'failed' && (
        <div className="set-notices">
          <ReadFailed variant="line" title={t('settings-notices-failed')} onRetry={notices.retry} />
        </div>
      )}
      {notices.data !== undefined && notices.data.length > 0 && (
        <div className="set-notices">
          {notices.data.map((notice) => (
            <p key={notice.code} className="set-warn" role="status">
              <WarningIcon aria-hidden />
              {noticeText(notice)}
            </p>
          ))}
        </div>
      )}
      <div className="set-activity">
        <ActivityList jobs={jobs} hideWhenEmpty />
      </div>
      {loadError !== null ? (
        <div className="set-load">
          <ErrorText code={loadError} />
          <Button className="set-btn" onPress={settings.retry}>
            {t('read-retry')}
          </Button>
        </div>
      ) : app === null || library === null ? (
        <p className="set-load" role="status">
          {t('settings-loading')}
        </p>
      ) : (
        <motion.div variants={rise} className="set-body">
          <Tabs
            orientation="vertical"
            className="set-tabs"
            selectedKey={selected}
            onSelectionChange={(key) => {
              const id = VISIBLE_SECTIONS.find((item) => item.id === key)?.id;
              if (id === undefined) return;
              setPicked(id);
              onSection?.(id);
            }}
          >
            <TabList aria-label={t('settings-sections')} className="set-tablist">
              {sections.map(({ id, label, icon: SectionIcon }) => (
                <Tab key={id} id={id} className="set-tab">
                  <SectionIcon aria-hidden className="set-tab-ic" />
                  <span>{t(label)}</span>
                </Tab>
              ))}
            </TabList>
            <TabPanel id="profile" className="set-panel">
              <ProfileSection />
            </TabPanel>
            <TabPanel id="providers" className="set-panel">
              <ProvidersSection library={library} onLibrary={updateLibrary} />
            </TabPanel>
            <TabPanel id="transcription" className="set-panel">
              <TranscriptionSection library={library} onLibrary={updateLibrary} />
            </TabPanel>
            <TabPanel id="recording" className="set-panel">
              <RecordingSection app={app} onApp={setApp} />
            </TabPanel>
            <TabPanel id="data" className="set-panel">
              <DataSection app={app} onApp={setApp} library={library} onLibrary={updateLibrary} />
            </TabPanel>
            <TabPanel id="appearance" className="set-panel">
              <AppearanceSection app={app} onApp={setApp} />
            </TabPanel>
            {server !== null && (
              <TabPanel id="claude" className="set-panel">
                <AgentsSection app={app} onApp={setApp} server={server} />
              </TabPanel>
            )}
            <TabPanel id="general" className="set-panel">
              <GeneralSection app={app} onApp={setApp} />
            </TabPanel>
          </Tabs>
        </motion.div>
      )}
    </motion.div>
  );
}
