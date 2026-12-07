//! Two tracks on one timeline: the timing sidecar, the offsets and the permanent errors.

use super::*;

/// A timing sidecar for a 48 kHz track whose first frame was captured `offset_ms` after
/// the recording started, on a device running `ppm` fast.
fn write_sidecar(path: &Path, offset_ms: u64, frames: u64, ppm: f64) {
    let origin = 5_000_000_000u64;
    let first = origin + offset_ms * 1_000_000;
    let host = |frame: u64| first + (frame as f64 / (48_000.0 * (1.0 + ppm / 1e6)) * 1e9) as u64;
    let mut text = format!(
        "{{\"t\":\"start\",\"version\":1,\"source\":\"x\",\"sample_rate\":48000,\"channels\":1,\"recording_start_ns\":{origin},\"unix_ms\":0}}\n"
    );
    for frame in (0..frames).step_by(48_000) {
        text.push_str(&format!(
            "{{\"t\":\"anchor\",\"frame\":{frame},\"host_ns\":{}}}\n",
            host(frame)
        ));
    }
    text.push_str(&format!(
        "{{\"t\":\"stop\",\"frame\":{frames},\"host_ns\":{},\"unix_ms\":0}}\n",
        host(frames)
    ));
    std::fs::write(path, text).unwrap();
}

#[test]
fn both_tracks_are_merged_on_the_recording_timeline() {
    let dir = tempfile::tempdir().unwrap();
    // Me: speech at 1-3 s and 9-10 s of the file, which starts with the recording.
    let me = concat(&[
        silence(1.0),
        tone(2.0, 250.0),
        silence(6.0),
        tone(1.0, 1000.0),
        silence(2.0),
    ]);
    // Others: the system track starts 4 s late; speech at 1-3 s of its file, so 5-7 s
    // of the recording.
    let others = concat(&[silence(1.0), tone(2.0, 500.0), silence(4.0)]);
    write_track(&dir.path().join("me.wav"), &me);
    write_track(&dir.path().join("others.wav"), &others);
    write_sidecar(
        &dir.path().join("others.timing.jsonl"),
        4_000,
        others.len() as u64 * 3,
        0.0,
    );
    let tracks = [
        TrackAudio {
            role: Role::Me,
            audio_path: dir.path().join("me.wav"),
            timing_path: None,
        },
        TrackAudio {
            role: Role::Others,
            audio_path: dir.path().join("others.wav"),
            timing_path: Some(dir.path().join("others.timing.jsonl")),
        },
    ];
    let mut engine = fake_engine();
    let mut seen = Vec::new();
    let segments =
        transcribe_tracks(&mut engine, &tracks, &mut |p| seen.push(p), &|| false).unwrap();
    let summary: Vec<_> = segments
        .iter()
        .map(|s| {
            (
                s.role,
                s.text.as_str(),
                tenths(s.start_ms),
                tenths(s.end_ms),
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            (Role::Me, "uno", 10, 30),
            (Role::Others, "due", 50, 70),
            (Role::Me, "tre", 90, 100),
        ]
    );
    assert!(seen.windows(2).all(|w| w[0] <= w[1] + 1e-6));
    assert!((seen.last().unwrap() - 1.0).abs() < 1e-6);
    assert!(engine.decoded.load(Ordering::SeqCst) > 0);
}

#[test]
fn a_damaged_sidecar_falls_back_to_the_nominal_rate() {
    let dir = tempfile::tempdir().unwrap();
    write_track(
        &dir.path().join("me.wav"),
        &concat(&[silence(2.0), tone(1.0, 250.0), silence(2.0)]),
    );
    std::fs::write(dir.path().join("me.timing.jsonl"), "garbage\n{}\n").unwrap();
    let tracks = [TrackAudio {
        role: Role::Me,
        audio_path: dir.path().join("me.wav"),
        timing_path: Some(dir.path().join("me.timing.jsonl")),
    }];
    let segments = transcribe_tracks(&mut fake_engine(), &tracks, &mut |_| {}, &|| false).unwrap();
    assert_eq!(segments.len(), 1);
    assert_eq!(tenths(segments[0].start_ms), 20);
}

#[test]
fn missing_audio_and_no_tracks_are_permanent_errors() {
    let dir = tempfile::tempdir().unwrap();
    let tracks = [TrackAudio {
        role: Role::Me,
        audio_path: dir.path().join("me.wav"),
        timing_path: None,
    }];
    let err = transcribe_tracks(&mut fake_engine(), &tracks, &mut |_| {}, &|| false).unwrap_err();
    assert_eq!(
        (err.code, err.retryable),
        (error_code::AUDIO_MISSING, false)
    );
    let err = transcribe_tracks(&mut fake_engine(), &[], &mut |_| {}, &|| false).unwrap_err();
    assert_eq!(err.code, error_code::NO_AUDIO);
}
