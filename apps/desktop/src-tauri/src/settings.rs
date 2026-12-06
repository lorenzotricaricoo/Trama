//! Bridge between the settings and the frontend: the app configuration on this Mac
//! ([`AppConfig`]), the settings kept in the library and the month's spend on language
//! models. Every failure reaches the frontend as a code it translates (A5).

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, Runtime, State};
use trama_core::config::{AppConfig, config_error, resolve_path};
use trama_core::jobs::lock;
use trama_core::storage::{
    AudioRetention, BudgetStatus, HeldAudio, Library, LibrarySettings, RetentionImpact,
    SettingsError, StorageError, UsageSettings,
};

use crate::command::{CommandError, CommandResult, INTERNAL, STORAGE, blocking, core};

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
}

impl StartupNotice {
    pub fn new(code: &'static str, path: Option<&Path>) -> Self {
        Self {
            code,
            path: path.map(path_text),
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
    // No local API here yet (a named pipe on Windows): nothing would answer.
    #[cfg(not(unix))]
    if enabled {
        let _ = app;
        return Err(CommandError::new(LOCAL_API_FAILED));
    }
    settings.update(|config| {
        config.agents_read_library = enabled;
        Ok(())
    })?;
    #[cfg(unix)]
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

#[cfg(not(target_os = "macos"))]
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
/// that couldn't be opened.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub fn startup_notices(settings: State<'_, Settings>) -> Vec<StartupNotice> {
    settings.notices.clone()
}

/// Shows the open library in the Finder.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub fn reveal_library(settings: State<'_, Settings>) -> CommandResult<()> {
    show_folder(&settings.open_library)
}

/// Shows the folder of the diagnostic log in the Finder, creating it if nothing was
/// logged yet (#195).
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
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        Err(CommandError::new(INTERNAL))
    }
}

/// The library settings, as the frontend sees them. Amounts are in millionths of the
/// currency unit.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct LibrarySettingsPayload {
    pub meeting_language: String,
    /// `never`, `7_days`, `30_days` or `always`.
    #[cfg_attr(test, specta(type = crate::bindings::unions::Retention))]
    pub audio_retention: String,
    pub currency: String,
    pub monthly_budget_micros: Option<u64>,
    pub warn_percent: u8,
    pub enforce_budget: bool,
}

impl From<LibrarySettings> for LibrarySettingsPayload {
    fn from(settings: LibrarySettings) -> Self {
        Self {
            meeting_language: settings.meeting_language,
            audio_retention: settings.audio_retention.as_str().to_owned(),
            currency: settings.usage.currency,
            monthly_budget_micros: settings.usage.monthly_budget_micros,
            warn_percent: settings.usage.warn_percent,
            enforce_budget: settings.usage.enforce_budget,
        }
    }
}

impl TryFrom<LibrarySettingsPayload> for LibrarySettings {
    type Error = CommandError;

    fn try_from(payload: LibrarySettingsPayload) -> Result<Self, Self::Error> {
        let audio_retention: AudioRetention = payload
            .audio_retention
            .parse()
            .map_err(|_| CommandError::new(INVALID_SETTING))?;
        Ok(Self {
            meeting_language: payload.meeting_language,
            audio_retention,
            usage: UsageSettings {
                currency: payload.currency,
                monthly_budget_micros: payload.monthly_budget_micros,
                warn_percent: payload.warn_percent,
                enforce_budget: payload.enforce_budget,
            },
        })
    }
}

/// The settings kept in the library.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn library_settings(app: AppHandle) -> CommandResult<LibrarySettingsPayload> {
    blocking(app, |app| {
        let core = core(app)?;
        let settings = lock(&core.library)
            .library_settings()
            .map_err(storage_code)?;
        Ok(settings.into())
    })
    .await
}

/// Stores the settings kept in the library and returns them as stored.
///
/// A change of audio retention that would delete audio the user already has is refused
/// with [`AUDIO_DELETION_UNCONFIRMED`] unless `confirm_audio_deletion` says the user
/// confirmed it. Once a new retention is stored it applies to every meeting, including
/// the audio on hold, and the runner looks for audio to delete right away.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn set_library_settings(
    app: AppHandle,
    settings: LibrarySettingsPayload,
    confirm_audio_deletion: Option<bool>,
) -> CommandResult<LibrarySettingsPayload> {
    blocking(app, move |app| {
        let settings = LibrarySettings::try_from(settings)?;
        let core = core(app)?;
        let (stored, retention_changed) = store_library_settings(
            &mut lock(&core.library),
            &settings,
            confirm_audio_deletion.unwrap_or(false),
        )?;
        if retention_changed {
            core.runner.request_sweep();
        }
        Ok(stored.into())
    })
    .await
}

