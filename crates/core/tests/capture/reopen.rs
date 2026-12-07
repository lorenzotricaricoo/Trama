//! Streams that fail, stall or cannot be reopened, and a default device that cannot
//! be watched.

use super::*;

#[test]
fn watches_the_format_of_another_device_opened_after_a_failed_reopen() {
    // #199, X-11: a stream reopened in the format its device just left is not watched
    // (the backend can't follow that device). That memory outlived a reopen that failed,
    // and turned the check off for the next device opened in that format.
    let s = setup();
    let rate = Arc::new(AtomicU32::new(0));
    s.set_system(|d| {
        d.actual_rate = rate.clone();
        d.reports_rate.store(true, Ordering::Release);
    });
    let recording = s.start().unwrap();
    s.run_for(500);
    // The speakers drop to 24 kHz, and cannot be opened again.
    s.backend
        .state()
        .fail_open
        .insert(Source::System, error_code::DEVICE_OPEN_FAILED);
    rate.store(24_000, Ordering::Release);
    s.observer.wait_for("failed reopen", |e| {
        matches!(
            e,
            CaptureEvent::TrackInterrupted {
                source: Source::System,
                code: error_code::DEVICE_OPEN_FAILED,
                ..
            }
        )
    });
    // USB speakers become the output, at 48 kHz: the format the others left.
    let mut usb = FakeDevice::new("usb-speakers", 48_000, 2);
    let usb_rate = Arc::new(AtomicU32::new(0));
    usb.actual_rate = usb_rate.clone();
    usb.reports_rate.store(true, Ordering::Release);
    s.backend.set_default(Source::System, usb);
    s.backend.state().fail_open.remove(&Source::System);
    s.wait_for_streams(Source::System, 2);
    s.run_for(500);
    // They change format too: their stream is reopened to follow.
    s.set_system(|d| d.format.sample_rate = 44_100);
    usb_rate.store(44_100, Ordering::Release);
    let deadline = Instant::now() + PATIENCE;
    while interruptions(&s, error_code::FORMAT_CHANGED) < 2 {
        assert!(
            Instant::now() < deadline,
            "the USB speakers' new format was not followed: {:?}",
            s.observer.events()
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    s.wait_for_streams(Source::System, 3);
    s.run_for(500);
    let (_, summary) = recording_stop(&s, recording);
    assert_eq!(
        segment_rates(&s, &summary.tracks[1]),
        [48_000, 48_000, 44_100]
    );
}

#[test]
fn reopens_a_failed_stream_and_fills_the_gap() {
    let s = setup();
    let recording = s.start().unwrap();
    s.run_for(1_200);
    s.backend.fault(Source::System, error_code::STREAM_FAILED);
    s.observer.wait_for("interruption", |e| {
        matches!(
            e,
            CaptureEvent::TrackInterrupted {
                source: Source::System,
                code: error_code::STREAM_FAILED,
                ..
            }
        )
    });
    s.wait_for_streams(Source::System, 2);
    s.run_for(2_500);
    let (start, summary) = recording_stop(&s, recording);
    let system = &summary.tracks[1];
    assert_eq!(system.interruptions, 1);
    assert_eq!(system.segments, 2);
    let timeline = Timeline::load(&s.path(&system.timing_path)).unwrap();
    assert!(timeline.lines().iter().any(
        |l| matches!(l, TimingLine::Interrupted { code, .. } if code == error_code::STREAM_FAILED)
    ));
    let clicks = clicks_ms(&s, system);
    let end = summary.duration_ms as f64 - 100.0;
    assert_clicks(
        "system",
        &clicks,
        &expected_clicks_from(&start, 0.0, end),
        1.0,
    );
}

#[test]
fn reopens_a_stalled_stream() {
    let s = setup();
    s.set_system(|d| d.stall_after = Some(100));
    let recording = s.start().unwrap();
    s.run_until("stall", |e| {
        matches!(
            e,
            CaptureEvent::TrackInterrupted {
                source: Source::System,
                code: error_code::STREAM_STALLED,
                ..
            }
        )
    });
    s.wait_for_streams(Source::System, 2);
    s.run_for(2_000);
    let (_, summary) = recording_stop(&s, recording);
    let system = &summary.tracks[1];
    assert_eq!(system.segments, 2);
    // Silence from the last buffer until the stall was noticed and the stream reopened.
    let stall_frames = 48 * tuning().stall_timeout.as_millis() as u64;
    assert!(system.padded_frames >= stall_frames, "{system:?}");
    let diff = system.duration_ms as i64 - summary.duration_ms as i64;
    assert!(diff.abs() < 80, "{system:?}");
}

#[test]
fn keeps_retrying_a_device_that_cannot_be_reopened() {
    let s = setup();
    let recording = s.start().unwrap();
    s.run_for(500);
    s.backend
        .state()
        .fail_open
        .insert(Source::Microphone, error_code::DEVICE_UNAVAILABLE);
    s.backend
        .fault(Source::Microphone, error_code::DEVICE_UNAVAILABLE);
    s.observer.wait_for("reopen failure", |e| {
        matches!(
            e,
            CaptureEvent::TrackInterrupted {
                source: Source::Microphone,
                code: error_code::DEVICE_UNAVAILABLE,
                detail
            } if detail == "fake failure"
        )
    });
    s.run_for(500);
    s.backend.state().fail_open.clear();
    s.wait_for_streams(Source::Microphone, 2);
    s.run_for(1_000);
    let (_, summary) = recording_stop(&s, recording);
    assert_eq!(summary.tracks[0].segments, 2);
}

#[test]
fn warns_when_the_default_device_cannot_be_watched() {
    let s = setup();
    let recording = s.start().unwrap();
    s.backend.state().default_fails = true;
    s.observer.wait_for("device watch warning", |e| {
        matches!(
            e,
            CaptureEvent::TrackProblem {
                source: Source::Microphone,
                code: error_code::DEVICE_WATCH_FAILED,
                ..
            }
        )
    });
    s.backend.state().default_fails = false;
    s.run_for(500);
    let (_, summary) = recording_stop(&s, recording);
    // Recording went on; the warning is reported once per track.
    assert_eq!(summary.tracks[0].segments, 1);
    let warnings = s
        .observer
        .problems(Source::Microphone)
        .into_iter()
        .filter(|&p| p == error_code::DEVICE_WATCH_FAILED)
        .count();
    assert_eq!(warnings, 1);
}
