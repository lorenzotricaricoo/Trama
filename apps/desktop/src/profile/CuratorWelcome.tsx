import { useState } from 'react';
import { Button, Dialog, Heading, Modal, ModalOverlay } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { READ_ONCE, useCoreQuery } from '../knowledge/useCoreQuery';
import { useProviders } from '../settings/ProvidersSection';
import { api, errorCode, type Provider, type TaskModel } from '../settings/api';
import { ErrorText, Row, SelectField } from '../settings/ui';
import {
  ArrowRightIcon,
  BrainIcon,
  InfoIcon,
  ListChecksIcon,
  SparkleIcon,
  UsersIcon,
  type Icon,
} from '../ui/icons';
import '../onboarding/onboarding.css';
import {
  cleanProfile,
  EMPTY_PROFILE,
  profileApi,
  profileOf,
  sameProfile,
  type Profile,
} from './api';
import { ProfileFields } from './ProfileFields';
import './profile.css';

/** The curator's tasks the welcome asks a model for. */
export const CURATOR_TASKS = ['extraction', 'page_writing'] as const;
type CuratorTask = (typeof CURATOR_TASKS)[number];

/** Separates provider and model in the key of a choice. */
const SEPARATOR = '\n';
const NO_MODEL = '';

const keyOf = (providerId: string, modelId: string) => `${providerId}${SEPARATOR}${modelId}`;

/** A provider that can be called: it has its key, or needs none. */
const configured = (provider: Provider) => provider.hasKey || !provider.needsKey;

/**
 * The model to propose for a task: the one already chosen, else the recommended one
 * (`claude-haiku-5-5` for extraction, `claude-sonnet-5-5` for pages, also as a gateway
 * lists them, `claude-haiku-5-5*`) when a configured provider offers it. The core says
 * which listed model is the recommended one.
 */
export function proposedModel(
  task: CuratorTask,
  providers: readonly Provider[],
  tasks: readonly TaskModel[],
): string {
  const chosen = tasks.find((existing) => existing.task === task);
  if (chosen) return keyOf(chosen.providerId, chosen.modelId);
  for (const provider of providers) {
    if (!configured(provider)) continue;
    const model = provider.models.find((m) => m.recommendedFor.includes(task));
    if (model) return keyOf(provider.id, model.modelId);
  }
  return NO_MODEL;
}

/** The model of a choice's key, if a provider lists it. */
function modelOf(providers: readonly Provider[], key: string) {
  const [providerId, modelId] = key.split(SEPARATOR);
  return providers
    .find((provider) => provider.id === providerId)
    ?.models.find((model) => model.modelId === modelId);
}

/**
 * "What's new" (#91): shown once to a library upgraded from 0.1.0. It introduces the
 * curator, asks who the user is and which models the curator uses, then lets the sources
 * from phase 1 be processed. Skipping it is fine: the sources wait for a model, and the
 * processing indicator says so.
 */
