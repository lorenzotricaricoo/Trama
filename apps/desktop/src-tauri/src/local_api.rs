//! The listener of the local API (ADR 0011, "The local API"): while the setting *Let
//! agents read this library* is on, the app answers `trama-mcp` (and later the CLI) on a
//! Unix socket. The requests and their answers are the core's
//! (`trama_core::api::serve_connection`); this module owns the socket and the file that
//! says where it is.
//!
//! - The socket is in a private folder of its own (`0700`, the socket `0600`) in the
//!   user's temporary folder: the library folder is too deep for the 104 bytes a socket
//!   path may have on macOS.
//! - `api.json` in the library folder says where it is: `{"v": 1, "socket": …, "pid": …}`.
//!   Both go when the listener stops (the setting turned off, the app quitting, the
//!   library deleted). A file left by a crash points to a socket nobody answers, and is
//!   removed at the next start.
//! - Never TCP. One thread accepts, one thread serves each connection, at most
//!   [`MAX_CONNECTIONS`] at once; a connection idle for [`IDLE_TIMEOUT`] is closed. A
//!   request holds the library only while it is answered.

use std::collections::HashMap;
use std::fs;
use std::io::{self, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use trama_core::api::{API_FILE, API_FILE_TEMPORARY};
use trama_core::jobs::SharedLibrary;

/// The socket's name in its folder.
const SOCKET_NAME: &str = "api.sock";
/// The longest socket path macOS accepts: `sun_path` is 104 bytes, the last one a NUL.
pub const MAX_SOCKET_PATH: usize = 103;
/// The connections served at once. `trama-mcp` opens one per tool call and closes it
/// after the answer, so a few are plenty; one more is closed as soon as it is accepted.
pub const MAX_CONNECTIONS: usize = 8;
/// How long a connection may wait between two requests before it is closed and its
/// thread freed. `trama-mcp` sends its request as soon as it connects.
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(30);

/// The folder the private folder of the socket goes in: the user's temporary folder
/// (`$TMPDIR`, per user on macOS), or `/tmp` when that one is too long for a socket path.
pub fn socket_parent() -> PathBuf {
    let temp = std::env::temp_dir();
    // `trama-<pid>-<n>/api.sock`, at its longest.
    let longest = temp.join("trama-4294967295-99").join(SOCKET_NAME);
    if longest.as_os_str().len() <= MAX_SOCKET_PATH {
        temp
    } else {
        PathBuf::from("/tmp")
    }
}

/// The limits of a listener: [`MAX_CONNECTIONS`] and [`IDLE_TIMEOUT`] in the app.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub connections: usize,
    pub idle: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            connections: MAX_CONNECTIONS,
            idle: IDLE_TIMEOUT,
        }
    }
}

/// The connections being served, by a number of their own.
type Connections = Arc<Mutex<HashMap<u64, UnixStream>>>;

/// The running listener.
pub struct LocalApi {
    dir: PathBuf,
    socket: PathBuf,
    file: PathBuf,
    stop: Arc<AtomicBool>,
    /// Closed when the listener stops.
    connections: Connections,
    thread: Option<JoinHandle<()>>,
}

/// Removes an `api.json` left in `library_dir` (by a crash, or a copy that never stopped):
/// the app holds the library, so no other listener answers for it.
pub fn remove_stale(library_dir: &Path) {
    for name in [API_FILE, API_FILE_TEMPORARY] {
        match fs::remove_file(library_dir.join(name)) {
            Ok(()) => trama_core::diagnostic!("INFO", "removed a stale local API file"),
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => {
                trama_core::diagnostic!(
                    "WARN",
                    "cannot remove the local API file: {:?}",
                    err.kind()
                );
            }
        }
    }
}

