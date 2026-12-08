//! Trama desktop app: a thin Tauri shell over `trama-core`.
//!
//! The shell owns windows, menus and the bridge to the frontend. Everything else
//! belongs to the core library (principle A1).

mod activity;
mod agent_server;
mod ask;
mod background;
mod backlog;
mod backup;
mod command;
mod dock_icon;
mod documents;
mod doubts;
mod export;
mod history;
mod home;
mod jobs;
mod knowledge;
#[cfg(any(unix, windows))]
mod local_api;
mod meetings;
mod menu;
mod model_check;
mod models;
mod notes;
mod onboarding;
mod pages;
mod profile;
mod providers;
mod quit;
mod recording;
mod search;
mod settings;
mod shortcut;
mod source_knowledge;
mod start_over;
mod summary;
#[cfg(test)]
mod test_support;
mod trash;
mod tray;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use tauri::{AppHandle, Manager, RunEvent, Runtime, State, WindowEvent};
use trama_core::config::{AppConfig, CONFIG_FILE, config_notice};
use trama_core::curator::pages::WritePage;
use trama_core::curator::{Curate, Maintain};
use trama_core::embed::Embed;
use trama_core::i18n::{Catalog, Localizer, system_locales};
use trama_core::jobs::{DeleteAudio, JobHandler, Runner, Transcribe};
use trama_core::providers::{ClientConfig, Keychain};
use trama_core::storage::{Id, Library, OpenFailure, OpenOptions, Opener, StorageError};
use trama_core::summary::Summarize;
use trama_core::transcription::SherpaLoader;

/// Catalogs used by the shell itself (native menus, notifications). The frontend loads its
/// own.
const CATALOGS: &[Catalog] = &[
    Catalog {
        locale: "en",
        name: "menu",
        source: include_str!("../../../../locales/en/menu.ftl"),
    },
    Catalog {
        locale: "it",
        name: "menu",
        source: include_str!("../../../../locales/it/menu.ftl"),
    },
    Catalog {
        locale: "en",
        name: "shell",
        source: include_str!("../../../../locales/en/shell.ftl"),
    },
    Catalog {
        locale: "it",
        name: "shell",
        source: include_str!("../../../../locales/it/shell.ftl"),
    },
];

/// Overrides the system language in development, for example `TRAMA_LOCALE=en`.
const LOCALE_OVERRIDE_ENV: &str = "TRAMA_LOCALE";

/// Overrides the library folder, for example to keep development data apart from the
/// installed app: `TRAMA_LIBRARY=/tmp/trama-dev`.
const LIBRARY_OVERRIDE_ENV: &str = "TRAMA_LIBRARY";

/// Name of the library folder inside the app data folder.
const LIBRARY_DIR: &str = "Library";

/// State shared with Tauri commands.
pub(crate) struct AppState {
    /// The interface locale; it changes when the user picks another language.
    locale: Mutex<String>,
}

