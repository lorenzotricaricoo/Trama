import { isTauri } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { AnimatePresence, MotionConfig, motion } from 'motion/react';
import { useEffect, useRef, useState, type KeyboardEvent } from 'react';
import { Button } from 'react-aria-components';
import { useAppearance } from '../appearance';
import { useI18n } from '../i18n/I18nProvider';
import { duration, ease } from '../motion';
import { useRecordShortcutLabel, loadRecordShortcut } from '../shell/recordShortcut';
import { useShortcuts } from '../shell/shortcuts';
import { ArrowsOutSimpleIcon } from '../ui/icons';
import { useThemeClasses } from '../useThemeClasses';
import {
  addRecordingNote,
  closeRecordingPanel,
  RECORDING_FAILED_EVENT,
  RECORDING_LEVEL_EVENT,
  RECORDING_NOTICE_EVENT,
  recordingFailure,
  setPanelCompact,
  stopRecording,
  type RecordingFailure,
  type RecordingNotice,
  type TrackLevel,
  type TrackSource,
} from './api';
import { recordingNoticeMessage } from './errors';
import { meterFill } from './format';
import { NoteRow } from './NoteRow';
import { RecordingFailed } from './RecordingFailed';
import { editFieldId, useRecordingNotes } from './useRecordingNotes';
import { useElapsed, useRecordingState } from './useRecordingState';
import { formatClock } from '../i18n/dates';

const noop = () => undefined;

/** How long Stop waits for a note being edited to be saved before it stops anyway. */
const STOP_SAVE_WAIT_MS = 1500;

/** A level meter of one track, updated outside React at the pace of the levels. */
function Meter({
  label,
  meterRef,
}: {
  label: string;
  meterRef: (element: HTMLDivElement | null) => void;
}) {
  return (
    <div className="rec-lv">
      <span>{label}</span>
      <div className="rec-track" aria-hidden>
        <div className="rec-level" ref={meterRef} />
      </div>
    </div>
  );
}

/** The warnings shown, one per track; a track that starts sounding clears its own. */
type Warnings = Partial<Record<TrackSource, string>>;

/**
 * The floating recording panel (its own window, see `recording.rs`): the timer, the levels
 * of the two tracks, notes pinned to the current minute, and Stop. "Reduce" shrinks it to
 * a pill with the timer.
 */
