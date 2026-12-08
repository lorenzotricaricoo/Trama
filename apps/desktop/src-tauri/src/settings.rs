//! Bridge between the settings and the frontend: the app configuration on this Mac
//! ([`AppConfig`]), the settings kept in the library and the month's spend on language
//! models. Every failure reaches the frontend as a code it translates (A5).

mod library;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::Serialize;
use tauri::{AppHandle, Manager, Runtime, State};
use trama_core::config::{AppConfig, config_error, config_notice, resolve_path};
use trama_core::storage::StorageError;

use crate::command::{CommandError, CommandResult, INTERNAL, STORAGE, blocking};

pub use library::*;

/// Code of a setting the core refused.
pub const INVALID_SETTING: &str = "invalid_setting";
/// Code of a change of audio retention that would delete existing audio and that the
/// user has not confirmed.
pub const AUDIO_DELETION_UNCONFIRMED: &str = "audio_deletion_unconfirmed";
/// Code of *Let agents read this library* turned on when the local API could not start:
/// the setting stays off.
pub const LOCAL_API_FAILED: &str = "local_api_failed";

/// The app configuration and where the library is, owned by the app for its whole life.
pub struct Settings {
    /// The configuration file.
    pub path: PathBuf,
    pub config: Mutex<AppConfig>,
    /// The library opened at start.
    pub open_library: PathBuf,
    /// The library location when none is chosen.
    pub default_library: PathBuf,
    /// `TRAMA_LIBRARY` is set: the configured location is ignored.
    pub library_overridden: bool,
    /// The user's home folder, to recognise synced folders.
    pub home: Option<PathBuf>,
    /// The configuration file couldn't be read nor set aside: saving would destroy it.
    pub save_blocked: bool,
    /// Problems found at start, for the frontend to tell the user.
    pub notices: Vec<StartupNotice>,
}

/// A problem found at start (a `config_notice` code); Trama started anyway.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct StartupNotice {
    #[cfg_attr(test, specta(type = crate::bindings::unions::StartupNoticeCode))]
    pub code: &'static str,
    /// The folder or file it is about.
    pub path: Option<String>,
    /// The library open instead (`library_unavailable`): the user must see where new
    /// meetings go.
    pub open_library: Option<String>,
    /// The schema version the library was written with, and the newest this Trama reads
    /// (`library_newer`).
    pub found: Option<u32>,
    pub supported: Option<u32>,
    /// The newest backup's file name (`library_damaged`), when there is one.
    pub backup: Option<String>,
    /// The backups folder (`library_damaged`, `library_backup_failed`).
    pub backups_dir: Option<String>,
}

impl StartupNotice {
    pub fn new(code: &'static str, path: Option<&Path>) -> Self {
        Self {
            code,
            path: path.map(path_text),
            open_library: None,
            found: None,
            supported: None,
            backup: None,
            backups_dir: None,
        }
    }
}

impl Settings {
    pub fn config(&self) -> MutexGuard<'_, AppConfig> {
        self.config.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Applies `change` to the configuration and saves it; nothing changes if either fails.
    pub fn update(
        &self,
        change: impl FnOnce(&mut AppConfig) -> Result<(), &'static str>,
    ) -> CommandResult<AppConfig> {
        let mut config = self.config();
        let mut next = config.clone();
        change(&mut next)?;
        if self.save_blocked {
            return Err(CommandError::new(config_error::CONFIG_WRITE));
        }
        next.save(&self.path).map_err(|_| {
            trama_core::diagnostic!("WARN", "cannot save application settings");
            CommandError::new(config_error::CONFIG_WRITE)
        })?;
        *config = next.clone();
        Ok(next)
    }

    /// The library the app opens at the next start.
    pub fn next_library(&self) -> PathBuf {
        if self.library_overridden {
            return self.open_library.clone();
        }
        self.config()
            .library_dir
            .clone()
            .unwrap_or_else(|| self.default_library.clone())
    }
}

/// Where the library is, as the frontend sees it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct LibraryLocation {
    /// The library open now.
    pub current: String,
    /// The library opened at the next start.
    pub next: String,
    pub default: String,
    /// Set by `TRAMA_LIBRARY` in development: it can't be changed here.
    pub overridden: bool,
    /// The next start opens another library.
    pub restart_required: bool,
}

