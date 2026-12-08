import { AnimatePresence, MotionConfig, motion, type Variants } from 'motion/react';
import { useCallback, useRef, useState, type ReactNode } from 'react';
import { Button } from 'react-aria-components';
import { useAppearance } from '../appearance';

import { useI18n } from '../i18n/I18nProvider';
import { READ_ONCE, useCoreQuery } from '../knowledge/useCoreQuery';
import { duration, ease } from '../motion';
import { useFlushBeforeQuit } from '../notes/flush';
import { drawsWindowTop, platform } from '../platform';
import {
  cleanProfile,
  EMPTY_PROFILE,
  profileApi,
  profileOf,
  sameProfile,
  type Profile,
} from '../profile/api';

import { api, errorCode, type AppSettings, type LibrarySettings } from '../settings/api';

import { useProviders } from '../settings/ProvidersSection';

import '../settings/settings.css';
import { useModelStatus } from '../settings/TranscriptionSection';
import { ErrorText } from '../settings/ui';
import { ArrowLeftIcon, ArrowRightIcon, CheckIcon } from '../ui/icons';
import { formatShortcut, SHORTCUTS } from '../shell/shortcuts';
import { WindowBar } from '../shell/WindowControls';
import { useThemeClasses } from '../useThemeClasses';
import { onboardingApi } from './api';
import './onboarding.css';
import {
  EverydayStep,
  LanguageStep,
  ModelStep,
  PermissionsStep,
  ProviderStep,
  ReadyStep,
  WelcomeStep,
  YouStep,
  type Permissions,
  type UpdateLibrary,
} from './OnboardingSteps';
import { DONE, nextStep, previousStep, STEP_ICONS, STEPS, stepIndex, type Step } from './steps';

import '../ui/controls.css';

/** The Dock icons of each accent (Ordito), as on macOS while Trama is open. */
const APP_ICONS = import.meta.glob<string>('../../src-tauri/icons/dock/*.png', {
  eager: true,
  query: '?url',
  import: 'default',
});

/** The app icon in the accent chosen now. */
function AppIcon({ className }: { className: string }) {
  const { accent } = useAppearance();
  const src = APP_ICONS[`../../src-tauri/icons/dock/${accent}.png`];
  return src ? <img className={className} src={src} alt="" aria-hidden draggable={false} /> : null;
}

// A step enters from the direction of travel and leaves quickly the other way.
const stage: Variants = {
  enter: (forward: boolean) => ({ opacity: 0, x: forward ? 18 : -18 }),
  center: { opacity: 1, x: 0, transition: { duration: duration.d4, ease: ease.out } },
  exit: (forward: boolean) => ({
    opacity: 0,
    x: forward ? -10 : 10,
    transition: { duration: duration.d1, ease: ease.in },
  }),
};

const list: Variants = { center: { transition: { staggerChildren: 0.05, delayChildren: 0.06 } } };
const rise: Variants = {
  enter: { opacity: 0, y: 10 },
  center: { opacity: 1, y: 0, transition: { duration: duration.d4, ease: ease.out } },
};

/**
 * First launch (flow F1): the meeting language, the permissions, the provider, the
 * transcription model and the menu bar, one step at a time. Every step can wait: the last
 * one says what is still missing, and Home keeps a reminder until it is set up.
 */
