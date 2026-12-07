//! Recording a meeting: Tauri commands to start and stop the capture and to pin notes to
//! the current minute, the floating recording panel, and the "meeting ready"
//! notification once transcription and summary are done.
//!
//! - Start: creates the meeting, opens the two tracks (asking for the microphone the first
//!   time) and opens the panel. If the capture cannot start, the empty meeting is removed
//!   and the error code goes back to the interface.
//! - While recording: levels go to the panel (`recording-level`), warnings and lost devices
//!   to every window (`recording-notice`). If a capture thread fails, the recording stops
//!   by itself like a stop, and the panel stays open on what happened and what was saved
//!   (`recording-failed`) until the user closes it.
//! - Stop: finishes the files, marks the meeting as processing and queues its
//!   transcription; the summary follows (see `trama_core::summary`). When the summary is
//!   done, or the transcription fails for good, a system notification says so.
//! - Quitting the app while recording stops and keeps the recording.
//!
//! The panel is hidden from screen sharing (`NSWindow.sharingType = none`). Apps that
//! capture with ScreenCaptureKit on macOS 15 and later ignore that setting, so the panel
//! can also shrink to a small pill.

mod events;
mod notes;
mod panel;
mod ready;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tauri::{AppHandle, Emitter, Manager, Runtime, State};
use trama_core::capture::{CaptureBackend, CaptureError, Recording, RecordingOptions};
use trama_core::jobs::lock;
use trama_core::storage::{Id, MeetingStatus, RecordingNote, StorageError, Timestamp};
// For the links of the docs.
#[cfg(doc)]
use trama_core::capture::CaptureEvent;

use crate::command::{CommandError, CommandResult};
use crate::jobs::Core;

pub use events::*;
pub use notes::*;
pub use panel::*;
pub use ready::on_job;

/// Label of the recording panel; the frontend picks the panel view from it.
pub const RECORDING_WINDOW: &str = "recording";

/// Sent to every window when a recording starts or stops.
pub const RECORDING_STATE_EVENT: &str = "recording-state";

/// Sent to the panel about 20 times a second per track.
pub const RECORDING_LEVEL_EVENT: &str = "recording-level";

/// Sent to every window for a warning or a device change during the recording.
pub const RECORDING_NOTICE_EVENT: &str = "recording-notice";

/// Sent to the main window when starting or stopping from the menu bar item or the global
/// shortcut failed. The payload is the error code.
pub const RECORDING_ERROR_EVENT: &str = "recording-error";

/// Sent to the panel when the recording stopped by itself (see [`stop_after_failure`]).
pub const RECORDING_FAILED_EVENT: &str = "recording-failed";

/// Error codes of this module, on top of the capture codes
/// (`trama_core::capture::error_code`). The interface translates them.
pub mod error_code {
    /// A recording is already running or starting.
    pub const ALREADY_RECORDING: &str = "already_recording";
    /// No recording is running.
    pub const NOT_RECORDING: &str = "not_recording";
    /// The library could not be read or written.
    pub const STORAGE_FAILED: &str = "storage_failed";
    /// Recording is not available on this system.
    #[cfg(not(any(target_os = "macos", windows)))]
    pub const UNSUPPORTED: &str = "recording_unsupported";
    /// A note without text.
    pub const EMPTY_NOTE: &str = "empty_note";
    /// The recording started, then a capture thread failed before the windows were told:
    /// it was finished at once, and the panel says what was saved.
    pub const STOPPED_AT_START: &str = "stopped_at_start";
}

/// Texts of the shell shown outside the webviews, taken from the catalogs at start.
#[derive(Debug, Clone, Default)]
pub struct Texts {
    pub panel_title: String,
    pub ready_title: String,
    pub ready_body: String,
    pub failed_title: String,
    pub failed_body: String,
}

/// Where the recording stands. Generic only so the decisions on it can be tested with a
/// stand-in for the running recording (see [`Running`]).
enum Phase<A = Box<Active>> {
    Idle,
    /// Opening the streams, possibly waiting for the microphone prompt.
    Starting,
    /// Running. Until `start_recording` has opened the panel and told the windows
    /// ([`Active::announced`]) only `start_recording` may take it.
    Recording(A),
    /// Finishing the files.
    Stopping,
}

/// What the decisions on the [`Phase`] need of a running recording.
trait Running {
    fn meeting_id(&self) -> Id;
    /// The windows were told it runs ([`Active::announced`]).
    fn announced(&self) -> bool;
    fn set_announced(&mut self);
    /// A capture thread failed ([`Recording::failed`]).
    fn failed(&self) -> bool;
}