/// The app configuration, as the frontend sees it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct AppSettingsPayload {
    /// `None` follows macOS.
    pub interface_language: Option<String>,
    #[cfg_attr(test, specta(type = crate::bindings::unions::Theme))]
    pub theme: String,
    #[cfg_attr(test, specta(type = crate::bindings::unions::Accent))]
    pub accent: String,
    pub reduce_transparency: bool,
    pub reduce_motion: bool,
    /// A system notification when the curator asks new doubts.
    pub notify_doubts: bool,
    /// The app answers agents (`trama-mcp`) on the local API while it runs.
    pub agents_read_library: bool,
    /// Microphone by device id; `None` follows the system default.
    pub microphone: Option<String>,
    pub global_shortcut: String,
    pub default_global_shortcut: &'static str,
    /// Why the stored shortcut is not listening (`shortcut_taken`), if it is not.
    pub global_shortcut_error: Option<&'static str>,
    pub library: LibraryLocation,
    pub log_directory: Option<String>,
}

pub fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn location(settings: &Settings) -> LibraryLocation {
    let next = settings.next_library();
    LibraryLocation {
        current: path_text(&settings.open_library),
        restart_required: resolve_path(&next) != resolve_path(&settings.open_library),
        next: path_text(&next),
        default: path_text(&settings.default_library),
        overridden: settings.library_overridden,
    }
}

fn payload(settings: &Settings, shortcut_error: Option<&'static str>) -> AppSettingsPayload {
    let config = settings.config().clone();
    AppSettingsPayload {
        interface_language: config.interface_language,
        theme: config.theme,
        accent: config.accent,
        reduce_transparency: config.reduce_transparency,
        reduce_motion: config.reduce_motion,
        notify_doubts: config.notify_doubts,
        agents_read_library: config.agents_read_library,
        microphone: config.microphone,
        global_shortcut: config.global_shortcut,
        default_global_shortcut: trama_core::config::DEFAULT_GLOBAL_SHORTCUT,
        global_shortcut_error: shortcut_error,
        library: location(settings),
        log_directory: trama_core::diagnostics::directory().map(path_text),
    }
}

/// A storage error of a setting as a code: one the core refused is `invalid_setting`,
/// anything else `storage`; its kind goes to the log.
pub fn storage_code(err: StorageError) -> CommandError {
    trama_core::diagnostic!("WARN", "settings storage error: {}", err.code());
    match err {
        StorageError::Invalid(_) => CommandError::new(INVALID_SETTING),
        _ => CommandError::new(STORAGE),
    }
}

/// The app configuration.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub fn app_settings(
    settings: State<'_, Settings>,
    shortcut: State<'_, crate::shortcut::GlobalShortcut>,
) -> AppSettingsPayload {
    payload(&settings, shortcut.error())
}

/// Sets the interface language (`None` follows macOS), translates the native menus again
/// and returns the locale now in use.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub fn set_interface_language<R: Runtime>(
    app: AppHandle<R>,
    settings: State<'_, Settings>,
    language: Option<String>,
) -> CommandResult<String> {
    settings.update(|config| config.set_interface_language(language.as_deref()))?;
    crate::apply_locale(&app).map_err(|_| {
        trama_core::diagnostic!("WARN", "cannot translate the menus again");
        CommandError::new(INTERNAL)
    })
}

/// Sets the theme and the accent colour.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub fn set_appearance(
    app: AppHandle,
    settings: State<'_, Settings>,
    theme: String,
    accent: String,
) -> CommandResult<()> {
    let config = settings.update(|config| config.set_appearance(&theme, &accent))?;
    app.set_theme(native_theme(&config.theme));
    crate::dock_icon::show(&app, &config.accent);
    Ok(())
}

/// The macOS appearance for a theme: forcing it makes the window's vibrancy (sidebar,
/// glass) match the chosen theme instead of the system one. `None` follows the system.
pub fn native_theme(theme: &str) -> Option<tauri::Theme> {
    match theme {
        "light" => Some(tauri::Theme::Light),
        "dark" => Some(tauri::Theme::Dark),
        _ => None,
    }
}

/// Keeps the window opaque even when macOS keeps transparency on.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub fn set_reduce_transparency(settings: State<'_, Settings>, enabled: bool) -> CommandResult<()> {
    settings
        .update(|config| {
            config.reduce_transparency = enabled;
            Ok(())
        })
        .map(drop)
}

/// Turns transitions off even when macOS keeps motion on.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub fn set_reduce_motion(settings: State<'_, Settings>, enabled: bool) -> CommandResult<()> {
    settings
        .update(|config| {
            config.reduce_motion = enabled;
            Ok(())
        })
        .map(drop)
}

/// Turns the notification of new doubts on or off.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub fn set_notify_doubts(settings: State<'_, Settings>, enabled: bool) -> CommandResult<()> {
    settings
        .update(|config| {
            config.notify_doubts = enabled;
            Ok(())
        })
        .map(drop)
}

