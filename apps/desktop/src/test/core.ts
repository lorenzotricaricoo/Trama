import { act } from '@testing-library/react';
import { vi } from 'vitest';

/** The arguments of a command. */
export type Args = Record<string, unknown>;
/** A command the screen sent. */
export interface Call {
  cmd: string;
  args: Args;
}
/** What `listen` is given. */
export type Listener = (event: { payload: unknown }) => void;
/** How a suite's core answers a command. */
export type Respond = (cmd: string, args: Args) => unknown;

/** What a suite keeps of its core: at least the calls it received. */
export interface CoreState {
  calls: Call[];
}

/**
 * One fake core per test file (each file has its own modules): the suite says how it answers
 * with `fakeCore`, and mocks the Tauri modules with the two below.
 *
 * ```ts
 * vi.mock('@tauri-apps/api/core', () => import('../test/core').then((m) => m.coreModule));
 * vi.mock('@tauri-apps/api/event', () => import('../test/core').then((m) => m.eventModule));
 * ```
 */
const fake = {
  state: { calls: [] } as CoreState,
  respond: undefined as Respond | undefined,
  tauri: () => true,
  listeners: new Map<string, Listener>(),
  revision: 0,
};

/** A command no handler expects. */
export const unexpected = (cmd: string) => Promise.reject(new Error(`unexpected command ${cmd}`));

/** The mocked `@tauri-apps/api/core`: each call is recorded in the suite's state, then answered. */
export const coreModule = {
  isTauri: () => fake.tauri(),
  convertFileSrc: (path: string) => `asset://localhost${path}`,
  invoke: vi.fn((cmd: string, args: Args = {}) => {
    fake.state.calls.push({ cmd, args });
    return fake.respond ? fake.respond(cmd, args) : unexpected(cmd);
  }),
};

/** The mocked `@tauri-apps/api/event`: the last listener of each event is kept, never removed. */
export const eventModule = {
  listen: vi.fn((name: string, handler: Listener) => {
    fake.listeners.set(name, handler);
    return Promise.resolve(() => {});
  }),
};

/**
 * The core of this test file: `respond` answers each command after it is recorded in
 * `state.calls`; the listeners go in `listeners` when given (the suite's own map, else a new
 * one), `isTauri` answers `tauri()` (else true), and `changed` counts from `revision` (else
 * 0). Each call starts from scratch, so nothing of an earlier core is kept. Returns `state`.
 */
export function fakeCore<S extends CoreState>(
  state: S,
  respond: Respond,
  options: { listeners?: Map<string, Listener>; tauri?: () => boolean; revision?: number } = {},
): S {
  fake.state = state;
  fake.respond = respond;
  fake.listeners = options.listeners ?? new Map();
  fake.tauri = options.tauri ?? (() => true);
  fake.revision = options.revision ?? 0;
  return state;
}

/** The calls of `cmd`, in order. */
export const commands = (cmd: string) => fake.state.calls.filter((call) => call.cmd === cmd);

/** The listener of `name`, once the screen listens. */
export const listener = (name: string) => fake.listeners.get(name);

/** Sends `payload` to the listener of `name`, if any, as the shell would. */
export function emit(name: string, payload: unknown) {
  act(() => fake.listeners.get(name)?.({ payload }));
}

/** The core tells the screens that these kinds of knowledge changed, with a new revision. */
export function changed(kinds: string[]) {
  fake.revision += 1;
  emit('knowledge', { revision: fake.revision, kinds });
}
