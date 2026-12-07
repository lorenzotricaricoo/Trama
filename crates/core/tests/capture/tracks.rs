//! Recording two tracks: realignment, silence, live levels, microphone access, the
//! files on disk and the library.

use super::*;

#[test]
fn records_two_tracks_on_separate_clocks_and_realigns_them() {
    let s = setup();
    // A headset mic 300 ppm fast, system audio 200 ppm slow at 44.1 kHz stereo, which
    // starts playing 1.7 s after the recording starts.
    s.backend.edit(Source::Microphone, |d| d.ppm = 300.0);
    s.set_system(|d| {
        d.format = StreamFormat {
            sample_rate: 44_100,
            channels: 2,
        };
        d.ppm = -200.0;
        d.first_sound_after = Duration::from_millis(1_700);
    });
    let recording = s.start().unwrap();
    s.run_for(5_000);
    let summary = recording_stop(&s, recording);

    let [mic, system] = &summary.1.tracks[..] else {
        panic!("two tracks expected: {:?}", summary.1);
    };
    assert_eq!(mic.source, Source::Microphone);
    assert_eq!(
        mic.audio_path,
        Library::meeting_audio_dir(s.options.meeting_id).join("me.wav")
    );
    assert_eq!(
        system.timing_path.file_name().unwrap(),
        "others.timing.jsonl"
    );
    assert_eq!(system.format.unwrap().sample_rate, 44_100);
    assert_eq!(system.format.unwrap().channels, 1, "mixed down to mono");
    assert!(mic.first_audio_ms.unwrap() < 100);
    let offset = system.first_audio_ms.unwrap();
    assert!(
        (1_650..2_000).contains(&offset),
        "system started at {offset} ms"
    );
    assert!(system.padded_frames >= 44_100 * 165 / 100);
    assert!(
        mic.problems.is_empty() && system.problems.is_empty(),
        "{summary:?}"
    );

    // Both files cover the recording, so they line up even when played naively.
    for track in [mic, system] {
        let diff = track.duration_ms as i64 - summary.1.duration_ms as i64;
        assert!(diff.abs() < 80, "{track:?} vs {} ms", summary.1.duration_ms);
    }

    // Through their time lines, the same instants line up within a millisecond.
    let mic_clicks = clicks_ms(&s, mic);
    let system_clicks = clicks_ms(&s, system);
    let end = summary.1.duration_ms as f64 - 100.0;
    assert_clicks(
        "mic",
        &mic_clicks,
        &expected_clicks_from(&summary.0, 0.0, end),
        1.0,
    );
    assert_clicks(
        "system",
        &system_clicks,
        &expected_clicks_from(&summary.0, 1_800.0, end),
        1.0,
    );
    // Before the first sound, the system track is silence.
    assert!(
        system_clicks.iter().all(|&c| c > 1_600.0),
        "{system_clicks:?}"
    );

    let mic_timeline = Timeline::load(&s.path(&mic.timing_path)).unwrap();
    let drift = mic_timeline.drift_ppm().unwrap();
    assert!((drift - 300.0).abs() < 20.0, "mic drift {drift} ppm");
    let system_timeline = Timeline::load(&s.path(&system.timing_path)).unwrap();
    let first = system_timeline.first_audio_ms().unwrap();
    assert!((first - offset as f64).abs() < 2.0, "{first} vs {offset}");

    let started: Vec<_> = s
        .observer
        .events()
        .into_iter()
        .filter(|e| matches!(e, CaptureEvent::TrackStarted { .. }))
        .collect();
    assert_eq!(started.len(), 2, "{started:?}");
}
#[test]
fn system_audio_that_never_plays_is_silence_for_the_whole_recording() {
    let s = setup();
    s.set_system(|d| d.first_sound_after = Duration::from_secs(3_600));
    let recording = s.start().unwrap();
    s.run_for(2_000);
    let (_, summary) = recording_stop(&s, recording);
    let system = &summary.tracks[1];
    assert_eq!(system.first_audio_ms, None);
    let diff = system.duration_ms as i64 - summary.duration_ms as i64;
    assert!(diff.abs() < 5, "{system:?}");
    let (_, samples) = wav::read(&s.path(&system.audio_path)).unwrap();
    assert!(samples.iter().all(|&x| x == 0.0));
    assert!(
        Timeline::load(&s.path(&system.timing_path))
            .unwrap()
            .first_audio_ms()
            .is_none()
    );
}

