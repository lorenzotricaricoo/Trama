//! Streams whose format or real rate changes during a recording.

use super::*;

#[test]
fn follows_a_device_change_to_a_different_format() {
    let s = setup();
    let recording = s.start().unwrap();
    s.run_for(1_500);
    // A Bluetooth headset connects: 16 kHz stereo on its own clock.
    let mut headset = FakeDevice::new("headset", 16_000, 2);
    headset.ppm = 500.0;
    s.backend.set_default(Source::Microphone, headset);
    s.observer.wait_for("device changed", |e| {
        matches!(e, CaptureEvent::DeviceChanged { source: Source::Microphone, device } if device.id == "headset")
    });
    s.observer.wait_for("headset opened", |e| {
        matches!(e, CaptureEvent::DeviceOpened { source: Source::Microphone, device, .. } if device.id == "headset")
    });
    s.run_for(3_000);
    let (start, summary) = recording_stop(&s, recording);

    let mic = &summary.tracks[0];
    assert_eq!(mic.segments, 2);
    assert_eq!(mic.interruptions, 0);
    assert_eq!(mic.device.as_deref(), Some("Fake built-in-mic"));
    assert_eq!(
        mic.format,
        Some(StreamFormat {
            sample_rate: 48_000,
            channels: 1
        }),
        "the track keeps its format"
    );
    let timeline = Timeline::load(&s.path(&mic.timing_path)).unwrap();
    let segments: Vec<_> = timeline
        .lines()
        .iter()
        .filter_map(|l| match l {
            TimingLine::Segment {
                device_id,
                sample_rate,
                ..
            } => Some((device_id.clone(), *sample_rate)),
            _ => None,
        })
        .collect();
    assert_eq!(
        segments,
        [("built-in-mic".into(), 48_000), ("headset".into(), 16_000)]
    );
    // Clicks stay on time before and after the change, resampled from 16 kHz.
    let clicks = clicks_ms(&s, mic);
    let end = summary.duration_ms as f64 - 100.0;
    assert_clicks("mic", &clicks, &expected_clicks_from(&start, 0.0, end), 1.0);
    assert!(s.backend.state().opened.contains(&"headset".to_string()));
    // System audio was not disturbed.
    assert_eq!(summary.tracks[1].segments, 1);
}

/// Pitch of the tone in a track between two recording times, in Hz of the file's rate:
/// upward zero crossings per second of file.
fn tone_hz(setup: &Setup, track: &TrackSummary, from_ms: f64, to_ms: f64) -> f64 {
    let (format, samples) = wav::read(&setup.path(&track.audio_path)).unwrap();
    let timeline = Timeline::load(&setup.path(&track.timing_path)).unwrap();
    let channels = usize::from(format.channels);
    let from = timeline.frame_at(from_ms) as usize;
    let to = timeline.frame_at(to_ms) as usize;
    let mono: Vec<f32> = samples.chunks_exact(channels).map(|f| f[0]).collect();
    let crossings = mono[from..to]
        .windows(2)
        .filter(|w| w[0] < 0.0 && w[1] >= 0.0)
        .count();
    crossings as f64 * f64::from(format.sample_rate) / (to - from) as f64
}

/// Checks that a system track recorded from 48 kHz that dropped to 24 kHz after 1.5 s
/// kept its format, its length, its pitch and its clicks, from `settled_ms` on.
fn assert_system_track_survived_the_drop(
    s: &Setup,
    start: &StartTime,
    summary: &RecordingSummary,
    settled_ms: f64,
) {
    let system = &summary.tracks[1];
    assert_eq!(
        system.format,
        Some(StreamFormat {
            sample_rate: 48_000,
            channels: 1
        }),
        "the track keeps its format"
    );
    let diff = system.duration_ms as i64 - summary.duration_ms as i64;
    assert!(diff.abs() < 80, "{system:?} vs {} ms", summary.duration_ms);
    let end = summary.duration_ms as f64 - 100.0;
    for (from, to) in [(200.0, 1_400.0), (settled_ms, end)] {
        let hz = tone_hz(s, system, from, to);
        assert!(
            (hz - TONE_HZ).abs() < TONE_HZ * 0.01,
            "{hz} Hz from {from} to {to} ms"
        );
    }
    let clicks = clicks_ms(s, system);
    assert_clicks(
        "system before",
        &clicks,
        &expected_clicks_from(start, 0.0, 1_400.0),
        1.0,
    );
    assert_clicks(
        "system after",
        &clicks,
        &expected_clicks_from(start, settled_ms, end),
        1.0,
    );
    // Naively too: the silence that makes up for lost time keeps the file on the time
    // line, so the frame of a click is its recording time at 48 kHz.
    let (_, samples) = wav::read(&s.path(&system.audio_path)).unwrap();
    for t in expected_clicks_from(start, settled_ms, end) {
        let frame = (t * 48.0) as usize;
        let near = &samples[frame.saturating_sub(48 * 20)..(frame + 48 * 20).min(samples.len())];
        assert!(
            near.iter().any(|&v| v > 0.3),
            "no click within 20 ms of {t} ms played naively"
        );
    }
}