impl Running for Box<Active> {
    fn meeting_id(&self) -> Id {
        self.meeting_id
    }

    fn announced(&self) -> bool {
        self.announced
    }

    fn set_announced(&mut self) {
        self.announced = true;
    }

    fn failed(&self) -> bool {
        self.recording.failed()
    }
}

/// [`announce`] on the phase, under its lock.
fn announce_in<A: Running>(phase: &mut Phase<A>, meeting_id: Id) -> Option<A> {
    match std::mem::replace(phase, Phase::Stopping) {
        Phase::Recording(active) if active.meeting_id() == meeting_id && active.failed() => {
            Some(active)
        }
        Phase::Recording(mut active) if active.meeting_id() == meeting_id => {
            active.set_announced();
            *phase = Phase::Recording(active);
            None
        }
        // Taken meanwhile by quitting the app.
        other => {
            *phase = other;
            None
        }
    }
}

/// [`take_active`] on the phase, under its lock.
fn take_in<A: Running>(phase: &mut Phase<A>, any: bool) -> Option<A> {
    match std::mem::replace(phase, Phase::Stopping) {
        Phase::Recording(active) if active.announced() || any => Some(active),
        other => {
            *phase = other;
            None
        }
    }
}

/// What a failure of the recording of `meeting_id` finds in the phase, under its lock:
/// the recording, taken (the recorder left stopping), or who else finishes it (see
/// [`stop_after_failure`]).
fn claim_failure<A: Running>(phase: &mut Phase<A>, meeting_id: Id) -> Result<A, &'static str> {
    match std::mem::replace(phase, Phase::Stopping) {
        Phase::Recording(active) if active.meeting_id() == meeting_id && active.announced() => {
            Ok(active)
        }
        other => {
            let left_to = match &other {
                Phase::Starting => "the start",
                Phase::Recording(active) if active.meeting_id() == meeting_id => "the start",
                Phase::Stopping => "the stop",
                Phase::Idle | Phase::Recording(_) => "no one",
            };
            *phase = other;
            Err(left_to)
        }
    }
}

/// What the menu bar item or the shortcut does: start (`false`), stop (`true`), or
/// nothing while a recording starts, is not announced yet, or stops.
fn toggle_stops<A: Running>(phase: &Phase<A>) -> Option<bool> {
    match phase {
        Phase::Idle => Some(false),
        Phase::Recording(active) if active.announced() => Some(true),
        Phase::Starting | Phase::Recording(_) | Phase::Stopping => None,
    }
}

/// Leaves `Starting` for `Idle`; any other phase is left as it is.
fn leave_starting<A>(phase: &mut Phase<A>) {
    if matches!(phase, Phase::Starting) {
        *phase = Phase::Idle;
    }
}

struct Active {
    recording: Recording,
    backend: Arc<dyn CaptureBackend>,
    meeting_id: Id,
    started_at: Timestamp,
    /// The windows were told it runs (see [`announce`]). Before that, a stop or a failure
    /// that took it could tell them it stopped before they hear it started: they would
    /// then show a recording that is over (#199).
    announced: bool,
}

impl Active {
    /// Time since the recording started, on the capture clock, so notes line up with the
    /// audio.
    fn elapsed_ms(&self) -> u64 {
        self.backend
            .now_ns()
            .saturating_sub(self.recording.start_ns())
            / 1_000_000
    }

    fn status(&self) -> RecordingStatus {
        RecordingStatus {
            meeting_id: self.meeting_id.to_string(),
            started_at: self.started_at,
            elapsed_ms: self.elapsed_ms(),
        }
    }
}

/// The recording and the meetings waiting for their notification.
///
/// Lock order: the library (`Core::library`) first, then `phase`, then `failure`;
/// `deleted_note` only after the library or alone. No path locks the library while it
/// holds `phase`, `failure` or `deleted_note`, nor `phase` while it holds `failure` or
/// `deleted_note`: the note commands lock the library and then read the phase; the
/// start, the stop and a failure take the phase and release it before `finish` locks
/// the library.
pub struct Recorder {
    phase: Mutex<Phase>,
    /// Meetings stopped while the app was open whose notification is still due.
    awaiting: Mutex<HashSet<Id>>,
    /// In the interface language, which can change while the app runs.
    texts: Mutex<Texts>,
    /// The last recording that stopped by itself, until the panel is closed or another
    /// recording starts: for a panel that was still loading when it was told.
    failure: Mutex<Option<FailedPayload>>,
    /// The last note deleted in the recording window, for its *Undo*. Only a note of the
    /// meeting being recorded comes back: the stop makes the deletion final.
    deleted_note: Mutex<Option<RecordingNote>>,
}

