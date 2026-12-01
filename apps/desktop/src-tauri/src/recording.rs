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

use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde::Serialize;
use tauri::{
    AppHandle, Emitter, LogicalSize, Manager, Runtime, State, WebviewUrl, WebviewWindowBuilder,
};
use tauri_plugin_notification::NotificationExt;
use trama_core::capture::{
    CaptureBackend, CaptureError, CaptureEvent, CaptureObserver, Level, Recording, RecordingOptions,
};
use trama_core::jobs::lock;
use trama_core::storage::{
    Id, Job, JobKind, JobState, MeetingStatus, RecordingNote, StorageError, Timestamp,
};

use crate::jobs::Core;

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
    #[cfg(not(target_os = "macos"))]
    pub const UNSUPPORTED: &str = "recording_unsupported";
    /// A note without text.
    pub const EMPTY_NOTE: &str = "empty_note";
    /// The recording started, then a capture thread failed before the windows were told:
    /// it was finished at once, and the panel says what was saved.
    pub const STOPPED_AT_START: &str = "stopped_at_start";
}

/// Size of the panel, in logical pixels.
const PANEL_SIZE: (f64, f64) = (360.0, 380.0);

/// Size of the panel reduced to a pill.
const PILL_SIZE: (f64, f64) = (220.0, 52.0);

/// Distance of the panel from the top right corner of the screen.
const PANEL_MARGIN: f64 = 16.0;

/// Longest note, in characters.
const MAX_NOTE_CHARS: usize = 2000;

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
pub struct Recorder {
    phase: Mutex<Phase>,
    /// Meetings stopped while the app was open whose notification is still due.
    awaiting: Mutex<HashSet<Id>>,
    /// In the interface language, which can change while the app runs.
    texts: Mutex<Texts>,
    /// The last recording that stopped by itself, until the panel is closed or another
    /// recording starts: for a panel that was still loading when it was told.
    failure: Mutex<Option<FailedPayload>>,
}

impl Default for Recorder {
    fn default() -> Self {
        Self {
            phase: Mutex::new(Phase::Idle),
            awaiting: Mutex::new(HashSet::new()),
            texts: Mutex::new(Texts::default()),
            failure: Mutex::new(None),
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

/// A running recording as the frontend sees it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RecordingStatus {
    pub meeting_id: String,
    pub started_at: Timestamp,
    /// Time recorded so far, for the timer.
    pub elapsed_ms: u64,
}

/// Payload of [`RECORDING_STATE_EVENT`].
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RecordingStatePayload {
    /// The running recording; `None` once it stopped.
    pub recording: Option<RecordingStatus>,
    /// The meeting that was just stopped.
    pub stopped_meeting_id: Option<String>,
}

/// Payload of [`RECORDING_LEVEL_EVENT`].
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LevelPayload {
    /// `microphone` (the user) or `system` (the others).
    pub source: &'static str,
    pub peak_db: f32,
    pub rms_db: f32,
}

/// Payload of [`RECORDING_NOTICE_EVENT`].
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NoticePayload {
    pub source: &'static str,
    /// `started` (first audio), `device_changed`, `interrupted` or `problem`.
    pub kind: &'static str,
    /// Capture error code for `interrupted` and `problem`.
    pub code: Option<&'static str>,
}

/// Payload of [`RECORDING_FAILED_EVENT`].
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FailedPayload {
    pub meeting_id: String,
    /// Why it stopped: a capture code (`capture_failed`).
    pub code: &'static str,
    /// Time recorded when it stopped.
    pub elapsed_ms: u64,
    /// The meeting was saved and its transcription queued, as after a stop. Otherwise
    /// its audio is kept and the meeting page offers to transcribe it.
    pub transcribing: bool,
}

/// A note taken while recording.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RecordingNotePayload {
    pub id: String,
    pub meeting_id: String,
    pub at_ms: i64,
    pub text: String,
}

impl From<&RecordingNote> for RecordingNotePayload {
    fn from(note: &RecordingNote) -> Self {
        Self {
            id: note.id.to_string(),
            meeting_id: note.meeting_id.to_string(),
            at_ms: note.at_ms,
            text: note.text.clone(),
        }
    }
}

impl NoticePayload {
    fn from_event(event: &CaptureEvent) -> Option<Self> {
        let (source, kind, code) = match event {
            CaptureEvent::DeviceOpened { .. } => return None,
            CaptureEvent::TrackStarted { source, .. } => (source, "started", None),
            CaptureEvent::DeviceChanged { source, .. } => (source, "device_changed", None),
            CaptureEvent::TrackInterrupted { source, code, .. } => {
                (source, "interrupted", Some(*code))
            }
            CaptureEvent::TrackProblem { source, code, .. } => (source, "problem", Some(*code)),
            // Not a warning: the recording stops, see `stop_after_failure`.
            CaptureEvent::Failed { .. } => return None,
        };
        Some(Self {
            source: source.as_str(),
            kind,
            code,
        })
    }
}

/// Forwards levels and events to the windows. Called from the capture threads: emitting
/// only queues a message for the webview.
struct Forwarder<R: Runtime> {
    meeting_id: Id,
    app: AppHandle<R>,
}

impl<R: Runtime> CaptureObserver for Forwarder<R> {
    fn level(&self, level: Level) {
        let payload = LevelPayload {
            source: level.source.as_str(),
            peak_db: level.peak_dbfs(),
            rms_db: level.rms_dbfs(),
        };
        // The panel may be closing; a lost level is harmless.
        let _ = self
            .app
            .emit_to(RECORDING_WINDOW, RECORDING_LEVEL_EVENT, payload);
    }

