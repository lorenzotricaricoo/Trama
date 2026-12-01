//! Capture tests, headless: fake devices on a simulated clock, the real recorder, writer
//! threads and files on disk.
//!
//! The clock only moves when a test advances it, and each step waits until every fake
//! stream has delivered its audio up to the new time: the result does not depend on how
//! fast the machine is. Wall time is only used to wait for the capture threads to react.
//!
//! The fake devices put a click on the host clock every whole second, so a test can
//! check where the same instant lands in each track after realignment.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use tempfile::TempDir;
use trama_core::capture::*;
use trama_core::storage::{Library, Role};

const PATIENCE: Duration = Duration::from_secs(20);
const CLICK_PERIOD_NS: u64 = 1_000_000_000;
/// The fake devices deliver 10 ms buffers.
const BUFFER_MS: u64 = 10;

/// The simulated host clock shared by the fake devices and the recorder.
struct Clock {
    now_ns: Mutex<u64>,
    tick: Condvar,
}

impl Clock {
    /// Starts at 100.25 s, like a host clock that has been running for a while, and
    /// between two clicks.
    fn new() -> Self {
        Self {
            now_ns: Mutex::new(100_250_000_000),
            tick: Condvar::new(),
        }
    }

    fn now_ns(&self) -> u64 {
        *self.now_ns.lock().unwrap()
    }

    fn advance(&self, ns: u64) {
        *self.now_ns.lock().unwrap() += ns;
        self.tick.notify_all();
    }

    /// Waits until the clock reaches `ns`; false if `stop` was set first.
    fn wait_until(&self, ns: u64, stop: &AtomicBool) -> bool {
        let mut now = self.now_ns.lock().unwrap();
        while *now < ns {
            if stop.load(Ordering::Acquire) {
                return false;
            }
            now = self
                .tick
                .wait_timeout(now, Duration::from_millis(5))
                .unwrap()
                .0;
        }
        !stop.load(Ordering::Acquire)
    }
}

/// How far a fake stream has delivered: the end of the next buffer it will push.
/// `u64::MAX` when it will push nothing more (stalled or stopped).
struct Progress {
    next_end_ns: AtomicU64,
}

#[derive(Clone, Copy, PartialEq)]
enum Signal {
    /// Low noise with a click every whole second of host time.
    Clicks,
    /// Digital silence, as delivered when access is denied.
    Zeros,
    /// A different constant on each channel: channel `c` is `(c + 1) / 10`.
    Channels,
    /// A sine at [`TONE_HZ`] of host time, with the clicks on top: a pitch to measure.
    ToneAndClicks,
}

/// Frequency of [`Signal::ToneAndClicks`].
const TONE_HZ: f64 = 440.0;

#[derive(Clone)]
struct FakeDevice {
    info: DeviceInfo,
    format: StreamFormat,
    /// How far the device's clock is off the host clock.
    ppm: f64,
    signal: Signal,
    /// The first stream delivers its first buffer this long after opening (system audio
    /// starts at the first sound).
    first_sound_after: Duration,
    /// The first stream stops delivering after this many buffers.
    stall_after: Option<u64>,
    /// The rate the device really delivers at, if not 0 and not the one in `format`.
    /// Shared by every copy, so a test can change it under a running stream.
    actual_rate: Arc<AtomicU32>,
    /// Whether its streams report `actual_rate` as their current format. Shared like
    /// `actual_rate`, so a test can choose when a running stream starts reporting it.
    reports_rate: Arc<AtomicBool>,
}

impl FakeDevice {
    fn new(id: &str, sample_rate: u32, channels: u16) -> Self {
        Self {
            info: DeviceInfo {
                id: id.into(),
                name: format!("Fake {id}"),
            },
            format: StreamFormat {
                sample_rate,
                channels,
            },
            ppm: 0.0,
            signal: Signal::Clicks,
            first_sound_after: Duration::ZERO,
            stall_after: None,
            actual_rate: Arc::new(AtomicU32::new(0)),
            reports_rate: Arc::new(AtomicBool::new(false)),
        }
    }