/// Stores the library settings with the core's audio retention rules
/// (`Library::store_library_settings`), as the codes the interface translates.
fn store_library_settings(
    library: &mut Library,
    settings: &LibrarySettings,
    confirmed: bool,
) -> CommandResult<(LibrarySettings, bool)> {
    library
        .store_library_settings(settings, confirmed)
        .map_err(|err| match err {
            SettingsError::AudioDeletionUnconfirmed => {
                CommandError::new(AUDIO_DELETION_UNCONFIRMED)
            }
            SettingsError::Storage(err) => storage_code(err),
        })
}

/// What a retention setting would delete of the audio that exists now.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct RetentionImpactPayload {
    /// Recordings whose audio would be deleted right away.
    pub delete_now: u32,
    /// Recordings whose audio would be deleted when their period ends.
    pub delete_later: u32,
    /// Days the setting keeps audio after the transcription; absent for "always".
    pub days: Option<u32>,
}

impl RetentionImpactPayload {
    fn new(impact: RetentionImpact, retention: AudioRetention) -> Self {
        Self {
            delete_now: impact.delete_now,
            delete_later: impact.delete_later,
            days: retention.days(),
        }
    }
}

/// What changing the audio retention to `retention` would delete, so the interface can
/// ask before.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn audio_retention_impact(
    app: AppHandle,
    retention: String,
) -> CommandResult<RetentionImpactPayload> {
    blocking(app, move |app| {
        let retention: AudioRetention = retention
            .parse()
            .map_err(|_| CommandError::new(INVALID_SETTING))?;
        let core = core(app)?;
        let impact = lock(&core.library)
            .audio_retention_impact(retention)
            .map_err(storage_code)?;
        Ok(RetentionImpactPayload::new(impact, retention))
    })
    .await
}

/// Audio recorded before audio retention existed, kept until the user confirms.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct HeldAudioPayload {
    pub count: u32,
    /// What the current setting would delete of it.
    pub impact: RetentionImpactPayload,
}

fn held_payload(library: &Library) -> CommandResult<HeldAudioPayload> {
    let HeldAudio { count, impact } = library.held_audio().map_err(storage_code)?;
    let retention = library
        .library_settings()
        .map_err(storage_code)?
        .audio_retention;
    Ok(HeldAudioPayload {
        count,
        impact: RetentionImpactPayload::new(impact, retention),
    })
}

/// The audio on hold, and what the current setting would delete of it.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn held_audio(app: AppHandle) -> CommandResult<HeldAudioPayload> {
    blocking(app, |app| {
        let core = core(app)?;
        held_payload(&lock(&core.library))
    })
    .await
}

/// Applies the audio retention to the audio on hold, after the user confirmed; returns
/// what is left on hold (nothing).
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn apply_retention_to_held_audio(app: AppHandle) -> CommandResult<HeldAudioPayload> {
    blocking(app, |app| {
        let core = core(app)?;
        let held = {
            let mut library = lock(&core.library);
            let released = library.release_audio_holds().map_err(storage_code)?;
            trama_core::diagnostic!(
                "INFO",
                "audio retention now applies to {released} meetings recorded before"
            );
            held_payload(&library)?
        };
        core.runner.request_sweep();
        Ok(held)
    })
    .await
}

/// The month's spend on language models against the budget.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct BudgetPayload {
    /// Start of the month (UTC milliseconds).
    pub period_start: i64,
    pub requests: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub spent_micros: u64,
    /// Requests whose model had no price: the real spend is higher.
    pub unpriced_requests: u64,
    pub budget_micros: Option<u64>,
    pub warn_percent: u8,
    pub enforce: bool,
    /// `no_budget`, `ok`, `warning` or `exceeded`.
    #[cfg_attr(test, specta(type = crate::bindings::unions::BudgetState))]
    pub state: &'static str,
}

