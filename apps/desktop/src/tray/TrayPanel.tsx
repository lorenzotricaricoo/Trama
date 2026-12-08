import { isTauri } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { getCurrentWindow } from '@tauri-apps/api/window';
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type KeyboardEvent,
} from 'react';
import { Button } from 'react-aria-components';
import { loadAppearance } from '../appearance';
import { isSupportedLocale } from '../i18n/catalogs';
import { formatClock, formatPercent } from '../i18n/dates';
import { useI18n } from '../i18n/I18nProvider';
import { useElapsed, useRecordingState } from '../recording/useRecordingState';
import { useSourceFormat } from '../screens/sources';
import { formatShortcut } from '../shell/shortcuts';
import { AppWindowIcon, GearIcon, NotePencilIcon, PowerIcon } from '../ui/icons';
import { useThemeClasses } from '../useThemeClasses';
import {
  closeTrayPanel,
  fitTrayPanel,
  runTrayPanelEntry,
  TRAY_PANEL_OPENED_EVENT,
  TRAY_PANEL_STATE_EVENT,
  trayPanelState,
  type TrayJobState,
  type TrayPanelEntry,
  type TrayPanelState,
} from './api';

/** What a meeting being processed is doing, in the words the rest of the app uses. */
const JOB_STATE_MESSAGE: Record<TrayJobState, string> = {
  transcribing: 'job-transcribe',
  summarizing: 'job-summarize',
  waiting: 'job-queued',
  retrying: 'tray-panel-retrying',
};

/** What the panel shows, kept up to date by the shell; `null` until it is read. */
function useTrayPanelState(): TrayPanelState | null {
  const [state, setState] = useState<TrayPanelState | null>(null);
  useEffect(() => {
    if (!isTauri()) return;
    let active = true;
    let fromEvent = false;
    const unlisten = listen<TrayPanelState>(TRAY_PANEL_STATE_EVENT, (event) => {
      fromEvent = true;
      setState(event.payload);
    });
    // Listen first, then ask: an event that arrives meanwhile is newer.
    void unlisten
      .then(() => trayPanelState())
      .then((read) => {
        if (active && !fromEvent) setState(read);
      })
      .catch((error: unknown) => {
        console.error('Cannot read what the panel shows', error);
      });
    return () => {
      active = false;
      void unlisten.then((stop) => {
        stop();
      });
    };
  }, []);
  return state;
}

/**
 * The panel that a click on Trama's icon opens, in the notification area of Windows and in
 * the menu bar of macOS (its own window, see `tray/panel.rs`), in the place of the system's
 * menu: record or stop, a new note, the meetings being processed with their progress, the
 * latest meetings, then Open, Settings and Quit.
 *
 * The window is as tall as this content: the panel measures itself and tells the shell. It
 * stays loaded while hidden, so it follows the language, and reads the appearance again
 * each time it is shown. Tab and the arrow keys move through the entries, Enter runs one,
 * Esc closes the panel; losing the focus closes it too, which the shell sees.
 */
