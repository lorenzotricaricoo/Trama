//! The microphone: a shared-mode WASAPI capture stream through `cpal`.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use super::super::{
    ActiveStream, CaptureError, DeviceInfo, FaultReporter, FrameSink, Result, StreamFormat,
    error_code,
};
use super::{
    CpalStream, calibrate, capture_config, capture_host_ns, device_by_id, info, open_error, report,
    specific,
};

pub(super) fn input_devices() -> Result<Vec<DeviceInfo>> {
    let devices = cpal::default_host()
        .input_devices()
        .map_err(|e| CaptureError::new(error_code::DEVICE_OPEN_FAILED, e))?;
    Ok(devices.map(|d| info(&d)).collect())
}

/// The input device a stream would use: the pinned one, or the default one now.
pub(super) fn device(pinned: Option<&str>) -> Result<cpal::Device> {
    let host = cpal::default_host();
    match pinned {
        Some(id) => device_by_id(&host, id),
        None => host
            .default_input_device()
            .map(|d| specific(&host, d))
            .ok_or_else(|| CaptureError::new(error_code::NO_INPUT_DEVICE, "")),
    }
}

pub(super) fn open(
    pinned: Option<&str>,
    mut sink: FrameSink,
    faults: FaultReporter,
) -> Result<Box<dyn ActiveStream>> {
    let denied = error_code::MICROPHONE_DENIED;
    let device = device(pinned)?;
    let config = device
        .default_input_config()
        .map_err(|e| open_error(&e, denied))?;
    let format = StreamFormat {
        sample_rate: config.sample_rate(),
        channels: config.channels(),
    };
    let channels = usize::from(format.channels);
    let stream = device
        .build_input_stream::<f32, _, _>(
            capture_config(&config),
            move |data: &[f32], info: &cpal::InputCallbackInfo| {
                let host_ns = capture_host_ns(info.timestamp().capture);
                sink.push(data, channels, host_ns);
            },
            move |err: cpal::Error| report(&faults, &err),
            None,
        )
        .map_err(|e| open_error(&e, denied))?;
    calibrate(&stream);
    stream.play().map_err(|e| open_error(&e, denied))?;
    Ok(Box::new(CpalStream {
        _stream: stream,
        _keep_alive: None,
        device: info(&device),
        format,
    }))
}
