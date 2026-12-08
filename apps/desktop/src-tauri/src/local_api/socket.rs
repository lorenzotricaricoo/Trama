//! The transport of the local API on Unix: a socket in a private folder of its own
//! (`0700`, the socket `0600`) in the user's temporary folder, and `api.json` `0600`.

use std::fs;
use std::io;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

/// A connection.
pub type Stream = UnixStream;
/// What accepts the connections.
pub type Listener = UnixListener;

/// The socket's name in its folder.
pub const SOCKET_NAME: &str = "api.sock";
/// The longest socket path macOS accepts: `sun_path` is 104 bytes, the last one a NUL.
pub const MAX_SOCKET_PATH: usize = 103;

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

/// Creates (or empties) `path` as a file only the user can read and write (`0600`).
pub fn private_file(path: &Path) -> io::Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
}

/// Where the listener is: the socket and its private folder.
pub struct Endpoint {
    dir: PathBuf,
    socket: PathBuf,
}

impl Endpoint {
    /// Listens on a socket in a new private folder in `parent` ([`socket_parent`] in the
    /// app).
    pub fn bind(parent: &Path) -> io::Result<(Self, Listener)> {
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
        Ok((Self { dir, socket }, listener))
    }

    /// What `api.json` says of it, besides `v` and `pid`.
    pub fn describe(&self) -> Map<String, Value> {
        Map::from_iter([(
            "socket".to_owned(),
            Value::String(self.socket.to_string_lossy().into_owned()),
        )])
    }

    /// The socket's path.
    #[cfg(test)]
    pub fn socket(&self) -> &Path {
        &self.socket
    }

    /// Anyone who can open the private folder is the user: every connection is let in.
    pub fn admit(&self, _stream: &Stream) -> io::Result<bool> {
        Ok(true)
    }

    /// A connection, as a client makes it.
    #[cfg(test)]
    pub fn connect(&self) -> io::Result<Stream> {
        UnixStream::connect(&self.socket)
    }

    /// Wakes the thread blocked in `accept`.
    pub fn wake(&self) {
        let _ = UnixStream::connect(&self.socket);
    }

    /// Removes the socket and its folder.
    pub fn remove(&self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}
