import { commands } from '../bindings';

/**
 * The onboarding commands of the desktop shell (see `src-tauri/src/onboarding.rs`). Every
 * failure rejects with an error code to translate. The types are generated from Rust
 * (`src/bindings.ts`).
 */

/** A permission as macOS reports it; `unknown` when it can't be read (system audio). */
export type { OnboardingState, Permission } from '../bindings';

/** Panes of System Settings › Privacy & Security. */
export type PrivacyPane = 'microphone' | 'system_audio';

export const onboardingApi = {
  state: () => commands.onboardingState(),
  /** A step name, or `done`. */
  setStep: (step: string) => commands.setOnboardingStep(step),
  microphone: () => commands.microphonePermission(),
  /** Shows the macOS prompt if it was never shown; resolves with the answer. */
  requestMicrophone: () => commands.requestMicrophonePermission(),
  /** Plays an inaudible probe (about a second); the first time macOS asks the user. */
  checkSystemAudio: () => commands.checkSystemAudioPermission(),
  openPrivacySettings: (pane: PrivacyPane) => commands.openPrivacySettings(pane),
};
