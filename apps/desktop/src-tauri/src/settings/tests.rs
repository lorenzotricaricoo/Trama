use trama_core::storage::{AudioRetention, LibrarySettings, RetentionImpact};

use super::*;

#[test]
fn native_theme_follows_the_chosen_theme() {
    assert_eq!(native_theme("light"), Some(tauri::Theme::Light));
    assert_eq!(native_theme("dark"), Some(tauri::Theme::Dark));
    assert_eq!(native_theme("system"), None);
}

#[test]
fn on_windows_a_folder_opens_in_explorer_as_one_argument() {
    let folder = Path::new(r"C:\Users\Ada Lovelace\Trama Library");
    let command = explorer_command(folder);
    assert_eq!(command.get_program(), "explorer.exe");
    assert_eq!(command.get_args().collect::<Vec<_>>(), [folder.as_os_str()]);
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

/// A damaged library restored from a backup (#404) is open: it is no longer said to be
/// damaged, and the other notices stay.
#[test]
fn a_damaged_library_restored_is_no_longer_said_to_be_damaged() {
    let notices = [
        StartupNotice::new(config_notice::SETTINGS_RESET, None),
        StartupNotice::new(config_notice::LIBRARY_DAMAGED, Some(Path::new("Library"))),
    ];
    assert_eq!(current_notices(&notices, false), notices);
    assert_eq!(current_notices(&notices, true), notices[..1]);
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
    assert_eq!(
        json["globalShortcut"],
        trama_core::config::DEFAULT_GLOBAL_SHORTCUT
    );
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