    fn event(&self, event: CaptureEvent) {
        if let CaptureEvent::TrackInterrupted { source, code, .. }
        | CaptureEvent::TrackProblem { source, code, .. }
        | CaptureEvent::Failed { source, code, .. } = &event
        {
            trama_core::diagnostic!(
                "WARN",
                "meeting {} track {}: {code}",
                self.meeting_id,
                source.as_str()
            );
        }
        if let CaptureEvent::Failed { code, .. } = &event {
            stop_after_failure(&self.app, self.meeting_id, code);
        }
        if let Some(payload) = NoticePayload::from_event(&event)
            && self.app.emit(RECORDING_NOTICE_EVENT, payload).is_err()
        {
            trama_core::diagnostic!("WARN", "cannot send a recording notice");
        }
    }
}

fn storage_error(err: StorageError) -> String {
    trama_core::diagnostic!("WARN", "recording: storage error: {}", err.code());
    error_code::STORAGE_FAILED.to_owned()
}

fn capture_error(err: &CaptureError) -> String {
    trama_core::diagnostic!("WARN", "capture failed: {}", err.code);
    err.code.to_owned()
}

#[cfg(target_os = "macos")]
fn backend() -> Result<Arc<dyn CaptureBackend>, String> {
    Ok(Arc::new(trama_core::capture::macos::MacBackend::new()))
}

#[cfg(not(target_os = "macos"))]
fn backend() -> Result<Arc<dyn CaptureBackend>, String> {
    Err(error_code::UNSUPPORTED.to_owned())
}

/// Opens the panel at the top right of the main screen, or shows it again.
fn open_panel<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    if let Some(window) = app.get_webview_window(RECORDING_WINDOW) {
        window.show()?;
        return window.set_focus();
    }
    let title = app.state::<Recorder>().texts().panel_title;
    let mut builder =
        WebviewWindowBuilder::new(app, RECORDING_WINDOW, WebviewUrl::App("index.html".into()))
            .title(&title)
            .inner_size(PANEL_SIZE.0, PANEL_SIZE.1)
            .resizable(false)
            .maximizable(false)
            .minimizable(false)
            .decorations(false)
            .transparent(true)
            .shadow(true)
            .always_on_top(true)
            .visible_on_all_workspaces(true)
            .skip_taskbar(true)
            // Hidden from screen sharing and screenshots where the system honors it.
            .content_protected(true);
    if let Some(monitor) = app.primary_monitor()? {
        let scale = monitor.scale_factor();
        let area = monitor.work_area();
        let right = f64::from(area.position.x) / scale + f64::from(area.size.width) / scale;
        let top = f64::from(area.position.y) / scale;
        builder = builder.position(right - PANEL_SIZE.0 - PANEL_MARGIN, top + PANEL_MARGIN);
    }
    #[cfg(target_os = "macos")]
    {
        use tauri::window::{Effect, EffectState, EffectsBuilder};
        builder = builder.effects(
            EffectsBuilder::new()
                .effect(Effect::HudWindow)
                .state(EffectState::Active)
                .radius(16.0)
                .build(),
        );
    }
    builder.build()?;
    Ok(())
}

