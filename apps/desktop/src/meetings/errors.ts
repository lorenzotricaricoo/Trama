/** Codes stored on a failed meeting that have their own message. */
const MEETING_ERRORS: Record<string, string> = {
  model_missing: 'meeting-error-model-missing',
  model_corrupt: 'meeting-error-model-missing',
  no_audio: 'meeting-error-no-audio',
  audio_missing: 'meeting-error-audio-missing',
  audio_invalid: 'meeting-error-audio-invalid',
  audio_read_failed: 'meeting-error-audio-invalid',
  language_unsupported: 'meeting-error-language-unsupported',
  transcription_cancelled: 'meeting-error-cancelled',
  recording_interrupted: 'meeting-error-recording-interrupted',
  write_failed: 'meeting-error-write-failed',
  storage_failed: 'meeting-error-storage-failed',
};

/**
 * The message id for why a meeting failed. `retryable`: the page offers to transcribe it
 * again; a recording that could not be saved promises its audio only then (one whose
 * tracks were never registered has none to offer).
 */
export function meetingErrorMessage(code: string | null, retryable = true): string {
  if (code === 'storage_failed' && !retryable) return 'meeting-error-storage-failed-no-audio';
  return (code && MEETING_ERRORS[code]) ?? 'meeting-error-generic';
}

/**
 * Whether reading a meeting failed because it does not exist (a wrong id, or it is in the
 * trash): the core's `NotFound` error reads "<kind> <id> not found". Anything else is a
 * failure worth trying again.
 */
export function isMissingError(error: unknown): boolean {
  return (
    typeof error === 'string' &&
    (/ not found$/.test(error) || error.startsWith('invalid meeting id'))
  );
}
