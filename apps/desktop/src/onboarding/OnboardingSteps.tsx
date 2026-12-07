import { useState, type ReactNode } from 'react';
import { Button } from 'react-aria-components';

import { formatPercent } from '../i18n/dates';
import { useI18n } from '../i18n/I18nProvider';

import { type Profile } from '../profile/api';
import { ProfileFields } from '../profile/ProfileFields';
import { AccentPicker } from '../settings/AppearanceSection';
import { errorCode, type AppSettings, type LibrarySettings } from '../settings/api';
import { languageName, OpenAtLoginToggle } from '../settings/GeneralSection';
import { ProvidersGroup, TasksGroup, useProviders } from '../settings/ProvidersSection';
import { ShortcutField } from '../settings/RecordingSection';
import '../settings/settings.css';
import {
  ModelCard,
  ModelFacts,
  useMeetingLanguageOptions,
  useModelStatus,
} from '../settings/TranscriptionSection';
import { ErrorText } from '../settings/ui';
import {
  CheckIcon,
  DesktopIcon,
  InfoIcon,
  MicrophoneIcon,
  NotePencilIcon,
  RecordIcon,
  SparkleIcon,
  SpeakerHighIcon,
  WarningIcon,
  WaveformIcon,
  type Icon,
} from '../ui/icons';
import { formatShortcut, SHORTCUTS } from '../shell/shortcuts';

import { onboardingApi, type Permission, type PrivacyPane } from './api';
import './onboarding.css';
import { type Step } from './steps';
import trayIcon from '../../src-tauri/icons/tray/tray.png';
import { Group, SelectField } from '../ui/Fields';
import '../ui/controls.css';

/** Saves a change of the library settings; resolves to an error code, or `null`. */
export type UpdateLibrary = (change: Partial<LibrarySettings>) => Promise<string | null>;

/** What the steps share: the permissions found so far, and the settings being changed. */
export interface Permissions {
  microphone: Permission | null;
  /** `null` until checked: macOS has no way to read it without the probe. */
  systemAudio: Permission | null;
}

/** A short note under a step: what happens if it waits. */
function Note({ children, tone }: { children: ReactNode; tone?: 'warn' }) {
  return (
    <p className="onb-note" data-tone={tone}>
      {tone === 'warn' ? <WarningIcon aria-hidden /> : <InfoIcon aria-hidden />}
      <span>{children}</span>
    </p>
  );
}

export function WelcomeStep({
  app,
  onApp,
}: {
  app: AppSettings;
  onApp: (app: AppSettings) => void;
}) {
  const { t } = useI18n();
  const points: { id: string; icon: Icon }[] = [
    { id: 'record', icon: RecordIcon },
    { id: 'local', icon: DesktopIcon },
    { id: 'summary', icon: SparkleIcon },
  ];
  return (
    <>
      <ul className="onb-points">
        {points.map(({ id, icon: PointIcon }) => (
          <li key={id} className="onb-point">
            <span className="onb-point-ic" aria-hidden>
              <PointIcon />
            </span>
            <span className="onb-point-text">
              <b>{t(`onboarding-welcome-${id}`)}</b>
              <span>{t(`onboarding-welcome-${id}-desc`)}</span>
            </span>
          </li>
        ))}
      </ul>
      <Group
        title={t('onboarding-welcome-accent')}
        description={t('onboarding-welcome-accent-desc')}
      >
        <AccentPicker app={app} onApp={onApp} preview={false} />
      </Group>
    </>
  );
}

export function YouStep({
  profile,
  onChange,
  onCommit,
}: {
  profile: Profile;
  onChange: (profile: Profile) => void;
  onCommit: (profile: Profile) => void;
}) {
  const { t } = useI18n();
  return (
    <>
      <ProfileFields value={profile} onChange={onChange} onCommit={onCommit} autoFocus />
      <Note>{t('onboarding-you-note')}</Note>
    </>
  );
}

export function LanguageStep({
  library,
  onLibrary,
}: {
  library: LibrarySettings;
  onLibrary: UpdateLibrary;
}) {
  const { t, locale } = useI18n();
  const options = useMeetingLanguageOptions();
  const [error, setError] = useState<string | null>(null);
  return (
    <>
      <Group title={t('onboarding-language-label')}>
        <SelectField
          label={t('onboarding-language-label')}
          labelHidden
          options={options}
          value={library.meetingLanguage}
          onChange={(meetingLanguage) => {
            setError(null);
            void onLibrary({ meetingLanguage }).then(setError);
          }}
        />
        <ErrorText code={error} />
      </Group>
      <Note>
        {t('onboarding-language-note', {
          // Inside a sentence: as Intl writes it ("italiano", "English").
          language:
            new Intl.DisplayNames([locale], { type: 'language' }).of(library.meetingLanguage) ??
            library.meetingLanguage,
        })}
      </Note>
    </>
  );
}