impl Default for Recorder {
    fn default() -> Self {
        Self {
            phase: Mutex::new(Phase::Idle),
            awaiting: Mutex::new(HashSet::new()),
            texts: Mutex::new(Texts::default()),
            failure: Mutex::new(None),
            deleted_note: Mutex::new(None),
        }
    }
}

impl Recorder {
    /// Sets the texts in the interface language.
    pub fn set_texts(&self, texts: Texts) {
        *self.texts.lock().unwrap_or_else(PoisonError::into_inner) = texts;
    }

    /// No recording is starting, running or stopping.
    pub fn is_idle(&self) -> bool {
        matches!(*self.phase(), Phase::Idle)
    }

    fn texts(&self) -> Texts {
        self.texts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn phase(&self) -> MutexGuard<'_, Phase> {
        self.phase.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn awaiting(&self) -> MutexGuard<'_, HashSet<Id>> {
        self.awaiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn failure(&self) -> MutexGuard<'_, Option<FailedPayload>> {
        self.failure.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn deleted_note(&self) -> MutexGuard<'_, Option<RecordingNote>> {
        self.deleted_note
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

/// Leaves `Starting` for `Idle` when `start_recording` ends without a recording, on every
/// path, a panic included: the recorder never stays starting, and a failure never waits
/// for a start that will not come.
struct LeaveStarting<'a>(&'a Recorder);

impl Drop for LeaveStarting<'_> {
    fn drop(&mut self) {
        leave_starting(&mut self.0.phase());
    }
}

/// Announces the recording of `start_recording` ([`announce`]) even when it leaves before
/// doing so, by a panic in `open_panel` or `emit_state`: otherwise nothing could stop the
/// recording until the app quits. If a capture thread failed, the recording is finished
/// as after a failure.
struct Announcing<R: Runtime> {
    app: AppHandle<R>,
    /// Taken once announced.
    meeting_id: Option<Id>,
}

impl<R: Runtime> Announcing<R> {
    /// Announces it now: the recording, taken, if a capture thread already failed.
    fn now(mut self) -> Option<Box<Active>> {
        let meeting_id = self.meeting_id.take()?;
        announce(&self.app.state::<Recorder>(), meeting_id)
    }
}

impl<R: Runtime> Drop for Announcing<R> {
    fn drop(&mut self) {
        let Some(meeting_id) = self.meeting_id.take() else {
            return;
        };
        trama_core::diagnostic!("WARN", "meeting {meeting_id}: announced on the way out");
        if let Some(active) = announce(&self.app.state::<Recorder>(), meeting_id) {
            let app = self.app.clone();
            tauri::async_runtime::spawn(async move {
                end_after_failure(
                    &app,
                    active,
                    trama_core::capture::error_code::CAPTURE_FAILED,
                )
                .await;
            });
        }
    }
}

/// A storage error of the recording: `storage_failed`, which the panel and the meeting page
/// translate; its kind goes to the log.
fn storage_error(err: StorageError) -> CommandError {
    trama_core::diagnostic!("WARN", "recording: storage error: {}", err.code());
    CommandError::new(error_code::STORAGE_FAILED)
}

fn capture_error(err: &CaptureError) -> CommandError {
    trama_core::diagnostic!("WARN", "capture failed: {}", err.code);
    CommandError::new(err.code)
}

#[cfg(target_os = "macos")]
fn backend() -> CommandResult<Arc<dyn CaptureBackend>> {
    Ok(Arc::new(trama_core::capture::macos::MacBackend::new()))
}

#[cfg(windows)]
fn backend() -> CommandResult<Arc<dyn CaptureBackend>> {
    Ok(Arc::new(trama_core::capture::windows::WindowsBackend::new()))
}

#[cfg(not(any(target_os = "macos", windows)))]
fn backend() -> CommandResult<Arc<dyn CaptureBackend>> {
    Err(CommandError::new(error_code::UNSUPPORTED))
}

fn emit_state<R: Runtime>(app: &AppHandle<R>, payload: RecordingStatePayload) {
    crate::activity::set_recording(app, payload.recording.is_some());
    if app.emit(RECORDING_STATE_EVENT, payload).is_err() {
        trama_core::diagnostic!("WARN", "cannot send the recording state");
    }
}

