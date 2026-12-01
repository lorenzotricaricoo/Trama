import { invoke } from '@tauri-apps/api/core';
import type { Accent, Theme } from '../appearance';

/**
 * The settings commands of the desktop shell (see `src-tauri/src/settings.rs` and
 * `src-tauri/src/providers.rs`). Every failure rejects with an error code to translate.
 */

export interface LibraryLocation {
  current: string;
  next: string;
  default: string;
  overridden: boolean;
  restartRequired: boolean;
}

export interface AppSettings {
  interfaceLanguage: string | null;
  theme: Theme;
  accent: Accent;
  reduceTransparency: boolean;
  reduceMotion: boolean;
  /** A system notification when the curator asks new doubts. */
  notifyDoubts: boolean;
  microphone: string | null;
  globalShortcut: string;
  defaultGlobalShortcut: string;
  /** Why the stored shortcut is not listening (`shortcut_taken`), if it is not. */
  globalShortcutError: string | null;
  library: LibraryLocation;
  logDirectory: string | null;
}

export const RETENTIONS = ['never', '7_days', '30_days', 'always'] as const;
export type Retention = (typeof RETENTIONS)[number];

export interface LibrarySettings {
  meetingLanguage: string;
  audioRetention: Retention;
  currency: string;
  /** Millionths of the currency unit. */
  monthlyBudgetMicros: number | null;
  warnPercent: number;
  enforceBudget: boolean;
}

/** What a retention setting would delete of the audio that exists now. */
export interface RetentionImpact {
  /** Recordings whose audio would be deleted right away. */
  deleteNow: number;
  /** Recordings whose audio would be deleted when their period ends. */
  deleteLater: number;
  /** Days the setting keeps audio after the transcription; `null` for "always". */
  days: number | null;
}

/** Audio recorded before audio retention existed, kept until the user confirms. */
export interface HeldAudio {
  count: number;
  /** What the current setting would delete of it. */
  impact: RetentionImpact;
}

export interface Budget {
  periodStart: number;
  requests: number;
  inputTokens: number;
  outputTokens: number;
  spentMicros: number;
  unpricedRequests: number;
  budgetMicros: number | null;
  warnPercent: number;
  enforce: boolean;
  state: 'no_budget' | 'ok' | 'warning' | 'exceeded';
}

export interface ProviderModel {
  modelId: string;
  listed: boolean;
  catalogContextTokens: number | null;
  catalogMaxOutputTokens: number | null;
  contextTokensOverride: number | null;
  maxOutputTokensOverride: number | null;
  /** Per million tokens, in millionths of the currency unit. */
  inputPriceMicros: number | null;
  outputPriceMicros: number | null;
  /**
   * Whether the curator's review thresholds are calibrated for this model, from the core,
   * which also recognises the ids a gateway decorates (`claude-haiku-5-5*`). Any other
   * extraction model uses a stricter threshold, and Settings says so (ADR 0009).
   */
  calibrated: boolean;
  /** The tasks this model is the recommended one of, from the core. */
  recommendedFor: Task[];
}

export interface Provider {
  id: string;
  name: string;
  baseUrl: string;
  needsKey: boolean;
  hasKey: boolean;
  catalogFetchedAt: number | null;
  models: ProviderModel[];
}

export interface ProviderInput {
  name: string;
  baseUrl: string;
  needsKey: boolean;
  /** Only when the user typed one; never read back. */
  apiKey?: string;
}

export interface ModelSettings {
  providerId: string;
  modelId: string;
  contextTokens: number | null;
  maxOutputTokens: number | null;
  inputPriceMicros: number | null;
  outputPriceMicros: number | null;
}

/**
 * Tasks that need a language model: the summary, and the curator's extraction and page
 * writing (ADR 0009).
 */
export const TASKS = ['summary', 'extraction', 'page_writing'] as const;
export type Task = (typeof TASKS)[number];

/**
 * The model recommended for a task, by its canonical id, from the core (ADR 0009,
 * "Calibration record"). Whether a listed model is that one comes with the model
 * (`ProviderModel.recommendedFor`): ids are never compared here.
 */
export interface RecommendedModel {
  task: Task;
  modelId: string;
}

export interface TaskModel {
  task: Task;
  providerId: string;
  modelId: string;
}

export interface InputDevices {
  devices: { id: string; name: string }[];
  defaultId: string | null;
}

/** Why the library can't start over now (`settings-start-over-<code>`). */
export const START_OVER_BUSY = ['library_recording', 'library_transcribing'] as const;

/**
 * What starting over would remove (see `src-tauri/src/start_over.rs`), and why it can't
 * be done now, if so.
 */
export interface StartOverState {
  /** Sources not in the trash: the curator reads them all again after a clear. */
  sources: number;
  sourcesInTrash: number;
  projects: number;
  /** People, the user left out. */
  people: number;
  items: number;
  /** Doubts waiting for an answer. */
  doubts: number;
  busy: (typeof START_OVER_BUSY)[number] | null;
  /** The folder *Delete the library* moves to the Trash. */
  library: string;
}

/** What starting over did, for the shell to say once it is back. */
export type StartedOver = { kind: 'cleared'; sources: number } | { kind: 'deleted' };

export interface ChosenFolder {
  path: string;
  warning: string | null;
  error: string | null;
}