    /// The rate its buffers really come at.
    fn rate(&self) -> u32 {
        match self.actual_rate.load(Ordering::Acquire) {
            0 => self.format.sample_rate,
            rate => rate,
        }
    }
}

struct FakeState {
    devices: HashMap<String, FakeDevice>,
    defaults: HashMap<Source, String>,
    microphone: PermissionState,
    answer: PermissionState,
    fail_open: HashMap<Source, &'static str>,
    faults: HashMap<Source, FaultReporter>,
    opened: Vec<String>,
    /// The default device cannot be read.
    default_fails: bool,
}

struct FakeBackend {
    clock: Arc<Clock>,
    streams: Mutex<Vec<Arc<Progress>>>,
    state: Mutex<FakeState>,
    requests: AtomicU32,
}

impl FakeBackend {
    fn new() -> Arc<Self> {
        let mut devices = HashMap::new();
        let mut defaults = HashMap::new();
        for (source, device) in [
            (
                Source::Microphone,
                FakeDevice::new("built-in-mic", 48_000, 1),
            ),
            (Source::System, FakeDevice::new("speakers", 48_000, 2)),
        ] {
            defaults.insert(source, device.info.id.clone());
            devices.insert(device.info.id.clone(), device);
        }
        Arc::new(Self {
            clock: Arc::new(Clock::new()),
            streams: Mutex::new(Vec::new()),
            state: Mutex::new(FakeState {
                devices,
                defaults,
                microphone: PermissionState::Granted,
                answer: PermissionState::Granted,
                fail_open: HashMap::new(),
                faults: HashMap::new(),
                opened: Vec::new(),
                default_fails: false,
            }),
            requests: AtomicU32::new(0),
        })
    }

    fn state(&self) -> std::sync::MutexGuard<'_, FakeState> {
        self.state.lock().unwrap()
    }

    /// Changes the default device of `source`, adding it if new.
    fn set_default(&self, source: Source, device: FakeDevice) {
        let mut state = self.state();
        state.defaults.insert(source, device.info.id.clone());
        state.devices.insert(device.info.id.clone(), device);
    }

    fn edit(&self, source: Source, f: impl FnOnce(&mut FakeDevice)) {
        let mut state = self.state();
        let id = state.defaults[&source].clone();
        f(state.devices.get_mut(&id).unwrap());
    }

    fn fault(&self, source: Source, code: &'static str) {
        self.state().faults[&source].report(code, "injected");
    }

    /// Advances the clock by `ms`, one buffer at a time, each time waiting until every
    /// open stream has delivered its audio up to the new time.
    fn advance(&self, ms: u64) {
        for _ in 0..ms.div_ceil(BUFFER_MS) {
            self.clock.advance(BUFFER_MS * 1_000_000);
            let now = self.clock.now_ns();
            let deadline = Instant::now() + PATIENCE;
            loop {
                let behind = self
                    .streams
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|p| p.next_end_ns.load(Ordering::Acquire) <= now);
                if !behind {
                    break;
                }
                assert!(Instant::now() < deadline, "a fake stream is stuck");
                std::thread::sleep(Duration::from_micros(100));
            }
        }
    }
}

struct FakeStream {
    device: FakeDevice,
    progress: Arc<Progress>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl ActiveStream for FakeStream {
    fn format(&self) -> StreamFormat {
        self.device.format
    }
    fn current_format(&self) -> Option<StreamFormat> {
        let reports = self.device.reports_rate.load(Ordering::Acquire);
        reports.then(|| StreamFormat {
            sample_rate: self.device.rate(),
            channels: self.device.format.channels,
        })
    }
    fn device(&self) -> DeviceInfo {
        self.device.info.clone()
    }
    fn backend(&self) -> &'static str {
        "fake"
    }
}

impl Drop for FakeStream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            thread.join().unwrap();
        }
        self.progress.next_end_ns.store(u64::MAX, Ordering::Release);
    }
}