/// Starts recording a new meeting and opens the panel. Returns once both tracks are
/// recording; the first time it waits for the user to answer the microphone prompt.
///
/// If a capture thread failed before the windows were told the recording runs, it is
/// finished here as [`stop_after_failure`] would, and the start fails with
/// `stopped_at_start`: the panel says what was saved. A failure inside
/// `Recording::start` fails the start like any other start error (nothing is kept).
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn start_recording<R: Runtime>(app: AppHandle<R>) -> CommandResult<RecordingStatus> {
    let recorder = app.state::<Recorder>();
    {
        let mut phase = recorder.phase();
        if !matches!(*phase, Phase::Idle) {
            return Err(CommandError::new(error_code::ALREADY_RECORDING));
        }
        *phase = Phase::Starting;
        // The panel no longer reports the last recording's failure.
        *recorder.failure() = None;
    }
    let _starting = LeaveStarting(recorder.inner());
    let active = start(&app).await?;
    let status = active.status();
    let meeting_id = active.meeting_id;
    // In place for `recording_status` (the panel opening below asks for it), but neither a
    // stop nor a failure takes it before it is announced.
    *recorder.phase() = Phase::Recording(Box::new(active));
    let announcing = Announcing {
        app: app.clone(),
        meeting_id: Some(meeting_id),
    };
    if open_panel(&app).is_err() {
        // The recording goes on; the main window still shows it and can stop it.
        trama_core::diagnostic!("WARN", "cannot open the recording panel");
    }
    emit_state(
        &app,
        RecordingStatePayload {
            recording: Some(status.clone()),
            stopped_meeting_id: None,
        },
    );
    if let Some(active) = announcing.now() {
        end_after_failure(
            &app,
            active,
            trama_core::capture::error_code::CAPTURE_FAILED,
        )
        .await;
        return Err(CommandError::new(error_code::STOPPED_AT_START));
    }
    Ok(status)
}

/// Marks the recording of `meeting_id` announced: from now on a stop or a failure may take
/// it. If a capture thread already failed, takes it instead, leaving the recorder
/// stopping, for the caller to finish.
///
/// No failure is lost: the failed flag is set before [`CaptureEvent::Failed`] is sent, and
/// both this check and [`stop_after_failure`] look at the phase under its lock. A failure
/// whose `stop_after_failure` found the recording not announced yet (or still starting)
/// had set the flag before that look, so before this one, which sees it; one that looks
/// after this one finds the recording announced and takes it.
fn announce(recorder: &Recorder, meeting_id: Id) -> Option<Box<Active>> {
    announce_in(&mut recorder.phase(), meeting_id)
}

async fn start<R: Runtime>(app: &AppHandle<R>) -> CommandResult<Active> {
    let backend = backend()?;
    // Without a library (it could not be opened at start) there is nowhere to record.
    let core = app
        .try_state::<Core>()
        .ok_or_else(|| CommandError::new(error_code::STORAGE_FAILED))?;
    let (meeting_id, started_at, root) = {
        let mut library = lock(&core.library);
        let language = library.meeting_language().map_err(storage_error)?;
        let started_at = library.now();
        let meeting = library
            .create_meeting(&language, started_at)
            .map_err(storage_error)?;
        (meeting.id, started_at, library.root().to_path_buf())
    };
    let observer = Arc::new(Forwarder {
        app: app.clone(),
        meeting_id,
    });
    let options = RecordingOptions::new(root, meeting_id);
    let opened = {
        let backend = Arc::clone(&backend);
        tauri::async_runtime::spawn_blocking(move || Recording::start(backend, options, observer))
            .await
    };
    let recording = match opened {
        Ok(Ok(recording)) => recording,
        failed => {
            // Nothing was recorded: leave no empty meeting behind.
            if let Err(err) = lock(&core.library).discard_meeting(meeting_id) {
                trama_core::diagnostic!(
                    "WARN",
                    "cannot remove the meeting that did not record: {}",
                    err.code()
                );
            }
            return Err(match failed {
                Ok(Err(err)) => capture_error(&err),
                _ => CommandError::new(trama_core::capture::error_code::INTERNAL),
            });
        }
    };
    if let Err(err) = recording.register_tracks(&mut lock(&core.library)) {
        // Without its tracks the meeting cannot be transcribed: stop at once.
        let code = storage_error(err);
        let _ = recording.stop();
        if let Err(err) = lock(&core.library).set_meeting_failed(meeting_id, code.code()) {
            trama_core::diagnostic!(
                "WARN",
                "cannot mark meeting {meeting_id} as failed: {}",
                err.code()
            );
        }
        return Err(code);
    }
    Ok(Active {
        recording,
        backend,
        meeting_id,
        started_at,
        announced: false,
    })
}