export function TrayPanel() {
  const { t, locale, setLocale } = useI18n();
  // The window is opaque on the Mac too, where the others are glass.
  useThemeClasses({ opaque: true });
  const format = useSourceFormat();
  const state = useTrayPanelState();
  const { status, receivedAt } = useRecordingState();
  const elapsed = useElapsed(status, receivedAt);
  const panel = useRef<HTMLDivElement>(null);
  const body = useRef<HTMLDivElement>(null);
  /** The height last told to the shell. */
  const fitted = useRef(0);

  // The page background: opaque, the window has no other.
  useEffect(() => {
    document.documentElement.classList.add('tray-window');
    return () => document.documentElement.classList.remove('tray-window');
  }, []);

  // The language may be changed in the main window while this one stays loaded.
  const shellLocale = state?.locale;
  useEffect(() => {
    if (shellLocale && shellLocale !== locale && isSupportedLocale(shellLocale)) {
      setLocale(shellLocale);
    }
  }, [shellLocale, locale, setLocale]);

  // The window is made with the name of the app; its title is the panel's, in the language.
  useEffect(() => {
    if (!isTauri()) return;
    getCurrentWindow()
      .setTitle(t('tray-panel-label'))
      .catch((error: unknown) => {
        console.error('Cannot name the window of the panel', error);
      });
  }, [t]);

  /** Tells the shell how tall the content is, when that changed. */
  const fit = useCallback(() => {
    const element = body.current;
    if (!element) return;
    const height = Math.ceil(element.getBoundingClientRect().height);
    if (height <= 0 || height === fitted.current) return;
    fitted.current = height;
    fitTrayPanel(height).catch((error: unknown) => {
      console.error('Cannot resize the panel', error);
      // Told again at the next change.
      fitted.current = 0;
    });
  }, []);

  // After every render, what it shows may be taller or shorter; and without a render,
  // when the fonts arrive.
  useLayoutEffect(fit);
  const loaded = state !== null;
  useEffect(() => {
    const element = body.current;
    if (!loaded || !element || typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(fit);
    observer.observe(element);
    return () => observer.disconnect();
  }, [fit, loaded]);

  // Each time the panel is shown: the focus is in it, from its top, and it has the theme
  // and the accent chosen since it was last shown.
  useEffect(() => {
    if (!isTauri()) return;
    const unlisten = listen(TRAY_PANEL_OPENED_EVENT, () => {
      void loadAppearance();
      const element = panel.current;
      if (!element) return;
      element.scrollTop = 0;
      element.focus();
    });
    return () => {
      void unlisten.then((stop) => {
        stop();
      });
    };
  }, []);

  if (state === null) return null;

  const run = (entry: TrayPanelEntry) => {
    runTrayPanelEntry(entry).catch((error: unknown) => {
      console.error('Cannot run the entry of the panel', error);
    });
  };

  /** Esc closes; the arrow keys, Home and End move through the entries, as in a menu. */
  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key === 'Escape') {
      event.preventDefault();
      closeTrayPanel().catch((error: unknown) => {
        console.error('Cannot close the panel', error);
      });
      return;
    }
    if (!['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(event.key)) return;
    const entries = Array.from(
      event.currentTarget.querySelectorAll<HTMLElement>('[data-tray-entry]'),
    );
    if (entries.length === 0) return;
    event.preventDefault();
    // -1 while the focus is on the panel itself, as when it has just opened.
    const index = entries.findIndex((entry) => entry === document.activeElement);
    const last = entries.length - 1;
    const next = {
      ArrowDown: index >= last ? 0 : index + 1,
      ArrowUp: index <= 0 ? last : index - 1,
      Home: 0,
      End: last,
    }[event.key];
    entries[next ?? 0]?.focus();
  };

  const recording = status !== null;
  const shortcut = state.shortcut ? formatShortcut(state.shortcut, t) : null;
  /** A meeting's title, or "Meeting of …" while it has none, as the lists of the app say. */
  const name = (title: string, occurredAt: number | null) =>
    title ||
    (occurredAt === null
      ? t('source-kind-meeting')
      : t('meeting-untitled', { date: format.date.format(occurredAt) }));

  return (
    <div
      className="tray"
      ref={panel}
      role="group"
      aria-label={t('tray-panel-label')}
      tabIndex={-1}
      onKeyDown={onKeyDown}
    >
      <div className="tray-body" ref={body}>
        <Button
          className="side-rec"
          data-tray-entry
          data-recording={recording || undefined}
          // The clock is not part of the name: it would be read again at every second.
          aria-label={recording ? t('record-stop-meeting') : undefined}
          onPress={() => run({ kind: 'record' })}
        >
          <span className="side-recdot" aria-hidden />
          <span className="side-label">
            {recording ? t('record-stop-meeting') : t('record-meeting')}
          </span>
          {recording && <span className="tray-clock">{formatClock(elapsed)}</span>}
          {shortcut && (
            <kbd className="kbd side-kbd" aria-hidden>
              {shortcut}
            </kbd>
          )}
        </Button>
        <Button className="side-item" data-tray-entry onPress={() => run({ kind: 'newNote' })}>
          <NotePencilIcon className="side-ic" aria-hidden />
          <span className="side-label">{t('note-new')}</span>
        </Button>

        {state.processing.length > 0 && (
          <section className="tray-group" aria-labelledby="tray-processing">
            <h2 className="side-slabel" id="tray-processing">
              {t('tray-panel-processing')}
            </h2>
            {state.processing.map((job, index) => (
              <Button
                // A meeting can wait for its summary while it is transcribed again.
                key={`${job.meetingId}-${index}`}
                className="side-item tray-job"
                data-tray-entry
                onPress={() => run({ kind: 'meeting', id: job.meetingId })}
              >
                <span className="tray-line">
                  <span className="side-label tray-name">{name(job.title, job.occurredAt)}</span>
                  <span className="tray-meta">
                    {t(JOB_STATE_MESSAGE[job.state])}
                    {job.percent !== null && (
                      <span className="tray-mono">{formatPercent(locale, job.percent / 100)}</span>
                    )}
                  </span>
                </span>
                {job.percent !== null && (
                  <span className="bar bar-live" aria-hidden>
                    <span
                      className="bar-fill"
                      style={{ transform: `scaleX(${job.percent / 100})` }}
                    />
                  </span>
                )}
              </Button>
            ))}
          </section>
        )}

        <section className="tray-group" aria-labelledby="tray-latest">
          <h2 className="side-slabel" id="tray-latest">
            {t('home-latest-meetings')}
          </h2>
          {state.meetings.length === 0 ? (
            <p className="tray-none">{t('home-no-meetings')}</p>
          ) : (
            state.meetings.map((meeting) => (
              <Button
                key={meeting.id}
                className="side-item"
                data-tray-entry
                onPress={() => run({ kind: 'meeting', id: meeting.id })}
              >
                <span className="side-label tray-name">
                  {name(meeting.title, meeting.occurredAt)}
                </span>
                <time
                  className="tray-meta tray-mono"
                  dateTime={new Date(meeting.occurredAt).toISOString()}
                >
                  {format.when(meeting.occurredAt)}
                </time>
              </Button>
            ))
          )}
        </section>

        <div className="tray-foot">
          <Button className="side-item" data-tray-entry onPress={() => run({ kind: 'open' })}>
            <AppWindowIcon className="side-ic" aria-hidden />
            <span className="side-label">{t('tray-panel-open')}</span>
          </Button>
          <Button className="side-item" data-tray-entry onPress={() => run({ kind: 'settings' })}>
            <GearIcon className="side-ic" aria-hidden />
            <span className="side-label">{t('nav-settings')}</span>
          </Button>
          <Button className="side-item" data-tray-entry onPress={() => run({ kind: 'quit' })}>
            <PowerIcon className="side-ic" aria-hidden />
            <span className="side-label">{t('tray-panel-quit')}</span>
          </Button>
        </div>
      </div>
    </div>
  );
}