#[test]
fn warns_when_a_track_is_only_digital_silence() {
    let s = setup();
    s.set_system(|d| d.signal = Signal::Zeros);
    let recording = s.start().unwrap();
    s.run_until("silence warning", |e| {
        matches!(
            e,
            CaptureEvent::TrackProblem {
                source: Source::System,
                code: error_code::SYSTEM_AUDIO_SILENT,
                ..
            }
        )
    });
    let (_, summary) = recording_stop(&s, recording);
    assert_eq!(
        summary.tracks[1].problems,
        [error_code::SYSTEM_AUDIO_SILENT]
    );
    assert!(s.observer.problems(Source::Microphone).is_empty());
}

#[test]
fn sends_live_levels_for_both_tracks() {
    let s = setup();
    let recording = s.start().unwrap();
    s.run_for(2_000);
    drop(recording);
    let levels = s.observer.levels.lock().unwrap().clone();
    for source in Source::ALL {
        let ours: Vec<_> = levels.iter().filter(|l| l.source == source).collect();
        // 20 a second: about 40 in 2 s.
        assert!(ours.len() >= 25, "{source:?}: {} levels", ours.len());
        assert!(ours.iter().all(|l| l.rms > 0.0 && l.rms < 0.1));
        assert!(
            ours.iter().any(|l| l.peak > 0.8),
            "a click shows in the peak"
        );
        assert!(
            ours.iter()
                .all(|l| l.peak_dbfs() <= 0.0 && l.rms_dbfs() > -120.0)
        );
    }
}

#[test]
fn asks_for_microphone_access_once_and_respects_a_no() {
    // Not asked yet: ask, and record when the user agrees.
    let s = setup();
    s.backend.state().microphone = PermissionState::NotDetermined;
    let recording = s.start().unwrap();
    assert_eq!(s.backend.requests.load(Ordering::Relaxed), 1);
    drop(recording);

    // Not asked yet, and the user says no.
    let s = setup();
    {
        let mut state = s.backend.state();
        state.microphone = PermissionState::NotDetermined;
        state.answer = PermissionState::Denied;
    }
    assert_eq!(s.start().unwrap_err().code, error_code::MICROPHONE_DENIED);

    // Denied or restricted earlier: don't ask again, and leave nothing behind.
    for (state, code) in [
        (PermissionState::Denied, error_code::MICROPHONE_DENIED),
        (
            PermissionState::Restricted,
            error_code::MICROPHONE_RESTRICTED,
        ),
    ] {
        let s = setup();
        s.backend.state().microphone = state;
        assert_eq!(s.start().unwrap_err().code, code);
        assert_eq!(s.backend.requests.load(Ordering::Relaxed), 0);
        assert!(s.backend.state().opened.is_empty());
        assert!(!s.audio_dir().join("me.wav").exists());
    }

    // System audio alone does not need the microphone.
    let mut s = setup();
    s.backend.state().microphone = PermissionState::Denied;
    s.options.microphone = false;
    let (_, summary) = recording_stop(&s, s.start().unwrap());
    assert_eq!(summary.tracks.len(), 1);
    assert_eq!(summary.tracks[0].source, Source::System);
}

#[test]
fn a_failure_to_start_leaves_nothing_behind() {
    let s = setup();
    s.backend
        .state()
        .fail_open
        .insert(Source::System, error_code::SYSTEM_AUDIO_UNAVAILABLE);
    let err = s.start().unwrap_err();
    assert_eq!(err.code, error_code::SYSTEM_AUDIO_UNAVAILABLE);
    // The microphone had started: its files are removed again.
    assert_eq!(s.backend.state().opened, ["built-in-mic"]);
    assert!(!s.audio_dir().exists(), "audio folder left behind");

    let mut s = setup();
    s.options.microphone = false;
    s.options.system_audio = false;
    assert_eq!(s.start().unwrap_err().code, error_code::NOTHING_TO_RECORD);
}