export const MODEL_STATES = ['missing', 'downloading', 'verifying', 'ready', 'corrupt'] as const;
export type ModelState = (typeof MODEL_STATES)[number];

/** What the transcription card says about the model (`settings-model-fact-<fact>`). */
export const MODEL_FACTS = ['languages', 'local', 'offline'] as const;

/** What deleting a meeting leaves behind (`settings-leaves-<item>`). */
export const LEAVES_ITEMS = ['audio', 'sources', 'index'] as const;

export interface ModelStatus {
  state: ModelState;
  downloadedBytes: number;
  totalBytes: number;
  errorCode: string | null;
  progress: number | null;
}

/** A problem found at start; Trama started anyway. */
export interface StartupNotice {
  code: 'settings_reset' | 'settings_unreadable' | 'library_unavailable' | 'library_failed';
  path: string | null;
}

/** Event the core sends for every change of the transcription model. */
export const MODEL_EVENT = 'model';

/** An error code from a rejected command; anything else is reported and becomes `internal`. */
export function errorCode(error: unknown): string {
  if (typeof error === 'string' && /^[a-z0-9_]+$/.test(error)) return error;
  console.error('Settings command failed', error);
  return 'internal';
}

export const api = {
  appSettings: () => invoke<AppSettings>('app_settings'),
  setInterfaceLanguage: (language: string | null) =>
    invoke<string>('set_interface_language', { language }),
  setAppearance: (theme: Theme, accent: Accent) =>
    invoke<void>('set_appearance', { theme, accent }),
  setReduceTransparency: (enabled: boolean) => invoke<void>('set_reduce_transparency', { enabled }),
  setReduceMotion: (enabled: boolean) => invoke<void>('set_reduce_motion', { enabled }),
  setNotifyDoubts: (enabled: boolean) => invoke<void>('set_notify_doubts', { enabled }),
  setMicrophone: (device: string | null) => invoke<void>('set_microphone', { device }),
  setGlobalShortcut: (shortcut: string) => invoke<void>('set_global_shortcut', { shortcut }),
  openAtLogin: () => invoke<boolean>('open_at_login'),
  setOpenAtLogin: (enabled: boolean) => invoke<void>('set_open_at_login', { enabled }),
  inputDevices: () => invoke<InputDevices>('input_devices'),
  chooseLibraryFolder: () => invoke<ChosenFolder | null>('choose_library_folder'),
  setLibraryLocation: (path: string | null) =>
    invoke<LibraryLocation>('set_library_location', { path }),
  revealLibrary: () => invoke<void>('reveal_library'),
  revealLogs: () => invoke<void>('reveal_logs'),
  startOverState: () => invoke<StartOverState>('start_over_state'),
  /** Resolves to the number of sources the curator reads again. */
  clearCuratorKnowledge: () => invoke<number>('clear_curator_knowledge'),
  /** Resolves to where the old library went in the Trash; `null` when the Trash did not say. */
  deleteLibrary: () => invoke<string | null>('delete_library'),
  startupNotices: () => invoke<StartupNotice[]>('startup_notices'),
  librarySettings: () => invoke<LibrarySettings>('library_settings'),
  /** `confirmAudioDeletion`: the user confirmed that existing audio may be deleted. */
  setLibrarySettings: (settings: LibrarySettings, confirmAudioDeletion = false) =>
    invoke<LibrarySettings>(
      'set_library_settings',
      confirmAudioDeletion ? { settings, confirmAudioDeletion } : { settings },
    ),
  audioRetentionImpact: (retention: Retention) =>
    invoke<RetentionImpact>('audio_retention_impact', { retention }),
  heldAudio: () => invoke<HeldAudio>('held_audio'),
  applyRetentionToHeldAudio: () => invoke<HeldAudio>('apply_retention_to_held_audio'),
  budgetStatus: () => invoke<Budget>('budget_status'),
  listProviders: () => invoke<Provider[]>('list_providers'),
  addProvider: (input: ProviderInput) => invoke<Provider>('add_provider', { input }),
  updateProvider: (id: string, input: ProviderInput) =>
    invoke<Provider>('update_provider', { id, input }),
  removeProvider: (id: string) => invoke<void>('remove_provider', { id }),
  testProvider: (id: string) => invoke<Provider>('test_provider', { id }),
  setModelSettings: (input: ModelSettings) =>
    invoke<ProviderModel>('set_model_settings', { input }),
  taskModels: () => invoke<TaskModel[]>('task_models'),
  /** The model recommended for each task that has one, for Settings to name it. */
  recommendedModels: () => invoke<RecommendedModel[]>('recommended_models'),
  setTaskModel: (task: Task, choice: Omit<TaskModel, 'task'> | null) =>
    invoke<void>('set_task_model', { task, choice: choice && { task, ...choice } }),
  modelStatus: () => invoke<ModelStatus>('model_status'),
  downloadModel: () => invoke<ModelStatus>('download_model'),
  cancelModelDownload: () => invoke<ModelStatus>('cancel_model_download'),
  verifyModel: () => invoke<ModelStatus>('verify_model'),
  removeModel: () => invoke<ModelStatus>('remove_model'),
};

/** Millionths of a currency unit to the unit, and back. */
export const fromMicros = (micros: number | null) => (micros === null ? null : micros / 1e6);
export const toMicros = (value: number | null) =>
  value === null || Number.isNaN(value) ? null : Math.round(value * 1e6);