impl AppState {
    pub(crate) fn locale(&self) -> String {
        self.locale
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// The shell's texts in the interface locale, once it is known.
pub(crate) fn localizer<R: Runtime>(app: &AppHandle<R>) -> Option<Localizer> {
    let locale = app.try_state::<AppState>()?.locale();
    Localizer::new(&[locale], CATALOGS).ok()
}

/// Locales to negotiate: the override if set, then the language chosen in Settings,
/// otherwise the system preferences.
fn requested_locales(config: &AppConfig) -> Vec<String> {
    match std::env::var(LOCALE_OVERRIDE_ENV) {
        Ok(locale) if !locale.trim().is_empty() => vec![locale],
        _ => match &config.interface_language {
            Some(language) => vec![language.clone()],
            None => system_locales(),
        },
    }
}

/// The library folder: the override if set, then the location chosen in Settings,
/// otherwise inside the app data folder
/// (`~/Library/Application Support/<identifier>/Library` on macOS). Returns the folder
/// and whether the override decided it.
fn library_dir(config: &AppConfig, default: &Path) -> (PathBuf, bool) {
    match std::env::var_os(LIBRARY_OVERRIDE_ENV) {
        Some(dir) if !dir.is_empty() => (PathBuf::from(dir), true),
        _ => (
            config
                .library_dir
                .clone()
                .unwrap_or_else(|| default.to_path_buf()),
            false,
        ),
    }
}

/// Reads the app configuration from the app data folder. A file that can't be read is set
/// aside (or, failing that, never overwritten) and reported as a startup notice. Also says
/// whether the file existed, which tells a new install apart (see `onboarding.rs`).
fn load_settings<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<(settings::Settings, bool)> {
    let data_dir = app.path().app_data_dir()?;
    let path = data_dir.join(CONFIG_FILE);
    let existed = path.exists();
    let mut loaded = AppConfig::load(&path);
    // This computer's identifier (#379), made once and saved at once; never while the
    // file can't be overwritten (a new one is then made at each start).
    if loaded.config.ensure_computer_id().1
        && !loaded.save_blocked
        && loaded.config.save(&path).is_err()
    {
        trama_core::diagnostic!("WARN", "cannot save application settings");
    }
    let notices = loaded
        .notice
        .map(|code| settings::StartupNotice::new(code, Some(&path)))
        .into_iter()
        .collect();
    let default_library = data_dir.join(LIBRARY_DIR);
    let (open_library, library_overridden) = library_dir(&loaded.config, &default_library);
    let settings = settings::Settings {
        path,
        config: Mutex::new(loaded.config),
        open_library,
        default_library,
        library_overridden,
        home: app.path().home_dir().ok(),
        save_blocked: loaded.save_blocked,
        notices,
    };
    Ok((settings, existed))
}

/// What opening the library at start gave.
struct LibraryOpening<T> {
    /// The open library, if any could be opened.
    core: Option<T>,
    /// The folder of the open library (the one tried last when none opened).
    dir: PathBuf,
    notice: Option<settings::StartupNotice>,
}

/// Opens the library in `wanted`. When its folder or disk is not there, or can't be read
/// or written ([`OpenFailure::Unavailable`]), the default library is opened instead if
/// `may_fall_back`, and the notice names both; the chosen location stays saved, so it is
/// tried again at the next start.
///
/// For any other reason (another Trama holds it, a newer Trama wrote it, it is damaged,
/// its backup before an upgrade failed) no other library is opened: the user has to act
/// on that library, and new meetings recorded meanwhile in another one would be scattered
/// across two libraries. Without a library nothing records.
///
/// Never fails: without any library the app still starts, and the notice says why, with
/// `backups` (the backups folder) where the reason needs it.
fn open_with_fallback<T>(
    wanted: &Path,
    default: &Path,
    may_fall_back: bool,
    backups: Option<&Path>,
    mut open: impl FnMut(&Path) -> Result<T, OpenFailure>,
) -> LibraryOpening<T> {
    let failure = match open(wanted) {
        Ok(core) => {
            return LibraryOpening {
                core: Some(core),
                dir: wanted.to_path_buf(),
                notice: None,
            };
        }
        Err(failure) => failure,
    };
    trama_core::diagnostic!("WARN", "cannot open the configured library");
    let failed = |dir: &Path, failure: &OpenFailure| LibraryOpening {
        core: None,
        dir: dir.to_path_buf(),
        notice: Some(not_opened_notice(failure, dir, backups)),
    };
    if failure != OpenFailure::Unavailable || !may_fall_back || wanted == default {
        return failed(wanted, &failure);
    }
    match open(default) {
        Ok(core) => LibraryOpening {
            core: Some(core),
            dir: default.to_path_buf(),
            notice: Some(settings::StartupNotice {
                open_library: Some(settings::path_text(default)),
                ..settings::StartupNotice::new(config_notice::LIBRARY_UNAVAILABLE, Some(wanted))
            }),
        },
        Err(failure) => {
            trama_core::diagnostic!("WARN", "cannot open the default library");
            failed(default, &failure)
        }
    }
}

/// The notice for the library in `dir`, not opened for `failure`, with no other library
/// open in its place: what went wrong, and what the interface needs to say what to do.
fn not_opened_notice(
    failure: &OpenFailure,
    dir: &Path,
    backups: Option<&Path>,
) -> settings::StartupNotice {
    let notice = |code| settings::StartupNotice::new(code, Some(dir));
    let backups_dir = backups.map(settings::path_text);
    match failure {
        OpenFailure::NewerSchema { found, supported } => settings::StartupNotice {
            found: Some(*found),
            supported: Some(*supported),
            ..notice(config_notice::LIBRARY_NEWER)
        },
        OpenFailure::Locked => notice(config_notice::LIBRARY_LOCKED),
        OpenFailure::MigrationBackupFailed => settings::StartupNotice {
            backups_dir,
            ..notice(config_notice::LIBRARY_BACKUP_FAILED)
        },
        OpenFailure::Damaged { newest_backup } => settings::StartupNotice {
            backup: newest_backup
                .as_deref()
                .and_then(Path::file_name)
                .map(|name| name.to_string_lossy().into_owned()),
            // Where that backup is, which is the backups folder.
            backups_dir: newest_backup
                .as_deref()
                .and_then(Path::parent)
                .map(settings::path_text)
                .or(backups_dir),
            ..notice(config_notice::LIBRARY_DAMAGED)
        },
        OpenFailure::Unavailable | OpenFailure::Other => notice(config_notice::LIBRARY_FAILED),
    }
}

/// Why [`start_core`] failed: the core's reason when opening the library failed, and
/// [`OpenFailure::Other`] for anything the shell could not set up around it.
fn open_failure(err: &(dyn std::error::Error + 'static)) -> OpenFailure {
    err.downcast_ref::<StorageError>()
        .map_or(OpenFailure::Other, StorageError::open_failure)
}

/// Negotiates the interface locale from the configuration and translates the native
/// menus with it. Returns the locale.
fn apply_locale<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<String> {
    let config = app.state::<settings::Settings>().config().clone();
    let l10n = Localizer::new(&requested_locales(&config), CATALOGS)
        .expect("the embedded menu catalogs are valid (checked by tests)");
    let locale = l10n.locale().to_string();
    menu::install(app, &l10n)?;
    if let Some(recorder) = app.try_state::<recording::Recorder>() {
        recorder.set_texts(recording_texts(&l10n));
    }
    match app.try_state::<AppState>() {
        Some(state) => {
            *state.locale.lock().unwrap_or_else(PoisonError::into_inner) = locale.clone();
        }
        None => {
            app.manage(AppState {
                locale: Mutex::new(locale.clone()),
            });
        }
    }
    tray::refresh(app);
    Ok(locale)
}

/// The language pages are written in: the interface locale, read when a page is written.
fn page_language<R: Runtime>(app: AppHandle<R>) -> trama_core::curator::pages::job::Language {
    Arc::new(move || {
        app.try_state::<AppState>()
            .map_or_else(|| "en".to_owned(), |state| state.locale())
    })
}

/// Opens the library and starts the job runner with the handlers available so far.
/// `computer_id` is recorded as the library's last opener; `sole_library` says whether
/// `library_dir` is the only library this app data folder has used (see
/// `backup::adopt`).
fn start_core<R: Runtime>(
    app: &AppHandle<R>,
    library_dir: &Path,
    computer_id: Id,
    sole_library: bool,
) -> Result<jobs::Core, Box<dyn std::error::Error>> {
    // A library at an older schema is backed up before it is migrated; when that fails,
    // it is not migrated, and not opened.
    let backups = backup::backups_dir(app)?;
    let options = OpenOptions::new().backups(&backups).opener(Opener::new(
        computer_id,
        app.package_info().version.to_string(),
    ));
    let mut library = Library::open_with(library_dir, options).inspect_err(|err| {
        trama_core::diagnostic!("WARN", "cannot open the library: {}", err.code());
    })?;
    backup::adopt(&backups, &library, sole_library);
    jobs::observe_knowledge(&mut library, app.clone())?;
    // The meeting page plays the tracks through the asset protocol, from this library only.
    app.asset_protocol_scope()
        .allow_directory(library.root().join(trama_core::storage::AUDIO_DIR), true)?;
    let recovery = library.recovery();
    if !recovery.is_empty() {
        trama_core::diagnostic!(
            "INFO",
            "recovered: {} jobs requeued, {} jobs failed, {} transcriptions queued, {} recordings interrupted",
            recovery.requeued_jobs.len(),
            recovery.failed_jobs.len(),
            recovery.missing_transcriptions.len(),
            recovery.interrupted_recordings.len()
        );
    }
    // A recording cut short by the stop: its audio is repaired, then transcribed as a
    // stopped recording would be when it holds enough (#380), before the runner starts.
    if !recovery.interrupted_recordings.is_empty() {
        let picked = trama_core::capture::pick_up_interrupted_recordings(&mut library);
        trama_core::diagnostic!(
            "INFO",
            "interrupted recordings: {} queued for transcription, {} without audio, {} left failed",
            picked.transcribed.len(),
            picked.without_audio.len(),
            picked.left.len()
        );
    }
    let library = Arc::new(Mutex::new(library));
    // The transcription model is loaded from the folder the model manager downloads into.
    let transcribe = Transcribe::new(SherpaLoader::new(models::models_dir(app)?));
    let handlers: Vec<Arc<dyn JobHandler>> = vec![
        Arc::new(DeleteAudio),
        Arc::new(transcribe),
        Arc::new(Summarize::new(Arc::new(Keychain), ClientConfig::default())),
        Arc::new(Curate::new(Arc::new(Keychain), ClientConfig::default())),
        Arc::new(Maintain::new(Arc::new(Keychain), ClientConfig::default())),
        // After the curator: its backlog, when there is one, goes first when idle.
        Arc::new(Embed::new(Arc::new(Keychain), ClientConfig::default())),
        Arc::new(WritePage::new(
            Arc::new(Keychain),
            ClientConfig::default(),
            page_language(app.clone()),
        )),
    ];
    let runner = Runner::start(
        Arc::clone(&library),
        handlers,
        jobs::event_sink(app.clone()),
    );
    Ok(jobs::Core { library, runner })
}

/// Opens the library at its folder after a damaged one was restored from a backup
/// (#404), as at start, and gives the commands its core: the app started without one.
pub(crate) fn open_restored_library<R: Runtime>(
    app: &AppHandle<R>,
) -> Result<(), Box<dyn std::error::Error>> {
    let settings = app.state::<settings::Settings>();
    let dir = settings.open_library.clone();
    let computer_id = settings.config().ensure_computer_id().0;
    let sole_library = !settings.library_overridden
        && settings.config().library_dir.is_none()
        && dir == settings.default_library;
    // Why it fails is logged as at start (`start_core`).
    let core = start_core(app, &dir, computer_id, sole_library)?;
    match trama_core::jobs::lock(&core.library).active_jobs() {
        Ok(jobs) => activity::seed(app, &jobs),
        Err(err) => {
            trama_core::diagnostic!("WARN", "cannot read the queued jobs: {}", err.code());
        }
    }
    app.manage(core);
    // Agents read the library only once there is one.
    #[cfg(unix)]
    {
        let _ = local_api::apply_or_turn_off(app);
    }
    tray::refresh(app);
    Ok(())
}

/// Every command the frontend can call, once: the app registers them with
/// `tauri::generate_handler!`, and the test of the TypeScript bindings (`bindings.rs`)
/// collects their types with `tauri_specta::collect_commands!`. `<Wry>` marks a command
/// generic over the runtime, which the bindings need spelled out.
macro_rules! commands {
    ($then:ident) => {
        $then! {
            app_locale,
            jobs::active_jobs,
            jobs::retry_job,
            jobs::cancel_job,
            jobs::job_targets,
            models::model_status,
            models::download_model,
            models::cancel_model_download,
            models::verify_model,
            models::remove_model,
            settings::app_settings,
            settings::set_interface_language<Wry>,
            settings::set_appearance,
            settings::set_reduce_transparency,
            settings::set_reduce_motion,
            settings::set_notify_doubts,
            settings::set_agents_read_library<Wry>,
            agent_server::agent_server<Wry>,
            settings::set_microphone,
            settings::set_global_shortcut<Wry>,
            settings::input_devices,
            settings::choose_library_folder,
            settings::set_library_location,
            settings::reveal_library,
            settings::reveal_logs,
            start_over::start_over_state,
            start_over::clear_curator_knowledge,
            start_over::delete_library,
            backup::backup_now,
            backup::list_backups,
            export::export_library,
            export::cancel_export,
            export::reveal_export,
            export::save_meeting_markdown,
            export::save_note_markdown,
            export::save_project_markdown,
            export::save_person_markdown,
            backup::restore_backup,
            backup::restore_damaged_library,
            settings::library_settings,
            settings::set_library_settings,
            settings::audio_retention_impact,
            settings::held_audio,
            settings::apply_retention_to_held_audio,
            settings::budget_status,
            providers::list_providers,
            providers::add_provider,
            providers::update_provider,
            providers::remove_provider,
            providers::test_provider,
            providers::set_model_settings,
            providers::task_models,
            providers::set_task_model,
            providers::recommended_models,
            model_check::model_check_estimate,
            model_check::check_model,
            model_check::cancel_model_check,
            model_check::check_embeddings,
            model_check::embedding_progress,
            ask::ask_question,
            ask::cancel_question,
            ask::list_conversations,
            ask::get_conversation,
            ask::delete_conversation,
            settings::startup_notices,
            summary::source_summary,
            summary::regenerate_summary,
            summary::set_source_title,
            summary::edit_summary,
            meetings::retranscribe,
            notes::create_note,
            notes::save_note,
            notes::get_note,
            notes::set_note_title,
            documents::get_document,
            documents::open_document_original,
            notes::open_link,
            notes::list_sources,
            notes::search_sources,
            notes::source_counts,
            search::search_knowledge,
            notes::import_notes,
            trash::trash_source,
            trash::restore_source,
            trash::delete_source_for_good,
            trash::list_trash,
            notes::choose_notes_to_import,
            meetings::get_meeting,
            knowledge::list_projects,
            knowledge::get_project_page,
            pages::list_page_versions,
            pages::get_page_version,
            knowledge::update_project_details,
            knowledge::merge_projects,
            knowledge::undo_change,
            knowledge::list_people,
            knowledge::list_actions,
            knowledge::get_person_page,
            knowledge::update_person_details,
            knowledge::add_person_name,
            knowledge::merge_people,
            source_knowledge::get_source_knowledge,
            source_knowledge::assign_source_project,
            source_knowledge::unassign_source_project,
            home::get_home,
            history::get_project_history,
            history::get_person_history,
            history::redo_change,
            history::set_action_closed,
            history::update_item,
            history::add_curator_note,
            history::edit_curator_note,
            history::remove_curator_note,
            doubts::list_doubts,
            doubts::doubt_count,
            doubts::answer_doubt,
            doubts::skip_doubt,
            doubts::reopen_doubt,
            doubts::unanswer_doubt,
            profile::get_profile,
            profile::update_profile_details,
            profile::curator_welcome_state,
            profile::finish_curator_welcome,
            backlog::curator_backlog_progress,
            recording::start_recording<Wry>,
            recording::stop_recording<Wry>,
            recording::recording_status,
            recording::show_recording_panel<Wry>,
            recording::set_recording_panel_compact<Wry>,
            recording::close_recording_panel<Wry>,
            recording::recording_failure,
            recording::add_recording_note<Wry>,
            recording::update_recording_note<Wry>,
            recording::delete_recording_note<Wry>,
            recording::undo_delete_recording_note<Wry>,
            recording::recording_notes,
            menu::set_menu_state<Wry>,
            tray::tray_panel_state,
            tray::fit_tray_panel<Wry>,
            tray::close_tray_panel<Wry>,
            tray::run_tray_panel_entry<Wry>,
            background::open_at_login<Wry>,
            background::set_open_at_login<Wry>,
            onboarding::onboarding_state,
            onboarding::set_onboarding_step,
            onboarding::microphone_permission,
            onboarding::request_microphone_permission,
            onboarding::check_system_audio_permission,
            onboarding::open_privacy_settings,
            quit::quit_ready<Wry>,
            quit::quit_cancelled,
        }
    };
}

/// `tauri::generate_handler!` over the list of [`commands!`].
macro_rules! generate_handler {
    ($($($path:ident)::+ $(<$runtime:ident>)?),* $(,)?) => {
        tauri::generate_handler![$($($path)::+),*]
    };
}

// For the bindings test, which hands the same list to `tauri_specta::collect_commands!`.
#[cfg(test)]
pub(crate) use commands;

/// The interface locale negotiated by the core, so the shell and the frontend agree.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
fn app_locale(state: State<'_, AppState>) -> String {
    state.locale()
}

/// Texts of the recording panel and its notifications.
fn recording_texts(l10n: &Localizer) -> recording::Texts {
    let t = |id: &str| l10n.message(id, None);
    recording::Texts {
        panel_title: t("recording-panel-title"),
        ready_title: t("meeting-ready-title"),
        ready_body: t("meeting-ready-body"),
        failed_title: t("meeting-failed-title"),
        failed_body: t("meeting-failed-body"),
    }
}

/// Starts the desktop app.
pub fn run() {
    let context = tauri::generate_context!();
    // First, before anything is logged: the development build (`Trama Dev`) keeps its own
    // log folder, as it keeps its own library.
    trama_core::diagnostics::initialize(context.config().identifier.ends_with(".dev"));
    trama_core::diagnostics::log_panics();
    let login_item = background::login_item_name(&context.config().identifier);
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .app_name(login_item)
                .args([background::BACKGROUND_ARG])
                .build(),
        )
        .manage(quit::Quit::default())
        .manage(activity::Activity::default())
        .manage(shortcut::GlobalShortcut::default())
        .manage(recording::Recorder::default())
        .manage(menu::ShellMenu::<tauri::Wry>::default())
        .manage(tray::Panel::default())
        .manage(export::Exporting::default())
        .manage(notes::PdfReader::of_this_app())
        .invoke_handler(commands!(generate_handler))
        .on_menu_event(|app, event| {
            if event.id() == quit::QUIT_MENU_ID {
                quit::request(app);
            } else if !tray::handle_event(app, event.id().as_ref()) {
                menu::handle_event(app, event.id().as_ref());
            }
        })
        .on_window_event(|window, event| {
            // The taskbar of Windows changes colour with the system's: the notification-area
            // icon is drawn again for it (see `tray.rs`).
            #[cfg(windows)]
            if matches!(event, WindowEvent::ThemeChanged(_)) {
                tray::refresh(window.app_handle());
            }
            // The panel of the icon (notification area, menu bar) closes when it loses the
            // focus, as a menu does (see `tray::panel`).
            if window.label() == tray::PANEL_WINDOW && matches!(event, WindowEvent::Focused(false))
            {
                tray::panel_lost_focus(window.app_handle());
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.state::<quit::Quit>().may_close() {
                    return;
                }
                api.prevent_close();
                if window.label() == recording::RECORDING_WINDOW {
                    // Closing the panel only hides it: the recording goes on, and the
                    // main window can show the panel again.
                    if window.hide().is_err() {
                        trama_core::diagnostic!("WARN", "cannot hide the recording panel");
                    }
                } else if window.label() == tray::PANEL_WINDOW {
                    // Alt+F4 on the panel of the notification-area icon closes the panel,
                    // not the main window. The one of the menu bar cannot be asked to close.
                    tray::hide_panel(window.app_handle());
                } else {
                    // Closing the main window keeps Trama in the menu bar, with recording
                    // and processing going on, until the user quits.
                    background::hide_main(window.app_handle());
                }
            }
        })
        .setup(move |app| {
            let (mut settings, config_existed) = load_settings(app.handle())?;
            // Before the library is opened, which creates its database.
            onboarding::prepare(&settings, config_existed);
            // The vibrancy follows the app's appearance, so it must match the chosen theme.
            let theme = settings::native_theme(&settings.config().theme);
            app.set_theme(theme);
            dock_icon::show(app.handle(), &settings.config().accent);
            // A library chosen with TRAMA_LIBRARY is never swapped for the real one.
            let backups = backup::backups_dir(app.handle()).ok();
            let computer_id = settings.config().ensure_computer_id().0;
            // The default library, with no other location chosen nor forced: the backups
            // whose library is unknown can only be its own.
            let only_default =
                !settings.library_overridden && settings.config().library_dir.is_none();
            let default_library = settings.default_library.clone();
            let opening = open_with_fallback(
                &settings.open_library,
                &settings.default_library,
                !settings.library_overridden,
                backups.as_deref(),
                |dir| {
                    let sole_library = only_default && dir == default_library;
                    start_core(app.handle(), dir, computer_id, sole_library)
                        .map_err(|err| open_failure(err.as_ref()))
                },
            );
            settings.open_library = opening.dir;
            settings.notices.extend(opening.notice);
            app.manage(settings);
            apply_locale(app.handle())?;
            if let Some(core) = opening.core {
                match trama_core::jobs::lock(&core.library).active_jobs() {
                    Ok(jobs) => activity::seed(app.handle(), &jobs),
                    Err(err) => {
                        trama_core::diagnostic!(
                            "WARN",
                            "cannot read the queued jobs: {}",
                            err.code()
                        );
                    }
                }
                app.manage(core);
            }
            #[cfg(any(unix, windows))]
            {
                // A file left by a crash points to an endpoint nobody answers.
                local_api::remove_stale(&app.state::<settings::Settings>().open_library);
                app.manage(local_api::Listener::default());
                // When it cannot start, the setting is turned off (and logged).
                let _ = local_api::apply_or_turn_off(app.handle());
            }
            app.manage(models::start(app.handle())?);
            app.manage(onboarding::Permissions::from_env());
            let shortcut = app
                .state::<settings::Settings>()
                .config()
                .global_shortcut
                .clone();
            shortcut::start(app.handle(), &shortcut);
            tray::install(app.handle())?;
            if let Some(window) = app.get_webview_window(background::MAIN_WINDOW) {
                window.set_title(&app.package_info().name)?;
            }
            // The window starts hidden: the login item opens Trama in the menu bar only.
            if background::started_in_background() {
                background::hide_main(app.handle());
            } else {
                background::show_main(app.handle());
            }
            Ok(())
        })
        .build(context)
        .expect("error while building the Trama desktop app")
        .run(|app, event| {
            // Opening Trama again (Finder, Spotlight, the Dock) shows the window.
            #[cfg(target_os = "macos")]
            if let RunEvent::Reopen { .. } = event {
                background::show_main(app);
            }
            if let RunEvent::Exit = event {
                activity::stop(app);
                // The listener and `api.json` go first: agents are told Trama is not running.
                #[cfg(any(unix, windows))]
                local_api::stop(app);
                // Before the runner stops, so the transcription is queued for next time.
                recording::stop_on_exit(app);
                if let Some(core) = app.try_state::<jobs::Core>() {
                    // Unfinished jobs stay queued and resume at the next start.
                    core.runner.stop();
                }
                if let Some(models) = app.try_state::<models::Models>() {
                    // A partial download stays on disk and resumes when asked again.
                    models.transcription.shutdown();
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Message ids of the standard items of the menu (see `menu::build`).
    const MENU_IDS: &[&str] = &[
        "menu-about",
        "menu-services",
        "menu-hide",
        "menu-hide-others",
        "menu-show-all",
        "menu-quit",
        "menu-file",
        "menu-edit",
        "menu-view",
        "menu-go",
        "menu-undo",
        "menu-redo",
        "menu-cut",
        "menu-copy",
        "menu-paste",
        "menu-select-all",
        "menu-window",
        "menu-minimize",
        "menu-zoom",
        "menu-fullscreen",
        "menu-close-window",
    ];

    #[test]
    fn every_menu_label_is_translated() {
        for locale in ["en", "it"] {
            let l10n = Localizer::new(&[locale], CATALOGS).unwrap();
            assert_eq!(l10n.locale().to_string(), locale);
            for id in MENU_IDS {
                let label = l10n.message(id, None);
                assert_ne!(label, *id, "{id} is missing in {locale}");
            }
        }
    }

    /// Info.plist strings shown to the user, translated in `macos/<lang>.lproj`.
    const USAGE_KEYS: &[&str] = &[
        "NSMicrophoneUsageDescription",
        "NSAudioCaptureUsageDescription",
    ];

    #[test]
    fn permission_prompts_are_translated() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let info_plist = std::fs::read_to_string(dir.join("Info.plist")).unwrap();
        for key in USAGE_KEYS {
            assert!(
                info_plist.contains(&format!("<key>{key}</key>")),
                "{key} missing in Info.plist"
            );
        }
        for locale in trama_core::i18n::SUPPORTED_LOCALES {
            let path = dir.join(format!("macos/{locale}.lproj/InfoPlist.strings"));
            let strings = std::fs::read_to_string(&path)
                .unwrap_or_else(|_| panic!("missing {}", path.display()));
            for key in USAGE_KEYS {
                assert!(
                    strings.contains(&format!("\"{key}\" = \"")),
                    "{key} missing in {locale}"
                );
            }
        }
    }

    /// Message ids used by [`recording_texts`].
    const SHELL_IDS: &[&str] = &[
        "recording-panel-title",
        "meeting-ready-title",
        "meeting-ready-body",
        "meeting-failed-title",
        "meeting-failed-body",
    ];

    #[test]
    fn every_shell_text_is_translated() {
        for locale in ["en", "it"] {
            let l10n = Localizer::new(&[locale], CATALOGS).unwrap();
            for id in SHELL_IDS {
                let text = l10n.message(id, None);
                assert_ne!(text, *id, "{id} is missing in {locale}");
            }
        }
        let l10n = Localizer::new(&["it"], CATALOGS).unwrap();
        assert_eq!(
            l10n.message("recording-panel-title", None),
            "Trama — Registrazione"
        );
    }

    /// Opens a library as the app does, with its reason when it can't.
    fn open(dir: &Path) -> Result<Library, OpenFailure> {
        Library::open(dir).map_err(|err| err.open_failure())
    }

    #[test]
    fn a_library_that_is_not_there_falls_back_to_the_default_and_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let default = dir.path().join("Library");
        // A file where the chosen library should be: like a disk that is gone.
        let broken = dir.path().join("Gone");
        std::fs::write(&broken, b"not a folder").unwrap();

        let opening = open_with_fallback(&broken, &default, true, None, open);
        assert!(opening.core.is_some());
        assert_eq!(opening.dir, default);
        let notice = opening.notice.unwrap();
        assert_eq!(notice.code, config_notice::LIBRARY_UNAVAILABLE);
        assert_eq!(notice.path, Some(settings::path_text(&broken)));
        // Which library new meetings go to now.
        assert_eq!(notice.open_library, Some(settings::path_text(&default)));

        // A library that opens gives no notice.
        drop(opening.core);
        let opening = open_with_fallback(&default, &default, true, None, open);
        assert!(opening.core.is_some() && opening.notice.is_none());
    }

    #[test]
    fn without_any_library_the_app_still_starts() {
        let dir = tempfile::tempdir().unwrap();
        let broken = dir.path().join("Gone");
        std::fs::write(&broken, b"not a folder").unwrap();
        let default = dir.path().join("AlsoGone");
        std::fs::write(&default, b"not a folder").unwrap();

        let opening = open_with_fallback(&broken, &default, true, None, open);
        assert!(opening.core.is_none());
        assert_eq!(opening.notice.unwrap().code, config_notice::LIBRARY_FAILED);

        // TRAMA_LIBRARY in development: no silent switch to the real library.
        let ok_default = dir.path().join("Library");
        let opening = open_with_fallback(&broken, &ok_default, false, None, open);
        assert!(opening.core.is_none());
        assert_eq!(opening.dir, broken);
        assert!(!ok_default.exists());
    }

    /// Opening the chosen library fails for `failure`: no other library is opened, and the
    /// notice is about the chosen one.
    fn not_opened(failure: OpenFailure, backups: Option<&Path>) -> settings::StartupNotice {
        let dir = tempfile::tempdir().unwrap();
        let chosen = dir.path().join("Chosen");
        let default = dir.path().join("Library");
        let mut tried = Vec::new();
        let opening = open_with_fallback(&chosen, &default, true, backups, |d: &Path| {
            tried.push(d.to_path_buf());
            Err::<(), _>(failure.clone())
        });
        assert!(opening.core.is_none());
        assert_eq!(opening.dir, chosen);
        assert_eq!(
            tried,
            std::slice::from_ref(&chosen),
            "{failure:?}: another library was tried"
        );
        let notice = opening.notice.unwrap();
        assert_eq!(notice.path, Some(settings::path_text(&chosen)));
        assert_eq!(notice.open_library, None);
        notice
    }

    #[test]
    fn a_library_newer_locked_damaged_or_not_backed_up_is_never_swapped_for_another() {
        let backups = Path::new("Backups");
        let notice = not_opened(
            OpenFailure::NewerSchema {
                found: 20,
                supported: 13,
            },
            None,
        );
        assert_eq!(notice.code, config_notice::LIBRARY_NEWER);
        assert_eq!((notice.found, notice.supported), (Some(20), Some(13)));

        let notice = not_opened(OpenFailure::Locked, None);
        assert_eq!(notice.code, config_notice::LIBRARY_LOCKED);

        let notice = not_opened(OpenFailure::MigrationBackupFailed, Some(backups));
        assert_eq!(notice.code, config_notice::LIBRARY_BACKUP_FAILED);
        assert_eq!(notice.backups_dir, Some(settings::path_text(backups)));

        let newest = Path::new("Elsewhere").join("trama-backup-x.db");
        let notice = not_opened(
            OpenFailure::Damaged {
                newest_backup: Some(newest.clone()),
            },
            Some(backups),
        );
        assert_eq!(notice.code, config_notice::LIBRARY_DAMAGED);
        assert_eq!(notice.backup.as_deref(), Some("trama-backup-x.db"));
        // The folder the backup is in.
        assert_eq!(
            notice.backups_dir,
            Some(settings::path_text(newest.parent().unwrap()))
        );
        // No backup yet: the folder they would be in.
        let notice = not_opened(
            OpenFailure::Damaged {
                newest_backup: None,
            },
            Some(backups),
        );
        assert_eq!(
            (notice.backup, notice.backups_dir),
            (None, Some(settings::path_text(backups)))
        );

        let notice = not_opened(OpenFailure::Other, None);
        assert_eq!(notice.code, config_notice::LIBRARY_FAILED);
    }

    #[test]
    fn a_default_library_that_cannot_open_says_why() {
        let dir = tempfile::tempdir().unwrap();
        let default = dir.path().join("Library");
        let held = Library::open(&default).unwrap();

        // The default library is the one chosen, and another Trama holds it.
        let opening = open_with_fallback(&default, &default, true, None, open);
        assert!(opening.core.is_none());
        let notice = opening.notice.unwrap();
        assert_eq!(notice.code, config_notice::LIBRARY_LOCKED);
        assert_eq!(notice.path, Some(settings::path_text(&default)));

        // The chosen library is not there, and the default is held: the notice is about
        // the default, which is the one that could have opened.
        let gone = dir.path().join("Gone");
        std::fs::write(&gone, b"not a folder").unwrap();
        let opening = open_with_fallback(&gone, &default, true, None, open);
        assert!(opening.core.is_none());
        let notice = opening.notice.unwrap();
        assert_eq!(notice.code, config_notice::LIBRARY_LOCKED);
        assert_eq!(notice.path, Some(settings::path_text(&default)));
        drop(held);
    }

    #[test]
    fn the_reason_comes_through_the_shell_from_the_core() {
        let dir = tempfile::tempdir().unwrap();
        let held = Library::open(dir.path()).unwrap();
        let err: Box<dyn std::error::Error> = Library::open(dir.path()).unwrap_err().into();
        assert_eq!(open_failure(err.as_ref()), OpenFailure::Locked);
        drop(held);
        let err: Box<dyn std::error::Error> = "no app data folder".into();
        assert_eq!(open_failure(err.as_ref()), OpenFailure::Other);
    }

    #[test]
    fn labels_use_the_brand_name() {
        let l10n = Localizer::new(&["it"], CATALOGS).unwrap();
        assert_eq!(l10n.message("menu-quit", None), "Esci da Trama");
    }
}

// Last: it uses the macros the commands above define (`__cmd__app_locale`, …).
#[cfg(test)]
mod bindings;