/// Takes the running recording, leaving the recorder stopping. One not announced yet
/// (see [`announce`]) is taken only when the app quits (`any`).
fn take_active(recorder: &Recorder, any: bool) -> CommandResult<Box<Active>> {
    take_in(&mut recorder.phase(), any).ok_or_else(|| CommandError::new(error_code::NOT_RECORDING))
}

/// Stores the outcome of a stopped recording and queues its transcription. If that cannot
/// be stored, the meeting is marked failed, with its duration, so it is not left
/// `recording` with no recording: it keeps its audio, which its page offers to transcribe
/// again.
fn finish(core: &Core, meeting_id: Id, stopped: Result<u64, CaptureError>) -> CommandResult<()> {
    match stopped {
        Ok(duration_ms) => {
            let duration = i64::try_from(duration_ms).unwrap_or(i64::MAX);
            if let Err(err) = core.runner.finish_recording(meeting_id, duration) {
                let code = storage_error(err);
                let failed = lock(&core.library).transaction(|library| {
                    library.set_meeting_status(
                        meeting_id,
                        MeetingStatus::Failed,
                        Some(duration),
                    )?;
                    library.set_meeting_failed(meeting_id, code.code())
                });
                if let Err(err) = failed {
                    trama_core::diagnostic!(
                        "WARN",
                        "cannot mark meeting {meeting_id} as failed: {}",
                        err.code()
                    );
                }
                return Err(code);
            }
            Ok(())
        }
        Err(err) => {
            let code = capture_error(&err);
            lock(&core.library)
                .set_meeting_failed(meeting_id, code.code())
                .map_err(storage_error)?;
            Err(code)
        }
    }
}

/// Stops the recording, closes the panel and queues the transcription. Returns the id of
/// the meeting, to open its page.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn stop_recording<R: Runtime>(app: AppHandle<R>) -> CommandResult<String> {
    let active = take_active(&app.state::<Recorder>(), false)?;
    let meeting_id = active.meeting_id;
    let stopped = tauri::async_runtime::spawn_blocking(move || {
        active.recording.stop().map(|summary| summary.duration_ms)
    })
    .await
    .unwrap_or_else(|_| {
        Err(CaptureError::new(
            trama_core::capture::error_code::INTERNAL,
            "the stop panicked",
        ))
    });
    let result = finish(&app.state::<Core>(), meeting_id, stopped);
    let recorder = app.state::<Recorder>();
    *recorder.phase() = Phase::Idle;
    if result.is_ok() {
        recorder.awaiting().insert(meeting_id);
    }
    close_panel(&app);
    emit_state(
        &app,
        RecordingStatePayload {
            recording: None,
            stopped_meeting_id: Some(meeting_id.to_string()),
        },
    );
    result.map(|()| meeting_id.to_string())
}

/// The recording stopped by itself: a capture thread failed ([`CaptureEvent::Failed`]),
/// both streams are closed and nothing more is written (#199, B23). Takes the recording
/// and finishes it ([`end_after_failure`]).
///
/// Called from a capture thread; does not wait. Leaves the recording where someone else
/// finishes it, with a diagnostic line: not announced yet (or still starting), to
/// `start_recording` (see [`announce`]); already stopping, to that stop, which keeps the
/// audio the same way; idle or another recording, to no one, as it already ended.
fn stop_after_failure<R: Runtime>(app: &AppHandle<R>, meeting_id: Id, code: &'static str) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let taken = claim_failure(&mut app.state::<Recorder>().phase(), meeting_id);
        match taken {
            Ok(active) => end_after_failure(&app, active, code).await,
            Err(left_to) => {
                trama_core::diagnostic!("INFO", "meeting {meeting_id}: {code} left to {left_to}")
            }
        }
    });
}