/// Delivers the device's audio in 10 ms buffers as the clock reaches the end of each,
/// at the rate it really runs at, which may change between two buffers.
fn generate(
    clock: Arc<Clock>,
    device: FakeDevice,
    mut sink: FrameSink,
    progress: Arc<Progress>,
    stop: Arc<AtomicBool>,
) {
    let channels = usize::from(device.format.channels);
    let speed = 1.0 + device.ppm / 1e6;
    // Host time is `origin_ns + (n - origin_frame) / rate` since the last rate change.
    let mut rate = device.rate();
    let mut origin_ns = clock.now_ns() as f64 + device.first_sound_after.as_secs_f64() * 1e9;
    let mut origin_frame = 0u64;
    let host = |n: u64, rate: u32, origin_ns: f64, origin_frame: u64| {
        origin_ns + (n - origin_frame) as f64 * 1e9 / (f64::from(rate) * speed)
    };
    let mut start = 0u64;
    let mut before = 0.0;
    let mut buffer = Vec::new();
    for k in 0.. {
        if device.stall_after.is_some_and(|n| k >= n) {
            progress.next_end_ns.store(u64::MAX, Ordering::Release);
            while !stop.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(1));
            }
            return;
        }
        let now_rate = device.rate();
        if now_rate != rate {
            origin_ns = host(start, rate, origin_ns, origin_frame);
            origin_frame = start;
            rate = now_rate;
        }
        let frames = u64::from(rate) * BUFFER_MS / 1000;
        let at = |n: u64| host(n, rate, origin_ns, origin_frame);
        let end_ns = at(start + frames).ceil() as u64;
        progress.next_end_ns.store(end_ns, Ordering::Release);
        if !clock.wait_until(end_ns, &stop) {
            return;
        }
        buffer.clear();
        for n in start..start + frames {
            if device.signal == Signal::Channels {
                buffer.extend((1..=channels).map(|c| c as f32 / 10.0));
                continue;
            }
            let now = at(n);
            let period = CLICK_PERIOD_NS as f64;
            let click = n > 0 && (now / period).floor() > (before / period).floor();
            before = now;
            let value = match device.signal {
                Signal::Zeros | Signal::Channels => 0.0,
                Signal::Clicks | Signal::ToneAndClicks if click => 0.9,
                Signal::Clicks => 0.01 * ((n % 100) as f32 / 100.0 - 0.5),
                Signal::ToneAndClicks => {
                    let phase = (now / 1e9 * TONE_HZ).fract();
                    0.2 * (phase * std::f64::consts::TAU).sin() as f32
                }
            };
            buffer.extend(std::iter::repeat_n(value, channels));
        }
        sink.push(&buffer, channels, at(start) as u64);
        start += frames;
    }
}

impl CaptureBackend for FakeBackend {
    fn now_ns(&self) -> u64 {
        self.clock.now_ns()
    }

    fn microphone_permission(&self) -> PermissionState {
        self.state().microphone
    }

    fn request_microphone_permission(&self) -> PermissionState {
        self.requests.fetch_add(1, Ordering::Relaxed);
        let mut state = self.state();
        state.microphone = state.answer;
        state.answer
    }

    fn default_device(&self, source: Source) -> Result<Option<DeviceInfo>> {
        let state = self.state();
        if state.default_fails {
            return Err(CaptureError::new(error_code::DEVICE_UNAVAILABLE, "fake"));
        }
        Ok(state
            .defaults
            .get(&source)
            .map(|id| state.devices[id].info.clone()))
    }

    fn open(
        &self,
        source: Source,
        device: Option<&str>,
        sink: FrameSink,
        faults: FaultReporter,
    ) -> Result<Box<dyn ActiveStream>> {
        let mut state = self.state();
        if let Some(code) = state.fail_open.get(&source) {
            return Err(CaptureError::new(code, "fake failure"));
        }
        let id = device.map_or_else(|| state.defaults[&source].clone(), str::to_owned);
        let Some(fake) = state.devices.get_mut(&id) else {
            return Err(CaptureError::new(error_code::DEVICE_UNAVAILABLE, id));
        };
        let device = fake.clone();
        // Only the first stream of a device starts late or stalls.
        fake.first_sound_after = Duration::ZERO;
        fake.stall_after = None;
        state.faults.insert(source, faults);
        state.opened.push(id);
        drop(state);
        let stop = Arc::new(AtomicBool::new(false));
        // Behind until the thread has looked at the clock.
        let progress = Arc::new(Progress {
            next_end_ns: AtomicU64::new(0),
        });
        self.streams.lock().unwrap().push(progress.clone());
        let thread = {
            let (clock, device, progress, stop) = (
                self.clock.clone(),
                device.clone(),
                progress.clone(),
                stop.clone(),
            );
            std::thread::spawn(move || generate(clock, device, sink, progress, stop))
        };
        Ok(Box::new(FakeStream {
            device,
            progress,
            stop,
            thread: Some(thread),
        }))
    }
}

