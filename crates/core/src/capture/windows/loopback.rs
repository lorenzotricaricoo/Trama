//! System audio: a WASAPI loopback capture of the default output device, through `cpal`
//! (an input stream built on an output device).
//!
//! The loopback runs at the device's mix format, which can have more than two channels
//! (a 7.1 device, or a virtual surround one): the backend folds them to stereo, so that
//! the usual stereo of a call keeps its level once the writer mixes the track to mono.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use super::super::{
    ActiveStream, CaptureError, FaultReporter, FrameSink, Result, StreamFormat, error_code,
};
use super::{
    CpalStream, calibrate, capture_config, capture_host_ns, info, open_error, report, specific,
};

/// Frames folded to stereo at a time; WASAPI hands over 10 ms (480 frames at 48 kHz).
const SCRATCH_FRAMES: usize = 4_096;
/// -3 dB, the gain of the channels folded into both sides.
const SIDE_GAIN: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// Folds interleaved frames of `channels` (more than two) to interleaved stereo in `out`,
/// which must hold two samples per frame. The first two channels are front left and right
/// (`WAVEFORMATEXTENSIBLE` order); every other channel but the low-frequency one (the
/// fourth, from 5.1 up) goes to both sides at -3 dB.
fn fold_to_stereo(input: &[f32], channels: usize, out: &mut [f32]) {
    let lfe = if channels >= 6 { Some(3) } else { None };
    for (frame, pair) in input.chunks_exact(channels).zip(out.chunks_exact_mut(2)) {
        let rest: f32 = frame
            .iter()
            .enumerate()
            .skip(2)
            .filter(|(i, _)| Some(*i) != lfe)
            .map(|(_, s)| s)
            .sum();
        pair[0] = frame[0] + SIDE_GAIN * rest;
        pair[1] = frame[1] + SIDE_GAIN * rest;
    }
}

/// Copies a loopback buffer into the sink, folded to stereo when it has more channels.
/// Real-time: no locks, no allocation.
struct Delivery {
    sink: FrameSink,
    channels: usize,
    sample_rate: u32,
    scratch: Vec<f32>,
}

impl Delivery {
    fn push(&mut self, data: &[f32], host_ns: u64) {
        if self.channels <= 2 {
            self.sink.push(data, self.channels, host_ns);
            return;
        }
        let chunk = SCRATCH_FRAMES * self.channels;
        let mut done = 0u64;
        for input in data.chunks(chunk) {
            let frames = input.len() / self.channels;
            let out = &mut self.scratch[..frames * 2];
            fold_to_stereo(input, self.channels, out);
            let offset = done * 1_000_000_000 / u64::from(self.sample_rate.max(1));
            self.sink.push(out, 2, host_ns + offset);
            done += frames as u64;
        }
    }
}

pub(super) fn open(sink: FrameSink, faults: FaultReporter) -> Result<Box<dyn ActiveStream>> {
    // There is no permission to refuse; a refused stream is a failed one.
    let failed = error_code::DEVICE_OPEN_FAILED;
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .map(|d| specific(&host, d))
        .ok_or_else(|| CaptureError::new(error_code::NO_OUTPUT_DEVICE, ""))?;
    let config = device
        .default_output_config()
        .map_err(|e| open_error(&e, failed))?;
    let channels = usize::from(config.channels()).max(1);
    let sample_rate = config.sample_rate();
    let format = StreamFormat {
        sample_rate,
        channels: config.channels().min(2),
    };

    // Silence played on the device keeps its loopback delivering buffers while nothing
    // else plays: WASAPI sends none on an idle device. `cpal` fills the buffer with
    // silence before calling back.
    let keep_alive = device
        .build_output_stream::<f32, _, _>(
            config.config(),
            |data: &mut [f32], _: &cpal::OutputCallbackInfo| data.fill(0.0),
            {
                let faults = faults.clone();
                move |err: cpal::Error| report(&faults, &err)
            },
            None,
        )
        .map_err(|e| open_error(&e, failed))?;
    keep_alive.play().map_err(|e| open_error(&e, failed))?;

    let mut delivery = Delivery {
        sink,
        channels,
        sample_rate,
        scratch: vec![0.0; SCRATCH_FRAMES * 2],
    };
    let stream = device
        .build_input_stream::<f32, _, _>(
            capture_config(&config),
            move |data: &[f32], info: &cpal::InputCallbackInfo| {
                let host_ns = capture_host_ns(info.timestamp().capture);
                delivery.push(data, host_ns);
            },
            move |err: cpal::Error| report(&faults, &err),
            None,
        )
        .map_err(|e| open_error(&e, failed))?;
    calibrate(&stream);
    stream.play().map_err(|e| open_error(&e, failed))?;
    Ok(Box::new(CpalStream {
        _stream: stream,
        _keep_alive: Some(keep_alive),
        device: info(&device),
        format,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stereo_on_a_surround_device_keeps_its_level() {
        // 7.1: FL FR FC LFE BL BR SL SR, with a call playing on the front pair only.
        let frame = [0.5, -0.25, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        let mut out = [0.0; 2];
        fold_to_stereo(&frame, 8, &mut out);
        assert_eq!(out, [0.5, -0.25]);
    }

    #[test]
    fn the_centre_and_the_surrounds_go_to_both_sides_but_not_the_lfe() {
        let frame = [0.0, 0.0, 1.0, 1.0, 0.0, 0.0];
        let mut out = [0.0; 2];
        fold_to_stereo(&frame, 6, &mut out);
        assert!((out[0] - SIDE_GAIN).abs() < 1e-6 && (out[1] - SIDE_GAIN).abs() < 1e-6);
        // Quad (FL FR BL BR) has no LFE: the fourth channel is a rear one.
        let frame = [0.0, 0.0, 0.0, 1.0];
        fold_to_stereo(&frame, 4, &mut out);
        assert!((out[0] - SIDE_GAIN).abs() < 1e-6);
    }

    #[test]
    fn a_long_buffer_is_delivered_in_chunks_dated_by_their_first_frame() {
        let (sink, mut source, _) = crate::capture::backend::frame_channel();
        let mut delivery = Delivery {
            sink,
            channels: 8,
            sample_rate: 48_000,
            scratch: vec![0.0; SCRATCH_FRAMES * 2],
        };
        let frames = SCRATCH_FRAMES + 480;
        delivery.push(&vec![0.25; frames * 8], 1_000_000_000);
        let first = source.metas.pop().unwrap();
        let second = source.metas.pop().unwrap();
        assert!(source.metas.pop().is_err());
        assert_eq!(
            (first.host_ns, first.frames as usize),
            (1_000_000_000, SCRATCH_FRAMES)
        );
        let offset = SCRATCH_FRAMES as u64 * 1_000_000_000 / 48_000;
        assert_eq!(
            (second.host_ns, second.frames),
            (1_000_000_000 + offset, 480)
        );
        assert_eq!(source.samples.slots(), frames * 2);
        // Stereo passes through untouched.
        delivery.channels = 2;
        delivery.push(&[0.5; 960], 7);
        assert_eq!(source.metas.pop().unwrap().frames, 480);
    }

    #[test]
    fn several_frames_are_folded_in_order() {
        let input = [1.0, 2.0, 0.0, 3.0, 4.0, 0.0];
        let mut out = [0.0; 4];
        fold_to_stereo(&input, 3, &mut out);
        assert_eq!(out, [1.0, 2.0, 3.0, 4.0]);
    }
}
