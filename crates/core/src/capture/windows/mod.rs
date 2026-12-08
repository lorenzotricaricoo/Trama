//! The Windows backend: the microphone and the system audio through WASAPI, by way of
//! `cpal`, as established by the spike of #347 (`docs/architecture/audio-capture.md`).
//!
//! - The microphone is a shared-mode capture stream on the chosen input device, or on the
//!   default one.
//! - System audio is a loopback capture of the default output device: `cpal` opens one
//!   when an input stream is built on an output device. WASAPI delivers no loopback
//!   packets while nothing plays, so a stream of silence is kept playing on the same
//!   device for as long as the loopback runs: the track then flows without gaps and the
//!   supervisor does not take a quiet call for a stalled stream.
//! - Every buffer is stamped on one clock, [`host_time_ns`]: WASAPI stamps the first
//!   frame of each buffer with `QueryPerformanceCounter`, which is mapped to that clock by
//!   an offset measured once ([`calibrate`]).
//!
//! Streams are opened on a specific endpoint, never on `cpal`'s "default device" handle:
//! the supervisor polls the default device and reopens the stream when it changes, and a
//! device that disappears ends its stream with [`error_code::DEVICE_UNAVAILABLE`].
//!
//! No `unsafe` code: `cpal` holds all of it.

mod loopback;
mod mic;
mod permission;

use std::sync::OnceLock;
use std::time::Instant;

use cpal::traits::{DeviceTrait, HostTrait};
use cpal::{DeviceId, ErrorKind};

use super::{
    ActiveStream, CaptureBackend, CaptureError, DeviceInfo, FaultReporter, FrameSink,
    PermissionState, Result, Source, StreamFormat, error_code,
};

/// Origin of [`host_time_ns`]: the first time any part of the backend reads the clock.
static EPOCH: OnceLock<Instant> = OnceLock::new();

/// Host time in nanoseconds, the clock of every buffer time stamp: monotonic, from the
/// first time it is read in this process. [`Instant`] reads `QueryPerformanceCounter` on
/// Windows, the clock of WASAPI's time stamps.
pub fn host_time_ns() -> u64 {
    let epoch = *EPOCH.get_or_init(Instant::now);
    epoch.elapsed().as_nanos() as u64
}

/// [`host_time_ns`] minus `QueryPerformanceCounter` time, measured once (see
/// [`calibrate`]): both tracks map their time stamps the same way.
static QPC_OFFSET: OnceLock<u64> = OnceLock::new();

/// Nanoseconds of a `cpal` time stamp.
fn instant_ns(instant: cpal::StreamInstant) -> u64 {
    instant.as_nanos() as u64
}

/// Measures, the first time, how far [`host_time_ns`] is from the
/// `QueryPerformanceCounter` time `cpal` stamps buffers with, by reading both side by
/// side: the tightest of a few readings, within a microsecond or two.
fn calibrate(stream: &cpal::Stream) {
    QPC_OFFSET.get_or_init(|| {
        let mut best = (u64::MAX, 0);
        for _ in 0..8 {
            let before = host_time_ns();
            let qpc = instant_ns(cpal::traits::StreamTrait::now(stream));
            let after = host_time_ns();
            let width = after - before;
            if width < best.0 {
                best = (width, qpc.saturating_sub(before + width / 2));
            }
        }
        best.1
    });
}

/// Host time of the first frame of a buffer, from its `QueryPerformanceCounter` capture
/// time stamp. Before [`calibrate`] (never: streams are calibrated before they start),
/// the time of the callback.
fn capture_host_ns(capture: cpal::StreamInstant) -> u64 {
    match QPC_OFFSET.get() {
        Some(&offset) => to_host_ns(instant_ns(capture), offset),
        None => host_time_ns(),
    }
}

/// A `QueryPerformanceCounter` time in nanoseconds, on [`host_time_ns`]'s clock.
fn to_host_ns(qpc_ns: u64, offset: u64) -> u64 {
    qpc_ns.saturating_sub(offset)
}

/// How much audio WASAPI holds for a capture stream until it is read. Callbacks still come
/// every device period (10 ms); with `cpal`'s default (the minimum, about one period) a
/// busy computer that reads late loses a packet now and then, as 20 ms holes in the
/// loopback showed under load.
const CAPTURE_BUFFER_MS: u32 = 200;

/// The stream configuration of a capture stream: the device's format, with a buffer of
/// [`CAPTURE_BUFFER_MS`].
fn capture_config(config: &cpal::SupportedStreamConfig) -> cpal::StreamConfig {
    let mut stream = config.config();
    stream.buffer_size = cpal::BufferSize::Fixed(capture_buffer_frames(stream.sample_rate));
    stream
}

