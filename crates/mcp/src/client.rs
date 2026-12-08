//! The client of the app's local API (ADR 0011): one connection per call, one request
//! line out, one answer line back. On Unix the connection is a socket, on Windows a port
//! of `127.0.0.1` where the client first sends the token of `api.json` and checks the
//! proof the app answers with ([`tcp`]).

use std::io::{BufRead, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

use crate::library::API_FILE;

/// The version of the local API this client speaks.
pub const API_VERSION: u64 = 1;
/// How long a call waits for the app. A brief takes milliseconds; a job holding the
/// library can hold it for a while.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(30);
/// The longest answer read from the app: 16 MiB. The app's answers are bounded well
/// below it (a page of a source is at most 8,000 characters).
pub const MAX_ANSWER: usize = 16 << 20;
/// What a tool says when the socket `api.json` names is not one only this user can
/// reach: nothing is sent to it.
#[cfg(not(windows))]
pub const UNTRUSTED: &str = "The local API file cannot be trusted: the socket it names is \
    not in a folder that only you can open. Nothing was sent. Quit Trama and open it again.";
/// What a tool says when the port `api.json` names is not Trama's: the file names another
/// computer, or what answers there did not give the file's proof. No request is sent.
#[cfg(windows)]
pub const UNTRUSTED: &str = "The local API file cannot be trusted: what answers at the port \
    it names did not prove it is Trama, or the file names another computer. No request was \
    sent. Quit Trama and open it again.";

/// What a call to the app came back with.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    /// The answer: Markdown text, and the same as data.
    Ok { text: String, data: Value },
    /// The app answered with an error (`not_found`, `invalid_params`, …).
    Error { code: String, message: String },
    /// No app answered: not running, the setting off, or a file left by a crash.
    Unavailable,
    /// `api.json` names a socket another user could have put there: not connected to.
    Untrusted,
    /// The app answered something this client does not read, or did not answer in time.
    Failed(String),
}

/// Who answers the tools: the running app, or a stand-in in tests.
pub trait Backend {
    fn call(&self, method: &str, params: Value) -> Answer;
}

/// The running app, found through `api.json` in the library folder.
pub struct App {
    // Read by the clients of Unix and Windows.
    #[cfg_attr(not(any(unix, windows)), allow(dead_code))]
    library_dir: Option<PathBuf>,
}

impl App {
    /// The app of the library in `library_dir`; `None` when there is no library folder to
    /// look in, which answers as if the app were not running.
    pub fn new(library_dir: Option<PathBuf>) -> Self {
        Self { library_dir }
    }
}

/// The socket named by `api.json` in `library_dir`; `None` if the file is missing or not
/// one this client reads.
pub fn socket_path(library_dir: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(library_dir.join(API_FILE)).ok()?;
    let file: Value = serde_json::from_str(&text).ok()?;
    if file.get("v")?.as_u64()? != API_VERSION {
        return None;
    }
    file.get("socket")?.as_str().map(PathBuf::from)
}

/// The request line of a call.
#[cfg_attr(not(any(unix, windows, test)), allow(dead_code))]
fn request_line(method: &str, params: Value) -> String {
    let request = json!({"v": API_VERSION, "id": 1, "method": method, "params": params});
    let mut line = request.to_string();
    line.push('\n');
    line
}

/// Reads the answer line of a call from `reader`, once the request is sent.
#[cfg_attr(not(any(unix, windows, test)), allow(dead_code))]
fn read_reply(reader: &mut impl BufRead) -> Answer {
    match crate::read_line(reader, MAX_ANSWER) {
        Ok(crate::Line::End) => Answer::Unavailable,
        Ok(crate::Line::TooLong) => Answer::Failed("Trama sent an answer too long to read.".into()),
        Ok(crate::Line::Text(answer)) => match String::from_utf8(answer) {
            Ok(answer) => read_answer(&answer),
            Err(_) => Answer::Failed("Trama sent an answer that is not text.".into()),
        },
        Err(err) if matches!(err.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
            Answer::Failed("Trama did not answer in time: it may be busy. Try again.".into())
        }
        Err(_) => Answer::Unavailable,
    }
}