#[test]
fn reopens_the_stream_when_the_device_reports_a_new_sample_rate() {
    // AirPods: the microphone opens, they switch to the headset profile and their
    // output drops from 48 to 24 kHz. The backend notices.
    let s = setup();
    let rate = Arc::new(AtomicU32::new(0));
    s.set_system(|d| {
        d.signal = Signal::ToneAndClicks;
        d.actual_rate = rate.clone();
        d.reports_rate.store(true, Ordering::Release);
    });
    let recording = s.start().unwrap();
    s.run_for(1_500);
    s.set_system(|d| d.format.sample_rate = 24_000);
    rate.store(24_000, Ordering::Release);
    s.observer.wait_for("format change", |e| {
        matches!(
            e,
            CaptureEvent::TrackInterrupted {
                source: Source::System,
                code: error_code::FORMAT_CHANGED,
                ..
            }
        )
    });
    s.wait_for_streams(Source::System, 2);
    s.run_for(3_000);
    let (start, summary) = recording_stop(&s, recording);

    let system = &summary.tracks[1];
    assert_eq!(system.segments, 2);
    assert_eq!(system.interruptions, 1);
    assert_eq!(segment_rates(&s, system), [48_000, 24_000]);
    assert!(system.problems.is_empty(), "{system:?}");
    assert_system_track_survived_the_drop(&s, &start, &summary, 1_600.0);
    // The microphone was not disturbed.
    assert_eq!(summary.tracks[0].segments, 1);
}

#[test]
fn does_not_reopen_in_a_loop_a_stream_that_comes_back_in_the_old_format() {
    // The device reports 24 kHz, but a new stream still declares 48 kHz (and delivers
    // 24): one reopen, then the writer follows the buffers.
    let s = setup();
    let rate = Arc::new(AtomicU32::new(0));
    s.set_system(|d| {
        d.signal = Signal::ToneAndClicks;
        d.actual_rate = rate.clone();
        d.reports_rate.store(true, Ordering::Release);
    });
    let recording = s.start().unwrap();
    s.run_for(1_500);
    rate.store(24_000, Ordering::Release);
    s.wait_for_streams(Source::System, 2);
    s.run_for(3_500);
    // Time for the supervisor to poll many times.
    std::thread::sleep(Duration::from_millis(100));
    let (start, summary) = recording_stop(&s, recording);

    let system = &summary.tracks[1];
    assert_eq!(system.interruptions, 1, "{system:?}");
    assert_eq!(system.segments, 2);
    assert_eq!(system.problems, [error_code::STREAM_RATE_MISMATCH]);
    assert_system_track_survived_the_drop(&s, &start, &summary, 3_100.0);
}

#[test]
fn follows_the_real_rate_of_a_stream_that_keeps_declaring_the_old_one() {
    // The same drop, but nothing tells the backend: the stream still says 48 kHz and
    // delivers 24 kHz. Written as is, the audio would play twice as fast. The writer
    // finds the real rate from the buffers' time stamps.
    let s = setup();
    let rate = Arc::new(AtomicU32::new(0));
    s.set_system(|d| {
        d.signal = Signal::ToneAndClicks;
        d.actual_rate = rate.clone();
    });
    let recording = s.start().unwrap();
    s.run_for(1_500);
    rate.store(24_000, Ordering::Release);
    s.run_for(3_500);
    let (start, summary) = recording_stop(&s, recording);

    let system = &summary.tracks[1];
    assert_eq!(system.segments, 1, "the stream was never reopened");
    assert_eq!(system.problems, [error_code::STREAM_RATE_MISMATCH]);
    assert_eq!(segment_rates(&s, system), [48_000, 24_000]);
    let timeline = Timeline::load(&s.path(&system.timing_path)).unwrap();
    assert!(timeline.lines().iter().any(
        |l| matches!(l, TimingLine::Pad { reason, frames, .. } if reason == "rate" && *frames > 0)
    ));
    // Found within a second and a half, a window and a half of 500 ms.
    assert_system_track_survived_the_drop(&s, &start, &summary, 3_100.0);
}