export function PermissionsStep({
  permissions,
  onChange,
}: {
  permissions: Permissions;
  onChange: (update: (current: Permissions) => Permissions) => void;
}) {
  const { t } = useI18n();
  const [asking, setAsking] = useState<'microphone' | 'systemAudio' | null>(null);
  const [error, setError] = useState<string | null>(null);

  const ask = async (which: 'microphone' | 'systemAudio', call: () => Promise<Permission>) => {
    setAsking(which);
    setError(null);
    try {
      const state = await call();
      onChange((current) => ({ ...current, [which]: state }));
    } catch (err) {
      setError(errorCode(err));
    } finally {
      setAsking(null);
    }
  };

  const openSettings = (pane: PrivacyPane) => {
    onboardingApi.openPrivacySettings(pane).catch((err: unknown) => setError(errorCode(err)));
  };

  const mic = permissions.microphone;
  const system = permissions.systemAudio;

  return (
    <>
      <div className="onb-perms">
        <PermissionCard
          icon={MicrophoneIcon}
          title={t('onboarding-mic-title')}
          description={t('onboarding-mic-desc')}
          state={mic}
          busy={asking === 'microphone'}
          busyLabel={t('onboarding-perm-asking')}
          allowLabel={t('onboarding-allow-mic')}
          problem={
            mic === 'denied'
              ? t('onboarding-mic-denied')
              : mic === 'restricted'
                ? t('onboarding-mic-restricted')
                : null
          }
          // Asking again after a refusal shows nothing: macOS asks only once.
          onAllow={() => void ask('microphone', onboardingApi.requestMicrophone)}
          onCheck={() => void ask('microphone', onboardingApi.microphone)}
          onOpenSettings={mic === 'restricted' ? undefined : () => openSettings('microphone')}
        />
        <PermissionCard
          icon={SpeakerHighIcon}
          title={t('onboarding-system-title')}
          description={t('onboarding-system-desc')}
          state={system}
          busy={asking === 'systemAudio'}
          busyLabel={t('onboarding-perm-checking')}
          allowLabel={t('onboarding-allow-system')}
          problem={
            system !== null && system !== 'granted' ? t('onboarding-system-not-heard') : null
          }
          onAllow={() => void ask('systemAudio', onboardingApi.checkSystemAudio)}
          onCheck={() => void ask('systemAudio', onboardingApi.checkSystemAudio)}
          onOpenSettings={() => openSettings('system_audio')}
          footnote={t('onboarding-system-probe-note')}
        />
      </div>
      <ErrorText code={error} />
      <Note>{t('onboarding-permissions-later')}</Note>
    </>
  );
}

function PermissionCard({
  icon: CardIcon,
  title,
  description,
  state,
  busy,
  busyLabel,
  allowLabel,
  problem,
  onAllow,
  onCheck,
  onOpenSettings,
  footnote,
}: {
  icon: Icon;
  title: string;
  description: string;
  state: Permission | null;
  busy: boolean;
  busyLabel: string;
  allowLabel: string;
  /** Why the permission is missing after asking; `null` while it was never asked. */
  problem: string | null;
  onAllow: () => void;
  onCheck: () => void;
  onOpenSettings?: () => void;
  footnote?: string;
}) {
  const { t } = useI18n();
  const granted = state === 'granted';
  return (
    <article className="set-card onb-perm" aria-label={title} data-granted={granted || undefined}>
      <div className="onb-perm-head">
        <span className="set-engine-ic" aria-hidden>
          <CardIcon />
        </span>
        <div className="onb-perm-text">
          <h3 className="onb-perm-title">{title}</h3>
          <p className="onb-perm-desc">{description}</p>
        </div>
        <div className="onb-perm-action" role="status">
          {granted ? (
            <span className="set-status" data-tone="ok">
              <span className="set-dot" aria-hidden />
              {t('onboarding-perm-granted')}
            </span>
          ) : problem === null ? (
            <Button className="set-btn" data-variant="primary" onPress={onAllow} isPending={busy}>
              {busy ? busyLabel : allowLabel}
            </Button>
          ) : (
            busy && <span className="set-row-desc">{busyLabel}</span>
          )}
        </div>
      </div>
      {!granted && problem !== null && (
        <div className="onb-perm-problem">
          <p className="set-warn">
            <WarningIcon aria-hidden />
            {problem}
          </p>
          <div className="onb-perm-buttons">
            {onOpenSettings && (
              <Button className="set-btn" onPress={onOpenSettings}>
                {t('onboarding-open-settings')}
              </Button>
            )}
            <Button className="set-btn" data-variant="quiet" onPress={onCheck} isDisabled={busy}>
              {t('onboarding-check-again')}
            </Button>
          </div>
        </div>
      )}
      {footnote && !granted && <p className="onb-perm-foot">{footnote}</p>}
    </article>
  );
}

export function ProviderStep({
  state,
  currency,
}: {
  state: ReturnType<typeof useProviders>;
  currency: string;
}) {
  const { t } = useI18n();
  return (
    <>
      <ProvidersGroup
        state={state}
        currency={currency}
        description={t('onboarding-provider-group-desc')}
      />
      {(state.providers?.length ?? 0) > 0 && <TasksGroup state={state} />}
      <Note>{t('onboarding-provider-later')}</Note>
    </>
  );
}