#[derive(Default)]
struct Collector {
    events: Mutex<Vec<CaptureEvent>>,
    levels: Mutex<Vec<Level>>,
}

impl CaptureObserver for Collector {
    fn level(&self, level: Level) {
        self.levels.lock().unwrap().push(level);
    }
    fn event(&self, event: CaptureEvent) {
        self.events.lock().unwrap().push(event);
    }
}

impl Collector {
    fn events(&self) -> Vec<CaptureEvent> {
        self.events.lock().unwrap().clone()
    }

    fn wait_for(&self, what: &str, test: impl Fn(&CaptureEvent) -> bool) -> CaptureEvent {
        let deadline = Instant::now() + PATIENCE;
        loop {
            if let Some(event) = self.events().into_iter().find(&test) {
                return event;
            }
            assert!(
                Instant::now() < deadline,
                "no {what} event: {:?}",
                self.events()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn problems(&self, source: Source) -> Vec<&'static str> {
        self.events()
            .into_iter()
            .filter_map(|e| match e {
                CaptureEvent::TrackProblem {
                    source: s, code, ..
                } if s == source => Some(code),
                _ => None,
            })
            .collect()
    }
}

fn tuning() -> Tuning {
    Tuning {
        device_poll: Duration::from_millis(10),
        stall_timeout: Duration::from_millis(150),
        retry_every: Duration::from_millis(20),
        writer_pass: Duration::from_millis(5),
        checkpoint_every: Duration::from_millis(50),
        silent_after: Duration::from_secs(1),
    }
}

struct Setup {
    dir: TempDir,
    backend: Arc<FakeBackend>,
    observer: Arc<Collector>,
    options: RecordingOptions,
}

fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let meeting = uuid::Uuid::now_v7();
    let mut options = RecordingOptions::new(dir.path(), meeting);
    options.tuning = tuning();
    Setup {
        dir,
        backend: FakeBackend::new(),
        observer: Arc::new(Collector::default()),
        options,
    }
}

impl Setup {
    fn start(&self) -> Result<Recording> {
        Recording::start(
            self.backend.clone(),
            self.options.clone(),
            self.observer.clone(),
        )
    }

    /// Lets `ms` of simulated time pass, every stream delivering its audio.
    fn run_for(&self, ms: u64) {
        self.backend.advance(ms);
    }