#[test]
fn follows_the_real_rate_of_a_stream_wrong_from_its_first_buffer() {
    // The recording that showed the bug: AirPods already at 24 kHz when the system
    // audio starts, 1.7 s in, under a tap that says 48 kHz.
    let s = setup();
    s.set_system(|d| {
        d.signal = Signal::ToneAndClicks;
        d.actual_rate = Arc::new(AtomicU32::new(24_000));
        d.first_sound_after = Duration::from_millis(1_700);
    });
    let recording = s.start().unwrap();
    s.run_for(5_000);
    let (start, summary) = recording_stop(&s, recording);

    let system = &summary.tracks[1];
    assert_eq!(system.problems, [error_code::STREAM_RATE_MISMATCH]);
    assert_eq!(system.format.unwrap().sample_rate, 48_000);
    let diff = system.duration_ms as i64 - summary.duration_ms as i64;
    assert!(diff.abs() < 80, "{system:?} vs {} ms", summary.duration_ms);
    let end = summary.duration_ms as f64 - 100.0;
    let hz = tone_hz(&s, system, 2_900.0, end);
    assert!((hz - TONE_HZ).abs() < TONE_HZ * 0.01, "{hz} Hz");
    assert_clicks(
        "system",
        &clicks_ms(&s, system),
        &expected_clicks_from(&start, 2_900.0, end),
        1.0,
    );
}

/// The `pad` lines of a track's sidecar with this reason: their frame counts.
fn pads(setup: &Setup, track: &TrackSummary, why: &str) -> Vec<u64> {
    Timeline::load(&setup.path(&track.timing_path))
        .unwrap()
        .lines()
        .iter()
        .filter_map(|l| match l {
            TimingLine::Pad { reason, frames, .. } if reason == why => Some(*frames),
            _ => None,
        })
        .collect()
}

#[test]
fn makes_up_for_the_audio_taken_at_the_old_rate_before_the_format_check() {
    // #199, X-11: the device drops to 24 kHz and the stream keeps declaring 48 kHz until
    // the supervisor's next format check, up to 500 ms later on a real device. Here the
    // check sees it only after 300 ms at the new rate, too short for the rate watch (two
    // windows of 500 ms): that audio was written as 48 kHz, half the frames for the time
    // it took, and the file fell behind the time line for the rest of the recording.
    let s = setup();
    let rate = Arc::new(AtomicU32::new(0));
    let reports = Arc::new(AtomicBool::new(false));
    s.set_system(|d| {
        d.signal = Signal::ToneAndClicks;
        d.actual_rate = rate.clone();
        d.reports_rate = reports.clone();
    });
    let recording = s.start().unwrap();
    s.run_for(1_500);
    s.set_system(|d| d.format.sample_rate = 24_000);
    rate.store(24_000, Ordering::Release);
    s.run_for(300);
    // The check comes while the clock stands still.
    reports.store(true, Ordering::Release);
    s.observer.wait_for("format change", |e| {
        matches!(
            e,
            CaptureEvent::TrackInterrupted {
                source: Source::System,
                code: error_code::FORMAT_CHANGED,
                ..
            }
        )
    });
    s.wait_for_streams(Source::System, 2);
    s.run_for(3_000);
    let (start, summary) = recording_stop(&s, recording);

    let system = &summary.tracks[1];
    assert_eq!(system.interruptions, 1, "{system:?}");
    assert_eq!(segment_rates(&s, system), [48_000, 24_000]);
    // 300 ms written as 150 ms: about 150 ms of silence to make up for it.
    let made_up = pads(&s, system, "rate");
    assert_eq!(made_up.len(), 1, "{made_up:?}");
    assert!(
        (48 * 130..48 * 170).contains(&made_up[0]),
        "{} ms made up",
        made_up[0] / 48
    );
    assert_system_track_survived_the_drop(&s, &start, &summary, 2_000.0);
    // The microphone, at its rate all along, needed nothing.
    assert!(pads(&s, &summary.tracks[0], "rate").is_empty());
}