/// Lets agents read this library, or stops them: starts or stops the local API (ADR 0011)
/// at once. When it cannot start, the setting is saved off again and the answer is
/// `local_api_failed`: the setting is never on while nothing answers agents.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub fn set_agents_read_library<R: Runtime>(
    app: AppHandle<R>,
    settings: State<'_, Settings>,
    enabled: bool,
) -> CommandResult<()> {
    // No local API on this system: nothing would answer.
    #[cfg(not(any(unix, windows)))]
    if enabled {
        let _ = app;
        return Err(CommandError::new(LOCAL_API_FAILED));
    }
    settings.update(|config| {
        config.agents_read_library = enabled;
        Ok(())
    })?;
    #[cfg(any(unix, windows))]
    crate::local_api::apply_or_turn_off(&app).map_err(|_| CommandError::new(LOCAL_API_FAILED))?;
    Ok(())
}

/// Sets the microphone (`None` follows the system default). The recording flow reads it.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub fn set_microphone(settings: State<'_, Settings>, device: Option<String>) -> CommandResult<()> {
    settings
        .update(|config| {
            config.microphone = device.filter(|id| !id.is_empty());
            Ok(())
        })
        .map(drop)
}

/// Sets the global shortcut that starts and stops recording, and listens for it instead of
/// the current one. A shortcut that macOS or Trama already uses, or that cannot be
/// registered, is refused and the current one stays.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub fn set_global_shortcut<R: Runtime>(
    app: AppHandle<R>,
    settings: State<'_, Settings>,
    shortcut: String,
) -> CommandResult<()> {
    if !trama_core::config::is_valid_shortcut(&shortcut) {
        return Err(CommandError::new(config_error::INVALID_SHORTCUT));
    }
    crate::shortcut::replace(&app, &shortcut, || {
        settings
            .update(|config| config.set_global_shortcut(&shortcut))
            .map(drop)
    })?;
    crate::tray::refresh(&app);
    Ok(())
}

/// A microphone, as the frontend sees it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct InputDevice {
    pub id: String,
    pub name: String,
}

/// The microphones connected now and the system default.
#[derive(Debug, Clone, Serialize, PartialEq, Default)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct InputDevices {
    pub devices: Vec<InputDevice>,
    pub default_id: Option<String>,
}

/// The microphones connected now. Fails with a capture error code.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn input_devices(app: AppHandle) -> CommandResult<InputDevices> {
    blocking(app, |_| list_input_devices()).await
}

#[cfg(target_os = "macos")]
fn list_input_devices() -> CommandResult<InputDevices> {
    use trama_core::capture::macos::MacBackend;
    use trama_core::capture::{CaptureBackend, Source};

    let backend = MacBackend::new();
    let to_code = |err: trama_core::capture::CaptureError| {
        trama_core::diagnostic!("WARN", "cannot list the microphones");
        CommandError::new(err.code)
    };
    let devices = backend.input_devices().map_err(to_code)?;
    let default_id = backend
        .default_device(Source::Microphone)
        .map_err(to_code)?
        .map(|device| device.id);
    Ok(InputDevices {
        devices: devices
            .into_iter()
            .map(|device| InputDevice {
                id: device.id,
                name: device.name,
            })
            .collect(),
        default_id,
    })
}

#[cfg(windows)]
fn list_input_devices() -> CommandResult<InputDevices> {
    use trama_core::capture::windows::WindowsBackend;
    use trama_core::capture::{CaptureBackend, Source};

    let backend = WindowsBackend::new();
    let to_code = |err: trama_core::capture::CaptureError| {
        trama_core::diagnostic!("WARN", "cannot list the microphones");
        CommandError::new(err.code)
    };
    let devices = backend.input_devices().map_err(to_code)?;
    let default_id = backend
        .default_device(Source::Microphone)
        .map_err(to_code)?
        .map(|device| device.id);
    Ok(InputDevices {
        devices: devices
            .into_iter()
            .map(|device| InputDevice {
                id: device.id,
                name: device.name,
            })
            .collect(),
        default_id,
    })
}

#[cfg(not(any(target_os = "macos", windows)))]
fn list_input_devices() -> CommandResult<InputDevices> {
    Ok(InputDevices::default())
}

/// A folder chosen for the library, checked.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ChosenFolder {
    pub path: String,
    /// Accepted with a caveat (a `config_warning` code).
    pub warning: Option<&'static str>,
    /// Refused (a `config_error` code).
    pub error: Option<&'static str>,
}

