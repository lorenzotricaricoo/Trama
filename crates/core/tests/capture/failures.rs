//! Threads that fail and crashes: what the recording keeps.

use super::*;

/// Where [`Sabotage`] makes a microphone thread panic.
#[derive(Clone, Copy, PartialEq)]
enum Injected {
    /// At its next level, in its writer.
    Level,
    /// When its stream opens, in its supervisor, before `start` returns.
    DeviceOpened,
    /// When its default device changes, in its supervisor.
    DeviceChanged,
}

/// Forwards everything to the setup's collector, but once armed makes a capture thread of
/// the microphone panic, as a bug would.
struct Sabotage {
    inner: Arc<Collector>,
    at: Injected,
    armed: AtomicBool,
}

impl Sabotage {
    fn new(s: &Setup, at: Injected, armed: bool) -> Arc<Self> {
        Arc::new(Self {
            inner: s.observer.clone(),
            at,
            armed: AtomicBool::new(armed),
        })
    }

    fn fire(&self, at: Injected) {
        if self.at == at && self.armed.swap(false, Ordering::AcqRel) {
            panic!("injected failure");
        }
    }
}

impl CaptureObserver for Sabotage {
    fn level(&self, level: Level) {
        if level.source == Source::Microphone {
            self.fire(Injected::Level);
        }
        self.inner.level(level);
    }

    fn event(&self, event: CaptureEvent) {
        match &event {
            CaptureEvent::DeviceOpened {
                source: Source::Microphone,
                ..
            } => self.fire(Injected::DeviceOpened),
            CaptureEvent::DeviceChanged {
                source: Source::Microphone,
                ..
            } => self.fire(Injected::DeviceChanged),
            _ => {}
        }
        self.inner.event(event);
    }
}

impl Setup {
    /// Waits for the failure of a microphone thread, then until both streams are closed.
    fn wait_for_failure(&self, recording: &Recording) {
        self.observer.wait_for("failure", |e| {
            matches!(
                e,
                CaptureEvent::Failed {
                    source: Source::Microphone,
                    code: error_code::CAPTURE_FAILED,
                    ..
                }
            )
        });
        assert!(recording.failed());
        let deadline = Instant::now() + PATIENCE;
        while self
            .backend
            .streams
            .lock()
            .unwrap()
            .iter()
            .any(|p| p.next_end_ns.load(Ordering::Acquire) != u64::MAX)
        {
            assert!(Instant::now() < deadline, "a stream is still open");
            std::thread::sleep(Duration::from_millis(2));
        }
        // Until both writers drained what came before: neither file grows any more over
        // several writer passes.
        let mut last = self.frames_on_disk();
        let mut steady_since = Instant::now();
        while steady_since.elapsed() < Duration::from_millis(100) {
            assert!(Instant::now() < deadline, "a file keeps growing: {last:?}");
            std::thread::sleep(Duration::from_millis(5));
            let now = self.frames_on_disk();
            if now != last {
                last = now;
                steady_since = Instant::now();
            }
        }
    }

    /// Frames on disk in each track.
    fn frames_on_disk(&self) -> [u64; 2] {
        ["me.wav", "others.wav"].map(|name| {
            wav::inspect(&self.audio_dir().join(name)).map_or(0, |info| info.file_frames)
        })
    }
}

#[test]
fn a_writer_that_fails_stops_the_recording_and_keeps_what_it_wrote() {
    // #199, B23: a writer thread that panicked went unnoticed: the recording seemed to go
    // on and nothing more was written to its track, and the stop failed the meeting.
    let s = setup();
    let sabotage = Sabotage::new(&s, Injected::Level, false);
    let recording =
        Recording::start(s.backend.clone(), s.options.clone(), sabotage.clone()).unwrap();
    s.run_for(2_000);
    s.wait_for_file(&s.audio_dir().join("me.wav"), 96_000);
    s.wait_for_file(&s.audio_dir().join("others.wav"), 96_000);
    sabotage.armed.store(true, Ordering::Release);
    s.run_for(100);
    s.wait_for_failure(&recording);

    // Stopped: nothing more reaches either track, though the clock goes on.
    let at_failure = s.frames_on_disk();
    s.run_for(500);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(s.frames_on_disk(), at_failure);
    assert!(
        s.observer
            .events()
            .iter()
            .filter(|e| matches!(e, CaptureEvent::Failed { .. }))
            .count()
            == 1
    );

    // The stop keeps everything: the dead writer's file repaired to its last frame, the
    // other track finished as usual.
    let (start, summary) = recording_stop(&s, recording);
    let [mic, system] = &summary.tracks[..] else {
        panic!("two tracks expected: {summary:?}");
    };
    assert_eq!(mic.problems, [error_code::CAPTURE_FAILED]);
    assert_eq!(mic.frames, at_failure[0]);
    assert!(mic.frames >= 96_000, "{mic:?}");
    assert!(system.problems.is_empty(), "{system:?}");
    assert!(system.frames >= at_failure[1]);
    // The sidecar was flushed on the way out: the clicks written are still placed.
    assert_clicks(
        "mic",
        &clicks_ms(&s, mic),
        &expected_clicks_from(&start, 0.0, 1_900.0),
        1.0,
    );
}

