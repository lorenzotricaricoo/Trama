import {
  commands,
  type FailedPayload,
  type LevelPayload,
  type NoticePayload,
  type RecordingNotePayload,
  type RecordingStatePayload,
} from '../bindings';

/**
 * The recording commands and events (see `src-tauri/src/recording.rs`). The types are
 * generated from Rust (`src/bindings.ts`); the names below are the ones the screens use.
 */

export type { RecordingStatus, TrackSource } from '../bindings';

/** Sent to every window when a recording starts or stops. */
export type RecordingState = RecordingStatePayload;
/** Live level of a track, about 20 times a second. */
export type TrackLevel = LevelPayload;
/** A warning or a device change during the recording. */
export type RecordingNotice = NoticePayload;
/**
 * Sent to the panel when the recording stopped by itself: a capture thread failed. The
 * recording is finished as after a stop (see `stop_after_failure` in `recording.rs`).
 */
export type RecordingFailure = FailedPayload;
/** A note taken while recording, pinned to its moment. */
export type RecordingNote = RecordingNotePayload;

export const RECORDING_STATE_EVENT = 'recording-state';
export const RECORDING_LEVEL_EVENT = 'recording-level';
export const RECORDING_NOTICE_EVENT = 'recording-notice';
export const RECORDING_FAILED_EVENT = 'recording-failed';

/** Starts recording a new meeting; rejects with an error code. */
export const startRecording = () => commands.startRecording();

/** Stops the recording and queues its transcription; resolves to the meeting id. */
export const stopRecording = () => commands.stopRecording();

/** The running recording, if any. */
export const recordingStatus = () => commands.recordingStatus();

/** Shows the recording panel again after it was closed. */
export const showRecordingPanel = () => commands.showRecordingPanel();

/** The recording that stopped by itself, while its panel is open: for a panel that loads after. */
export const recordingFailure = () => commands.recordingFailure();

/** Closes the panel left open by a recording that stopped by itself. */
export const closeRecordingPanel = () => commands.closeRecordingPanel();

/** Shrinks the panel to a pill, or brings it back. */
export const setPanelCompact = (compact: boolean) => commands.setRecordingPanelCompact(compact);

/** Adds a note at the current moment of the recording. */
export const addRecordingNote = (text: string) => commands.addRecordingNote(text);

/** The notes of a meeting, in order of time. */
export const recordingNotes = (meetingId: string) => commands.recordingNotes(meetingId);

/** Changes the text of a note of the running recording; its moment stays. */
export const updateRecordingNote = (id: string, text: string) =>
  commands.updateRecordingNote(id, text);

/** Deletes a note of the running recording; it can come back until the recording stops. */
export const deleteRecordingNote = (id: string) => commands.deleteRecordingNote(id);

/** Brings back the note deleted last, with its id, moment and text. */
export const undoDeleteRecordingNote = (id: string) => commands.undoDeleteRecordingNote(id);
