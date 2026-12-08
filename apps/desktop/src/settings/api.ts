import {
  commands,
  type AgentServerPayload,
  type AppSettingsPayload,
  type BackupPayload,
  type BackupReason,
  type BudgetPayload,
  type HeldAudioPayload,
  type LibrarySettingsPayload,
  type ModelSettingsInput,
  type ModelState,
  type ProviderInput,
  type ProviderPayload,
  type RecommendedModelPayload,
  type Retention,
  type RetentionImpactPayload,
  type StartOverBusy,
  type Task,
  type TaskModelPayload,
} from '../bindings';
import type { Accent, Theme } from '../appearance';
import { allValues } from '../lib/values';
import { setRecordShortcut } from '../shell/recordShortcut';

/**
 * The settings commands of the desktop shell (see `src-tauri/src/settings.rs` and
 * `src-tauri/src/providers.rs`). Every failure rejects with an error code to translate.
 * The types are generated from Rust (`src/bindings.ts`); the names below are the ones the
 * screens use.
 */

export type {
  ChosenFolder,
  InputDevices,
  ModelCheckEstimate,
  ModelCheckPayload,
  ModelCheckProgress,
  ModelState,
  ModelStatus,
  ProviderInput,
  ProviderModel,
  Retention,
  StartOverState,
  StartupNotice,
  Task,
} from '../bindings';

export type AppSettings = AppSettingsPayload;
/** Where `trama-mcp` is, for the line that adds it to an MCP client. */
export type AgentServer = AgentServerPayload;
export type LibrarySettings = LibrarySettingsPayload;
/** What a retention setting would delete of the audio that exists now. */
export type RetentionImpact = RetentionImpactPayload;
/** Audio recorded before audio retention existed, kept until the user confirms. */
export type HeldAudio = HeldAudioPayload;
export type Budget = BudgetPayload;
/** A copy of the library in the backups folder, newest first in a list. */
export type Backup = BackupPayload;
export type Provider = ProviderPayload;
export type ModelSettings = ModelSettingsInput;
/**
 * The model recommended for a task, by its canonical id, from the core (ADR 0009,
 * "Calibration record"). Whether a listed model is that one comes with the model
 * (`ProviderModel.recommendedFor`): ids are never compared here.
 */
export type RecommendedModel = RecommendedModelPayload;
export type TaskModel = TaskModelPayload;

export const RETENTIONS = allValues<Retention>()(['never', '7_days', '30_days', 'always']);

/**
 * Tasks that need a model: the summary, the curator's extraction and page writing
 * (ADR 0009), and the answers of *Ask* with the embeddings that find what they read (#432).
 */
export const TASKS = allValues<Task>()([
  'summary',
  'extraction',
  'page_writing',
  'answers',
  'embeddings',
]);

/** Why the library can't start over now (`settings-start-over-<code>`). */
export const START_OVER_BUSY = allValues<StartOverBusy>()([
  'library_recording',
  'library_transcribing',
]);

/** Why a copy of the library was taken (`settings-backups-reason-<reason>`). */
export const BACKUP_REASONS = allValues<BackupReason>()([
  'daily',
  'before_migration',
  'manual',
  'before_restore',
]);

/**
 * What starting over, or restoring a backup (#404), did, for the shell to say once it is
 * back: `takenAt` is when the copy restored was made, `setAside` where the files of a
 * damaged library went.
 */
export type StartedOver =
  | { kind: 'cleared'; sources: number }
  | { kind: 'deleted' }
  | { kind: 'restored'; takenAt: number; setAside: string | null };

export const MODEL_STATES = allValues<ModelState>()([
  'missing',
  'downloading',
  'verifying',
  'ready',
  'corrupt',
]);

/** What the transcription card says about the model (`settings-model-fact-<fact>`). */
export const MODEL_FACTS = ['languages', 'local', 'offline'] as const;

/** What deleting a meeting leaves behind (`settings-leaves-<item>`). */
export const LEAVES_ITEMS = ['audio', 'sources', 'index'] as const;

/** Event the core sends when a check of a model starts a step. */
export const MODEL_CHECK_EVENT = 'model_check';

/** Event the core sends for every change of the transcription model. */
export const MODEL_EVENT = 'model';

/** An error code from a rejected command; anything else is reported and becomes `internal`. */
export { errorCode } from '../lib/error';

