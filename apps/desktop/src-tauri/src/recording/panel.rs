//! The recording panel: its window, shown, hidden and shrunk to a pill.

use tauri::{AppHandle, LogicalSize, Manager, Runtime, State, WebviewUrl, WebviewWindowBuilder};

use super::{Phase, RECORDING_WINDOW, Recorder, error_code};
use crate::command::{CommandError, CommandResult, INTERNAL};

/// Size of the panel, in logical pixels.
const PANEL_SIZE: (f64, f64) = (360.0, 380.0);

/// Size of the panel reduced to a pill.
const PILL_SIZE: (f64, f64) = (220.0, 52.0);

/// Distance of the panel from the top right corner of the screen.
const PANEL_MARGIN: f64 = 16.0;

/// Opens the panel at the top right of the main screen, or shows it again.
pub(super) fn open_panel<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    if let Some(window) = app.get_webview_window(RECORDING_WINDOW) {
        window.show()?;
        return window.set_focus();
    }
    let title = app.state::<Recorder>().texts().panel_title;
    let mut builder =
        WebviewWindowBuilder::new(app, RECORDING_WINDOW, WebviewUrl::App("index.html".into()))
            .title(&title)
            .inner_size(PANEL_SIZE.0, PANEL_SIZE.1)
            .resizable(false)
            .maximizable(false)
            .minimizable(false)
            .decorations(false)
            .transparent(true)
            .shadow(true)
            .always_on_top(true)
            .visible_on_all_workspaces(true)
            .skip_taskbar(true)
            // Hidden from screen sharing and screenshots where the system honors it.
            .content_protected(true);
    if let Some(monitor) = app.primary_monitor()? {
        let scale = monitor.scale_factor();
        let area = monitor.work_area();
        let right = f64::from(area.position.x) / scale + f64::from(area.size.width) / scale;
        let top = f64::from(area.position.y) / scale;
        builder = builder.position(right - PANEL_SIZE.0 - PANEL_MARGIN, top + PANEL_MARGIN);
    }
    #[cfg(target_os = "macos")]
    {
        use tauri::window::{Effect, EffectState, EffectsBuilder};
        builder = builder.effects(
            EffectsBuilder::new()
                .effect(Effect::HudWindow)
                .state(EffectState::Active)
                .radius(16.0)
                .build(),
        );
    }
    builder.build()?;
    Ok(())
}

/// Closes the panel without asking (it only hides when the user closes it).
pub(super) fn close_panel<R: Runtime>(app: &AppHandle<R>) {
    if let Some(window) = app.get_webview_window(RECORDING_WINDOW)
        && window.destroy().is_err()
    {
        trama_core::diagnostic!("WARN", "cannot close the recording panel");
    }
}

/// Shows the panel again after it was closed.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub fn show_recording_panel<R: Runtime>(
    app: AppHandle<R>,
    recorder: State<'_, Recorder>,
) -> CommandResult<()> {
    if !matches!(*recorder.phase(), Phase::Recording(_)) {
        return Err(CommandError::new(error_code::NOT_RECORDING));
    }
    open_panel(&app).map_err(|_| window_error("cannot show the recording panel"))
}

/// Shrinks the panel to a pill, or brings it back to its full size. The top right corner
/// stays where it is.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub fn set_recording_panel_compact<R: Runtime>(
    app: AppHandle<R>,
    compact: bool,
) -> CommandResult<()> {
    let Some(window) = app.get_webview_window(RECORDING_WINDOW) else {
        return Ok(());
    };
    let (width, height) = if compact { PILL_SIZE } else { PANEL_SIZE };
    let resize = || -> tauri::Result<()> {
        let scale = window.scale_factor()?;
        let position = window.outer_position()?.to_logical::<f64>(scale);
        let size = window.outer_size()?.to_logical::<f64>(scale);
        window.set_size(LogicalSize::new(width, height))?;
        window.set_position(tauri::LogicalPosition::new(
            position.x + size.width - width,
            position.y,
        ))
    };
    resize().map_err(|_| window_error("cannot resize the recording panel"))
}

/// A window of the panel that could not be shown or resized: `internal`, logged.
fn window_error(what: &str) -> CommandError {
    trama_core::diagnostic!("WARN", "{what}");
    CommandError::new(INTERNAL)
}
