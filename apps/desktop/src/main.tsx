import '@fontsource-variable/geist';
import '@fontsource-variable/geist-mono';
import { isTauri } from '@tauri-apps/api/core';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { App } from './App';
import { loadAppearance } from './appearance';
import { applyPlatform } from './platform';
import './app.css';
import { negotiateLocale } from './i18n/catalogs';
import { I18nProvider } from './i18n/I18nProvider';
import { requestedLocales } from './i18n/locale';
import { onboardingApi } from './onboarding/api';
import { resumeStep } from './onboarding/steps';
import { profileApi } from './profile/api';
import { loadRecordShortcut } from './shell/recordShortcut';
import { RecordingPanel } from './recording/RecordingPanel';
import { TrayPanel } from './tray/TrayPanel';

const root = document.getElementById('root');
if (!root) {
  throw new Error('Missing #root element');
}

applyPlatform();

// The recording panel and the panel of the icon (in the notification area, in the menu bar)
// are windows of their own on the same page (see `recording.rs` and `tray/panel.rs`).
const label = isTauri() ? getCurrentWindow().label : null;
const recordingPanel = label === 'recording';
const trayPanel = label === 'tray';
const panel = recordingPanel || trayPanel;

/** The onboarding step to start at; `null` when it is done. Read before the first render. */
async function loadOnboarding() {
  if (!isTauri() || panel) return null;
  try {
    const { pending } = await onboardingApi.state();
    return pending === null ? null : resumeStep(pending);
  } catch (error) {
    console.error('Cannot read the onboarding state', error);
    return null;
  }
}

/** Whether to show the phase 2 welcome (a library upgraded from 0.1.0). */
async function loadCuratorWelcome() {
  if (!isTauri() || panel) return false;
  try {
    return (await profileApi.welcome()).needed;
  } catch (error) {
    console.error('Cannot read the curator welcome', error);
    return false;
  }
}

// The language, the appearance, the recording shortcut, the onboarding and the welcome are read before the first
// render, so nothing flashes.
const [requested, , , onboarding, curatorWelcome] = await Promise.all([
  requestedLocales(),
  loadAppearance(),
  loadRecordShortcut(),
  loadOnboarding(),
  loadCuratorWelcome(),
]);
const locale = negotiateLocale(requested);

createRoot(root).render(
  <StrictMode>
    <I18nProvider locale={locale}>
      {recordingPanel ? (
        <RecordingPanel />
      ) : trayPanel ? (
        <TrayPanel />
      ) : (
        <App onboarding={onboarding} curatorWelcome={curatorWelcome} />
      )}
    </I18nProvider>
  </StrictMode>,
);