export function RecordingPanel() {
  const { t } = useI18n();
  const recordShortcut = useRecordShortcutLabel();
  useThemeClasses();
  const { reduceMotion } = useAppearance();
  const { status, receivedAt } = useRecordingState();
  const elapsed = useElapsed(status, receivedAt);
  const [compact, setCompact] = useState(false);
  const [stopping, setStopping] = useState(false);
  const [draft, setDraft] = useState('');
  const [warnings, setWarnings] = useState<Warnings>({});
  const [noteFailed, setNoteFailed] = useState(false);
  /** Stop waits for the save of a note being edited; a second press doesn't. */
  const [saving, setSaving] = useState(false);
  const [failure, setFailure] = useState<RecordingFailure | null>(null);
  const meters = useRef<Partial<Record<TrackSource, HTMLDivElement | null>>>({});
  const list = useRef<HTMLOListElement>(null);
  const composer = useRef<HTMLInputElement>(null);
  const meetingId = status?.meetingId;

  // A new recording in the same panel (it stays open after a failure): nothing of the last
  // one is carried over. A draft not added is dropped, never added to the new meeting.
  const [shownMeeting, setShownMeeting] = useState(meetingId);
  if (meetingId && meetingId !== shownMeeting) {
    setShownMeeting(meetingId);
    setDraft('');
    setWarnings({});
    setNoteFailed(false);
    setSaving(false);
  }
  // A failure of another recording than the one running (the last one's, or one read
  // late) is dropped; one is shown only while nothing runs.
  if (failure && meetingId && failure.meetingId !== meetingId) setFailure(null);
  const failed = failure && !status ? failure : null;

  // The shortcut may be changed in the main window while this one stays open.
  useEffect(() => {
    window.addEventListener('focus', loadRecordShortcut);
    return () => window.removeEventListener('focus', loadRecordShortcut);
  }, []);

  // The panel shows above a transparent window: no page background.
  useEffect(() => {
    document.documentElement.classList.add('rec-window');
    return () => document.documentElement.classList.remove('rec-window');
  }, []);

  // After a note is edited, deleted or back, the focus goes back to the note still being
  // edited, else to the field for a new note: taking notes is what the window is for.
  // In an effect of the same commit as the change, not a frame later: a press the user makes
  // meanwhile keeps its focus.
  const [focusTo, setFocusTo] = useState<{ editing: string | null } | null>(null);
  const settled = (editing: string | null) => setFocusTo({ editing });
  useEffect(() => {
    if (!focusTo) return;
    const field = focusTo.editing ? document.getElementById(editFieldId(focusTo.editing)) : null;
    (field ?? composer.current)?.focus();
  }, [focusTo]);
  // Notes already taken, when the panel opens again during the recording: read once per
  // meeting (a transcript written meanwhile doesn't read them again).
  const notes = useRecordingNotes(meetingId, stopping, settled);
  /** The stop was sent (and hasn't failed): nothing sends it again. */
  const stopSent = useRef(false);
  const wait = useRef<number | undefined>(undefined);
  /**
   * Counts the stops given up: a stop still waiting for a save when the recording ended
   * by itself, or when another one started, never goes out (it would stop the next one).
   */
  const stopRound = useRef(0);

  // Another recording, or none: a stop of the last one left waiting is given up.
  useEffect(() => {
    stopRound.current += 1;
    window.clearTimeout(wait.current);
    wait.current = undefined;
    stopSent.current = false;
  }, [meetingId]);

  useEffect(() => {
    if (!isTauri()) return;
    const levels = listen<TrackLevel>(RECORDING_LEVEL_EVENT, (event) => {
      const meter = meters.current[event.payload.source];
      meter?.style.setProperty('--fill', String(meterFill(event.payload.rmsDb)));
    });
    const notices = listen<RecordingNotice>(RECORDING_NOTICE_EVENT, (event) => {
      const { source, kind, code } = event.payload;
      setWarnings((current) => {
        if (kind === 'started' || kind === 'device_changed') {
          const rest = { ...current };
          delete rest[source];
          return rest;
        }
        const message = recordingNoticeMessage(code);
        return message ? { ...current, [source]: message } : current;
      });
    });
    // The recording stopped by itself: the panel says so until it is closed.
    const showFailure = (payload: RecordingFailure) => {
      // A stop waiting for the save of a note is given up: there is nothing left to stop.
      stopRound.current += 1;
      window.clearTimeout(wait.current);
      wait.current = undefined;
      stopSent.current = false;
      setSaving(false);
      setFailure(payload);
      setStopping(false);
      setCompact((current) => {
        if (current) {
          setPanelCompact(false).catch((error: unknown) => {
            console.error('Cannot resize the recording panel', error);
          });
        }
        return false;
      });
    };
    let told = false;
    const failures = listen<RecordingFailure>(RECORDING_FAILED_EVENT, (event) => {
      told = true;
      showFailure(event.payload);
    });
    // Sent while this window was still loading: the core keeps it until the panel closes.
    void failures
      .then(() => recordingFailure())
      .then((payload) => {
        if (payload && !told) showFailure(payload);
      })
      .catch((error: unknown) => {
        console.error('Cannot read the recording failure', error);
      });
    return () => {
      for (const unlisten of [levels, notices, failures]) {
        void unlisten.then((stop) => {
          stop();
        });
      }
    };
  }, []);

  /** Stops the recording, now: whatever a save of a note still does is then ignored. */
  const sendStop = () => {
    window.clearTimeout(wait.current);
    wait.current = undefined;
    setSaving(false);
    if (stopSent.current) return;
    stopSent.current = true;
    setStopping(true);
    // The core closes this window once the files are finished.
    stopRecording().catch((error: unknown) => {
      console.error('Cannot stop the recording', error);
      stopSent.current = false;
      setStopping(false);
    });
  };

  /**
   * Stop always stops, on the first press. A note being edited is saved first if that
   * takes at most `STOP_SAVE_WAIT_MS`; a save that fails or takes longer is lost, as a note
   * half typed in the field for a new note is. A second press doesn't wait.
   */
  const stop = () => {
    if (stopSent.current) return;
    if (wait.current !== undefined) {
      sendStop();
      return;
    }
    setSaving(true);
    const round = stopRound.current;
    const send = () => {
      if (stopRound.current === round) sendStop();
    };
    wait.current = window.setTimeout(send, STOP_SAVE_WAIT_MS);
    void notes.saveBeforeStop().then(send, send);
  };

  // Gone with the window: no stop is left waiting.
  useEffect(() => () => window.clearTimeout(wait.current), []);

  const resize = (next: boolean) => {
    setCompact(next);
    setPanelCompact(next).catch((error: unknown) => {
      console.error('Cannot resize the recording panel', error);
    });
  };

  useShortcuts(
    {
      // Stopped already: nothing to stop.
      record: failed ? noop : stop,
      commandBar: noop,
      toggleSidebar: noop,
      settings: noop,
      back: noop,
      forward: noop,
      newNote: noop,
      importNotes: noop,
    },
    ['record'],
  );

  const addNote = () => {
    const text = draft.trim();
    if (!text) return;
    setDraft('');
    setNoteFailed(false);
    addRecordingNote(text)
      .then((note) => {
        notes.added(note);
        // The newest note in view.
        requestAnimationFrame(() => {
          const element = list.current;
          if (element) element.scrollTop = element.scrollHeight;
        });
      })
      .catch((error: unknown) => {
        console.error('Cannot save the note', error);
        // The text comes back, so nothing typed is lost.
        setDraft((current) => (current ? `${text} ${current}` : text));
        setNoteFailed(true);
      });
  };

  const onInputKey = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key === 'Enter' && !event.nativeEvent.isComposing) {
      event.preventDefault();
      addNote();
    }
  };

  if (failed) {
    const close = () => {
      closeRecordingPanel().catch((error: unknown) => {
        console.error('Cannot close the recording panel', error);
      });
    };
    return <RecordingFailed failure={failed} onClose={close} />;
  }

  const clock = formatClock(elapsed);
  const shownWarnings = Object.values(warnings);
  const fade = { duration: duration.d2, ease: ease.out };
  const { editing, deleted, problem, pending, locked } = notes;
  const busy = pending !== null;

  if (compact) {
    return (
      <MotionConfig reducedMotion={reduceMotion ? 'always' : 'user'}>
        <div className="rec-pill" data-tauri-drag-region>
          <span className="rec-live" aria-hidden />
          <span className="rec-pill-clock" role="timer" data-tauri-drag-region>
            {clock}
          </span>
          {shownWarnings.length > 0 && (
            <span className="rec-pill-warn" role="status" title={t(shownWarnings[0] ?? '')}>
              !
            </span>
          )}
          <Button
            className="rec-pill-btn"
            aria-label={t('record-expand')}
            onPress={() => resize(false)}
          >
            <ArrowsOutSimpleIcon aria-hidden />
          </Button>
          <Button
            className="rec-pill-btn rec-pill-stop"
            aria-label={t('record-stop')}
            isDisabled={stopping}
            onPress={stop}
          >
            <span className="rec-stopsq" aria-hidden />
          </Button>
        </div>
      </MotionConfig>
    );
  }

  return (
    <MotionConfig reducedMotion={reduceMotion ? 'always' : 'user'}>
      <section className="rec" aria-label={t('record-panel-label')} data-tauri-drag-region>
        <div className="rec-head" data-tauri-drag-region>
          <span className="rec-live" aria-hidden />
          <span data-tauri-drag-region>{t('record-in-progress')}</span>
          <span className="rec-stophint" data-tauri-drag-region>
            {recordShortcut && <kbd className="kbd">{recordShortcut}</kbd>}
            {t('record-stop-hint')}
          </span>
        </div>
        <div className="rec-clock" role="timer" data-tauri-drag-region>
          {clock}
        </div>
        <Meter
          label={t('record-track-me')}
          meterRef={(element) => {
            meters.current.microphone = element;
          }}
        />
        <Meter
          label={t('record-track-others')}
          meterRef={(element) => {
            meters.current.system = element;
          }}
        />
        <AnimatePresence initial={false}>
          {shownWarnings.map((message) => (
            <motion.p
              key={message}
              className="rec-warn"
              role="status"
              initial={{ opacity: 0, height: 0 }}
              animate={{ opacity: 1, height: 'auto' }}
              exit={{ opacity: 0, height: 0 }}
              transition={fade}
            >
              {t(message)}
            </motion.p>
          ))}
        </AnimatePresence>
        <label className="rec-input" data-failed={noteFailed || undefined}>
          <input
            ref={composer}
            type="text"
            value={draft}
            placeholder={t('record-note-placeholder')}
            aria-label={t('record-note-label')}
            aria-describedby={noteFailed ? 'rec-note-error' : undefined}
            onChange={(event) => setDraft(event.target.value)}
            onKeyDown={onInputKey}
            disabled={stopping}
            autoFocus
          />
          <kbd className="kbd" aria-hidden>
            ↵
          </kbd>
        </label>
        {noteFailed && (
          <p id="rec-note-error" className="rec-warn" role="alert">
            {t('record-note-failed')}
          </p>
        )}
        {/* Right after the field, so Tab reaches Undo first; gone at the stop, with the
            window: the deletion is then final. Always there, hidden while empty, so that a
            screen reader hears the first deletion too. */}
        <div className={deleted ? 'rec-undo' : 'visually-hidden'}>
          <span role="status">
            {deleted ? t('record-note-deleted', { at: formatClock(deleted.atMs) }) : ''}
          </span>
          {deleted && problem?.kind === 'undo' && (
            <span className="rec-warn" role="alert">
              {t('record-note-undo-failed')}
            </span>
          )}
          {deleted && (
            <Button
              className="rec-undo-btn"
              // Pending, not disabled, while it runs: a press leaves the focus here.
              isDisabled={pending?.kind !== 'undo' && locked}
              isPending={pending?.kind === 'undo'}
              onPress={notes.undo}
            >
              {t('record-note-undo')}
            </Button>
          )}
        </div>
        <ol className="rec-notes" ref={list} aria-label={t('record-notes-label')}>
          {notes.notes.map((note) => (
            <NoteRow
              key={note.id}
              note={note}
              editing={editing?.id === note.id ? editing.text : null}
              problem={problem?.id === note.id ? problem.kind : null}
              // One note changes at a time.
              locked={locked || (editing !== null && editing.id !== note.id)}
              busy={busy}
              pending={pending?.id === note.id ? pending.kind : null}
              actions={notes}
            />
          ))}
        </ol>
        <div className="rec-acts">
          <Button className="btn" onPress={() => resize(true)}>
            {t('record-reduce')}
          </Button>
          <Button
            className="btn rec-stop"
            isDisabled={stopping}
            // "Stopping…" while a note is saved, yet pressable: a second press stops at once.
            data-waiting={saving || undefined}
            onPress={stop}
          >
            <span className="rec-stopsq" aria-hidden />
            {stopping || saving ? t('record-stopping') : t('record-stop')}
          </Button>
        </div>
      </section>
    </MotionConfig>
  );
}
