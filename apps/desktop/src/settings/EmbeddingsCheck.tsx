import { useCallback, useEffect, useState, useSyncExternalStore } from 'react';
import { Button } from 'react-aria-components';
import { isTauri } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import type { IndexProgressPayload } from '../bindings';
import { useI18n } from '../i18n/I18nProvider';
import { JOB_EVENT, type Job } from '../jobs/useJobs';
import { CheckCircleIcon } from '../ui/icons';
import { api, errorCode } from './api';
import { ErrorText } from './ui';
import './settings-model-check.css';

/**
 * The check of the model chosen for *Embeddings* (#432): one short invented text embedded,
 * run as soon as the model is chosen, so Settings says at once whether it works. It costs
 * one small request, so nothing is estimated or confirmed first, unlike "Check this model".
 *
 * The last check is kept here while the app runs, outside any screen, with the model it
 * checked (`model`, the task's choice as a key): a result says nothing about another model.
 */
type EmbeddingsCheckState =
  | { status: 'running'; model: string }
  | { status: 'done'; model: string; dimensions: number }
  | { status: 'failed'; model: string; code: string };

let current: EmbeddingsCheckState | undefined;
const listeners = new Set<() => void>();

function set(state: EmbeddingsCheckState | undefined) {
  current = state;
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** Checks the model of *Embeddings* (`model`: its key); a check of it already running is kept. */
export async function checkEmbeddings(model: string): Promise<void> {
  if (current?.status === 'running' && current.model === model) return;
  set({ status: 'running', model });
  let next: EmbeddingsCheckState;
  try {
    const { dimensions } = await api.checkEmbeddings();
    next = { status: 'done', model, dimensions };
  } catch (err) {
    next = { status: 'failed', model, code: errorCode(err) };
  }
  // Another model chosen meanwhile has its own check: this one's result is not shown.
  if (current?.model === model) set(next);
}

/** Forgets the check: for the tests. */
export function resetEmbeddingsCheck() {
  set(undefined);
}

interface Props {
  /** The task's choice, as a key. */
  modelKey: string;
  modelId: string;
}

/** Under the model of *Embeddings*: whether it makes embeddings, and *Check again*. */
export function EmbeddingsCheck({ modelKey, modelId }: Props) {
  const { t } = useI18n();
  const check = useSyncExternalStore(subscribe, () => current);
  const state = check?.model === modelKey ? check : undefined;

  if (state?.status === 'running') {
    return (
      <div className="set-check" aria-label={t('settings-model-check-label', { model: modelId })}>
        <p role="status" className="set-check-line">
          {t('settings-embeddings-checking', { model: modelId })}
        </p>
      </div>
    );
  }
  return (
    <div className="set-check" aria-label={t('settings-model-check-label', { model: modelId })}>
      {state?.status === 'done' && (
        <p className="set-check-verdict" role="status">
          <CheckCircleIcon aria-hidden />
          {t('settings-embeddings-works', { model: modelId, dimensions: state.dimensions })}
        </p>
      )}
      {state?.status === 'failed' && <ErrorText code={state.code} />}
      <Button className="set-link" onPress={() => void checkEmbeddings(modelKey)}>
        {state === undefined ? t('settings-model-check') : t('settings-model-check-again')}
      </Button>
    </div>
  );
}

/**
 * How far the library is indexed for the model of *Embeddings* (#432): read when shown,
 * and again at each step of the indexing pass. Nothing while it cannot be read.
 */
export function IndexProgress({ modelKey }: { modelKey: string }) {
  const { t } = useI18n();
  const [progress, setProgress] = useState<IndexProgressPayload | null>(null);

  const refresh = useCallback(() => {
    api.embeddingProgress().then(setProgress, () => setProgress(null));
  }, []);

  // Read again when another model is chosen, and at each event of the pass.
  useEffect(() => {
    refresh();
    if (!isTauri()) return;
    const stop = listen<Job>(JOB_EVENT, (event) => {
      if (event.payload.kind === 'embed') refresh();
    });
    return () => void stop.then((unlisten) => unlisten());
  }, [refresh, modelKey]);

  if (progress === null) return null;
  const complete = progress.stale === 0 && progress.embedded >= progress.pieces;
  if (progress.errorCode !== null && !complete && !progress.active) {
    return (
      <div className="set-check">
        <p className="set-check-line">{t('settings-embeddings-index-stopped')}</p>
        <ErrorText code={progress.errorCode} />
      </div>
    );
  }
  return (
    <div className="set-check">
      <p className="set-check-line" role="status">
        {complete
          ? t('settings-embeddings-indexed', { total: progress.pieces })
          : progress.pieces === 0
            ? t('settings-embeddings-index-waiting')
            : t('settings-embeddings-indexing', {
                done: progress.embedded,
                total: progress.pieces,
              })}
      </p>
    </div>
  );
}
