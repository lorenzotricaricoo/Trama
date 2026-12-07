//! Microphone access.
//!
//! Windows does not ask a desktop app for the microphone: "Let desktop apps access your
//! microphone" (Settings › Privacy & security › Microphone) is on or off, and when it is
//! off WASAPI refuses to initialize a capture stream with `E_ACCESSDENIED`. The only
//! check is to initialize one: a stream is built on the default input and dropped without
//! being started, so no audio is captured.

use cpal::traits::DeviceTrait;

use super::super::{PermissionState, error_code};
use super::{mic, open_error};

/// Microphone access, by initializing a stream on the default input. `Unknown` when there
/// is no input device or the stream fails for another reason.
pub(super) fn microphone() -> PermissionState {
    let Ok(device) = mic::device(None) else {
        return PermissionState::Unknown;
    };
    let config = match device.default_input_config() {
        Ok(config) => config,
        Err(err) => return state_of(&err),
    };
    match device.build_input_stream::<f32, _, _>(
        config.config(),
        |_: &[f32], _: &cpal::InputCallbackInfo| {},
        |_| {},
        None,
    ) {
        // Dropped unstarted.
        Ok(_stream) => PermissionState::Granted,
        Err(err) => state_of(&err),
    }
}

fn state_of(err: &cpal::Error) -> PermissionState {
    let denied = error_code::MICROPHONE_DENIED;
    if open_error(err, denied).code == denied {
        PermissionState::Denied
    } else {
        PermissionState::Unknown
    }
}
