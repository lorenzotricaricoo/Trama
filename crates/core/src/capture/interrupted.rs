//! Recordings cut short by a crash, picked up when the library opens (#380).
//!
//! Opening the library marks a meeting still `recording` as `failed` with
//! [`meeting_error::RECORDING_INTERRUPTED`] ([`Library::recovery`]): it knows nothing of
//! the files. The audio is then repaired here, since the headers count only up to the
//! recorder's last checkpoint, and what it holds decides what follows: enough audio is
//! transcribed as a stopped recording would be, and the meeting keeps the mark that it was
//! cut short; too little leaves it failed with
//! [`meeting_error::RECORDING_INTERRUPTED_NO_AUDIO`], which says so.

use crate::storage::{Id, Library, meeting_error};

use super::recorder::repair_meeting_audio;
use super::wav;

/// Least audio, in the longest track, that an interrupted recording must hold to be
/// transcribed: a recording cut short in its first second has nothing to say, and its
/// transcription could only come back empty.
pub const MIN_INTERRUPTED_AUDIO_MS: u64 = 1_000;

/// What became of the recordings the library found interrupted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InterruptedRecordings {
    /// Queued for transcription, with the audio they hold.
    pub transcribed: Vec<Id>,
    /// Left failed: no track, or less than [`MIN_INTERRUPTED_AUDIO_MS`] of audio.
    pub without_audio: Vec<Id>,
    /// Left as the repairs on opening left them (`recording_interrupted`, which the page
    /// offers to transcribe again): the audio could not be repaired or read, or the
    /// library could not store the outcome. Each is logged.
    pub left: Vec<Id>,
}

/// Repairs the audio of every recording the library found interrupted when it opened, and
/// queues the transcription of those with enough of it. Called once, right after the
/// library opens and before the job runner starts. Nothing here stops the app: a meeting
/// whose audio or status cannot be handled stays as the repairs on opening left it.
pub fn pick_up_interrupted_recordings(library: &mut Library) -> InterruptedRecordings {
    let mut outcome = InterruptedRecordings::default();
    for id in library.recovery().interrupted_recordings.clone() {
        match pick_up(library, id) {
            Ok(Some(true)) => outcome.transcribed.push(id),
            Ok(Some(false)) => outcome.without_audio.push(id),
            Ok(None) => outcome.left.push(id),
            Err(err) => {
                crate::diagnostic!(
                    "WARN",
                    "cannot pick up the interrupted recording of meeting {id}: {}",
                    err.code()
                );
                outcome.left.push(id);
            }
        }
    }
    outcome
}

/// `Some(true)` when the transcription is queued, `Some(false)` when the meeting has too
/// little audio, `None` when its audio could not be repaired.
fn pick_up(library: &mut Library, id: Id) -> crate::storage::Result<Option<bool>> {
    let root = library.root().to_path_buf();
    // The headers count only up to the last checkpoint: the page would play, and the
    // transcription read, less than the files hold.
    if let Err(err) = repair_meeting_audio(&root, id) {
        crate::diagnostic!(
            "WARN",
            "cannot repair the audio of meeting {id}: {}",
            err.code
        );
        return Ok(None);
    }
    // Only the tracks the meeting registered are transcribed.
    let captured = library
        .tracks(id)?
        .iter()
        .filter_map(|track| wav::inspect(&root.join(&track.audio_path)).ok())
        .map(|info| info.duration_ms())
        .max()
        .unwrap_or(0);
    if captured < MIN_INTERRUPTED_AUDIO_MS {
        library.set_meeting_failed(id, meeting_error::RECORDING_INTERRUPTED_NO_AUDIO)?;
        return Ok(Some(false));
    }
    let duration = i64::try_from(captured).unwrap_or(i64::MAX);
    library.transcribe_interrupted_recording(id, duration)?;
    Ok(Some(true))
}
