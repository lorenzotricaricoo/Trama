//! The transport of the local API on Windows (ADR 0011, "The Windows transport"): a TCP
//! port on `127.0.0.1` chosen by the system, which no other computer can reach, and two
//! secrets in `api.json` (`trama_core::api::handshake`): a connection that does not send
//! the `token` first is closed without a word, and the app proves itself with the `proof`.
//! `api.json` is a file no other user of the computer can read: it is created anew, the
//! rights it inherits are removed and the user is given full control, before the secrets
//! are written into it.
//!
//! Not a named pipe, which ADR 0007 planned: a pipe that only the user can open needs a
//! security descriptor passed to `CreateNamedPipeW`, and the client needs the pipe's owner
//! from `GetSecurityInfo`, both foreign calls the workspace keeps out (`unsafe_code` is
//! denied), with no maintained blocking crate in the tree that does them.

use std::fs;
use std::io;
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use serde_json::{Map, Value};
use trama_core::api::handshake;

/// A connection.
pub type Stream = TcpStream;
/// What accepts the connections.
pub type Listener = TcpListener;

/// The folder of the endpoint: none, a port needs no folder. Kept so the listener starts
/// the same way on every system.
pub fn socket_parent() -> PathBuf {
    std::env::temp_dir()
}

/// `CREATE_NO_WINDOW`: the system tools below run without a console window flashing.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// A tool of the system, by its full path in `System32` (never one found on `PATH`).
fn system_tool(name: &str) -> Command {
    use std::os::windows::process::CommandExt;
    let root = std::env::var_os("SystemRoot")
        .filter(|root| !root.is_empty())
        .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    let mut command = Command::new(root.join("System32").join(name));
    command
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    command
}

/// The security identifier of the user running Trama (`S-1-5-21-…`), from `whoami`.
pub fn user_sid() -> io::Result<String> {
    static SID: OnceLock<Option<String>> = OnceLock::new();
    SID.get_or_init(|| {
        let output = system_tool("whoami.exe")
            .args(["/user", "/fo", "csv", "/nh"])
            .output()
            .ok()
            .filter(|output| output.status.success())?;
        // `"computer\name","S-1-5-21-…"`: the last field.
        let text = String::from_utf8_lossy(&output.stdout);
        let sid = text.trim().rsplit(',').next()?.trim().trim_matches('"');
        let valid = sid.starts_with("S-1-")
            && sid[4..]
                .bytes()
                .all(|byte| byte.is_ascii_digit() || byte == b'-');
        valid.then(|| sid.to_owned())
    })
    .clone()
    .ok_or_else(|| io::Error::other("the user's security identifier is unknown"))
}

/// Removes the rights `path` inherits from its folder and gives the user full control of
/// it (`icacls /inheritance:r /grant:r *<sid>:F`). In a folder that passes no rights on,
/// Windows gives a new file those of the program that made it: the user, the system and,
/// as it runs, the administrators or the user's own session. Those stay, and none of them
/// is another user; the system and the administrators read every file anyway.
pub fn restrict_to_user(path: &Path) -> io::Result<()> {
    let sid = user_sid()?;
    let status = system_tool("icacls.exe")
        .arg(path)
        .args(["/inheritance:r", "/grant:r", &format!("*{sid}:F")])
        .stdout(Stdio::null())
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the rights of the local API file cannot be set",
        ))
    }
}

/// Creates `path` as a file no other user of the computer can read: nothing is written
/// into it before its rights are set. A file left at `path` is removed first and never
/// reused, so its rights are those of a file Trama made, not those someone gave it. A
/// folder whose files cannot be given rights of their own (FAT, some shares) gets an
/// error: the API does not start there.
pub fn private_file(path: &Path) -> io::Result<fs::File> {
    match fs::remove_file(path) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    restrict_to_user(path)?;
    Ok(file)
}

/// Where the listener is: its address and the two secrets of this run.
pub struct Endpoint {
    address: SocketAddr,
    token: String,
    proof: String,
}

impl Endpoint {
    /// Listens on a port of `127.0.0.1` the system chooses, with two new secrets.
    pub fn bind(_parent: &Path) -> io::Result<(Self, Listener)> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let address = listener.local_addr()?;
        let token = handshake::new_secret()?;
        let proof = handshake::new_secret()?;
        Ok((
            Self {
                address,
                token,
                proof,
            },
            listener,
        ))
    }

    /// What `api.json` says of it, besides `v` and `pid`.
    pub fn describe(&self) -> Map<String, Value> {
        Map::from_iter([
            ("tcp".to_owned(), Value::String(self.address.to_string())),
            ("token".to_owned(), Value::String(self.token.clone())),
            ("proof".to_owned(), Value::String(self.proof.clone())),
        ])
    }

    /// The address it listens on.
    #[cfg(test)]
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// The first exchange of a connection: only a local one that sends the token is let
    /// in, and it gets the proof.
    pub fn admit(&self, stream: &Stream) -> io::Result<bool> {
        if !stream.peer_addr()?.ip().is_loopback() {
            return Ok(false);
        }
        handshake::admit(stream, &self.token, &self.proof)
    }

    /// A connection, as a client makes it: the token sent and the proof checked.
    #[cfg(test)]
    pub fn connect(&self) -> io::Result<Stream> {
        use std::io::{Read, Write};
        let mut stream = TcpStream::connect(self.address)?;
        stream.write_all(format!("{}\n", self.token).as_bytes())?;
        let mut line = Vec::new();
        let mut byte = [0_u8; 1];
        while stream.read(&mut byte)? == 1 && byte[0] != b'\n' {
            line.push(byte[0]);
        }
        if line == self.proof.as_bytes() {
            Ok(stream)
        } else {
            Err(io::Error::from(io::ErrorKind::PermissionDenied))
        }
    }

    /// Wakes the thread blocked in `accept`.
    pub fn wake(&self) {
        let _ = TcpStream::connect(self.address);
    }

    /// Nothing to remove: the port is the system's again when the listener closes.
    pub fn remove(&self) {}
}
