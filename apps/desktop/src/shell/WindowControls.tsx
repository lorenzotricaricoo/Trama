import { isTauri } from '@tauri-apps/api/core';
import { getCurrentWindow, type Window } from '@tauri-apps/api/window';
import { useEffect, useState } from 'react';
import { Button } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { platform } from '../platform';
import { Hint } from '../ui/Hint';

/** Whether the window is maximized, kept up to date as it is resized. Windows only. */
function useMaximized(enabled: boolean): boolean {
  const [maximized, setMaximized] = useState(false);
  useEffect(() => {
    if (!enabled || !isTauri()) return;
    const current = getCurrentWindow();
    let stale = false;
    const read = () => {
      current
        .isMaximized()
        .then((value) => {
          if (!stale) setMaximized(value);
        })
        .catch((error: unknown) =>
          console.error('Cannot tell whether the window is maximized', error),
        );
    };
    read();
    // Maximizing, restoring and snapping all resize the window.
    const listening = current.onResized(read);
    return () => {
      stale = true;
      listening
        .then((stop) => stop())
        .catch((error: unknown) => console.error('Cannot stop watching the window size', error));
    };
  }, [enabled]);
  return maximized;
}

/** Asks the system to do something with this window; outside the app there is no window to ask. */
function ask(what: string, run: (current: Window) => Promise<void>) {
  if (!isTauri()) return;
  run(getCurrentWindow()).catch((error: unknown) =>
    console.error(`Cannot ${what} the window`, error),
  );
}

/**
 * Minimize, Maximize and Close on Windows, where the window has no title bar of the system
 * (#409): they sit at the end of the top bar, as the traffic lights sit over the sidebar on
 * macOS. Nothing on the other systems, which draw their own.
 *
 * Like the system's, they are not Tab stops: the keyboard has Alt+F4 and Win+Up/Down. Close
 * goes through the same request as the system's button, so a running recording still asks
 * first.
 */
export function WindowControls() {
  const { t } = useI18n();
  const windows = platform() === 'windows';
  const maximized = useMaximized(windows);
  if (!windows) return null;
  const size = maximized ? t('window-restore') : t('window-maximize');
  return (
    <div className="winctl" data-maximized={maximized || undefined}>
      <Hint label={t('window-minimize')} placement="bottom">
        <Button
          className="winctl-btn winctl-min"
          aria-label={t('window-minimize')}
          excludeFromTabOrder
          onPress={() => ask('minimize', (current) => current.minimize())}
        />
      </Hint>
      <Hint label={size} placement="bottom">
        <Button
          className="winctl-btn winctl-size"
          aria-label={size}
          excludeFromTabOrder
          onPress={() => ask('resize', (current) => current.toggleMaximize())}
        />
      </Hint>
      <Hint label={t('window-close')} placement="bottom">
        <Button
          className="winctl-btn winctl-close"
          aria-label={t('window-close')}
          excludeFromTabOrder
          onPress={() => ask('close', (current) => current.close())}
        />
      </Hint>
    </div>
  );
}

/**
 * The strip that stands for the top bar on a screen without one (the first-run setup): it
 * moves the window and carries its buttons. Windows only.
 */
export function WindowBar() {
  if (platform() !== 'windows') return null;
  return (
    <div className="winbar" data-tauri-drag-region>
      <WindowControls />
    </div>
  );
}