impl From<BudgetStatus> for BudgetPayload {
    fn from(status: BudgetStatus) -> Self {
        Self {
            period_start: status.period_start,
            requests: status.totals.requests,
            input_tokens: status.totals.input_tokens,
            output_tokens: status.totals.output_tokens,
            spent_micros: status.totals.cost_micros,
            unpriced_requests: status.totals.unpriced_requests,
            budget_micros: status.budget_micros,
            warn_percent: status.warn_percent,
            enforce: status.enforce,
            state: status.state.as_str(),
        }
    }
}

/// The month's spend on language models against the budget.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn budget_status(app: AppHandle) -> CommandResult<BudgetPayload> {
    blocking(app, |app| {
        let core = core(app)?;
        let status = lock(&core.library).budget_status().map_err(storage_code)?;
        Ok(status.into())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_theme_follows_the_chosen_theme() {
        assert_eq!(native_theme("light"), Some(tauri::Theme::Light));
        assert_eq!(native_theme("dark"), Some(tauri::Theme::Dark));
        assert_eq!(native_theme("system"), None);
    }

    fn settings(dir: &Path) -> Settings {
        Settings {
            path: dir.join("settings.json"),
            config: Mutex::new(AppConfig::default()),
            open_library: dir.join("Library"),
            default_library: dir.join("Library"),
            library_overridden: false,
            home: None,
            save_blocked: false,
            notices: Vec::new(),
        }
    }

    #[test]
    fn a_refused_change_saves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let settings = settings(dir.path());
        let err = settings
            .update(|config| config.set_appearance("neon", "lime"))
            .unwrap_err();
        assert_eq!(err, config_error::UNKNOWN_APPEARANCE);
        assert!(!settings.path.exists());

        settings
            .update(|config| config.set_appearance("dark", "blue"))
            .unwrap();
        let saved = AppConfig::load(&settings.path).config;
        assert_eq!(
            (saved.theme.as_str(), saved.accent.as_str()),
            ("dark", "blue")
        );
    }

    #[test]
    fn a_new_library_location_waits_for_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let settings = settings(dir.path());
        assert!(!location(&settings).restart_required);
        settings
            .update(|config| {
                config.library_dir = Some(dir.path().join("Elsewhere"));
                Ok(())
            })
            .unwrap();
        let moved = location(&settings);
        assert!(moved.restart_required);
        assert_eq!(moved.current, path_text(&dir.path().join("Library")));
        assert_eq!(moved.next, path_text(&dir.path().join("Elsewhere")));
    }

    #[test]
    fn a_config_file_that_could_not_be_set_aside_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings {
            save_blocked: true,
            ..settings(dir.path())
        };
        let err = settings
            .update(|config| config.set_appearance("dark", "blue"))
            .unwrap_err();
        assert_eq!(err, config_error::CONFIG_WRITE);
        assert!(!settings.path.exists());
        assert_eq!(settings.config().theme, "system");
    }

    #[test]
    fn a_chosen_folder_is_stored_resolved() {
        let dir = tempfile::tempdir().unwrap();
        let settings = settings(dir.path());
        let chosen = dir.path().join("Data/x/../Trama");
        let location = set_location(&settings, Some(path_text(&chosen))).unwrap();
        let resolved = resolve_path(&dir.path().join("Data/Trama"));
        assert_eq!(location.next, path_text(&resolved));
        assert_eq!(settings.config().library_dir, Some(resolved));
        assert!(location.restart_required);

        // The default location, however it is written, is stored as no choice.
        let default = dir.path().join("Data/../Library");
        let location = set_location(&settings, Some(path_text(&default))).unwrap();
        assert_eq!(settings.config().library_dir, None);
        assert!(!location.restart_required);
    }

    #[test]
    fn payloads_use_the_frontend_names() {
        let dir = tempfile::tempdir().unwrap();
        let json =
            serde_json::to_value(payload(&settings(dir.path()), Some("shortcut_taken"))).unwrap();
        assert_eq!(json["theme"], "system");
        assert_eq!(json["globalShortcut"], "Alt+Super+KeyR");
        assert_eq!(json["globalShortcutError"], "shortcut_taken");
        assert_eq!(json["agentsReadLibrary"], false);
        assert_eq!(json["library"]["restartRequired"], false);

        let library: LibrarySettingsPayload = LibrarySettings::default().into();
        let json = serde_json::to_value(&library).unwrap();
        assert_eq!(json["audioRetention"], "never");
        assert_eq!(json["meetingLanguage"], "en");
        assert!(json["monthlyBudgetMicros"].is_null());
        let back = LibrarySettings::try_from(library).unwrap();
        assert_eq!(back, LibrarySettings::default());

        let bad = LibrarySettingsPayload {
            audio_retention: "forever".into(),
            ..LibrarySettings::default().into()
        };
        assert_eq!(LibrarySettings::try_from(bad).unwrap_err(), INVALID_SETTING);

        let impact = RetentionImpactPayload::new(
            RetentionImpact {
                delete_now: 2,
                delete_later: 1,
            },
            AudioRetention::Days7,
        );
        let json = serde_json::to_value(&impact).unwrap();
        assert_eq!(json["deleteNow"], 2);
        assert_eq!(json["deleteLater"], 1);
        assert_eq!(json["days"], 7);
    }

    /// A library with one transcribed meeting that still has its audio.
    fn library_with_audio(dir: &Path) -> Library {
        use trama_core::storage::{MeetingStatus, NewSegment, NewTrack, Role};
        let mut library = Library::open(dir).unwrap();
        let mut settings = library.library_settings().unwrap();
        settings.audio_retention = AudioRetention::Always;
        library.set_library_settings(&settings).unwrap();
        let id = library.create_meeting("it", 0).unwrap().id;
        library
            .add_track(
                id,
                &NewTrack {
                    role: Role::Me,
                    audio_path: Library::meeting_audio_dir(id).join("me.wav"),
                    timing_path: None,
                    device: None,
                },
            )
            .unwrap();
        library
            .set_meeting_status(id, MeetingStatus::Processing, None)
            .unwrap();
        library
            .complete_transcription(
                id,
                "engine",
                &[NewSegment {
                    role: Role::Me,
                    start_ms: 0,
                    end_ms: 1,
                    text: "ciao".into(),
                }],
            )
            .unwrap();
        library
    }

    #[test]
    fn deleting_existing_audio_needs_a_confirmation() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = library_with_audio(dir.path());
        let mut never = library.library_settings().unwrap();
        never.audio_retention = AudioRetention::Never;

        assert_eq!(
            store_library_settings(&mut library, &never, false).unwrap_err(),
            AUDIO_DELETION_UNCONFIRMED
        );
        assert_eq!(
            library.library_settings().unwrap().audio_retention,
            AudioRetention::Always
        );

        // Other settings save as usual while the retention stays.
        let mut currency = library.library_settings().unwrap();
        currency.usage.currency = "EUR".into();
        let (_, changed) = store_library_settings(&mut library, &currency, false).unwrap();
        assert!(!changed);

        let never = LibrarySettings {
            audio_retention: AudioRetention::Never,
            ..library.library_settings().unwrap()
        };
        let (stored, changed) = store_library_settings(&mut library, &never, true).unwrap();
        assert!(changed);
        assert_eq!(stored.audio_retention, AudioRetention::Never);
        assert_eq!(stored.usage.currency, "EUR");
        assert_eq!(library.audio_due_for_deletion().unwrap().len(), 1);

        // Keeping more deletes nothing: no confirmation needed.
        let mut always = stored.clone();
        always.audio_retention = AudioRetention::Always;
        assert!(store_library_settings(&mut library, &always, false).is_ok());
    }

    /// B14: when the audio on hold can't be released, the new retention is not stored
    /// either.
    #[test]
    fn a_retention_whose_holds_cannot_be_released_is_not_stored() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = library_with_audio(dir.path());
        let database =
            rusqlite::Connection::open(dir.path().join(trama_core::storage::DATABASE_FILE))
                .unwrap();
        database
            .execute_batch(
                "UPDATE meeting SET audio_on_hold = 1;
                 CREATE TRIGGER test_refuse BEFORE UPDATE OF audio_on_hold ON meeting
                 BEGIN SELECT RAISE(ABORT, 'refused by the test'); END;",
            )
            .unwrap();

        let mut days = library.library_settings().unwrap();
        days.audio_retention = AudioRetention::Days30;
        days.usage.currency = "JPY".into();
        assert_eq!(
            store_library_settings(&mut library, &days, true).unwrap_err(),
            STORAGE
        );
        let settings = library.library_settings().unwrap();
        assert_eq!(settings.audio_retention, AudioRetention::Always);
        assert_ne!(settings.usage.currency, "JPY");
        let held: i64 = database
            .query_row(
                "SELECT COUNT(*) FROM meeting WHERE audio_on_hold = 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(held, 1);
    }
}