/// Reads one answer line of the local API.
pub fn read_answer(line: &str) -> Answer {
    let Ok(value) = serde_json::from_str::<Value>(line) else {
        return Answer::Failed("Trama sent an answer that is not JSON.".into());
    };
    if let Some(error) = value.get("error") {
        let text = |key: &str| {
            error
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        return Answer::Error {
            code: text("code"),
            message: text("message"),
        };
    }
    match value.get("result") {
        Some(result) => Answer::Ok {
            text: result
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            data: result.get("data").cloned().unwrap_or(Value::Null),
        },
        None => Answer::Failed("Trama sent an answer without a result.".into()),
    }
}

/// Whether the socket at `socket` may be connected to.
#[cfg(unix)]
#[derive(Debug, PartialEq)]
pub enum Trust {
    /// It is a socket of this user, in a folder only this user can open (mode 0700).
    Trusted,
    /// The socket or its folder is gone: the app quit or crashed.
    Missing,
    /// Something else: another user's file, a folder others can open, not a socket.
    Untrusted,
}

/// The uid of this process, without `unsafe`: the owner of a file it has just created.
/// The standard library has no `getuid`, and calling the `libc` one needs `unsafe`
/// (denied in this workspace). `None` if no such file could be made.
#[cfg(unix)]
pub fn own_uid() -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    use std::sync::OnceLock;
    use std::time::{SystemTime, UNIX_EPOCH};

    static UID: OnceLock<Option<u32>> = OnceLock::new();
    *UID.get_or_init(|| {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |time| time.as_nanos());
        let path =
            std::env::temp_dir().join(format!(".trama-mcp-uid-{}-{nanos}", std::process::id()));
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .ok()?;
        let uid = file.metadata().map(|metadata| metadata.uid()).ok();
        drop(file);
        let _ = std::fs::remove_file(&path);
        uid
    })
}

/// Checks the socket `api.json` names before anything is sent to it: its folder must be
/// a folder of `uid` with mode 0700 (as the app makes it), and the socket a socket of
/// `uid`. Links are not followed.
#[cfg(unix)]
pub fn trust(socket: &Path, uid: u32) -> Trust {
    use std::io::ErrorKind;
    use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};

    let Some(folder) = socket
        .parent()
        .filter(|folder| socket.is_absolute() && folder.parent().is_some())
    else {
        return Trust::Untrusted;
    };
    let read = |path: &Path| match std::fs::symlink_metadata(path) {
        Ok(metadata) => Ok(metadata),
        Err(err) if err.kind() == ErrorKind::NotFound => Err(Trust::Missing),
        Err(_) => Err(Trust::Untrusted),
    };
    let folder = match read(folder) {
        Ok(folder) => folder,
        Err(trust) => return trust,
    };
    if !folder.is_dir() || folder.uid() != uid || folder.permissions().mode() & 0o7777 != 0o700 {
        return Trust::Untrusted;
    }
    match read(socket) {
        Ok(file) if file.file_type().is_socket() && file.uid() == uid => Trust::Trusted,
        Ok(_) => Trust::Untrusted,
        Err(trust) => trust,
    }
}

#[cfg(unix)]
impl Backend for App {
    fn call(&self, method: &str, params: Value) -> Answer {
        use std::io::{BufReader, Write};
        use std::os::unix::net::UnixStream;

        let Some(socket) = self.library_dir.as_deref().and_then(socket_path) else {
            return Answer::Unavailable;
        };
        let Some(uid) = own_uid() else {
            return Answer::Untrusted;
        };
        match trust(&socket, uid) {
            Trust::Trusted => {}
            Trust::Missing => return Answer::Unavailable,
            Trust::Untrusted => return Answer::Untrusted,
        }
        // Refused or missing: nobody listens there (the app quit, or crashed).
        let Ok(mut stream) = UnixStream::connect(&socket) else {
            return Answer::Unavailable;
        };
        let line = request_line(method, params);
        let timeouts = stream
            .set_read_timeout(Some(CALL_TIMEOUT))
            .and_then(|()| stream.set_write_timeout(Some(CALL_TIMEOUT)));
        if timeouts.is_err() || stream.write_all(line.as_bytes()).is_err() {
            return Answer::Unavailable;
        }
        read_reply(&mut BufReader::new(stream))
    }
}

#[cfg(windows)]
impl Backend for App {
    fn call(&self, method: &str, params: Value) -> Answer {
        let Some(library_dir) = self.library_dir.as_deref() else {
            return Answer::Unavailable;
        };
        tcp::call(library_dir, method, params)
    }
}

/// No local API on other systems.
#[cfg(not(any(unix, windows)))]
impl Backend for App {
    fn call(&self, _method: &str, _params: Value) -> Answer {
        Answer::Unavailable
    }
}

