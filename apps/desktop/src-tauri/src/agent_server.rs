//! Where `trama-mcp` is, for Settings to show the line that adds it to an MCP client
//! (ADR 0011, #286). Read-only: it looks for the file and says what it found; it starts
//! nothing and changes nothing.
//!
//! The bundle ships `trama-mcp` next to the app's executable (`Contents/MacOS` in
//! `Trama.app`, the install folder as `trama-mcp.exe` on Windows, through
//! `bundle.externalBin` in `tauri.bundle.conf.json`); a development build finds it in
//! `target/<profile>` once `cargo build -p trama-mcp` has run.

use std::path::{Path, PathBuf};

use serde::Serialize;
use tauri::{AppHandle, Runtime, State};

use crate::settings::{Settings, path_text};

/// The name of the MCP server next to the app's executable, without the platform's
/// extension ([`server_file_name`]).
pub const AGENT_SERVER_BINARY: &str = "trama-mcp";

/// The identifier of the released app: `trama-mcp` finds the library of this app by
/// itself (`APP_IDENTIFIER` in `crates/mcp/src/library.rs`).
pub const RELEASE_IDENTIFIER: &str = "io.github.lorenzotricaricoo.trama";

/// What Settings needs to write the line that adds `trama-mcp` to an MCP client.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct AgentServerPayload {
    /// The `trama-mcp` next to the app's executable; `None` when this build has none.
    pub command: Option<String>,
    /// The library to give `trama-mcp` as `TRAMA_LIBRARY`, when it would not find it by
    /// itself: another app than the released one ("Trama Dev"), or `TRAMA_LIBRARY` set.
    pub library: Option<String>,
}

/// Where `trama-mcp` is and which library it must be told about: on macOS and Linux (a
/// Unix socket) and on Windows (a loopback port, `local_api`). `None` on a system without
/// a local API, where every tool would answer that Trama is not running, so Settings
/// offers nothing. The frontend quotes the path for the system's shell.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub fn agent_server<R: Runtime>(
    app: AppHandle<R>,
    settings: State<'_, Settings>,
) -> Option<AgentServerPayload> {
    if !cfg!(any(unix, windows)) {
        return None;
    }
    let command = tauri::utils::platform::current_exe()
        .ok()
        .and_then(|exe| next_to(&exe))
        .map(|path| path_text(&path));
    Some(AgentServerPayload {
        command,
        library: library_to_name(&app.config().identifier, &settings),
    })
}

/// `trama-mcp` in the folder of `exe`, if it is a file there.
fn next_to(exe: &Path) -> Option<PathBuf> {
    let path = exe.parent()?.join(server_file_name());
    path.is_file().then_some(path)
}

/// The file name of the MCP server on this platform: `trama-mcp`, `trama-mcp.exe` on
/// Windows.
fn server_file_name() -> String {
    format!("{AGENT_SERVER_BINARY}{}", std::env::consts::EXE_SUFFIX)
}

/// The open library, when `trama-mcp` would look elsewhere without `TRAMA_LIBRARY`: it
/// reads only the released app's settings.
fn library_to_name(identifier: &str, settings: &Settings) -> Option<String> {
    (identifier != RELEASE_IDENTIFIER || settings.library_overridden)
        .then(|| path_text(&settings.open_library))
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use trama_core::config::AppConfig;

    use super::*;

    fn settings(dir: &Path, overridden: bool) -> Settings {
        Settings {
            path: dir.join("settings.json"),
            config: Mutex::new(AppConfig::default()),
            open_library: dir.join("Library"),
            default_library: dir.join("Library"),
            library_overridden: overridden,
            home: None,
            save_blocked: false,
            notices: Vec::new(),
        }
    }

    #[test]
    fn the_server_is_found_next_to_the_executable() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("trama-desktop");
        let server = dir.path().join(server_file_name());
        assert_eq!(next_to(&exe), None);

        std::fs::create_dir(&server).unwrap();
        assert_eq!(next_to(&exe), None, "a folder is not the server");
        std::fs::remove_dir(&server).unwrap();

        std::fs::write(&server, b"").unwrap();
        assert_eq!(next_to(&exe), Some(server));
    }

    #[test]
    fn on_windows_the_server_has_its_extension() {
        let expected = if cfg!(windows) {
            "trama-mcp.exe"
        } else {
            "trama-mcp"
        };
        assert_eq!(server_file_name(), expected);
    }

    #[test]
    fn the_library_is_named_only_when_the_server_would_miss_it() {
        let dir = tempfile::tempdir().unwrap();
        let library = Some(path_text(&dir.path().join("Library")));
        assert_eq!(
            library_to_name(RELEASE_IDENTIFIER, &settings(dir.path(), false)),
            None
        );
        assert_eq!(
            library_to_name(RELEASE_IDENTIFIER, &settings(dir.path(), true)),
            library
        );
        assert_eq!(
            library_to_name(
                "io.github.lorenzotricaricoo.trama.dev",
                &settings(dir.path(), false)
            ),
            library
        );
    }

    #[test]
    fn the_release_identifier_is_the_configured_one() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(config["identifier"], RELEASE_IDENTIFIER);
    }

    #[test]
    fn the_bundle_ships_the_server_by_its_name() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.bundle.conf.json")).unwrap();
        let bins = config["bundle"]["externalBin"].as_array().unwrap();
        assert_eq!(bins.len(), 1);
        let bin = bins[0].as_str().unwrap();
        assert_eq!(Path::new(bin).file_name().unwrap(), AGENT_SERVER_BINARY);
    }
}