    /// Waits until `count` streams of `source` have been opened, so that a reopen has
    /// happened before the clock moves on.
    fn wait_for_streams(&self, source: Source, count: usize) {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let opened = self
                .observer
                .events()
                .iter()
                .filter(
                    |e| matches!(e, CaptureEvent::DeviceOpened { source: s, .. } if *s == source),
                )
                .count();
            if opened >= count {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "{source:?} opened {opened} times"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Waits until the writer has put `frames` frames in the WAV at `path`. The file is
    /// created when the stream opens, just after `start` returns.
    fn wait_for_file(&self, path: &Path, frames: u64) {
        let deadline = Instant::now() + PATIENCE;
        while wav::inspect(path).map_or(0, |info| info.file_frames) < frames {
            assert!(Instant::now() < deadline, "the writer did not catch up");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Advances the clock until an event shows up.
    fn run_until(&self, what: &str, test: impl Fn(&CaptureEvent) -> bool) {
        let deadline = Instant::now() + PATIENCE;
        while !self.observer.events().iter().any(&test) {
            assert!(
                Instant::now() < deadline,
                "no {what} event: {:?}",
                self.observer.events()
            );
            self.backend.advance(BUFFER_MS);
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn path(&self, relative: &Path) -> std::path::PathBuf {
        self.dir.path().join(relative)
    }

    fn audio_dir(&self) -> std::path::PathBuf {
        self.dir
            .path()
            .join(Library::meeting_audio_dir(self.options.meeting_id))
    }
}

/// Recording times (ms) of the clicks in a track, through its time line.
fn clicks_ms(setup: &Setup, track: &TrackSummary) -> Vec<f64> {
    let (format, samples) = wav::read(&setup.path(&track.audio_path)).unwrap();
    let timeline = Timeline::load(&setup.path(&track.timing_path)).unwrap();
    let channels = usize::from(format.channels);
    let mut clicks = Vec::new();
    let mut last: Option<usize> = None;
    for (i, frame) in samples.chunks_exact(channels).enumerate() {
        if frame[0] > 0.3 && last.is_none_or(|l| i - l > format.sample_rate as usize / 2) {
            clicks.push(timeline.recording_ms(i as f64));
            last = Some(i);
        }
    }
    clicks
}

/// Every expected click is found in `clicks` within `tolerance_ms`.
fn assert_clicks(name: &str, clicks: &[f64], expected: &[f64], tolerance_ms: f64) {
    assert!(!expected.is_empty());
    for t in expected {
        let nearest = clicks
            .iter()
            .map(|c| (c - t).abs())
            .fold(f64::INFINITY, f64::min);
        assert!(
            nearest < tolerance_ms,
            "{name}: click at {t:.3} ms found {nearest:.3} ms away; clicks {clicks:?}"
        );
    }
}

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

impl Setup {
    fn set_system(&self, f: impl FnOnce(&mut FakeDevice)) {
        self.backend.edit(Source::System, f);
    }
}

/// Stops a recording, keeping its start time for the checks.
fn recording_stop(s: &Setup, recording: Recording) -> (StartTime, RecordingSummary) {
    let start = StartTime(recording.start_ns());
    let summary = recording.stop().unwrap();
    for track in &summary.tracks {
        assert!(s.path(&track.audio_path).exists());
        // Stopped normally: the header already counts every frame.
        let info = wav::inspect(&s.path(&track.audio_path)).unwrap();
        assert_eq!(info.header_frames, info.file_frames);
        assert_eq!(info.file_frames, track.frames);
    }
    (start, summary)
}

/// The start time of a stopped recording.
#[derive(Debug)]
struct StartTime(u64);

impl StartTime {
    fn start_ns(&self) -> u64 {
        self.0
    }
}

fn expected_clicks_from(start: &StartTime, from_ms: f64, to_ms: f64) -> Vec<f64> {
    let start = start.start_ns();
    let first = start.div_ceil(CLICK_PERIOD_NS) * CLICK_PERIOD_NS;
    (0..)
        .map(|k| (first + k * CLICK_PERIOD_NS - start) as f64 / 1e6)
        .skip_while(|&t| t < from_ms)
        .take_while(|&t| t <= to_ms)
        .collect()
}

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

/// The sample rates of the `segment` lines of a track's sidecar.
fn segment_rates(setup: &Setup, track: &TrackSummary) -> Vec<u32> {
    Timeline::load(&setup.path(&track.timing_path))
        .unwrap()
        .lines()
        .iter()
        .filter_map(|l| match l {
            TimingLine::Segment { sample_rate, .. } => Some(*sample_rate),
            _ => None,
        })
        .collect()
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

/// The `interrupted` events of system audio with this code.
fn interruptions(setup: &Setup, code: &str) -> usize {
    setup
        .observer
        .events()
        .iter()
        .filter(|e| {
            matches!(e, CaptureEvent::TrackInterrupted { source: Source::System, code: c, .. } if *c == code)
        })
        .count()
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
    // Until the watch finds 24 kHz, and no further.
    let deadline = Instant::now() + PATIENCE;
    while !s
        .observer
        .problems(Source::System)
        .contains(&error_code::STREAM_RATE_MISMATCH)
    {
        assert!(Instant::now() < deadline, "the rate was never found");
        s.run_for(20);
        std::thread::sleep(Duration::from_millis(20));
    }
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