fn capture_buffer_frames(sample_rate: u32) -> u32 {
    (sample_rate / 1000).max(1) * CAPTURE_BUFFER_MS
}

/// The Windows capture backend.
#[derive(Debug)]
pub struct WindowsBackend {
    _private: (),
}

impl Default for WindowsBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowsBackend {
    pub fn new() -> Self {
        // Start the clock now, so the first buffers are not before its origin.
        host_time_ns();
        Self { _private: () }
    }

    /// Input devices, for a microphone picker.
    pub fn input_devices(&self) -> Result<Vec<DeviceInfo>> {
        mic::input_devices()
    }
}

impl CaptureBackend for WindowsBackend {
    fn now_ns(&self) -> u64 {
        host_time_ns()
    }

    fn microphone_permission(&self) -> PermissionState {
        permission::microphone()
    }

    fn request_microphone_permission(&self) -> PermissionState {
        // Windows never asks a desktop app: the setting is on or off.
        permission::microphone()
    }

    fn probe_system_audio_permission(&self) -> PermissionState {
        // Windows has no permission for the loopback of an output device.
        PermissionState::Granted
    }

    fn default_device(&self, source: Source) -> Result<Option<DeviceInfo>> {
        let host = cpal::default_host();
        let device = match source {
            Source::Microphone => host.default_input_device(),
            Source::System => host.default_output_device(),
        };
        Ok(device.map(|d| info(&d)))
    }

    fn open(
        &self,
        source: Source,
        device: Option<&str>,
        sink: FrameSink,
        faults: FaultReporter,
    ) -> Result<Box<dyn ActiveStream>> {
        match source {
            Source::Microphone => mic::open(device, sink, faults),
            Source::System => loopback::open(sink, faults),
        }
    }
}

fn info(device: &cpal::Device) -> DeviceInfo {
    DeviceInfo {
        id: device.id().map(|id| id.to_string()).unwrap_or_default(),
        name: device
            .description()
            .map(|d| d.name().to_owned())
            .unwrap_or_default(),
    }
}

/// The endpoint `device` stands for now. `cpal`'s default devices follow the system
/// default and report its changes as stream errors; a specific endpoint lets the
/// supervisor decide when to move.
fn specific(host: &cpal::Host, device: cpal::Device) -> cpal::Device {
    device
        .id()
        .ok()
        .and_then(|id| host.device_by_id(&id))
        .unwrap_or(device)
}

/// The device stored in settings as `id`: `wasapi:` and the endpoint id, which stays the
/// same while the device is installed.
fn device_by_id(host: &cpal::Host, id: &str) -> Result<cpal::Device> {
    let unavailable = || CaptureError::new(error_code::DEVICE_UNAVAILABLE, id);
    let parsed: DeviceId = id.parse().map_err(|_| unavailable())?;
    host.device_by_id(&parsed).ok_or_else(unavailable)
}

/// `E_ACCESSDENIED` as `cpal` prints it: an `HRESULT` turned into an OS error, whose
/// number does not depend on the language of Windows (its text does).
const ACCESS_DENIED: &str = "(os error -2147024891)";

/// Whether `cpal` refused a stream because the privacy settings block the microphone:
/// WASAPI then fails with `E_ACCESSDENIED`, which `cpal` reports as a backend error.
fn is_access_denied(kind: ErrorKind, message: &str) -> bool {
    kind == ErrorKind::PermissionDenied || message.contains(ACCESS_DENIED)
}

/// The code of an error opening a stream.
fn open_error_code(kind: ErrorKind, message: &str, denied: &'static str) -> &'static str {
    if is_access_denied(kind, message) {
        return denied;
    }
    match kind {
        ErrorKind::DeviceNotAvailable => error_code::DEVICE_UNAVAILABLE,
        _ => error_code::DEVICE_OPEN_FAILED,
    }
}

fn open_error(err: &cpal::Error, denied: &'static str) -> CaptureError {
    let message = err.to_string();
    CaptureError::new(open_error_code(err.kind(), &message, denied), message)
}

/// What a stream error means for the supervisor: `None` when the stream keeps running.
fn fault_code(kind: ErrorKind) -> Option<&'static str> {
    match kind {
        // WASAPI flags a discontinuity on the first packet of nearly every stream, and the
        // writer pads real gaps from the time stamps anyway.
        ErrorKind::Xrun | ErrorKind::DeviceChanged | ErrorKind::RealtimeDenied => None,
        ErrorKind::DeviceNotAvailable => Some(error_code::DEVICE_UNAVAILABLE),
        _ => Some(error_code::STREAM_FAILED),
    }
}

/// Reports a stream error to the supervisor unless the stream keeps running.
fn report(faults: &FaultReporter, err: &cpal::Error) {
    if let Some(code) = fault_code(err.kind()) {
        faults.report(code, err);
    }
}