#[test]
fn never_overwrites_a_recording() {
    let s = setup();
    drop(s.start().unwrap());
    let before = std::fs::read(s.audio_dir().join("me.wav")).unwrap();
    assert_eq!(s.start().unwrap_err().code, error_code::ALREADY_RECORDED);
    assert_eq!(std::fs::read(s.audio_dir().join("me.wav")).unwrap(), before);
}

#[test]
fn reports_the_wav_size_limit_and_keeps_the_other_track() {
    let mut s = setup();
    // About half a second of 48 kHz mono.
    s.options.max_track_bytes = 100_000;
    let recording = s.start().unwrap();
    s.run_until("size limit", |e| {
        matches!(
            e,
            CaptureEvent::TrackProblem {
                code: error_code::TRACK_SIZE_LIMIT,
                ..
            }
        )
    });
    s.run_for(1_000);
    let summary = recording.stop().unwrap();
    for track in &summary.tracks {
        assert_eq!(track.problems, [error_code::TRACK_SIZE_LIMIT]);
        let info = wav::inspect(&s.path(&track.audio_path)).unwrap();
        assert_eq!(info.header_frames, info.file_frames, "still a valid file");
        assert!(info.file_frames <= 25_000);
    }
}

#[test]
fn registers_the_tracks_in_the_library() {
    let s = setup();
    let mut library = Library::open(s.dir.path()).unwrap();
    let meeting = library.create_meeting("it", 0).unwrap().id;
    let mut options = s.options.clone();
    options.meeting_id = meeting;
    let recording = Recording::start(s.backend.clone(), options, Arc::new(NoObserver)).unwrap();
    let tracks = recording.register_tracks(&mut library).unwrap();
    recording.stop().unwrap();

    assert_eq!(tracks.len(), 2);
    assert_eq!(library.tracks(meeting).unwrap(), tracks);
    let dir = Library::meeting_audio_dir(meeting);
    assert_eq!(tracks[0].role, Role::Me);
    assert_eq!(tracks[0].audio_path, dir.join("me.wav"));
    assert_eq!(tracks[0].timing_path, Some(dir.join("me.timing.jsonl")));
    assert_eq!(tracks[0].device.as_deref(), Some("Fake built-in-mic"));
    assert_eq!(tracks[1].role, Role::Others);
    assert_eq!(tracks[1].audio_path, dir.join("others.wav"));
    for track in &tracks {
        assert!(s.dir.path().join(&track.audio_path).exists());
    }
}

/// The ring buffer holds 2^21 samples, which is not a whole number of 6-channel frames:
/// a frame read across the wrap must come out whole and in channel order.
#[test]
fn keeps_frames_whole_across_the_ring_buffer_wrap() {
    let mut s = setup();
    s.options.microphone = false;
    s.options.channels = 6;
    s.set_system(|d| {
        d.format = StreamFormat {
            sample_rate: 48_000,
            channels: 6,
        };
        d.signal = Signal::Channels;
    });
    let recording = s.start().unwrap();
    // 2^21 / 6 frames is 7.28 s at 48 kHz: more than the ring holds, so let the writer
    // catch up every second instead of overflowing it on a slow machine.
    let others = s.audio_dir().join("others.wav");
    for second in 1..=8u64 {
        s.run_for(1_000);
        s.wait_for_file(&others, 48_000 * second);
    }
    let (_, summary) = recording_stop(&s, recording);
    let track = &summary.tracks[0];
    assert_eq!(track.format.unwrap().channels, 6);
    assert!(track.frames > (1 << 21) / 6, "{track:?}");
    let (_, samples) = wav::read(&s.path(&track.audio_path)).unwrap();
    let expected: Vec<f32> = (1..=6).map(|c| c as f32 / 10.0).collect();
    let mut audio_frames = 0;
    for (i, frame) in samples.chunks_exact(6).enumerate() {
        if frame.iter().all(|&x| x == 0.0) {
            continue; // padding
        }
        assert_eq!(frame, expected.as_slice(), "frame {i}");
        audio_frames += 1;
    }
    assert!(audio_frames > (1 << 21) / 6);
}