export function ModelStep() {
  const { t } = useI18n();
  return (
    <>
      <ModelCard />
      <ModelFacts />
      <Note>{t('onboarding-model-later')}</Note>
    </>
  );
}

export function EverydayStep({
  app,
  onApp,
}: {
  app: AppSettings;
  onApp: (app: AppSettings) => void;
}) {
  const { t } = useI18n();
  const items: { id: string; icon: Icon; shortcut?: string }[] = [
    { id: 'record', icon: RecordIcon, shortcut: formatShortcut(app.globalShortcut, t) },
    { id: 'note', icon: NotePencilIcon },
    { id: 'latest', icon: WaveformIcon },
  ];
  return (
    <>
      <div className="onb-menubar" aria-hidden>
        <div className="onb-menubar-strip">
          <span className="onb-menubar-tray" style={{ maskImage: `url(${trayIcon})` }} />
          <span className="onb-menubar-clock">9:41</span>
        </div>
        <ul className="onb-menubar-menu">
          {items.map(({ id, icon: ItemIcon, shortcut }) => (
            <li key={id}>
              <ItemIcon />
              <span>{t(`onboarding-menubar-${id}`)}</span>
              {shortcut && <span className="kbd">{shortcut}</span>}
            </li>
          ))}
        </ul>
      </div>
      <Group title={t('onboarding-shortcut-title')}>
        <ShortcutField app={app} onApp={onApp} />
      </Group>
      <Group title={t('onboarding-login-title')}>
        <OpenAtLoginToggle />
      </Group>
    </>
  );
}

export function ReadyStep({
  app,
  name,
  library,
  permissions,
  summaryChosen,
  model,
  onGo,
}: {
  app: AppSettings;
  /** The user's name; empty if they gave none. */
  name: string;
  library: LibrarySettings;
  permissions: Permissions;
  summaryChosen: boolean;
  model: ReturnType<typeof useModelStatus>['status'];
  onGo: (step: Step) => void;
}) {
  const { t, locale } = useI18n();
  const modelValue =
    model?.state === 'ready'
      ? { ok: true, text: t('onboarding-check-model-ready') }
      : (model?.state === 'downloading' || model?.state === 'verifying') && model.progress !== null
        ? {
            ok: false,
            busy: true,
            text: t('onboarding-check-model-downloading', {
              percent: formatPercent(locale, model.progress),
            }),
          }
        : { ok: false, text: t('onboarding-check-model-missing') };
  const rows: { id: string; step: Step; ok: boolean; busy?: boolean; text: string }[] = [
    {
      id: 'you',
      step: 'you',
      ok: name !== '',
      text: name || t('onboarding-check-no-name'),
    },
    {
      id: 'language',
      step: 'language',
      ok: true,
      text: languageName(library.meetingLanguage, locale),
    },
    {
      id: 'microphone',
      step: 'permissions',
      ok: permissions.microphone === 'granted',
      text:
        permissions.microphone === 'granted'
          ? t('onboarding-check-allowed')
          : t('onboarding-check-not-allowed'),
    },
    {
      id: 'system',
      step: 'permissions',
      ok: permissions.systemAudio === 'granted',
      text:
        permissions.systemAudio === 'granted'
          ? t('onboarding-check-allowed')
          : permissions.systemAudio === null
            ? t('onboarding-check-not-checked')
            : t('onboarding-check-not-allowed'),
    },
    {
      id: 'provider',
      step: 'provider',
      ok: summaryChosen,
      text: summaryChosen
        ? t('onboarding-check-provider-chosen')
        : t('onboarding-check-no-provider'),
    },
    { id: 'model', step: 'model', ...modelValue },
    {
      id: 'shortcut',
      step: 'everyday',
      ok: true,
      text: formatShortcut(app.globalShortcut, t),
    },
  ];
  const missing = rows.some((row) => !row.ok && !row.busy);
  return (
    <>
      <ul className="set-card onb-checks" aria-label={t('onboarding-checks')}>
        {rows.map((row) => (
          <li key={row.id} className="onb-check" data-ok={row.ok || undefined}>
            <span className="onb-check-mark" aria-hidden>
              {row.ok ? <CheckIcon weight="bold" /> : <span />}
            </span>
            <span className="onb-check-label">{t(`onboarding-check-${row.id}`)}</span>
            <span className="onb-check-value" data-mono={row.id === 'shortcut' || undefined}>
              {row.text}
            </span>
            {!row.ok && !row.busy && (
              <Button className="set-link" onPress={() => onGo(row.step)}>
                {t('onboarding-set-up')}
              </Button>
            )}
          </li>
        ))}
      </ul>
      {missing && <Note>{t('onboarding-ready-later')}</Note>}
      <Note>{t('onboarding-ready-import', { shortcut: SHORTCUTS.importNotes.label })}</Note>
    </>
  );
}
