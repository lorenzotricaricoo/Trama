//! Capture on real Windows devices. Ignored by default: they need audio hardware that CI
//! does not have. Run them by hand with
//! `cargo test -p trama-core --test capture_windows -- --ignored --test-threads 1`, and
//! see `docs/development/audio-capture.md` for the full manual checklist.
//!
//! They record a few seconds of the real microphone and of whatever the computer plays,
//! into a temporary folder deleted at the end, and check only numbers.

#![cfg(windows)]

use std::sync::Arc;
use std::time::Duration;

use trama_core::capture::windows::WindowsBackend;
use trama_core::capture::*;

#[test]
#[ignore = "needs real audio devices"]
fn lists_the_default_devices() {
    let backend = WindowsBackend::new();
    let output = backend.default_device(Source::System).unwrap();
    assert!(output.is_some_and(|d| d.id.starts_with("wasapi:")));
    let input = backend.default_device(Source::Microphone).unwrap().unwrap();
    let devices = backend.input_devices().unwrap();
    assert!(devices.iter().any(|d| d.id == input.id), "{devices:?}");
}

#[test]
#[ignore = "needs a microphone"]
fn reads_the_microphone_permission() {
    let backend = WindowsBackend::new();
    let state = backend.microphone_permission();
    assert!(
        matches!(state, PermissionState::Granted | PermissionState::Denied),
        "{state:?}"
    );
    assert_eq!(backend.request_microphone_permission(), state);
    assert_eq!(
        backend.probe_system_audio_permission(),
        PermissionState::Granted
    );
}

#[test]
#[ignore = "needs a microphone, allowed in the privacy settings, and an output device"]
fn records_both_tracks() {
    let dir = tempfile::tempdir().unwrap();
    let options = RecordingOptions::new(dir.path(), uuid::Uuid::now_v7());
    let recording = Recording::start(
        Arc::new(WindowsBackend::new()),
        options,
        Arc::new(NoObserver),
    )
    .unwrap();
    std::thread::sleep(Duration::from_secs(5));
    let summary = recording.stop().unwrap();
    for track in &summary.tracks {
        // One stream for the whole recording: no stall while nothing plays.
        assert_eq!((track.segments, track.interruptions), (1, 0), "{track:?}");
        assert!(
            track.duration_ms.abs_diff(summary.duration_ms) < 100,
            "{summary:?}"
        );
        // The silence kept playing on the output device makes system audio flow from the
        // start, like the microphone (within a second even on a busy computer), and with no
        // hole: only the start and the last buffers before the stop are padded.
        let first_ms = track.first_audio_ms.unwrap_or(u64::MAX);
        assert!(first_ms < 1_000, "{track:?}");
        let rate = u64::from(track.format.unwrap().sample_rate);
        assert!(
            track.padded_frames <= (first_ms + 500) * rate / 1_000,
            "{track:?}"
        );
        // Both tracks are on one host clock; a device drifts by a few ppm at most. Holes
        // in the stream would show here as thousands of ppm.
        let timeline = Timeline::load(&dir.path().join(&track.timing_path)).unwrap();
        if let Some(ppm) = timeline.drift_ppm() {
            assert!(ppm.abs() < 200.0, "{ppm} ppm");
        }
    }
    assert_eq!(summary.tracks.len(), 2);
}
