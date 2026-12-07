//! Capture tests, headless: fake devices on a simulated clock, the real recorder, writer
//! threads and files on disk.
//!
//! The clock only moves when a test advances it, and each step waits until every fake
//! stream has delivered its audio up to the new time: the result does not depend on how
//! fast the machine is. Wall time is only used to wait for the capture threads to react.
//!
//! The fake devices put a click on the host clock every whole second, so a test can
//! check where the same instant lands in each track after realignment.

mod failures;
mod rates;
mod reopen;
mod tracks;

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
