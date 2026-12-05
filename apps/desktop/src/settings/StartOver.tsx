import { useCallback, useEffect, useState, type ReactNode } from 'react';
import { Button } from 'react-aria-components';
import { isTauri } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { useI18n } from '../i18n/I18nProvider';
import { JOB_EVENT, type Job } from '../jobs/useJobs';
import { RECORDING_STATE_EVENT } from '../recording/api';
import { InfoIcon } from '../ui/icons';
import { api, errorCode, type StartOverState } from './api';
import { useStartedOver } from './useStartedOver';
import { ErrorText } from './ui';
import { Row } from '../ui/Fields';
import { ConfirmDialog } from '../ui/Dialog';
import './settings.css';
import '../ui/controls.css';

type Action = 'clear' | 'delete';

/** What goes and what stays, as two labelled lines of a confirmation. */
function Tally({ goes, stays }: { goes: ReactNode; stays: ReactNode }) {
  const { t } = useI18n();
  return (
    <dl className="set-tally">
      <div className="set-tally-row">
        <dt>{t('settings-start-over-goes')}</dt>
        <dd>{goes}</dd>
      </div>
      <div className="set-tally-row">
        <dt>{t('settings-start-over-stays')}</dt>
        <dd>{stays}</dd>
      </div>
    </dl>
  );
}

/**
 * Starting over (#153), in Settings › Data and privacy › Library: *Clear what the curator
 * knows* keeps the sources and has the curator read them all again; *Delete the library*
 * moves the library to the Trash and starts an empty one. Each asks first, with what goes
 * and what stays, and is disabled with the reason while a meeting records or is
 * transcribed (the core refuses it too).
 */
export function StartOver() {
  const { t } = useI18n();
  const startedOver = useStartedOver();
  const [state, setState] = useState<StartOverState | null>(null);
  const [asking, setAsking] = useState<Action | null>(null);
  const [running, setRunning] = useState<Action | null>(null);
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(
    () =>
      api.startOverState().then(
        (next) => {
          setState(next);
          return next;
        },
        (err: unknown) => {
          // An error already shown says more: after a failed delete the library may be
          // closed, and reading it fails too.
          const code = errorCode(err);
          setError((shown) => shown ?? code);
          return null;
        },
      ),
    [],
  );

  // The counts and whether it can be done now, read again when a recording starts or
  // stops and when a job changes state (not at each step of its progress).
  useEffect(() => {
    void refresh();
    if (!isTauri()) return;
    const stops = [
      listen(RECORDING_STATE_EVENT, () => void refresh()),
      listen<Job>(JOB_EVENT, (event) => {
        if (event.payload.progress === null) void refresh();
      }),
    ];
    return () => {
      for (const stop of stops) void stop.then((unlisten) => unlisten());
    };
  }, [refresh]);

  // The counts are read again just before asking, so the confirmation is up to date.
  const ask = async (action: Action) => {
    setError(null);
    const fresh = await refresh();
    if (fresh === null) return;
    if (fresh.busy !== null) {
      setError(fresh.busy);
      return;
    }
    setAsking(action);
  };

  const confirm = async () => {
    const action = asking;
    setAsking(null);
    if (action === null) return;
    setRunning(action);
    try {
      if (action === 'clear') {
        const sources = await api.clearCuratorKnowledge();
        startedOver({ kind: 'cleared', sources });
      } else {
        await api.deleteLibrary();
        startedOver({ kind: 'deleted' });
      }
    } catch (err) {
      setError(errorCode(err));
      void refresh();
    } finally {
      setRunning(null);
    }
  };

  const disabled = state === null || state.busy !== null || running !== null;
  const counts = state ?? {
    sources: 0,
    sourcesInTrash: 0,
    projects: 0,
    people: 0,
    items: 0,
    doubts: 0,
  };

  return (
    <div className="set-start-over">
      <Row
        label={t('settings-start-over-reread')}
        description={t('settings-start-over-reread-desc')}
      >
        <Button
          className="set-btn"
          isDisabled={disabled}
          isPending={running === 'clear'}
          onPress={() => void ask('clear')}
        >
          {t('settings-start-over-clear')}
        </Button>
      </Row>
      <Row label={t('settings-start-over-fresh')} description={t('settings-start-over-fresh-desc')}>
        <Button
          className="set-btn"
          isDisabled={disabled}
          isPending={running === 'delete'}
          onPress={() => void ask('delete')}
        >
          {t('settings-start-over-delete')}
        </Button>
      </Row>
      {state?.busy && (
        <p className="set-warn" role="status">
          <InfoIcon aria-hidden />
          {t(`settings-start-over-${state.busy.replace(/_/g, '-')}`)}
        </p>
      )}
      {!state?.busy && <ErrorText code={error} />}

      <ConfirmDialog
        isOpen={asking === 'clear'}
        title={t('settings-clear-confirm-title')}
        body={
          <>
            <Tally
              goes={t('settings-clear-confirm-goes', {
                projects: counts.projects,
                people: counts.people,
                doubts: counts.doubts,
              })}
              stays={t('settings-clear-confirm-stays', {
                sources: counts.sources,
                trash: counts.sourcesInTrash,
              })}
            />
            <p className="set-warn">
              <InfoIcon aria-hidden />
              <span>{t('settings-clear-confirm-reread', { sources: counts.sources })}</span>
            </p>
          </>
        }
        confirm={t('settings-clear-confirm')}
        destructive
        onConfirm={() => void confirm()}
        onCancel={() => setAsking(null)}
      />

      <ConfirmDialog
        isOpen={asking === 'delete'}
        title={t('settings-delete-confirm-title')}
        body={
          <>
            <p>{t('settings-delete-confirm-body')}</p>
            <p className="set-path">{state?.library}</p>
            <Tally
              goes={t('settings-delete-confirm-goes', {
                sources: counts.sources,
                trash: counts.sourcesInTrash,
                projects: counts.projects,
                people: counts.people,
                doubts: counts.doubts,
              })}
              stays={t('settings-delete-confirm-stays')}
            />
          </>
        }
        confirm={t('settings-delete-confirm')}
        destructive
        onConfirm={() => void confirm()}
        onCancel={() => setAsking(null)}
      />
    </div>
  );
}