export function CuratorWelcome({ isOpen, onClose }: { isOpen: boolean; onClose: () => void }) {
  const { t } = useI18n();
  const providers = useProviders();
  const [profile, setProfile] = useState<Profile>(EMPTY_PROFILE);
  const [saved, setSaved] = useState<Profile>(EMPTY_PROFILE);
  // A task missing here shows the proposal, until the user picks.
  const [picked, setPicked] = useState<Partial<Record<CuratorTask, string>>>({});
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  // Read once it opens: from then on the fields hold what the user types.
  const profileRead = useCoreQuery(
    () => (isOpen ? profileApi.get() : Promise.resolve(null)),
    [isOpen],
    { kinds: READ_ONCE },
  );
  const [read, setRead] = useState<unknown>(null);
  if (profileRead.data && profileRead.data !== read) {
    setRead(profileRead.data);
    setProfile(profileOf(profileRead.data));
    setSaved(profileOf(profileRead.data));
  }

  const list = providers.providers ?? [];
  const choice = (task: CuratorTask) => picked[task] ?? proposedModel(task, list, providers.tasks);
  const options = [
    { id: NO_MODEL, label: t('settings-task-no-model') },
    ...list.flatMap((provider) =>
      provider.models.map((model) => ({
        id: keyOf(provider.id, model.modelId),
        label: t('settings-task-model-option', { provider: provider.name, model: model.modelId }),
      })),
    ),
  ];
  const extraction = choice('extraction');
  // The recommended model shown for a task, until the user picks another.
  const proposedFor = (task: CuratorTask) => {
    if (picked[task] !== undefined) return undefined;
    const model = modelOf(list, choice(task));
    return model?.recommendedFor.includes(task) ? model.modelId : undefined;
  };

  const skip = async () => {
    setBusy(true);
    try {
      await profileApi.finishWelcome();
    } catch (err) {
      // Shown again next time: nothing is lost.
      console.error('Cannot record the welcome', err);
    }
    setBusy(false);
    onClose();
  };

  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      if (!sameProfile(profile, saved)) {
        await profileApi.update(profile);
        setSaved(cleanProfile(profile));
      }
      for (const task of CURATOR_TASKS) {
        const key = choice(task);
        const already = providers.tasks.find((existing) => existing.task === task);
        if (key === NO_MODEL || (already && keyOf(already.providerId, already.modelId) === key)) {
          continue;
        }
        const [providerId = '', modelId = ''] = key.split(SEPARATOR);
        await api.setTaskModel(task, { providerId, modelId });
      }
      await profileApi.finishWelcome();
      onClose();
    } catch (err) {
      setError(errorCode(err));
    } finally {
      setBusy(false);
    }
  };

  const points: { id: string; icon: Icon }[] = [
    { id: 'pages', icon: UsersIcon },
    { id: 'items', icon: ListChecksIcon },
    { id: 'doubts', icon: SparkleIcon },
  ];

  return (
    <ModalOverlay
      className="welcome-overlay"
      isOpen={isOpen}
      onOpenChange={(open) => {
        if (!open && !busy) void skip();
      }}
    >
      <Modal className="welcome-modal">
        <Dialog className="welcome-dialog">
          <div className="welcome-body">
            <header className="welcome-head">
              <div className="kicker onb-kicker">{t('curator-welcome-kicker')}</div>
              <Heading slot="title" className="welcome-title">
                {t('curator-welcome-title')}
              </Heading>
              <p className="onb-desc">{t('curator-welcome-desc')}</p>
            </header>
            <ul className="onb-points welcome-points">
              {points.map(({ id, icon: PointIcon }) => (
                <li key={id} className="onb-point">
                  <span className="onb-point-ic" aria-hidden>
                    <PointIcon />
                  </span>
                  <span className="onb-point-text">
                    <b>{t(`curator-welcome-point-${id}`)}</b>
                    <span>{t(`curator-welcome-point-${id}-desc`)}</span>
                  </span>
                </li>
              ))}
            </ul>
            <section className="welcome-section" aria-labelledby="welcome-you">
              <h3 className="welcome-section-title" id="welcome-you">
                {t('curator-welcome-you')}
              </h3>
              <ProfileFields value={profile} onChange={setProfile} showRole={false} />
              <p className="prof-note">
                <InfoIcon aria-hidden />
                <span>{t('curator-welcome-you-note')}</span>
              </p>
            </section>
            <section className="welcome-section" aria-labelledby="welcome-models">
              <h3 className="welcome-section-title" id="welcome-models">
                {t('curator-welcome-models')}
              </h3>
              {list.length === 0 && providers.providers !== null ? (
                <p className="prof-note">
                  <BrainIcon aria-hidden />
                  <span>{t('curator-welcome-no-provider')}</span>
                </p>
              ) : (
                <div className="welcome-models">
                  {CURATOR_TASKS.map((task) => {
                    const proposed = proposedFor(task);
                    return (
                      <Row
                        key={task}
                        label={t(`settings-task-${task}`)}
                        description={
                          proposed ? (
                            <span className="welcome-suggest">
                              <SparkleIcon aria-hidden />
                              {t(`curator-welcome-proposed-${task}`, { model: proposed })}
                            </span>
                          ) : (
                            t(`curator-welcome-task-${task}`)
                          )
                        }
                      >
                        <SelectField
                          label={t(`settings-task-${task}`)}
                          labelHidden
                          mono
                          options={options}
                          value={choice(task)}
                          onChange={(key) => setPicked((current) => ({ ...current, [task]: key }))}
                        />
                      </Row>
                    );
                  })}
                </div>
              )}
              {extraction === NO_MODEL && (
                <p className="prof-note">
                  <InfoIcon aria-hidden />
                  <span>{t('curator-welcome-wait-note')}</span>
                </p>
              )}
            </section>
            <ErrorText code={error} />
          </div>
          <footer className="welcome-foot">
            <span className="welcome-foot-hint">{t('curator-welcome-later-hint')}</span>
            <div className="onb-foot-end">
              <Button
                className="set-btn"
                data-variant="quiet"
                isDisabled={busy}
                onPress={() => void skip()}
              >
                {t('curator-welcome-skip')}
              </Button>
              <Button
                className="set-btn onb-next"
                data-variant="primary"
                isPending={busy}
                onPress={() => void save()}
              >
                {extraction === NO_MODEL ? t('curator-welcome-save') : t('curator-welcome-start')}
                <ArrowRightIcon aria-hidden />
              </Button>
            </div>
          </footer>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