/// Finishes a recording that stopped by itself, taken from the recorder (left stopping),
/// as a stop does: the files are completed, the meeting saved and its transcription
/// queued, with the audio written until then; if that cannot be stored the meeting is
/// marked failed and keeps its audio ([`finish`]). The panel stays open, shown again if
/// hidden, and says what happened and what was saved, until the user closes it
/// ([`close_recording_panel`]); a panel still loading reads it ([`recording_failure`]).
async fn end_after_failure<R: Runtime>(
    app: &AppHandle<R>,
    active: Box<Active>,
    code: &'static str,
) {
    let meeting_id = active.meeting_id;
    let elapsed_ms = active.elapsed_ms();
    let stopped = tauri::async_runtime::spawn_blocking(move || {
        active.recording.stop().map(|summary| summary.duration_ms)
    })
    .await
    .unwrap_or_else(|_| {
        Err(CaptureError::new(
            trama_core::capture::error_code::INTERNAL,
            "the stop panicked",
        ))
    });
    let result = finish(&app.state::<Core>(), meeting_id, stopped);
    let payload = FailedPayload {
        meeting_id: meeting_id.to_string(),
        code,
        elapsed_ms,
        transcribing: result.is_ok(),
    };
    let recorder = app.state::<Recorder>();
    *recorder.failure() = Some(payload.clone());
    *recorder.phase() = Phase::Idle;
    if result.is_ok() {
        recorder.awaiting().insert(meeting_id);
    }
    if open_panel(app).is_err() {
        trama_core::diagnostic!("WARN", "cannot show the recording panel");
    }
    // Before the state, which the panel would otherwise show as a recording at zero.
    if app
        .emit_to(RECORDING_WINDOW, RECORDING_FAILED_EVENT, payload)
        .is_err()
    {
        trama_core::diagnostic!("WARN", "cannot send the recording failure");
    }
    emit_state(
        app,
        RecordingStatePayload {
            recording: None,
            stopped_meeting_id: Some(meeting_id.to_string()),
        },
    );
}

/// The last recording that stopped by itself, while its panel is open: for a panel that
/// was still loading when [`RECORDING_FAILED_EVENT`] was sent.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub fn recording_failure(recorder: State<'_, Recorder>) -> Option<FailedPayload> {
    recorder.failure().clone()
}

/// Closes the panel left open by a recording that stopped by itself. Refused while a
/// recording starts, runs or stops.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub fn close_recording_panel<R: Runtime>(
    app: AppHandle<R>,
    recorder: State<'_, Recorder>,
) -> CommandResult<()> {
    if !recorder.is_idle() {
        return Err(CommandError::new(error_code::ALREADY_RECORDING));
    }
    *recorder.failure() = None;
    close_panel(&app);
    Ok(())
}

/// Starts or stops recording from the menu bar item or the global shortcut, with or
/// without the main window. A failure brings the main window up, which explains it; a
/// press while the recording is starting or stopping does nothing.
pub fn toggle<R: Runtime>(app: &AppHandle<R>) {
    let Some(recording) = toggle_stops(&*app.state::<Recorder>().phase()) else {
        return;
    };
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let result = if recording {
            stop_recording(app.clone()).await.map(drop)
        } else {
            start_recording(app.clone()).await.map(drop)
        };
        match result {
            Ok(()) => {}
            // Started or stopped meanwhile from elsewhere: nothing to tell.
            Err(code)
                if code == error_code::ALREADY_RECORDING || code == error_code::NOT_RECORDING => {}
            Err(code) => {
                crate::background::show_main(&app);
                if app
                    .emit_to(crate::background::MAIN_WINDOW, RECORDING_ERROR_EVENT, code)
                    .is_err()
                {
                    trama_core::diagnostic!("WARN", "cannot report the recording error");
                }
            }
        }
    });
}

/// Stops and keeps a running recording when the app quits. Its transcription runs at the
/// next start.
pub fn stop_on_exit<R: Runtime>(app: &AppHandle<R>) {
    let (Some(recorder), Some(core)) = (app.try_state::<Recorder>(), app.try_state::<Core>())
    else {
        return;
    };
    let Ok(active) = take_active(&recorder, true) else {
        return;
    };
    let meeting_id = active.meeting_id;
    let stopped = active.recording.stop().map(|summary| summary.duration_ms);
    if let Err(code) = finish(&core, meeting_id, stopped) {
        trama_core::diagnostic!("WARN", "the recording stopped by quitting failed: {code}");
    }
    *recorder.phase() = Phase::Idle;
}

/// The running recording, if any: for a window that opens while recording.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub fn recording_status(recorder: State<'_, Recorder>) -> Option<RecordingStatus> {
    match &*recorder.phase() {
        Phase::Recording(active) => Some(active.status()),
        _ => None,
    }
}