/// The client of the Windows transport (ADR 0011, "The Windows transport"). Built and
/// tested on every system: it is the standard library's TCP only.
#[cfg(any(windows, test))]
pub mod tcp {
    use std::io::{BufReader, Write};
    use std::net::{SocketAddr, TcpStream};
    use std::path::Path;
    use std::time::Duration;

    use serde_json::Value;

    use super::{API_FILE, API_VERSION, Answer, CALL_TIMEOUT, read_reply, request_line};

    /// How long connecting to the port may take. Windows answers that nobody listens on a
    /// port of `127.0.0.1` only after a few tries, in about two seconds.
    pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
    /// The length of a secret of `api.json`: 32 random bytes in hexadecimal.
    pub const SECRET_LEN: usize = 64;

    /// What `api.json` says of a port.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Endpoint {
        pub address: SocketAddr,
        pub token: String,
        pub proof: String,
    }

    /// A secret of `api.json`, if it is one the app makes: 64 lowercase hexadecimal digits.
    fn secret(file: &Value, key: &str) -> Option<String> {
        let text = file.get(key)?.as_str()?;
        let valid = text.len() == SECRET_LEN
            && text
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
        valid.then(|| text.to_owned())
    }

    /// The port named by `api.json` in `library_dir`. [`Answer::Unavailable`] when there
    /// is no such file, or one this client does not read (another version, a socket);
    /// [`Answer::Untrusted`] when it is not a plain file, names a port of another
    /// computer, or holds secrets the app does not make.
    pub fn endpoint(library_dir: &Path) -> Result<Endpoint, Answer> {
        let path = library_dir.join(API_FILE);
        match std::fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_file() => {}
            Ok(_) => return Err(Answer::Untrusted),
            Err(_) => return Err(Answer::Unavailable),
        }
        let text = std::fs::read_to_string(&path).map_err(|_| Answer::Unavailable)?;
        let file: Value = serde_json::from_str(&text).map_err(|_| Answer::Unavailable)?;
        if file.get("v").and_then(Value::as_u64) != Some(API_VERSION) {
            return Err(Answer::Unavailable);
        }
        let Some(address) = file.get("tcp") else {
            return Err(Answer::Unavailable);
        };
        let address: SocketAddr = address
            .as_str()
            .and_then(|text| text.parse().ok())
            .ok_or(Answer::Untrusted)?;
        if !address.ip().is_loopback() {
            return Err(Answer::Untrusted);
        }
        match (secret(&file, "token"), secret(&file, "proof")) {
            (Some(token), Some(proof)) if token != proof => Ok(Endpoint {
                address,
                token,
                proof,
            }),
            _ => Err(Answer::Untrusted),
        }
    }

    /// Whether `a` and `b` are the same, in a time that does not depend on where they
    /// differ.
    pub fn same_secret(a: &[u8], b: &[u8]) -> bool {
        a.len() == b.len() && a.iter().zip(b).fold(0_u8, |diff, (x, y)| diff | (x ^ y)) == 0
    }

    /// One call: connects, sends the token, checks the proof, then sends the request and
    /// reads the answer. Nothing but the token is sent before the proof is right.
    pub fn call(library_dir: &Path, method: &str, params: Value) -> Answer {
        let endpoint = match endpoint(library_dir) {
            Ok(endpoint) => endpoint,
            Err(answer) => return answer,
        };
        // Refused: nobody listens there (the app quit, or crashed).
        let Ok(stream) = TcpStream::connect_timeout(&endpoint.address, CONNECT_TIMEOUT) else {
            return Answer::Unavailable;
        };
        let token = format!("{}\n", endpoint.token);
        let sent = stream
            .set_read_timeout(Some(CALL_TIMEOUT))
            .and_then(|()| stream.set_write_timeout(Some(CALL_TIMEOUT)))
            .and_then(|()| (&stream).write_all(token.as_bytes()));
        if sent.is_err() {
            return Answer::Unavailable;
        }
        let mut reader = BufReader::new(&stream);
        match crate::read_line(&mut reader, SECRET_LEN + 1) {
            Ok(crate::Line::Text(mut line)) => {
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                if !same_secret(&line, endpoint.proof.as_bytes()) {
                    return Answer::Untrusted;
                }
            }
            Ok(crate::Line::TooLong) => return Answer::Untrusted,
            // Closed without the proof: the token is not this run's (a file left by a
            // crash), or nothing that speaks the API.
            Ok(crate::Line::End) | Err(_) => return Answer::Unavailable,
        }
        if (&stream)
            .write_all(request_line(method, params).as_bytes())
            .is_err()
        {
            return Answer::Unavailable;
        }
        read_reply(&mut reader)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_socket_comes_from_api_json() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(socket_path(dir.path()), None);
        let file = dir.path().join(API_FILE);
        std::fs::write(&file, r#"{"v":1,"socket":"/tmp/x/api.sock","pid":7}"#).unwrap();
        assert_eq!(
            socket_path(dir.path()),
            Some(PathBuf::from("/tmp/x/api.sock"))
        );
        // Another version of the API, or a broken file: not one to connect to.
        for text in [r#"{"v":2,"socket":"/tmp/x/api.sock"}"#, r#"{"v":1}"#, "{"] {
            std::fs::write(&file, text).unwrap();
            assert_eq!(socket_path(dir.path()), None, "{text}");
        }
    }

    #[test]
    fn answers_are_read() {
        assert_eq!(
            read_answer(r##"{"v":1,"id":1,"result":{"text":"# A","data":{"n":1}}}"##),
            Answer::Ok {
                text: "# A".into(),
                data: json!({"n": 1})
            }
        );
        assert_eq!(
            read_answer(r#"{"v":1,"error":{"code":"not_found","message":"No such project."}}"#),
            Answer::Error {
                code: "not_found".into(),
                message: "No such project.".into()
            }
        );
        assert!(matches!(read_answer("nope"), Answer::Failed(_)));
        assert!(matches!(read_answer(r#"{"v":1}"#), Answer::Failed(_)));
    }

    /// A folder of mode `mode` holding a listening socket; the listener keeps it open.
    #[cfg(unix)]
    fn socket_in(mode: u32) -> (tempfile::TempDir, PathBuf, std::os::unix::net::UnixListener) {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("s");
        std::fs::create_dir(&folder).unwrap();
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(mode)).unwrap();
        let socket = folder.join("api.sock");
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        (dir, socket, listener)
    }

    #[cfg(unix)]
    #[test]
    fn only_a_socket_of_this_user_in_a_private_folder_is_trusted() {
        let uid = own_uid().unwrap();
        let (_dir, socket, _listener) = socket_in(0o700);
        assert_eq!(trust(&socket, uid), Trust::Trusted);
        // Another user's.
        assert_eq!(trust(&socket, uid + 1), Trust::Untrusted);
        // A folder others can open.
        let (_open, socket, _listener) = socket_in(0o755);
        assert_eq!(trust(&socket, uid), Trust::Untrusted);
        // Not a socket.
        let (_file, socket, _listener) = socket_in(0o700);
        let file = socket.with_file_name("file");
        std::fs::write(&file, "").unwrap();
        assert_eq!(trust(&file, uid), Trust::Untrusted);
        // A link to the socket is not followed.
        let link = socket.with_file_name("link");
        std::os::unix::fs::symlink(&socket, &link).unwrap();
        assert_eq!(trust(&link, uid), Trust::Untrusted);
        // Gone: the app quit.
        assert_eq!(trust(&socket.with_file_name("gone"), uid), Trust::Missing);
        assert_eq!(
            trust(Path::new("/tmp/trama-mcp-test-gone/api.sock"), uid),
            Trust::Missing
        );
        // Not a path to a socket in a folder.
        assert_eq!(trust(Path::new("api.sock"), uid), Trust::Untrusted);
        assert_eq!(trust(Path::new("/api.sock"), uid), Trust::Untrusted);
    }

    /// A socket in a folder of mode 0755 gets the untrusted answer and is sent nothing.
    #[cfg(unix)]
    #[test]
    fn nothing_is_sent_to_an_untrusted_socket() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, socket, listener) = socket_in(0o755);
        std::fs::write(
            dir.path().join(API_FILE),
            json!({"v": 1, "socket": socket, "pid": 1}).to_string(),
        )
        .unwrap();
        let app = App::new(Some(dir.path().to_path_buf()));
        assert_eq!(app.call("list_projects", json!({})), Answer::Untrusted);
        listener.set_nonblocking(true).unwrap();
        assert!(listener.accept().is_err(), "a connection was made");

        // The same socket in a private folder is connected to.
        let folder = socket.parent().unwrap();
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700)).unwrap();
        let server = std::thread::spawn(move || {
            use std::io::{BufRead, Write};
            listener.set_nonblocking(false).unwrap();
            let (stream, _) = listener.accept().unwrap();
            let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
            let mut request = String::new();
            reader.read_line(&mut request).unwrap();
            (&stream)
                .write_all(b"{\"v\":1,\"id\":1,\"result\":{\"text\":\"ok\",\"data\":{}}}\n")
                .unwrap();
            request
        });
        assert_eq!(
            app.call("list_projects", json!({})),
            Answer::Ok {
                text: "ok".into(),
                data: json!({})
            }
        );
        assert!(server.join().unwrap().contains("list_projects"));
    }

    /// An answer over [`MAX_ANSWER`] is not read whole: the call fails.
    #[cfg(unix)]
    #[test]
    fn an_answer_too_long_fails() {
        let (dir, socket, listener) = socket_in(0o700);
        std::fs::write(
            dir.path().join(API_FILE),
            json!({"v": 1, "socket": socket, "pid": 1}).to_string(),
        )
        .unwrap();
        let server = std::thread::spawn(move || {
            use std::io::{BufRead, Write};
            let (stream, _) = listener.accept().unwrap();
            let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
            let mut request = String::new();
            reader.read_line(&mut request).unwrap();
            // The client stops reading at the limit and closes: a write error then is fine.
            let _ = (&stream).write_all(&vec![b'x'; MAX_ANSWER + 2]);
        });
        let app = App::new(Some(dir.path().to_path_buf()));
        assert_eq!(
            app.call("list_projects", json!({})),
            Answer::Failed("Trama sent an answer too long to read.".into())
        );
        server.join().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_stale_file_or_no_library_is_unavailable() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(API_FILE),
            r#"{"v":1,"socket":"/tmp/trama-mcp-test-gone/api.sock","pid":1}"#,
        )
        .unwrap();
        let app = App::new(Some(dir.path().to_path_buf()));
        assert_eq!(app.call("list_projects", json!({})), Answer::Unavailable);
        assert_eq!(
            App::new(None).call("list_projects", json!({})),
            Answer::Unavailable
        );
    }

    /// The Windows file names a port, not a socket: a client that reads only sockets
    /// (every client before the Windows transport) finds nothing to talk to, and the
    /// Windows client finds nothing in a Unix file.
    #[test]
    fn each_client_reads_only_its_own_transport() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(API_FILE);
        let token = "a".repeat(64);
        let proof = "b".repeat(64);
        std::fs::write(
            &file,
            json!({"v": 1, "tcp": "127.0.0.1:50000", "token": token, "proof": proof, "pid": 7})
                .to_string(),
        )
        .unwrap();
        assert_eq!(socket_path(dir.path()), None);
        assert_eq!(
            tcp::endpoint(dir.path()),
            Ok(tcp::Endpoint {
                address: "127.0.0.1:50000".parse().unwrap(),
                token,
                proof,
            })
        );
        std::fs::write(&file, r#"{"v":1,"socket":"/tmp/x/api.sock","pid":7}"#).unwrap();
        assert_eq!(tcp::endpoint(dir.path()), Err(Answer::Unavailable));
    }

    #[test]
    fn a_port_file_that_is_not_the_apps_is_not_trusted() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(API_FILE);
        let (token, proof) = ("a".repeat(64), "b".repeat(64));
        let write = |value: Value| std::fs::write(&file, value.to_string()).unwrap();

        assert_eq!(tcp::endpoint(dir.path()), Err(Answer::Unavailable));
        // Another version: not one to talk to.
        write(json!({"v": 2, "tcp": "127.0.0.1:50000", "token": token, "proof": proof}));
        assert_eq!(tcp::endpoint(dir.path()), Err(Answer::Unavailable));
        // Another computer, or no address at all.
        for address in [
            "192.168.1.2:50000",
            "0.0.0.0:50000",
            "example.com:80",
            "50000",
        ] {
            write(json!({"v": 1, "tcp": address, "token": token, "proof": proof}));
            assert_eq!(
                tcp::endpoint(dir.path()),
                Err(Answer::Untrusted),
                "{address}"
            );
        }
        // IPv6's loopback is this computer too.
        write(json!({"v": 1, "tcp": "[::1]:50000", "token": token, "proof": proof}));
        assert!(tcp::endpoint(dir.path()).is_ok());
        // Secrets the app does not make: short, not hexadecimal, missing, the same twice.
        for (token, proof) in [
            ("abc".to_owned(), proof.clone()),
            ("A".repeat(64), proof.clone()),
            ("g".repeat(64), proof.clone()),
            (token.clone(), String::new()),
            (token.clone(), token.clone()),
        ] {
            write(json!({"v": 1, "tcp": "127.0.0.1:50000", "token": token, "proof": proof}));
            assert_eq!(tcp::endpoint(dir.path()), Err(Answer::Untrusted));
        }
    }

    /// A stand-in for the app on a port of `127.0.0.1`: it reads the first line, answers
    /// `first`, then (if `then` is given) reads one more line and answers `then`. It gives
    /// back the lines it read.
    fn port_app(
        dir: &Path,
        first: String,
        then: Option<&'static str>,
    ) -> std::thread::JoinHandle<Vec<String>> {
        use std::io::{BufRead, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        std::fs::write(
            dir.join(API_FILE),
            json!({"v": 1, "tcp": listener.local_addr().unwrap().to_string(),
                   "token": "a".repeat(64), "proof": "b".repeat(64), "pid": 1})
            .to_string(),
        )
        .unwrap();
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = std::io::BufReader::new(&stream);
            let mut lines = Vec::new();
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            lines.push(std::mem::take(&mut line));
            (&stream).write_all(first.as_bytes()).unwrap();
            if first.is_empty() {
                // Closed at once, without a word.
                return lines;
            }
            if let Some(then) = then {
                reader.read_line(&mut line).unwrap();
                lines.push(line);
                (&stream).write_all(then.as_bytes()).unwrap();
            } else {
                // Whatever the client sends next, before it closes.
                let mut rest = String::new();
                let _ = std::io::Read::read_to_string(&mut reader, &mut rest);
                if !rest.is_empty() {
                    lines.push(rest);
                }
            }
            lines
        })
    }

    #[test]
    fn the_token_goes_first_and_the_request_only_after_the_proof() {
        let dir = tempfile::tempdir().unwrap();
        let app = port_app(
            dir.path(),
            format!("{}\n", "b".repeat(64)),
            Some("{\"v\":1,\"id\":1,\"result\":{\"text\":\"ok\",\"data\":{}}}\n"),
        );
        assert_eq!(
            tcp::call(dir.path(), "list_projects", json!({})),
            Answer::Ok {
                text: "ok".into(),
                data: json!({})
            }
        );
        let lines = app.join().unwrap();
        assert_eq!(lines[0], format!("{}\n", "a".repeat(64)));
        assert!(lines[1].contains("list_projects"));
    }

    #[test]
    fn without_the_proof_no_request_is_sent() {
        let dir = tempfile::tempdir().unwrap();
        // Another proof, or something that is not one.
        for answer in [
            "c".repeat(64) + "\n",
            "HTTP/1.1 400 Bad Request\r\n".to_owned(),
            "b".repeat(200) + "\n",
        ] {
            let app = port_app(dir.path(), answer.clone(), None);
            assert_eq!(
                tcp::call(dir.path(), "list_projects", json!({})),
                Answer::Untrusted,
                "{answer}"
            );
            let lines = app.join().unwrap();
            assert_eq!(lines, [format!("{}\n", "a".repeat(64))], "{answer}");
        }
        // Closed without a word: an app of an earlier run.
        let app = port_app(dir.path(), String::new(), None);
        assert_eq!(
            tcp::call(dir.path(), "list_projects", json!({})),
            Answer::Unavailable
        );
        app.join().unwrap();
    }

    #[test]
    fn nobody_on_the_port_is_unavailable() {
        let dir = tempfile::tempdir().unwrap();
        // A port that was just free.
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        std::fs::write(
            dir.path().join(API_FILE),
            json!({"v": 1, "tcp": format!("127.0.0.1:{port}"),
                   "token": "a".repeat(64), "proof": "b".repeat(64), "pid": 1})
            .to_string(),
        )
        .unwrap();
        assert_eq!(
            tcp::call(dir.path(), "list_projects", json!({})),
            Answer::Unavailable
        );
    }

    #[test]
    fn secrets_are_compared_whole() {
        assert!(tcp::same_secret(b"abcd", b"abcd"));
        assert!(!tcp::same_secret(b"abcd", b"abcx"));
        assert!(!tcp::same_secret(b"abcd", b"abcde"));
    }
}