/// A running `cpal` capture stream. Dropping it stops the stream (and, for system audio,
/// the silence that keeps the loopback flowing).
struct CpalStream {
    _stream: cpal::Stream,
    _keep_alive: Option<cpal::Stream>,
    device: DeviceInfo,
    format: StreamFormat,
}

impl ActiveStream for CpalStream {
    fn format(&self) -> StreamFormat {
        self.format
    }
    fn device(&self) -> DeviceInfo {
        self.device.clone()
    }
    fn backend(&self) -> &'static str {
        "wasapi"
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_time_stamp_moves_by_the_offset() {
        assert_eq!(
            to_host_ns(2_206_589_000_000, 2_206_000_000_000),
            589_000_000
        );
        // Captured before the clock's origin: dated at the origin.
        assert_eq!(to_host_ns(5, 10), 0);
    }

    #[test]
    fn the_time_stamps_of_a_stream_land_on_the_clock() {
        let Some(device) = cpal::default_host().default_output_device() else {
            return;
        };
        let Ok(config) = device.default_output_config() else {
            return;
        };
        // Built, never started: nothing plays.
        let Ok(stream) = device.build_output_stream::<f32, _, _>(
            config.config(),
            |_: &mut [f32], _: &cpal::OutputCallbackInfo| {},
            |_| {},
            None,
        ) else {
            return;
        };
        calibrate(&stream);
        let now = cpal::traits::StreamTrait::now(&stream);
        let ours = host_time_ns();
        let mapped = capture_host_ns(now);
        // The two clocks are read one after the other and the offset is the middle of an
        // interval, so the mapped time can fall a little on either side of ours, and
        // further when the computer is busy. What must hold is that they are the same
        // clock: a wrong offset is off by the time since the computer started.
        assert!(mapped.abs_diff(ours) < 50_000_000, "{mapped} {ours}");
    }

    #[test]
    fn a_capture_buffer_holds_200_ms() {
        assert_eq!(capture_buffer_frames(48_000), 9_600);
        assert_eq!(capture_buffer_frames(44_100), 8_800);
        assert_eq!(capture_buffer_frames(16_000), 3_200);
    }

    #[test]
    fn the_clock_is_monotonic() {
        let a = host_time_ns();
        std::thread::sleep(Duration::from_millis(2));
        let b = WindowsBackend::new().now_ns();
        assert!(b >= a + 2_000_000, "{a} -> {b}");
    }

    #[test]
    fn a_refused_microphone_is_recognised_in_any_language() {
        let denied = error_code::MICROPHONE_DENIED;
        let english = "Failed to initialize audio client: Access is denied. (os error -2147024891)";
        let italian = "Failed to initialize audio client: Accesso negato. (os error -2147024891)";
        for message in [english, italian] {
            assert_eq!(
                open_error_code(ErrorKind::BackendError, message, denied),
                denied
            );
        }
        // What `cpal` prints: the `HRESULT` as an OS error.
        let printed = std::io::Error::from_raw_os_error(0x8007_0005_u32 as i32).to_string();
        assert!(printed.ends_with(ACCESS_DENIED), "{printed}");
        assert_eq!(
            open_error_code(ErrorKind::PermissionDenied, "", denied),
            denied
        );
        assert_eq!(
            open_error_code(ErrorKind::DeviceNotAvailable, "gone", denied),
            error_code::DEVICE_UNAVAILABLE
        );
        assert_eq!(
            open_error_code(
                ErrorKind::UnsupportedConfig,
                "(os error -2147024890)",
                denied
            ),
            error_code::DEVICE_OPEN_FAILED
        );
    }

    #[test]
    fn only_lost_streams_are_reopened() {
        assert_eq!(fault_code(ErrorKind::Xrun), None);
        assert_eq!(fault_code(ErrorKind::DeviceChanged), None);
        assert_eq!(
            fault_code(ErrorKind::DeviceNotAvailable),
            Some(error_code::DEVICE_UNAVAILABLE)
        );
        assert_eq!(
            fault_code(ErrorKind::StreamInvalidated),
            Some(error_code::STREAM_FAILED)
        );
        assert_eq!(
            fault_code(ErrorKind::BackendError),
            Some(error_code::STREAM_FAILED)
        );
    }

    #[test]
    fn a_stored_id_that_is_not_a_device_is_unavailable() {
        let host = cpal::default_host();
        for id in [
            "",
            "not an id",
            "wasapi:{0.0.1.00000000}.{00000000-0000-0000-0000-000000000000}",
        ] {
            let err = device_by_id(&host, id).unwrap_err();
            assert_eq!(err.code, error_code::DEVICE_UNAVAILABLE, "{id}");
        }
    }
}
