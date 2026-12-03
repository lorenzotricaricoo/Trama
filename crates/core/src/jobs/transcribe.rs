//! Transcribes a meeting's tracks and stores the result as a new version.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::{JobContext, JobError, JobHandler};
use crate::capture::wav;
use crate::storage::{Id, Job, JobKind, MeetingStatus, StorageError};
use crate::transcription::{
    self, EngineLoader, MemoryMonitor, TrackAudio, TranscriptionError, error_code,
    is_supported_language,
};

/// How often memory is sampled during a transcription.
const MEMORY_SAMPLING: Duration = Duration::from_millis(200);

/// Handler for [`JobKind::Transcribe`].
///
/// The meeting goes to `processing` while it runs and to `ready` when the transcript is
/// stored. A failure that retrying won't fix (no model, missing audio), or the last
/// failed attempt, marks it `failed` with the error code; a cancelled transcription marks
/// it `failed` with [`error_code::CANCELLED`], which the cancel itself stores, run or not
/// ([`crate::storage::Library::cancel_job`]). When the app stops, the job goes back in
/// the queue and the meeting stays `processing` until it runs again.
///
/// A meeting whose audio was deleted is not queued again
/// ([`crate::storage::StorageError::MeetingAudioDeleted`]); a job queued before the audio
/// went fails with [`error_code::AUDIO_MISSING`] and leaves a `ready` meeting as it is.
///
/// The transcript and the `ready` status are written in one transaction
/// ([`crate::storage::Library::complete_transcription`]), so a retry never stores a
/// second version. If the meeting goes to the trash while the job runs, the job fails
/// with [`error_code::MEETING_DELETED`] and writes nothing to the meeting, not even the
/// failure; restoring the meeting marks it `failed` with that code
/// ([`crate::storage::Library::restore`]).
///
/// The model is loaded for each transcription and dropped afterwards, so its memory
/// (about 2.8 GB at peak) is held only while it runs; the peak is measured and logged.
pub struct Transcribe {
    loader: Arc<dyn EngineLoader>,
}

impl std::fmt::Debug for Transcribe {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Transcribe").finish_non_exhaustive()
    }
}

/// What a finished transcription measured.
#[derive(Debug, Clone, PartialEq)]
struct TranscriptionReport {
    segments: usize,
    /// Length of the longest track.
    audio: Duration,
    elapsed: Duration,
    /// Highest resident memory of the process during the transcription.
    peak_memory_bytes: Option<u64>,
}

impl Transcribe {
    pub fn new(loader: impl EngineLoader + 'static) -> Self {
        Self {
            loader: Arc::new(loader),
        }
    }

    fn transcribe(
        &self,
        job: &Job,
        ctx: &JobContext,
    ) -> Result<TranscriptionReport, TranscriptionError> {
        let started = Instant::now();
        let storage = |err: StorageError| match err {
            // The meeting went to the trash: retrying cannot help, and nothing is written.
            StorageError::NotFound { .. } => {
                TranscriptionError::permanent(error_code::MEETING_DELETED, err)
            }
            err => TranscriptionError::retryable(super::error_code::STORAGE, err),
        };
        let id = job.target().map_err(storage)?;
        let (tracks, audio) = {
            let mut library = ctx.library();
            let source = library.source(id).map_err(storage)?;
            let meeting = library.meeting(id).map_err(storage)?;
            if meeting.status == MeetingStatus::Recording {
                return Err(TranscriptionError::retryable(
                    error_code::STILL_RECORDING,
                    id,
                ));
            }
            if meeting.audio_deleted_at.is_some() {
                return Err(TranscriptionError::permanent(
                    error_code::AUDIO_MISSING,
                    "the meeting's audio was deleted",
                ));
            }
            if let Some(language) = &source.language
                && !is_supported_language(language)
            {
                return Err(TranscriptionError::permanent(
                    error_code::LANGUAGE_UNSUPPORTED,
                    language,
                ));
            }
            let root = library.root().to_path_buf();
            let tracks: Vec<TrackAudio> = library
                .tracks(id)
                .map_err(storage)?
                .into_iter()
                .map(|track| TrackAudio {
                    role: track.role,
                    audio_path: root.join(track.audio_path),
                    timing_path: track.timing_path.map(|path| root.join(path)),
                })
                .collect();
            if tracks.is_empty() {
                return Err(TranscriptionError::permanent(
                    error_code::NO_AUDIO,
                    "the meeting has no tracks",
                ));
            }
            // Cancelled already: the cancel settled the meeting, which must not go back to
            // `processing` (#222). Checked under the same lock as the write.
            if !ctx.still_running(&library).map_err(storage)? {
                return Err(TranscriptionError::stopped());
            }
            library
                .set_meeting_status(id, MeetingStatus::Processing, None)
                .map_err(storage)?;
            for track in &tracks {
                repair_interrupted(&track.audio_path);
            }
            let audio = tracks
                .iter()
                .filter_map(|t| transcription::WavSource::open(&t.audio_path).ok())
                .map(|source| source.duration_s())
                .fold(0.0, f64::max);
            (tracks, Duration::from_secs_f64(audio))
        };

        let memory = MemoryMonitor::start(MEMORY_SAMPLING);
        let segments = {
            let mut engine = self.loader.load()?;
            let segments = transcription::transcribe_tracks(
                engine.as_mut(),
                &tracks,
                &mut |fraction| ctx.progress(fraction * 0.99),
                &|| ctx.should_stop(),
            )?;
            (engine.description(), segments)
        };
        let peak_memory_bytes = memory.finish();
        let (engine, segments) = segments;

        // One transaction, which checks first that the meeting is not in the trash.
        ctx.library()
            .complete_transcription(id, &engine, &segments)
            .map_err(storage)?;
        // The transcript is stored: failing now would make a retry transcribe and store
        // it again, so a summary that cannot be queued is logged instead (the user can
        // still ask for it, `summary::regenerate`).
        if let Err(err) = crate::summary::enqueue_after_transcription(ctx, id) {
            crate::diagnostic!(
                "WARN",
                "cannot queue the summary of meeting {id}: {}",
                err.code()
            );
        }
        // Same for the audio: the runner's next sweep queues its deletion anyway.
        if let Err(err) = super::delete_audio::enqueue_if_due(ctx, id) {
            crate::diagnostic!(
                "WARN",
                "cannot queue the audio deletion of meeting {id}: {}",
                err.code()
            );
        }
        ctx.progress(1.0);
        Ok(TranscriptionReport {
            segments: segments.len(),
            audio,
            elapsed: started.elapsed(),
            peak_memory_bytes,
        })
    }