export const api = {
  appSettings: () => commands.appSettings(),
  setInterfaceLanguage: (language: string | null) => commands.setInterfaceLanguage(language),
  setAppearance: (theme: Theme, accent: Accent) => commands.setAppearance(theme, accent),
  setReduceTransparency: (enabled: boolean) => commands.setReduceTransparency(enabled),
  setReduceMotion: (enabled: boolean) => commands.setReduceMotion(enabled),
  setNotifyDoubts: (enabled: boolean) => commands.setNotifyDoubts(enabled),
  /** Rejects with `local_api_failed` when agents can't be let in: the setting stays off. */
  setAgentsReadLibrary: (enabled: boolean) => commands.setAgentsReadLibrary(enabled),
  /** `null` where agents can't read the library on this platform (Windows for now). */
  agentServer: () => commands.agentServer(),
  setMicrophone: (device: string | null) => commands.setMicrophone(device),
  setGlobalShortcut: async (shortcut: string) => {
    const result = await commands.setGlobalShortcut(shortcut);
    // The sidebar and the recording window name the shortcut the user chose.
    setRecordShortcut(shortcut);
    return result;
  },
  openAtLogin: () => commands.openAtLogin(),
  setOpenAtLogin: (enabled: boolean) => commands.setOpenAtLogin(enabled),
  inputDevices: () => commands.inputDevices(),
  chooseLibraryFolder: () => commands.chooseLibraryFolder(),
  setLibraryLocation: (path: string | null) => commands.setLibraryLocation(path),
  revealLibrary: () => commands.revealLibrary(),
  revealLogs: () => commands.revealLogs(),
  startOverState: () => commands.startOverState(),
  /** Resolves to the number of sources the curator reads again. */
  clearCuratorKnowledge: () => commands.clearCuratorKnowledge(),
  /** Resolves to where the old library went in the Trash; `null` when the Trash did not say. */
  deleteLibrary: () => commands.deleteLibrary(),
  /** The copies of the library, newest first. */
  listBackups: () => commands.listBackups(),
  /**
   * Takes a copy of the library now. Rejects with `library_recording`, `backup_running`,
   * `backup_damaged` (the copy failed its check and was deleted) or `backup_failed`.
   */
  backupNow: () => commands.backupNow(),
  /**
   * Puts the copy `fileName` in place of the open library; the library as it is now is
   * kept as a backup first. Rejects with `library_recording`, `restore_job_running`,
   * `backup_running` or a `restore_…` code: nothing changed, except after
   * `restore_failed_closed` (restart Trama).
   */
  restoreBackup: (fileName: string) => commands.restoreBackup(fileName),
  /** The same, over the damaged library Trama did not open at start; its files are kept. */
  restoreDamagedLibrary: (fileName: string) => commands.restoreDamagedLibrary(fileName),
  startupNotices: () => commands.startupNotices(),
  librarySettings: () => commands.librarySettings(),
  /** `confirmAudioDeletion`: the user confirmed that existing audio may be deleted. */
  setLibrarySettings: (settings: LibrarySettings, confirmAudioDeletion = false) =>
    commands.setLibrarySettings(settings, confirmAudioDeletion ? true : null),
  audioRetentionImpact: (retention: Retention) => commands.audioRetentionImpact(retention),
  heldAudio: () => commands.heldAudio(),
  applyRetentionToHeldAudio: () => commands.applyRetentionToHeldAudio(),
  budgetStatus: () => commands.budgetStatus(),
  listProviders: () => commands.listProviders(),
  addProvider: (input: ProviderInput) => commands.addProvider(input),
  updateProvider: (id: string, input: ProviderInput) => commands.updateProvider(id, input),
  removeProvider: (id: string) => commands.removeProvider(id),
  testProvider: (id: string) => commands.testProvider(id),
  setModelSettings: (input: ModelSettings) => commands.setModelSettings(input),
  taskModels: () => commands.taskModels(),
  /** The model recommended for each task that has one, for Settings to name it. */
  recommendedModels: () => commands.recommendedModels(),
  setTaskModel: (task: Task, choice: Omit<TaskModel, 'task'> | null) =>
    commands.setTaskModel(task, choice && { task, ...choice }),
  /** About what checking the model of a task costs, before it starts. */
  modelCheckEstimate: (task: Task) => commands.modelCheckEstimate(task),
  /**
   * Checks the model of a task on invented texts; `model_check` events name each step.
   * Rejects with `cancelled`, `model_check_running` or the provider's code.
   */
  checkModel: (task: Task) => commands.checkModel(task),
  cancelModelCheck: (task: Task) => commands.cancelModelCheck(task),
  /**
   * Embeds one short invented text with the model of *Embeddings*; resolves with the length
   * of its vectors. Rejects with the provider's code (`no_embeddings`, `not_embedding_model`, …).
   */
  checkEmbeddings: () => commands.checkEmbeddings(),
  /** How far the library is indexed for the model of *Embeddings*; `null` without one. */
  embeddingProgress: () => commands.embeddingProgress(),
  modelStatus: () => commands.modelStatus(),
  downloadModel: () => commands.downloadModel(),
  cancelModelDownload: () => commands.cancelModelDownload(),
  verifyModel: () => commands.verifyModel(),
  removeModel: () => commands.removeModel(),
};

/** Millionths of a currency unit to the unit, and back. */
export const fromMicros = (micros: number | null) => (micros === null ? null : micros / 1e6);
export const toMicros = (value: number | null) =>
  value === null || Number.isNaN(value) ? null : Math.round(value * 1e6);