/// Checks a folder; the path returned is the resolved one (links and `..` followed),
/// which is what gets stored.
fn check_folder(settings: &Settings, path: &Path) -> ChosenFolder {
    match trama_core::config::check_library_dir(path, settings.home.as_deref()) {
        Ok(checked) => ChosenFolder {
            path: path_text(&checked.path),
            warning: checked.warning,
            error: None,
        },
        Err(error) => ChosenFolder {
            path: path_text(path),
            warning: None,
            error: Some(error),
        },
    }
}

/// Asks for a folder for the library with the system dialog and checks it; nothing is
/// saved. `None` if the user cancelled.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn choose_library_folder(app: AppHandle) -> CommandResult<Option<ChosenFolder>> {
    blocking(app, |app| {
        use tauri_plugin_dialog::DialogExt;
        let settings = app.state::<Settings>();
        let start = settings
            .next_library()
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default();
        let picked = app
            .dialog()
            .file()
            .set_directory(start)
            .set_can_create_directories(true)
            .blocking_pick_folder();
        Ok(picked
            .and_then(|path| path.into_path().ok())
            .map(|path| check_folder(&settings, &path)))
    })
    .await
}

/// Sets where the library is opened at the next start (`None`: the default location).
/// The open library is not moved, copied or closed: the user is told a restart is needed.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub fn set_library_location(
    settings: State<'_, Settings>,
    path: Option<String>,
) -> CommandResult<LibraryLocation> {
    set_location(&settings, path)
}

fn set_location(settings: &Settings, path: Option<String>) -> CommandResult<LibraryLocation> {
    let dir = match path {
        Some(path) => {
            let checked =
                trama_core::config::check_library_dir(Path::new(&path), settings.home.as_deref())
                    .map_err(CommandError::new)?;
            // The default location is stored as "no choice", so it follows the app.
            let default = resolve_path(&settings.default_library);
            (checked.path != default).then_some(checked.path)
        }
        None => None,
    };
    settings.update(|config| {
        config.library_dir = dir;
        Ok(())
    })?;
    Ok(location(settings))
}

/// Problems found at start, to tell the user: a configuration file set aside, a library
/// that couldn't be opened. Once a damaged library was restored from a backup and is
/// open (#404), it is no longer said to be damaged.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub fn startup_notices(app: AppHandle, settings: State<'_, Settings>) -> Vec<StartupNotice> {
    current_notices(
        &settings.notices,
        app.try_state::<crate::jobs::Core>().is_some(),
    )
}

/// The notices found at start that still hold, `library_open` saying whether a library
/// is open now.
fn current_notices(notices: &[StartupNotice], library_open: bool) -> Vec<StartupNotice> {
    notices
        .iter()
        .filter(|notice| !(library_open && notice.code == config_notice::LIBRARY_DAMAGED))
        .cloned()
        .collect()
}

/// Shows the open library in the Finder (the File Explorer on Windows).
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub fn reveal_library(settings: State<'_, Settings>) -> CommandResult<()> {
    show_folder(&settings.open_library)
}

/// Shows the folder of the diagnostic log in the Finder (the File Explorer on Windows),
/// creating it if nothing was logged yet (#195).
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub fn reveal_logs() -> CommandResult<()> {
    let path = trama_core::diagnostics::directory().ok_or_else(|| CommandError::new(INTERNAL))?;
    std::fs::create_dir_all(path).map_err(|err| {
        trama_core::diagnostic!("WARN", "cannot create the log folder: io:{:?}", err.kind());
        CommandError::new(INTERNAL)
    })?;
    show_folder(path)
}

/// The command that opens a folder in the File Explorer: `explorer.exe` with the folder as
/// its only argument. Explorer reports failure (exit code 1) even when it opened the folder,
/// so only a failure to start it counts.
#[cfg(any(windows, test))]
fn explorer_command(folder: &Path) -> std::process::Command {
    let mut command = std::process::Command::new("explorer.exe");
    command.arg(folder);
    command
}

fn show_folder(path: &Path) -> CommandResult<()> {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("/usr/bin/open")
            .arg("--")
            .arg(path)
            .spawn()
            .map(drop)
            .map_err(|err| {
                trama_core::diagnostic!(
                    "WARN",
                    "cannot show a folder in the Finder: io:{:?}",
                    err.kind()
                );
                CommandError::new(INTERNAL)
            })
    }
    #[cfg(windows)]
    {
        explorer_command(path).spawn().map(drop).map_err(|err| {
            trama_core::diagnostic!(
                "WARN",
                "cannot show a folder in the File Explorer: io:{:?}",
                err.kind()
            );
            CommandError::new(INTERNAL)
        })
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = path;
        Err(CommandError::new(INTERNAL))
    }
}