export function Onboarding({
  initialStep,
  onFinish,
}: {
  initialStep: Step;
  /** The onboarding was finished or skipped, and stored as done. */
  onFinish: () => void;
}) {
  const { t } = useI18n();
  useThemeClasses();
  const { reduceMotion } = useAppearance();
  // Nothing to save while onboarding: quitting answers at once.
  useFlushBeforeQuit(() => {});

  const [step, setStep] = useState<Step>(initialStep);
  const [forward, setForward] = useState(true);
  // The furthest step reached: the ones before it count as seen.
  const [furthest, setFurthest] = useState(stepIndex(initialStep));
  const [app, setApp] = useState<AppSettings | null>(null);
  const [library, setLibrary] = useState<LibrarySettings | null>(null);
  const [permissions, setPermissions] = useState<Permissions>({
    microphone: null,
    // Windows has no permission for system audio: there is nothing to ask, so it counts as given.
    systemAudio: platform() === 'windows' ? 'granted' : null,
  });
  const providers = useProviders();
  const model = useModelStatus().status;
  const libraryRequest = useRef(0);
  // Who the user is: the draft of the "Who are you" step, and what is saved.
  const [profile, setProfile] = useState<Profile>(EMPTY_PROFILE);
  const savedProfile = useRef<Profile>(EMPTY_PROFILE);

  // Each read once: from then on the steps hold what the user types and chooses, and no
  // read goes over it. What is saved of the profile is known as soon as it is read.
  const profileRead = useCoreQuery(
    async () => {
      const person = await profileApi.get();
      savedProfile.current = profileOf(person);
      return person;
    },
    [],
    { kinds: READ_ONCE },
  );
  const settings = useCoreQuery(() => Promise.all([api.appSettings(), api.librarySettings()]), [], {
    kinds: READ_ONCE,
  });
  const microphone = useCoreQuery(() => onboardingApi.microphone(), [], { kinds: READ_ONCE });
  const [read, setRead] = useState<readonly unknown[]>([]);
  if (profileRead.data !== undefined && profileRead.data !== read[0]) {
    setProfile(profileOf(profileRead.data));
  }
  if (settings.data !== undefined && settings.data !== read[1]) {
    setApp(settings.data[0]);
    setLibrary(settings.data[1]);
  }
  if (microphone.data !== undefined && microphone.data !== read[2]) {
    const granted = microphone.data;
    setPermissions((current) => ({ ...current, microphone: granted }));
  }
  if (profileRead.data !== read[0] || settings.data !== read[1] || microphone.data !== read[2]) {
    setRead([profileRead.data, settings.data, microphone.data]);
  }
  const loadError =
    settings.status === 'failed' && (app === null || library === null)
      ? errorCode(settings.error)
      : null;

  const updateLibrary: UpdateLibrary = useCallback(
    async (change) => {
      if (!library) return null;
      const request = ++libraryRequest.current;
      const previous = library;
      setLibrary({ ...library, ...change });
      try {
        const saved = await api.setLibrarySettings({ ...library, ...change });
        if (request === libraryRequest.current) setLibrary(saved);
        return null;
      } catch (error) {
        if (request === libraryRequest.current) setLibrary(previous);
        return errorCode(error);
      }
    },
    [library],
  );

  const store = (next: string) => {
    onboardingApi.setStep(next).catch((error: unknown) => {
      console.error('Cannot record the onboarding step', error);
    });
  };

  // The profile is saved as the user leaves a field, and when they leave the step.
  const saveProfile = (next: Profile) => {
    if (sameProfile(next, savedProfile.current)) return;
    const previous = savedProfile.current;
    savedProfile.current = cleanProfile(next);
    profileApi.update(next).catch((error: unknown) => {
      savedProfile.current = previous;
      console.error('Cannot save the profile', error);
    });
  };

  const go = (next: Step) => {
    if (next === step) return;
    if (step === 'you') saveProfile(profile);
    setForward(stepIndex(next) > stepIndex(step));
    setFurthest((reached) => Math.max(reached, stepIndex(next)));
    setStep(next);
    store(next);
  };

  // Stored as done before leaving: an answer that never comes must not trap the user here.
  const finish = () => {
    if (step === 'you') saveProfile(profile);
    store(DONE);
    onFinish();
  };

  const name = cleanProfile(profile).name;
  const summaryChosen = providers.tasks.some((task) => task.task === 'summary');
  const modelBusy = model?.state === 'downloading' || model?.state === 'verifying';
  const complete: Record<Step, boolean> = {
    welcome: furthest > 0,
    you: name !== '',
    language: furthest > stepIndex('language'),
    permissions: permissions.microphone === 'granted' && permissions.systemAudio === 'granted',
    provider: summaryChosen,
    model: model?.state === 'ready',
    everyday: furthest > stepIndex('everyday'),
    ready: false,
  };
  // A step whose work goes on by itself (the download) lets the user go on without "Not now".
  const canContinue =
    complete[step] || (step === 'model' && modelBusy) || step === 'language' || step === 'everyday';

  // What recording a meeting still lacks. System audio is not counted: macOS can't say
  // whether it is allowed until it is checked, and a fresh start doesn't remember the check.
  const leftForLater =
    permissions.microphone !== 'granted' || !summaryChosen || model?.state !== 'ready';
  const index = stepIndex(step);
  const total = STEPS.length;

  let content: ReactNode;
  if (loadError !== null) {
    content = (
      <div className="onb-load">
        <ErrorText code={loadError} />
        <Button className="set-btn" onPress={settings.retry}>
          {t('read-retry')}
        </Button>
      </div>
    );
  } else if (app === null || library === null) {
    content = (
      <p className="onb-load" role="status">
        {t('settings-loading')}
      </p>
    );
  } else {
    switch (step) {
      case 'welcome':
        content = <WelcomeStep app={app} onApp={setApp} />;
        break;
      case 'you':
        content = <YouStep profile={profile} onChange={setProfile} onCommit={saveProfile} />;
        break;
      case 'language':
        content = <LanguageStep library={library} onLibrary={updateLibrary} />;
        break;
      case 'permissions':
        content = <PermissionsStep permissions={permissions} onChange={setPermissions} />;
        break;
      case 'provider':
        content = <ProviderStep state={providers} currency={library.currency} />;
        break;
      case 'model':
        content = <ModelStep />;
        break;
      case 'everyday':
        content = <EverydayStep app={app} onApp={setApp} />;
        break;
      case 'ready':
        content = (
          <ReadyStep
            app={app}
            name={name}
            library={library}
            permissions={permissions}
            summaryChosen={summaryChosen}
            model={model}
            onGo={go}
          />
        );
        break;
    }
  }

  return (
    <MotionConfig reducedMotion={reduceMotion ? 'always' : 'user'}>
      <div className="app onb">
        {drawsWindowTop() && <div className="titlebar" data-tauri-drag-region />}
        <nav className="side onb-rail" aria-label={t('onboarding-steps')}>
          <div className="side-head" data-tauri-drag-region />
          <div className="onb-brand">
            <AppIcon className="onb-brand-mark" />
            <span className="onb-brand-name">{t('onboarding-brand')}</span>
          </div>
          <ol className="onb-steps">
            {STEPS.map((id, position) => {
              const StepIcon = STEP_ICONS[id];
              const current = id === step;
              const done = complete[id];
              const later = !done && !current && position < furthest && id !== 'ready';
              return (
                <li key={id}>
                  <Button
                    className="side-item onb-step"
                    aria-current={current ? 'step' : undefined}
                    data-done={done || undefined}
                    onPress={() => go(id)}
                  >
                    {current && (
                      <motion.span
                        layoutId="onb-ind"
                        className="side-ind"
                        transition={{ type: 'spring', stiffness: 420, damping: 36 }}
                      />
                    )}
                    <span className="onb-step-mark" aria-hidden>
                      {done ? <CheckIcon weight="bold" /> : <StepIcon />}
                    </span>
                    <span className="side-label">{t(`onboarding-step-${id}`)}</span>
                    {id === 'model' && modelBusy && model.progress !== null ? (
                      <span className="onb-step-meta">{Math.round(model.progress * 100)}%</span>
                    ) : (
                      later && <span className="onb-step-meta">{t('onboarding-later-mark')}</span>
                    )}
                    {done && <span className="visually-hidden">{t('onboarding-step-done')}</span>}
                  </Button>
                </li>
              );
            })}
          </ol>
          <div className="side-grow" />
          {step !== 'ready' && (
            <div className="onb-skip">
              <Button className="onb-skip-btn" onPress={finish}>
                {t('onboarding-skip')}
              </Button>
              <p className="onb-skip-hint">
                {t('onboarding-skip-hint', { shortcut: SHORTCUTS.commandBar.label })}
              </p>
            </div>
          )}
        </nav>
        <main className="sheet onb-sheet">
          <WindowBar />
          <div className="stage onb-stage">
            <AnimatePresence mode="wait" initial={false} custom={forward}>
              <motion.div
                key={step}
                className="onb-page"
                custom={forward}
                variants={stage}
                initial="enter"
                animate="center"
                exit="exit"
              >
                <motion.div className="onb-content" variants={list}>
                  <motion.header className="onb-head" variants={rise}>
                    {step === 'welcome' && <AppIcon className="onb-hero" />}
                    <div className="kicker onb-kicker">
                      {t('onboarding-step-count', { current: index + 1, total })}
                    </div>
                    <h1 className="screen-title">
                      {t(`onboarding-${step}-title`, titleArgs(step, leftForLater))}
                    </h1>
                    <p className="onb-desc">{stepDescription(step, t, app)}</p>
                  </motion.header>
                  <motion.div className="onb-body" variants={rise}>
                    {content}
                  </motion.div>
                </motion.div>
              </motion.div>
            </AnimatePresence>
          </div>
          <footer className="onb-foot">
            {index > 0 ? (
              <Button
                className="set-btn"
                data-variant="quiet"
                onPress={() => go(previousStep(step))}
              >
                <ArrowLeftIcon aria-hidden />
                {t('onboarding-back')}
              </Button>
            ) : (
              <span />
            )}
            <div className="onb-foot-end">
              {step === 'ready' ? (
                <Button className="set-btn onb-next" data-variant="primary" onPress={finish}>
                  {t('onboarding-finish')}
                  <ArrowRightIcon aria-hidden />
                </Button>
              ) : step === 'welcome' ? (
                <Button
                  className="set-btn onb-next"
                  data-variant="primary"
                  onPress={() => go(nextStep(step))}
                >
                  {t('onboarding-start')}
                  <ArrowRightIcon aria-hidden />
                </Button>
              ) : canContinue ? (
                <Button
                  className="set-btn onb-next"
                  data-variant="primary"
                  onPress={() => go(nextStep(step))}
                >
                  {t('onboarding-continue')}
                  <ArrowRightIcon aria-hidden />
                </Button>
              ) : (
                <Button className="set-btn onb-next" onPress={() => go(nextStep(step))}>
                  {t('onboarding-later')}
                  <ArrowRightIcon aria-hidden />
                </Button>
              )}
            </div>
          </footer>
        </main>
      </div>
    </MotionConfig>
  );
}

/** The last step says whether something was left for later. */
function titleArgs(step: Step, missing: boolean) {
  return step === 'ready' ? { state: missing ? 'later' : 'all' } : undefined;
}

function stepDescription(
  step: Step,
  t: ReturnType<typeof useI18n>['t'],
  app: AppSettings | null,
): string {
  if (step === 'ready') {
    return t('onboarding-ready-desc', {
      shortcut: app ? formatShortcut(app.globalShortcut, t) : SHORTCUTS.record.label,
    });
  }
  return t(`onboarding-${step}-desc`);
}
