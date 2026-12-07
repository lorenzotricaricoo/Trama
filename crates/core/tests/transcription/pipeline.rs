//! The pipeline on one track: speech detection, padding, splitting, stopping and progress.

use super::*;

fn run(samples: &[f32]) -> (Vec<SpokenSegment>, FakeRecognizer) {
    let mut recognizer = FakeRecognizer::default();
    let mut detector = FakeDetector::new(VadSettings::ADR_0007);
    let segments = transcribe_track(
        &mut SliceSource::new(samples, 8_000),
        &mut detector,
        &mut recognizer,
        &VadSettings::ADR_0007,
        &mut |_| {},
        &|| false,
    )
    .unwrap();
    (segments, recognizer)
}

fn seconds(samples: u64) -> f32 {
    samples as f32 / RATE as f32
}

#[test]
fn each_stretch_of_speech_becomes_a_segment() {
    let audio = concat(&[
        silence(1.0),
        tone(2.0, 250.0),
        silence(3.0),
        tone(1.5, 1000.0),
        silence(2.0),
    ]);
    let (segments, recognizer) = run(&audio);
    let texts: Vec<_> = segments.iter().map(|s| s.text.as_str()).collect();
    assert_eq!(texts, ["uno", "tre"]);
    assert!((seconds(segments[0].start) - 1.0).abs() < 0.05);
    assert!((seconds(segments[0].end) - 3.0).abs() < 0.05);
    assert!((seconds(segments[1].start) - 6.0).abs() < 0.05);
    assert!((seconds(segments[1].end) - 7.5).abs() < 0.05);
    // Each stretch was decoded with 500 ms of padding on both sides.
    assert_eq!(recognizer.windows.len(), 2);
    assert!((seconds(recognizer.windows[0] as u64) - 3.0).abs() < 0.05);
    assert!((seconds(recognizer.windows[1] as u64) - 2.5).abs() < 0.05);
}

#[test]
fn padding_stops_at_the_edges_of_the_track() {
    let audio = concat(&[tone(1.0, 500.0), silence(1.2)]);
    let (segments, recognizer) = run(&audio);
    assert_eq!(segments.len(), 1);
    assert_eq!(segments[0].start, 0);
    assert!((seconds(recognizer.windows[0] as u64) - 1.5).abs() < 0.05);

    let (segments, _) = run(&tone(2.0, 500.0));
    assert_eq!(segments.len(), 1, "open speech is closed at the end");
}

#[test]
fn long_speech_is_split_and_no_audio_is_decoded_twice() {
    // 70 s without a pause: split at 30 s, 60 s.
    let audio = concat(&[silence(0.5), tone(70.0, 250.0), silence(2.0)]);
    let (segments, recognizer) = run(&audio);
    assert_eq!(segments.len(), 3, "{segments:?}");
    for pair in segments.windows(2) {
        assert!(pair[0].end <= pair[1].start);
    }
    let decoded = recognizer.decoded.load(Ordering::SeqCst);
    assert!(
        decoded <= audio.len() as u64,
        "decoded {decoded} of {} samples: windows overlap",
        audio.len()
    );
    // The first window still has its padding in front, the last one behind.
    assert!(seconds(recognizer.windows[0] as u64) >= 30.4);
}

#[test]
fn close_stretches_share_the_pause_without_overlapping() {
    // A 1.2 s pause closes the first stretch; 500 ms of padding on each side would meet
    // in the middle of it.
    let audio = concat(&[
        tone(2.0, 250.0),
        silence(1.2),
        tone(2.0, 1000.0),
        silence(1.5),
    ]);
    let (segments, recognizer) = run(&audio);
    let texts: Vec<_> = segments.iter().map(|s| s.text.as_str()).collect();
    assert_eq!(texts, ["uno", "tre"]);
    assert!(recognizer.decoded.load(Ordering::SeqCst) <= audio.len() as u64);
}

#[test]
fn silence_produces_no_segments_and_no_decoding() {
    let (segments, recognizer) = run(&silence(120.0));
    assert!(segments.is_empty());
    assert!(recognizer.windows.is_empty());
}

#[test]
fn stops_when_asked_and_reports_progress() {
    let audio = concat(&[
        tone(1.0, 250.0),
        silence(2.0),
        tone(1.0, 500.0),
        silence(60.0),
    ]);
    let mut recognizer = FakeRecognizer::default();
    let mut detector = FakeDetector::new(VadSettings::ADR_0007);
    let mut seen = Vec::new();
    let segments = transcribe_track(
        &mut SliceSource::new(&audio, 8_000),
        &mut detector,
        &mut recognizer,
        &VadSettings::ADR_0007,
        &mut |p| seen.push(p),
        &|| false,
    )
    .unwrap();
    assert_eq!(segments.len(), 2);
    assert!(seen.windows(2).all(|w| w[0] <= w[1]));
    assert_eq!(seen.last(), Some(&1.0));

    let stop = AtomicBool::new(false);
    let mut recognizer = FakeRecognizer::default();
    let err = transcribe_track(
        &mut SliceSource::new(&audio, 8_000),
        &mut FakeDetector::new(VadSettings::ADR_0007),
        &mut recognizer,
        &VadSettings::ADR_0007,
        &mut |p| stop.store(p > 0.5, Ordering::SeqCst),
        &|| stop.load(Ordering::SeqCst),
    )
    .unwrap_err();
    assert_eq!(err.code, error_code::STOPPED);
}
