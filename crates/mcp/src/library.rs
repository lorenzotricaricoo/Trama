//! Where the library is, found the way the app finds it (`library_dir` in the desktop
//! shell): `TRAMA_LIBRARY` if set, then `libraryDir` in the app's `settings.json`, then
//! `Library` in the app's data folder. Only the folder is needed: `api.json` in it says
//! where the running app listens.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use serde_json::Value;

/// The variable that chooses the library, as for the app.
pub const LIBRARY_ENV: &str = "TRAMA_LIBRARY";
/// The app's identifier: its data folder is named after it.
pub const APP_IDENTIFIER: &str = "io.github.lorenzotricaricoo.trama";
/// The app's configuration file in its data folder (`CONFIG_FILE` in the core).
pub const CONFIG_FILE: &str = "settings.json";
/// The library folder in the app's data folder, when none is chosen.
pub const LIBRARY_DIR: &str = "Library";
/// The file in the library folder that says where the app listens.
pub const API_FILE: &str = "api.json";

/// The app's data folder, as Tauri places it: `~/Library/Application Support/<id>` on
/// macOS, `$XDG_DATA_HOME/<id>` (or `~/.local/share/<id>`) on other Unix systems.
pub fn app_data_dir(home: &Path, xdg_data_home: Option<OsString>) -> PathBuf {
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support")
            .join(APP_IDENTIFIER)
    } else {
        xdg_data_home
            .filter(|dir| Path::new(dir).is_absolute())
            .map_or_else(|| home.join(".local/share"), PathBuf::from)
            .join(APP_IDENTIFIER)
    }
}

/// The library folder chosen in the app's settings: `libraryDir`, if it is an absolute
/// path. A missing or unreadable file chooses nothing, as for the app.
fn configured_library(data_dir: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(data_dir.join(CONFIG_FILE)).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    value
        .get("libraryDir")?
        .as_str()
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
}

/// The library folder: `library_env` (the value of `TRAMA_LIBRARY`) if it is not empty,
/// then the one chosen in the settings in `data_dir`, then `data_dir/Library`.
pub fn library_dir(library_env: Option<OsString>, data_dir: &Path) -> PathBuf {
    match library_env {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => configured_library(data_dir).unwrap_or_else(|| data_dir.join(LIBRARY_DIR)),
    }
}

/// The library folder of this user, from the environment. `None` without a home folder
/// and without `TRAMA_LIBRARY`.
pub fn from_env() -> Option<PathBuf> {
    let library_env = std::env::var_os(LIBRARY_ENV).filter(|dir| !dir.is_empty());
    if let Some(dir) = library_env {
        return Some(PathBuf::from(dir));
    }
    let home = std::env::var_os("HOME").filter(|home| !home.is_empty())?;
    let data_dir = app_data_dir(Path::new(&home), std::env::var_os("XDG_DATA_HOME"));
    Some(library_dir(None, &data_dir))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_variable_wins_then_the_settings_then_the_default() {
        let data = tempfile::tempdir().unwrap();
        let data_dir = data.path();
        // Nothing chosen: the default.
        assert_eq!(library_dir(None, data_dir), data_dir.join("Library"));
        // An empty variable is not a choice.
        assert_eq!(
            library_dir(Some(OsString::new()), data_dir),
            data_dir.join("Library")
        );

        std::fs::write(
            data_dir.join(CONFIG_FILE),
            r#"{"libraryDir": "/Volumes/Data/Trama", "theme": "dark"}"#,
        )
        .unwrap();
        assert_eq!(
            library_dir(None, data_dir),
            PathBuf::from("/Volumes/Data/Trama")
        );
        assert_eq!(
            library_dir(Some("/tmp/other".into()), data_dir),
            PathBuf::from("/tmp/other")
        );

        // A relative path, a wrong type or a broken file choose nothing, as for the app.
        for text in [
            r#"{"libraryDir": "relative/Trama"}"#,
            r#"{"libraryDir": 3}"#,
            "{not json",
        ] {
            std::fs::write(data_dir.join(CONFIG_FILE), text).unwrap();
            assert_eq!(
                library_dir(None, data_dir),
                data_dir.join("Library"),
                "{text}"
            );
        }
    }

    #[test]
    fn the_data_folder_is_where_tauri_puts_it() {
        let home = Path::new("/Users/someone");
        let dir = app_data_dir(home, Some("/data".into()));
        if cfg!(target_os = "macos") {
            assert_eq!(
                dir,
                PathBuf::from(
                    "/Users/someone/Library/Application Support/io.github.lorenzotricaricoo.trama"
                )
            );
        } else {
            assert_eq!(
                dir,
                PathBuf::from("/data/io.github.lorenzotricaricoo.trama")
            );
            assert_eq!(
                app_data_dir(home, None),
                PathBuf::from("/Users/someone/.local/share/io.github.lorenzotricaricoo.trama")
            );
        }
    }
}