/// Creates a new folder in `parent` that only the user can open.
fn private_dir(parent: &Path) -> io::Result<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let pid = std::process::id();
    for n in 0..100 {
        let dir = parent.join(format!("trama-{pid}-{n}"));
        match fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => {
                // The umask can only take rights away; set them exactly anyway.
                fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
                return Ok(dir);
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::from(io::ErrorKind::AlreadyExists))
}

/// Writes `api.json` (`0600`) in one step, through `api.json.tmp`.
fn write_api_file(library_dir: &Path, socket: &Path) -> io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let text = serde_json::json!({
        "v": trama_core::api::VERSION,
        "socket": socket.to_string_lossy(),
        "pid": std::process::id(),
    })
    .to_string();
    let temporary = library_dir.join(API_FILE_TEMPORARY);
    let written = (|| {
        let mut out = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&temporary)?;
        out.write_all(text.as_bytes())?;
        out.sync_all()?;
        fs::rename(&temporary, library_dir.join(API_FILE))
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written
}

impl LocalApi {
    /// Listens for `library`, whose folder is `library_dir`, with the socket in a new
    /// private folder in `parent` ([`socket_parent`] in the app).
    pub fn start(
        library_dir: &Path,
        library: SharedLibrary,
        parent: &Path,
        limits: Limits,
    ) -> io::Result<Self> {
        use std::os::unix::fs::PermissionsExt;

        let dir = private_dir(parent)?;
        let socket = dir.join(SOCKET_NAME);
        let clean = |err| {
            let _ = fs::remove_dir_all(&dir);
            err
        };
        if socket.as_os_str().len() > MAX_SOCKET_PATH {
            return Err(clean(io::Error::from(io::ErrorKind::InvalidFilename)));
        }
        let listener = UnixListener::bind(&socket).map_err(clean)?;
        fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).map_err(clean)?;
        write_api_file(library_dir, &socket).map_err(clean)?;
        let file = library_dir.join(API_FILE);

        let stop = Arc::new(AtomicBool::new(false));
        let connections = Connections::default();
        let thread = {
            let stop = Arc::clone(&stop);
            let connections = Arc::clone(&connections);
            std::thread::Builder::new()
                .name("local-api".into())
                .spawn(move || accept(&listener, &library, &stop, &connections, limits))
        };
        let thread = match thread {
            Ok(thread) => thread,
            Err(err) => {
                let _ = fs::remove_file(&file);
                return Err(clean(err));
            }
        };
        trama_core::diagnostic!("INFO", "local API listening");
        Ok(Self {
            dir,
            socket,
            file,
            stop,
            connections,
            thread: Some(thread),
        })
    }

    /// The socket's path.
    #[cfg(test)]
    pub fn socket(&self) -> &Path {
        &self.socket
    }

    /// How many connections are being served.
    #[cfg(test)]
    pub fn open_connections(&self) -> usize {
        self.connections
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    /// Stops listening, closes the connections and removes the socket, its folder and
    /// `api.json`.
    pub fn stop(mut self) {
        self.shut();
    }

    fn shut(&mut self) {
        let Some(thread) = self.thread.take() else {
            return;
        };
        self.stop.store(true, Ordering::SeqCst);
        // Wakes the thread blocked in `accept`.
        let _ = UnixStream::connect(&self.socket);
        let _ = thread.join();
        for (_, stream) in self
            .connections
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain()
        {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
        let _ = fs::remove_file(&self.file);
        let _ = fs::remove_dir_all(&self.dir);
        trama_core::diagnostic!("INFO", "local API stopped");
    }
}

impl Drop for LocalApi {
    fn drop(&mut self) {
        self.shut();
    }
}

fn accept(
    listener: &UnixListener,
    library: &SharedLibrary,
    stop: &AtomicBool,
    connections: &Connections,
    limits: Limits,
) {
    let mut next = 0_u64;
    for stream in listener.incoming() {
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let stream = match stream {
            Ok(stream) => stream,
            Err(err) => {
                trama_core::diagnostic!("WARN", "local API accept: {:?}", err.kind());
                continue;
            }
        };
        // An idle connection ends its `serve_connection` with a timeout, and frees its
        // thread.
        if stream.set_read_timeout(Some(limits.idle)).is_err() {
            continue;
        }
        let (Ok(reader), Ok(kept)) = (stream.try_clone(), stream.try_clone()) else {
            continue;
        };
        let id = next;
        next += 1;
        {
            let mut open = connections.lock().unwrap_or_else(PoisonError::into_inner);
            if open.len() >= limits.connections {
                trama_core::diagnostic!("WARN", "local API: too many connections, one closed");
                let _ = stream.shutdown(std::net::Shutdown::Both);
                continue;
            }
            open.insert(id, kept);
        }
        let library = Arc::clone(library);
        let served = Arc::clone(connections);
        let spawned = std::thread::Builder::new()
            .name("local-api-connection".into())
            .spawn(move || {
                if let Err(err) =
                    trama_core::api::serve_connection(BufReader::new(reader), stream, &library)
                {
                    trama_core::diagnostic!("INFO", "local API connection: {:?}", err.kind());
                }
                served
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(&id);
            });
        if spawned.is_err() {
            trama_core::diagnostic!("WARN", "cannot serve a local API connection");
            if let Some(stream) = connections
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&id)
            {
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }
        }
    }
}