/// Closes the panel without asking (it only hides when the user closes it).
fn close_panel<R: Runtime>(app: &AppHandle<R>) {
    if let Some(window) = app.get_webview_window(RECORDING_WINDOW)
        && window.destroy().is_err()
    {
        trama_core::diagnostic!("WARN", "cannot close the recording panel");
    }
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
pub async fn start_recording<R: Runtime>(app: AppHandle<R>) -> Result<RecordingStatus, String> {
    let recorder = app.state::<Recorder>();
    {
        let mut phase = recorder.phase();
        if !matches!(*phase, Phase::Idle) {
            return Err(error_code::ALREADY_RECORDING.to_owned());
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
        return Err(error_code::STOPPED_AT_START.to_owned());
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

async fn start<R: Runtime>(app: &AppHandle<R>) -> Result<Active, String> {
    let backend = backend()?;
    // Without a library (it could not be opened at start) there is nowhere to record.
    let core = app
        .try_state::<Core>()
        .ok_or_else(|| error_code::STORAGE_FAILED.to_owned())?;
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
                _ => trama_core::capture::error_code::INTERNAL.to_owned(),
            });
        }
    };
    if let Err(err) = recording.register_tracks(&mut lock(&core.library)) {
        // Without its tracks the meeting cannot be transcribed: stop at once.
        let code = storage_error(err);
        let _ = recording.stop();
        if let Err(err) = lock(&core.library).set_meeting_failed(meeting_id, &code) {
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
fn take_active(recorder: &Recorder, any: bool) -> Result<Box<Active>, String> {
    take_in(&mut recorder.phase(), any).ok_or_else(|| error_code::NOT_RECORDING.to_owned())
}

/// Stores the outcome of a stopped recording and queues its transcription. If that cannot
/// be stored, the meeting is marked failed, with its duration, so it is not left
/// `recording` with no recording: it keeps its audio, which its page offers to transcribe
/// again.
fn finish(core: &Core, meeting_id: Id, stopped: Result<u64, CaptureError>) -> Result<(), String> {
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
                    library.set_meeting_failed(meeting_id, &code)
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
                .set_meeting_failed(meeting_id, &code)
                .map_err(storage_error)?;
            Err(code)
        }
    }
}

/// Stops the recording, closes the panel and queues the transcription. Returns the id of
/// the meeting, to open its page.
#[tauri::command]
pub async fn stop_recording<R: Runtime>(app: AppHandle<R>) -> Result<String, String> {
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
pub fn recording_failure(recorder: State<'_, Recorder>) -> Option<FailedPayload> {
    recorder.failure().clone()
}

/// Closes the panel left open by a recording that stopped by itself. Refused while a
/// recording starts, runs or stops.
#[tauri::command]
pub fn close_recording_panel<R: Runtime>(
    app: AppHandle<R>,
    recorder: State<'_, Recorder>,
) -> Result<(), String> {
    if !recorder.is_idle() {
        return Err(error_code::ALREADY_RECORDING.to_owned());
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
pub fn recording_status(recorder: State<'_, Recorder>) -> Option<RecordingStatus> {
    match &*recorder.phase() {
        Phase::Recording(active) => Some(active.status()),
        _ => None,
    }
}

/// Shows the panel again after it was closed.
#[tauri::command]
pub fn show_recording_panel<R: Runtime>(
    app: AppHandle<R>,
    recorder: State<'_, Recorder>,
) -> Result<(), String> {
    if !matches!(*recorder.phase(), Phase::Recording(_)) {
        return Err(error_code::NOT_RECORDING.to_owned());
    }
    open_panel(&app).map_err(|err| err.to_string())
}

/// Shrinks the panel to a pill, or brings it back to its full size. The top right corner
/// stays where it is.
#[tauri::command]
pub fn set_recording_panel_compact<R: Runtime>(
    app: AppHandle<R>,
    compact: bool,
) -> Result<(), String> {
    let Some(window) = app.get_webview_window(RECORDING_WINDOW) else {
        return Ok(());
    };
    let (width, height) = if compact { PILL_SIZE } else { PANEL_SIZE };
    let resize = || -> tauri::Result<()> {
        let scale = window.scale_factor()?;
        let position = window.outer_position()?.to_logical::<f64>(scale);
        let size = window.outer_size()?.to_logical::<f64>(scale);
        window.set_size(LogicalSize::new(width, height))?;
        window.set_position(tauri::LogicalPosition::new(
            position.x + size.width - width,
            position.y,
        ))
    };
    resize().map_err(|err| err.to_string())
}

fn parse_id(id: &str) -> Result<Id, String> {
    Id::parse_str(id).map_err(|_| format!("invalid id {id:?}"))
}

/// A note as typed: trimmed and at most [`MAX_NOTE_CHARS`] long.
fn clean_note(text: &str) -> Result<String, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err(error_code::EMPTY_NOTE.to_owned());
    }
    Ok(text.chars().take(MAX_NOTE_CHARS).collect())
}

/// Adds a note pinned to the current moment of the recording.
#[tauri::command]
pub fn add_recording_note(
    core: State<'_, Core>,
    recorder: State<'_, Recorder>,
    text: String,
) -> Result<RecordingNotePayload, String> {
    let text = clean_note(&text)?;
    let (meeting_id, at_ms) = match &*recorder.phase() {
        Phase::Recording(active) => (active.meeting_id, active.elapsed_ms()),
        _ => return Err(error_code::NOT_RECORDING.to_owned()),
    };
    let at_ms = i64::try_from(at_ms).unwrap_or(i64::MAX);
    let note = lock(&core.library)
        .add_recording_note(meeting_id, at_ms, &text)
        .map_err(storage_error)?;
    Ok((&note).into())
}

/// Changes the text of a note; its moment stays.
#[tauri::command]
pub fn update_recording_note(
    core: State<'_, Core>,
    id: String,
    text: String,
) -> Result<RecordingNotePayload, String> {
    let text = clean_note(&text)?;
    let note = lock(&core.library)
        .update_recording_note(parse_id(&id)?, &text)
        .map_err(storage_error)?;
    Ok((&note).into())
}

/// Deletes a note.
#[tauri::command]
pub fn delete_recording_note(core: State<'_, Core>, id: String) -> Result<(), String> {
    lock(&core.library)
        .delete_recording_note(parse_id(&id)?)
        .map_err(storage_error)
}

/// The notes of a meeting, in order of time.
#[tauri::command]
pub fn recording_notes(
    core: State<'_, Core>,
    meeting_id: String,
) -> Result<Vec<RecordingNotePayload>, String> {
    let notes = lock(&core.library)
        .recording_notes(parse_id(&meeting_id)?)
        .map_err(storage_error)?;
    Ok(notes.iter().map(Into::into).collect())
}

/// What a job change means for a meeting stopped in this session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    /// The summary is done or failed for good: the meeting is ready.
    Ready,
    /// The transcription failed for good.
    Failed,
    /// Cancelled by the user: nothing to tell.
    Dropped,
}

fn outcome(job: &Job) -> Option<Outcome> {
    match (job.kind, job.state) {
        (JobKind::Summarize, JobState::Done | JobState::Failed) => Some(Outcome::Ready),
        (JobKind::Transcribe, JobState::Failed) => Some(Outcome::Failed),
        (JobKind::Transcribe | JobKind::Summarize, JobState::Cancelled) => Some(Outcome::Dropped),
        _ => None,
    }
}

/// Called for every job change: notifies when a meeting stopped in this session is ready
/// or its transcription failed.
pub fn on_job<R: Runtime>(app: &AppHandle<R>, job: &Job) {
    let Some(outcome) = outcome(job) else {
        return;
    };
    let (Some(recorder), Some(meeting_id)) = (app.try_state::<Recorder>(), job.target_id) else {
        return;
    };
    if !recorder.awaiting().remove(&meeting_id) || outcome == Outcome::Dropped {
        return;
    }
    let app = app.clone();
    // Job events may arrive while the runner holds the library: read it from another
    // thread.
    std::thread::spawn(move || {
        let texts = app.state::<Recorder>().texts();
        let (title, body) = match outcome {
            Outcome::Ready => {
                let name = app.try_state::<Core>().and_then(|core| {
                    lock(&core.library)
                        .source(meeting_id)
                        .ok()
                        .map(|source| source.title)
                        .filter(|title| !title.is_empty())
                });
                (
                    texts.ready_title.clone(),
                    name.unwrap_or_else(|| texts.ready_body.clone()),
                )
            }
            _ => (texts.failed_title.clone(), texts.failed_body.clone()),
        };
        if app
            .notification()
            .builder()
            .title(title)
            .body(body)
            .show()
            .is_err()
        {
            trama_core::diagnostic!("WARN", "cannot show the meeting notification");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use trama_core::capture::Source;

    #[test]
    fn payloads_use_the_frontend_names() {
        let status = RecordingStatus {
            meeting_id: "m".into(),
            started_at: 5,
            elapsed_ms: 61_000,
        };
        let json = serde_json::to_value(RecordingStatePayload {
            recording: Some(status),
            stopped_meeting_id: None,
        })
        .unwrap();
        assert_eq!(json["recording"]["meetingId"], "m");
        assert_eq!(json["recording"]["elapsedMs"], 61_000);
        assert!(json["stoppedMeetingId"].is_null());

        let json = serde_json::to_value(LevelPayload {
            source: Source::System.as_str(),
            peak_db: -6.0,
            rms_db: -18.0,
        })
        .unwrap();
        assert_eq!(json["source"], "system");
        assert_eq!(json["rmsDb"], -18.0);
    }

    #[test]
    fn notices_carry_the_capture_codes() {
        let notice = NoticePayload::from_event(&CaptureEvent::TrackProblem {
            source: Source::Microphone,
            code: trama_core::capture::error_code::MICROPHONE_SILENT,
            detail: "no signal".into(),
        })
        .unwrap();
        assert_eq!(notice.source, "microphone");
        assert_eq!(notice.kind, "problem");
        assert_eq!(notice.code, Some("microphone_silent"));
        let started = NoticePayload::from_event(&CaptureEvent::TrackStarted {
            source: Source::System,
            offset_ms: 4_000,
        })
        .unwrap();
        assert_eq!(started.kind, "started");
        assert_eq!(started.code, None);
    }

    /// A stand-in for a running recording.
    #[derive(Debug, PartialEq)]
    struct Fake {
        meeting_id: Id,
        announced: bool,
        failed: bool,
    }

    impl Running for Fake {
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
            self.failed
        }
    }

    fn running(meeting_id: Id, announced: bool, failed: bool) -> Phase<Fake> {
        Phase::Recording(Fake {
            meeting_id,
            announced,
            failed,
        })
    }

    fn is<A>(phase: &Phase<A>, what: &str) -> bool {
        let name = match phase {
            Phase::Idle => "idle",
            Phase::Starting => "starting",
            Phase::Recording(_) => "recording",
            Phase::Stopping => "stopping",
        };
        name == what
    }

    #[test]
    fn a_failure_before_the_announcement_is_left_to_the_start_which_finishes_it() {
        let a = Id::now_v7();
        // While starting, and once in place but not announced: left to the start.
        let mut phase: Phase<Fake> = Phase::Starting;
        assert_eq!(claim_failure(&mut phase, a), Err("the start"));
        assert!(is(&phase, "starting"));
        let mut phase = running(a, false, true);
        assert_eq!(claim_failure(&mut phase, a), Err("the start"));
        assert!(matches!(&phase, Phase::Recording(f) if !f.announced));
        // The start sees the failure and takes it: no one else can take it now.
        let taken = announce_in(&mut phase, a).unwrap();
        assert!(taken.failed && !taken.announced);
        assert!(is(&phase, "stopping"));
        assert_eq!(claim_failure(&mut phase, a), Err("the stop"));
        assert!(take_in(&mut phase, true).is_none());
    }

    #[test]
    fn a_failure_after_the_announcement_takes_the_recording_once() {
        let a = Id::now_v7();
        let mut phase = running(a, false, false);
        assert!(announce_in(&mut phase, a).is_none());
        assert!(matches!(&phase, Phase::Recording(f) if f.announced));
        // Two failures (both tracks): the first takes it, the second finds it stopping.
        let taken = claim_failure(&mut phase, a).unwrap();
        assert_eq!(taken.meeting_id, a);
        assert!(is(&phase, "stopping"));
        assert_eq!(claim_failure(&mut phase, a), Err("the stop"));
        // Nor can the user's stop take it again.
        assert!(take_in(&mut phase, false).is_none());
        assert!(is(&phase, "stopping"));
    }

    #[test]
    fn quitting_before_the_announcement_takes_the_recording() {
        let a = Id::now_v7();
        let mut phase = running(a, false, false);
        let taken = take_in(&mut phase, true).unwrap();
        assert!(!taken.announced);
        // The start then finds it gone and leaves the phase alone.
        assert!(announce_in(&mut phase, a).is_none());
        assert!(is(&phase, "stopping"));
    }

    #[test]
    fn a_stop_is_refused_until_the_recording_is_announced() {
        let a = Id::now_v7();
        let mut phase = running(a, false, false);
        assert!(take_in(&mut phase, false).is_none());
        assert_eq!(toggle_stops(&phase), None);
        assert!(matches!(&phase, Phase::Recording(f) if !f.announced));
        assert!(announce_in(&mut phase, a).is_none());
        assert_eq!(toggle_stops(&phase), Some(true));
        assert!(take_in(&mut phase, false).is_some());
        assert!(is(&phase, "stopping"));
        assert_eq!(toggle_stops(&phase), None);
        assert_eq!(toggle_stops(&Phase::<Fake>::Starting), None);
        assert_eq!(toggle_stops(&Phase::<Fake>::Idle), Some(false));
    }

    #[test]
    fn a_stale_failure_leaves_the_next_recording_alone() {
        let (a, b) = (Id::now_v7(), Id::now_v7());
        // Recording A ended; B is starting, then running: A's late failure is no one's.
        let mut phase: Phase<Fake> = Phase::Idle;
        assert_eq!(claim_failure(&mut phase, a), Err("no one"));
        assert!(is(&phase, "idle"));
        let mut phase = running(b, true, false);
        assert_eq!(claim_failure(&mut phase, a), Err("no one"));
        assert!(matches!(&phase, Phase::Recording(f) if f.meeting_id == b && f.announced));
        // Nor does announcing A touch B.
        let mut phase = running(b, false, true);
        assert!(announce_in(&mut phase, a).is_none());
        assert!(matches!(&phase, Phase::Recording(f) if f.meeting_id == b && !f.announced));
    }

    #[test]
    fn starting_always_ends_and_nothing_else_is_touched() {
        let a = Id::now_v7();
        let mut phase: Phase<Fake> = Phase::Starting;
        leave_starting(&mut phase);
        assert!(is(&phase, "idle"));
        let mut phase = running(a, false, false);
        leave_starting(&mut phase);
        assert!(is(&phase, "recording"));
        let mut phase: Phase<Fake> = Phase::Stopping;
        leave_starting(&mut phase);
        assert!(is(&phase, "stopping"));
    }

    #[test]
    fn a_stop_that_cannot_be_stored_fails_the_meeting_and_keeps_its_audio() {
        let dir = tempfile::tempdir().unwrap();
        let library = Arc::new(Mutex::new(
            trama_core::storage::Library::open(dir.path()).unwrap(),
        ));
        let sink: Arc<dyn trama_core::jobs::EventSink> =
            Arc::new(|_: trama_core::jobs::JobEvent| {});
        let runner = trama_core::jobs::Runner::start(Arc::clone(&library), vec![], sink);
        let core = Core { library, runner };
        let meeting = lock(&core.library).create_meeting("en", 1_000).unwrap().id;
        // The transcription cannot be queued (here its audio is gone): nothing of the stop
        // is stored.
        lock(&core.library).mark_audio_deleted(meeting).unwrap();

        let err = finish(&core, meeting, Ok(61_000)).unwrap_err();
        assert_eq!(err, error_code::STORAGE_FAILED);
        // Not left `recording` with no recording: failed, with its code.
        let stored = lock(&core.library).meeting(meeting).unwrap();
        assert_eq!(stored.status, MeetingStatus::Failed);
        assert_eq!(
            stored.error_code.as_deref(),
            Some(error_code::STORAGE_FAILED)
        );
        assert_eq!(stored.duration_ms, Some(61_000));
        core.runner.stop();
    }

    #[test]
    fn a_failure_is_not_a_notice_and_carries_its_code() {
        let failed = CaptureEvent::Failed {
            source: Source::Microphone,
            code: trama_core::capture::error_code::CAPTURE_FAILED,
            detail: "the writer thread panicked".into(),
        };
        assert_eq!(NoticePayload::from_event(&failed), None);
        let json = serde_json::to_value(FailedPayload {
            meeting_id: "m".into(),
            code: trama_core::capture::error_code::CAPTURE_FAILED,
            elapsed_ms: 754_000,
            transcribing: true,
        })
        .unwrap();
        assert_eq!(json["meetingId"], "m");
        assert_eq!(json["code"], "capture_failed");
        assert_eq!(json["elapsedMs"], 754_000);
        assert_eq!(json["transcribing"], true);
    }

    #[test]
    fn notes_are_trimmed_and_never_empty() {
        assert_eq!(clean_note("  ok \n").unwrap(), "ok");
        assert_eq!(clean_note(" \n ").unwrap_err(), error_code::EMPTY_NOTE);
        assert_eq!(
            clean_note(&"a".repeat(MAX_NOTE_CHARS + 5))
                .unwrap()
                .chars()
                .count(),
            MAX_NOTE_CHARS
        );
    }

    fn job(kind: JobKind, state: JobState) -> Job {
        Job {
            id: Id::now_v7(),
            kind,
            target_id: Some(Id::now_v7()),
            state,
            attempts: 1,
            max_attempts: 5,
            run_after: 0,
            error_code: None,
            error_detail: None,
            created_at: 0,
            updated_at: 0,
            finished_at: None,
        }
    }

    #[test]
    fn the_meeting_is_ready_when_the_summary_ends() {
        use JobKind::{Summarize, Transcribe};
        use JobState::{Cancelled, Done, Failed, Queued, Running};
        assert_eq!(outcome(&job(Summarize, Done)), Some(Outcome::Ready));
        // A failed summary leaves the transcript: the meeting is ready all the same.
        assert_eq!(outcome(&job(Summarize, Failed)), Some(Outcome::Ready));
        assert_eq!(outcome(&job(Transcribe, Failed)), Some(Outcome::Failed));
        assert_eq!(outcome(&job(Transcribe, Cancelled)), Some(Outcome::Dropped));
        // The transcription done only queues the summary.
        assert_eq!(outcome(&job(Transcribe, Done)), None);
        assert_eq!(outcome(&job(Transcribe, Queued)), None);
        assert_eq!(outcome(&job(Summarize, Running)), None);
    }
}
