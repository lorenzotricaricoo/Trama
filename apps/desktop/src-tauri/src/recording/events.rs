//! What the recording sends to the windows: the payloads of its events and replies, and
//! the observer that forwards the capture's levels and events.

use serde::Serialize;
use tauri::{AppHandle, Emitter, Runtime};
use trama_core::capture::{CaptureEvent, CaptureObserver, Level};
use trama_core::storage::{Id, RecordingNote, Timestamp};

use super::{RECORDING_LEVEL_EVENT, RECORDING_NOTICE_EVENT, RECORDING_WINDOW, stop_after_failure};
// For the links of the docs.
#[cfg(doc)]
use super::{RECORDING_FAILED_EVENT, RECORDING_STATE_EVENT};

/// A running recording as the frontend sees it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct RecordingStatus {
    pub meeting_id: String,
    pub started_at: Timestamp,
    /// Time recorded so far, for the timer.
    pub elapsed_ms: u64,
}

/// Payload of [`RECORDING_STATE_EVENT`].
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct RecordingStatePayload {
    /// The running recording; `None` once it stopped.
    pub recording: Option<RecordingStatus>,
    /// The meeting that was just stopped.
    pub stopped_meeting_id: Option<String>,
}

/// Payload of [`RECORDING_LEVEL_EVENT`].
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct LevelPayload {
    /// `microphone` (the user) or `system` (the others).
    #[cfg_attr(test, specta(type = crate::bindings::unions::TrackSource))]
    pub source: &'static str,
    pub peak_db: f32,
    pub rms_db: f32,
}

/// Payload of [`RECORDING_NOTICE_EVENT`].
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct NoticePayload {
    #[cfg_attr(test, specta(type = crate::bindings::unions::TrackSource))]
    pub source: &'static str,
    /// `started` (first audio), `device_changed`, `interrupted` or `problem`.
    #[cfg_attr(test, specta(type = crate::bindings::unions::NoticeKind))]
    pub kind: &'static str,
    /// Capture error code for `interrupted` and `problem`.
    pub code: Option<&'static str>,
}

/// Payload of [`RECORDING_FAILED_EVENT`].
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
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
#[cfg_attr(test, derive(specta::Type))]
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
pub(super) struct Forwarder<R: Runtime> {
    pub(super) meeting_id: Id,
    pub(super) app: AppHandle<R>,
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
}