#[test]
fn a_stream_faster_than_declared_leaves_the_file_ahead_but_on_its_time_line() {
    // #199, X-11, the other way: the device goes back from 24 to 48 kHz under a stream
    // that keeps declaring 24 kHz, and nothing tells the backend. Until the rate watch
    // finds the real rate, the audio is written as 24 kHz: twice the frames for the time
    // it took. Silence cannot make up for audio written ahead of time; undoing it would
    // mean rewriting audio already on disk, so it stays, and is bounded by the time the
    // watch takes. Through its anchors every frame still lands where it was captured.
    let s = setup();
    let rate = Arc::new(AtomicU32::new(0));
    s.set_system(|d| {
        d.signal = Signal::ToneAndClicks;
        d.format.sample_rate = 24_000;
        d.actual_rate = rate.clone();
    });
    let recording = s.start().unwrap();
    s.run_for(1_500);
    rate.store(48_000, Ordering::Release);
    s.run_for(3_500);
    let (start, summary) = recording_stop(&s, recording);

    let system = &summary.tracks[1];
    assert_eq!(system.problems, [error_code::STREAM_RATE_MISMATCH]);
    assert_eq!(segment_rates(&s, system), [24_000, 48_000]);
    assert!(pads(&s, system, "rate").is_empty());
    let ahead = system.duration_ms as i64 - summary.duration_ms as i64;
    assert!(
        (0..=1_600).contains(&ahead),
        "{ahead} ms ahead: more than the watch takes to find the rate"
    );
    // Before the change, and once the rate is found (two windows of 500 ms at most after
    // the first that saw it). In between, a click lies between two anchors on either side
    // of the change, where the mapping is a straight line through a bend.
    let clicks = clicks_ms(&s, system);
    let end = summary.duration_ms as f64 - 100.0;
    for (from, to) in [(0.0, 1_400.0), (3_100.0, end)] {
        assert_clicks(
            "system",
            &clicks,
            &expected_clicks_from(&start, from, to),
            1.0,
        );
    }
}

#[test]
fn makes_up_for_a_second_slow_down_soon_after_the_rate_was_found() {
    // #199, X-11: once the rate watch finds a slower rate it pads the time lost; the file
    // position it then counts from must include that pad. Otherwise a second slow-down
    // before the next window measures the new rate, cut short by a format check, counts
    // the pad as audio and is not made up for.
    let s = setup();
    let rate = Arc::new(AtomicU32::new(0));
    let reports = Arc::new(AtomicBool::new(false));
    s.set_system(|d| {
        d.signal = Signal::ToneAndClicks;
        d.actual_rate = rate.clone();
        d.reports_rate = reports.clone();
    });
    let recording = s.start().unwrap();
    s.run_for(1_500);
    rate.store(24_000, Ordering::Release);
    // The watch finds 24 kHz on the buffer that ends its second window at 24 kHz, 1.5 s
    // of simulated time after the change, and writes the pad (#332). Pass that time
    // plus a margin in one go, then wait for the writer thread to report it, without
    // moving the clock. Stepping the clock until the report shows up would let the next
    // slow-down land a different time after the first one on each run, depending on how
    // fast the writer thread is: when a window closes within the 300 ms after the
    // slow-down, that window still measures 24 kHz (the slow buffers count as dropouts
    // and are left out) and its end becomes the point the file is known to be right
    // from, so most of the time lost since is not made up for.
    s.run_for(1_550);
    s.observer.wait_for("rate found", |e| {
        matches!(
            e,
            CaptureEvent::TrackProblem {
                source: Source::System,
                code: error_code::STREAM_RATE_MISMATCH,
                ..
            }
        )
    });
    // At once down again, to 12 kHz, seen by the format check 300 ms later.
    s.set_system(|d| d.format.sample_rate = 12_000);
    rate.store(12_000, Ordering::Release);
    s.run_for(300);
    reports.store(true, Ordering::Release);
    s.observer.wait_for("format change", |e| {
        matches!(
            e,
            CaptureEvent::TrackInterrupted {
                source: Source::System,
                code: error_code::FORMAT_CHANGED,
                ..
            }
        )
    });
    s.wait_for_streams(Source::System, 2);
    s.run_for(2_000);
    let (start, summary) = recording_stop(&s, recording);

    let system = &summary.tracks[1];
    assert_eq!(segment_rates(&s, system), [48_000, 24_000, 12_000]);
    // 300 ms written as 150 ms: made up for, after the pad of the first slow-down.
    let made_up = pads(&s, system, "rate");
    assert_eq!(made_up.len(), 2, "{made_up:?}");
    assert!(
        (48 * 130..48 * 170).contains(&made_up[1]),
        "{} ms made up",
        made_up[1] / 48
    );
    let diff = system.duration_ms as i64 - summary.duration_ms as i64;
    assert!(diff.abs() < 80, "{system:?} vs {} ms", summary.duration_ms);
    let end = summary.duration_ms as f64 - 100.0;
    assert_clicks(
        "system",
        &clicks_ms(&s, system),
        &expected_clicks_from(&start, end - 1_500.0, end),
        1.0,
    );
}