#[test]
fn a_supervisor_that_fails_stops_the_recording() {
    let s = setup();
    let sabotage = Sabotage::new(&s, Injected::DeviceChanged, true);
    let recording =
        Recording::start(s.backend.clone(), s.options.clone(), sabotage.clone()).unwrap();
    s.run_for(1_000);
    // Both files hold their second of audio before the failure.
    s.wait_for_file(&s.audio_dir().join("me.wav"), 48_000);
    s.wait_for_file(&s.audio_dir().join("others.wav"), 48_000);
    s.backend
        .set_default(Source::Microphone, FakeDevice::new("headset", 16_000, 1));
    s.wait_for_failure(&recording);
    let at_failure = s.frames_on_disk();
    s.run_for(500);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(s.frames_on_disk(), at_failure);

    let (_, summary) = recording_stop(&s, recording);
    assert_eq!(summary.tracks[0].problems, [error_code::CAPTURE_FAILED]);
    assert!(summary.tracks[1].problems.is_empty());
    // Both files cover the recording up to the stop.
    for track in &summary.tracks {
        let diff = track.duration_ms as i64 - summary.duration_ms as i64;
        assert!(diff.abs() < 80, "{track:?} vs {} ms", summary.duration_ms);
    }
}

#[test]
fn a_capture_thread_that_fails_while_starting_leaves_nothing_behind() {
    let s = setup();
    let sabotage = Sabotage::new(&s, Injected::DeviceOpened, true);
    let err = Recording::start(s.backend.clone(), s.options.clone(), sabotage.clone()).unwrap_err();
    assert_eq!(err.code, error_code::INTERNAL, "{err}");
    assert!(!s.audio_dir().exists());
}

/// What a crash leaves on disk: the files as they are mid-recording, without a final
/// header patch. The writer appends every pass (20 ms by default) with no checkpoint
/// needed, so a crash loses at most the audio of the last pass.
#[test]
fn a_crash_loses_only_the_last_writer_pass() {
    assert!(Tuning::default().writer_pass <= Duration::from_millis(100));
    let mut s = setup();
    s.options.tuning = Tuning::default();
    s.options.system_audio = false;
    let recording = s.start().unwrap();
    s.run_for(1_600);
    // Every buffer up to now was delivered: wait for one writer pass to reach the file.
    let me = s.audio_dir().join("me.wav");
    let delivered = 48_000 * 1_600 / 1_000;
    s.wait_for_file(&me, delivered);
    // The process dies now: copy the files as they are.
    let crashed = s.dir.path().join("crashed.wav");
    std::fs::copy(&me, &crashed).unwrap();
    std::fs::copy(
        s.audio_dir().join("me.timing.jsonl"),
        s.dir.path().join("crashed.timing.jsonl"),
    )
    .unwrap();
    drop(recording);

    // Readable as is, up to the last checkpoint...
    let before = wav::inspect(&crashed).unwrap();
    assert!(before.header_frames <= before.file_frames);
    // ...and after a repair, up to the crash.
    let after = repair_wav(&crashed).unwrap();
    assert_eq!(after.header_frames, after.file_frames);
    assert!(after.file_frames >= delivered, "{after:?}");
    // The sidecar survives too, a torn last line at worst.
    let timeline = Timeline::load(&s.dir.path().join("crashed.timing.jsonl")).unwrap();
    assert!(timeline.first_audio_ms().is_some());
}

#[test]
fn repairs_the_audio_of_an_interrupted_meeting() {
    let s = setup();
    drop(s.start().unwrap());
    // Append half a second of audio the header does not count, as after a crash.
    let me = s.audio_dir().join("me.wav");
    let mut bytes = std::fs::read(&me).unwrap();
    bytes.extend(std::iter::repeat_n(0u8, 48_000 * 2));
    std::fs::write(&me, bytes).unwrap();
    let before = wav::inspect(&me).unwrap();
    assert_eq!(before.file_frames - before.header_frames, 24_000);

    let repaired = repair_meeting_audio(s.dir.path(), s.options.meeting_id).unwrap();
    assert_eq!(repaired.len(), 2);
    assert_eq!(repaired[0].0.file_name().unwrap(), "me.wav");
    assert_eq!(repaired[0].1.header_frames, before.file_frames);
}
