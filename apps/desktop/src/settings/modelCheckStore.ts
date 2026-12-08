import { listen } from '@tauri-apps/api/event';
import { useSyncExternalStore } from 'react';
import {
  api,
  errorCode,
  MODEL_CHECK_EVENT,
  type ModelCheckPayload,
  type ModelCheckProgress,
  type Task,
} from './api';

/**
 * "Check this model" (#375): the state of the check of each task, kept here while the app
 * runs, outside any screen, so leaving Settings during a check and coming back shows it
 * still running, and then its result. Nothing is stored: a restart forgets it.
 *
 * Each state belongs to the model it checked (`model`, the task's choice as a key): a
 * result says nothing about another model, so the screen shows it only while the task
 * keeps that model.
 */
export type ModelCheckState =
  | { status: 'running'; model: string; step: ModelCheckProgress | null }
  | { status: 'done'; model: string; result: ModelCheckPayload }
  | { status: 'cancelled'; model: string }
  | { status: 'failed'; model: string; code: string };

const states = new Map<Task, ModelCheckState>();
const listeners = new Set<() => void>();

function set(task: Task, state: ModelCheckState | undefined) {
  if (state === undefined) states.delete(task);
  else states.set(task, state);
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** The check of `task`, if one ran or runs since the app started. */
export function useModelCheck(task: Task): ModelCheckState | undefined {
  return useSyncExternalStore(subscribe, () => states.get(task));
}

/** Starts the check of `task`'s model (`model`: its key); one per task at a time. */
export async function startModelCheck(task: Task, model: string): Promise<void> {
  if (states.get(task)?.status === 'running') return;
  set(task, { status: 'running', model, step: null });
  const unlisten = await listen<ModelCheckProgress>(MODEL_CHECK_EVENT, (event) => {
    const current = states.get(task);
    if (event.payload.task === task && current?.status === 'running') {
      set(task, { ...current, step: event.payload });
    }
  }).catch(() => null);
  try {
    const result = await api.checkModel(task);
    set(task, { status: 'done', model, result });
  } catch (err) {
    const code = errorCode(err);
    set(
      task,
      code === 'cancelled' ? { status: 'cancelled', model } : { status: 'failed', model, code },
    );
  } finally {
    unlisten?.();
  }
}

/** Asks the check of `task` to stop before its next call. */
export async function cancelModelCheck(task: Task): Promise<void> {
  await api.cancelModelCheck(task);
}

/** Forgets every check: for the tests. */
export function resetModelChecks() {
  states.clear();
  for (const listener of listeners) listener();
}