    /// Records a failure on the meeting when it is final.
    fn record_failure(
        &self,
        job: &Job,
        ctx: &JobContext,
        err: &TranscriptionError,
    ) -> Result<(), JobError> {
        let id = job.target()?;
        // Stopped by the app shutting down: it runs again. Or cancelled by the user: the
        // cancel marked the meeting, `processing` since this job set it so, in the same
        // transaction ([`crate::storage::Library::cancel_job`]).
        if err.code == error_code::STOPPED
            || err.code == error_code::STILL_RECORDING
            || (err.retryable && job.attempts < job.max_attempts)
        {
            return Ok(());
        }
        let code = err.code;
        let mut library = ctx.library();
        // Cancelled during this attempt: the cancel marked the meeting, and a failure
        // after it must not replace that. Or the app is stopping: the job goes back in the
        // queue, and the meeting waits for it. Checked under the lock of the write.
        if !ctx.still_running(&library)? {
            return Ok(());
        }
        // A transcription queued before retention deleted the audio (the queue refuses
        // one after, #199): nothing can be transcribed again, and the transcript the
        // meeting has stays readable. Only the job says it failed.
        if code == error_code::AUDIO_MISSING
            && library
                .meeting(id)
                .is_ok_and(|meeting| meeting.status == MeetingStatus::Ready)
        {
            return Ok(());
        }
        match library.set_meeting_failed(id, code) {
            // In the trash: nothing to write; restoring it settles the status.
            Ok(_) | Err(StorageError::NotFound { .. }) => Ok(()),
            Err(err) => Err(err.into()),
        }
    }
}

/// Makes the header of a track written by the recorder count all the audio in the file.
/// After a crash it counts only up to the recorder's last checkpoint, and reading would
/// leave out what was recorded after it. A file whose header already counts everything,
/// or that the recorder did not write, is left as it is; a repair that fails is logged
/// and the track is read up to its header, as before.
fn repair_interrupted(path: &Path) {
    let Ok(info) = wav::inspect(path) else {
        return;
    };
    if info.header_frames >= info.file_frames {
        return;
    }
    if let Err(err) = wav::repair_wav(path) {
        crate::diagnostic!("WARN", "cannot repair an audio track: {}", err.code);
    }
}

impl JobHandler for Transcribe {
    fn kind(&self) -> JobKind {
        JobKind::Transcribe
    }

    fn run(&self, job: &Job, ctx: &JobContext) -> Result<(), JobError> {
        match self.transcribe(job, ctx) {
            Ok(report) => {
                log_report(job.target()?, &report);
                Ok(())
            }
            Err(err) => {
                self.record_failure(job, ctx, &err)?;
                Err(if err.code == error_code::STOPPED {
                    JobError::stopped()
                } else {
                    JobError {
                        code: err.code.to_owned(),
                        detail: err.detail,
                        retryable: err.retryable,
                        resume_at: None,
                    }
                })
            }
        }
    }
}

/// Diagnostics on stderr, like the rest of the core: length, speed and peak memory.
fn log_report(meeting: Id, report: &TranscriptionReport) {
    let elapsed = report.elapsed.as_secs_f64();
    let speed = report.audio.as_secs_f64() / elapsed.max(1e-3);
    let memory = report
        .peak_memory_bytes
        .map_or("unknown".to_owned(), |bytes| {
            format!("{:.2} GB", bytes as f64 / 1e9)
        });
    crate::diagnostic!(
        "INFO",
        "transcribed meeting {meeting}: {} segments, {:.0} s of audio in {elapsed:.0} s ({speed:.1}x real time), peak memory {memory}",
        report.segments,
        report.audio.as_secs_f64(),
    );
}
