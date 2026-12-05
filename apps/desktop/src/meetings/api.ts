import {
  commands,
  type AudioTrackPayload,
  type KeyPointPayload,
  type MeetingPayload,
  type SegmentPayload,
  type SummaryPayload,
} from '../bindings';

/**
 * The meeting and summary commands (see `src-tauri/src/meetings.rs` and `summary.rs`). The
 * types are generated from Rust (`src/bindings.ts`); the names below are the ones the
 * screens use.
 */

/** A stretch of the transcript. */
export type Segment = SegmentPayload;
/** A meeting with its current transcript. */
export type Meeting = MeetingPayload;
/** An audio track of a meeting: an absolute path, played through the asset protocol. */
export type AudioTrack = AudioTrackPayload;
/** A key point of a summary, pinned to a moment when it has one. */
export type KeyPoint = KeyPointPayload;
/** The newest summary of a meeting. */
export type Summary = SummaryPayload;

/** {@link Summary.model} of a summary edited by the user (see `storage/model.rs`). */
export const USER_SUMMARY_MODEL = 'user';

export const getMeeting = (id: string) => commands.getMeeting(id);

export const sourceSummary = (sourceId: string) => commands.sourceSummary(sourceId);

/** Generates the summary again; progress arrives through the job events. */
export const regenerateSummary = (sourceId: string) => commands.regenerateSummary(sourceId);

/** Stores the user's edit of the newest summary; the generated one stays in the history. */
export const editSummary = (sourceId: string, body: string, keyPoints: KeyPoint[]) =>
  commands.editSummary(sourceId, body, keyPoints);

/** Sets the title written by the user; an empty title gives it back to the summaries. */
export const setSourceTitle = (sourceId: string, title: string) =>
  commands.setSourceTitle(sourceId, title);

/** Transcribes a failed meeting again from its audio. */
export const retranscribe = (id: string) => commands.retranscribe(id);

export { retryJob } from '../jobs/api';
