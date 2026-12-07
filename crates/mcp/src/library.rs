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
/// macOS, `%APPDATA%\<id>` on Windows, `$XDG_DATA_HOME/<id>` (or `~/.local/share/<id>`) on
/// other systems. `var` reads an environment variable; `None` when the one this platform
/// needs is not set.
pub fn app_data_dir(var: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let set = |name: &str| {
        var(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    let base = if cfg!(target_os = "macos") {
        set("HOME")?.join("Library/Application Support")
    } else if cfg!(windows) {
        set("APPDATA")?
    } else {
        match set("XDG_DATA_HOME").filter(|dir| dir.is_absolute()) {
            Some(dir) => dir,
            None => set("HOME")?.join(".local/share"),
        }
    };
    Some(base.join(APP_IDENTIFIER))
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

/// The library folder of this user, from the environment. `None` without `TRAMA_LIBRARY`
/// and without the variable that places the app's data folder.
pub fn from_env() -> Option<PathBuf> {
    let library_env = std::env::var_os(LIBRARY_ENV).filter(|dir| !dir.is_empty());
    if let Some(dir) = library_env {
        return Some(PathBuf::from(dir));
    }
    let data_dir = app_data_dir(|name| std::env::var_os(name))?;
    Some(library_dir(None, &data_dir))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An environment with these variables and no others.
    fn env(vars: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<OsString> {
        move |name| {
            vars.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| OsString::from(value))
        }
    }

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

        // Absolute paths on every platform (`/Volumes/...` is not one on Windows).
        let chosen = data_dir.join("Chosen");
        let other = data_dir.join("Other");
        std::fs::write(
            data_dir.join(CONFIG_FILE),
            serde_json::json!({"libraryDir": chosen, "theme": "dark"}).to_string(),
        )
        .unwrap();
        assert_eq!(library_dir(None, data_dir), chosen);
        assert_eq!(library_dir(Some(other.clone().into()), data_dir), other);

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
        let id = "io.github.lorenzotricaricoo.trama";
        if cfg!(target_os = "macos") {
            assert_eq!(
                app_data_dir(env(&[("HOME", "/Users/someone")])),
                Some(PathBuf::from("/Users/someone/Library/Application Support").join(id))
            );
            assert_eq!(app_data_dir(env(&[])), None);
        } else if cfg!(windows) {
            const ROAMING: &str = r"C:\Users\someone\AppData\Roaming";
            assert_eq!(
                app_data_dir(env(&[("APPDATA", ROAMING), ("HOME", "/home/someone")])),
                Some(PathBuf::from(ROAMING).join(id))
            );
            // Without `APPDATA`, or with an empty one, there is no data folder to name.
            assert_eq!(app_data_dir(env(&[("HOME", "/home/someone")])), None);
            assert_eq!(app_data_dir(env(&[("APPDATA", "")])), None);
        } else {
            assert_eq!(
                app_data_dir(env(&[
                    ("HOME", "/home/someone"),
                    ("XDG_DATA_HOME", "/data")
                ])),
                Some(PathBuf::from("/data").join(id))
            );
            assert_eq!(
                app_data_dir(env(&[("HOME", "/home/someone")])),
                Some(PathBuf::from("/home/someone/.local/share").join(id))
            );
            // A relative `XDG_DATA_HOME` is not followed.
            assert_eq!(
                app_data_dir(env(&[("HOME", "/home/someone"), ("XDG_DATA_HOME", "data")])),
                Some(PathBuf::from("/home/someone/.local/share").join(id))
            );
            assert_eq!(app_data_dir(env(&[])), None);
        }
    }
}