/// The listener of the app, while the setting is on.
#[derive(Default)]
pub struct Listener(Mutex<Option<LocalApi>>);

/// Starts or stops the listener to match the setting: on when it is on and a library is
/// open. With the setting off there is no socket and no `api.json`.
pub fn apply<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> io::Result<()> {
    use tauri::Manager;
    let Some(listener) = app.try_state::<Listener>() else {
        return Ok(());
    };
    let wanted = app
        .try_state::<crate::settings::Settings>()
        .map(|settings| {
            (
                settings.config().agents_read_library,
                settings.open_library.clone(),
            )
        });
    let core = app.try_state::<crate::jobs::Core>();
    let mut running = listener.0.lock().unwrap_or_else(PoisonError::into_inner);
    match (wanted, core) {
        (Some((true, library_dir)), Some(core)) => {
            if running.is_none() {
                *running = Some(LocalApi::start(
                    &library_dir,
                    Arc::clone(&core.library),
                    &socket_parent(),
                    Limits::default(),
                )?);
            }
        }
        _ => {
            if let Some(api) = running.take() {
                api.stop();
            }
        }
    }
    Ok(())
}

/// [`apply`], and when the listener cannot start, the setting is turned off and saved:
/// it never says agents may read while nothing answers them.
pub fn apply_or_turn_off<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> io::Result<()> {
    use tauri::Manager;
    let Err(err) = apply(app) else {
        return Ok(());
    };
    trama_core::diagnostic!(
        "WARN",
        "cannot start the local API, agents are not let in: {:?}",
        err.kind()
    );
    if let Some(settings) = app.try_state::<crate::settings::Settings>() {
        let saved = settings.update(|config| {
            config.agents_read_library = false;
            Ok(())
        });
        if saved.is_err() {
            // Not saved: at least this run does not say it is on.
            settings.config().agents_read_library = false;
        }
    }
    Err(err)
}

/// Runs `work` with the listener stopped, so the library folder holds no `api.json`
/// (starting over checks and moves that folder), then starts it again if the setting is
/// on.
pub fn while_stopped<R: tauri::Runtime, T>(
    app: &tauri::AppHandle<R>,
    work: impl FnOnce() -> T,
) -> T {
    stop(app);
    let value = work();
    let _ = apply_or_turn_off(app);
    value
}

/// Stops the listener, when the app quits.
pub fn stop<R: tauri::Runtime>(app: &tauri::AppHandle<R>) {
    use tauri::Manager;
    if let Some(listener) = app.try_state::<Listener>()
        && let Some(api) = listener
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    {
        api.stop();
    }
}

#[cfg(test)]
mod tests;
