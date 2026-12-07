//! Model download tests, headless, against a local fake HTTP server: no real download.
//!
//! The real files are checked by the `#[ignore]`d tests at the end:
//! `cargo test -p trama-core --test models -- --ignored`.

#[path = "../common/mod.rs"]
mod common;
mod manager;
mod real;
mod store;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::events::Events;
use sha2::{Digest, Sha256};
use tempfile::TempDir;
use trama_core::models::*;

/// How long to wait for an event here: this file kept its own wait, not
/// `common::events::PATIENCE` (15 s), when the event helpers were shared.
const PATIENCE: Duration = Duration::from_secs(10);
const PLENTY: u64 = u64::MAX / 2;

// --- Fake server -------------------------------------------------------------------

/// A request the server received.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Request {
    path: String,
    range: Option<String>,
}

#[derive(Default)]
struct ServerState {
    files: HashMap<String, Vec<u8>>,
    /// Path → path it redirects to.
    redirects: HashMap<String, String>,
    /// Path → status answered instead of the file.
    statuses: HashMap<String, u16>,
    /// Close the connection after this many body bytes, once.
    drop_after: Option<usize>,
    /// Close every connection after this many body bytes.
    drop_always: Option<usize>,
    /// Stop after this many body bytes, once, until `release` is set.
    hold_after: Option<usize>,
    release: bool,
    /// Answer 200 with the whole file even to range requests.
    ignore_range: bool,
    requests: Vec<Request>,
}

#[derive(Clone)]
struct Server {
    base: String,
    state: Arc<Mutex<ServerState>>,
}

impl Server {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let state = Arc::new(Mutex::new(ServerState::default()));
        let shared = Arc::clone(&state);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let state = Arc::clone(&shared);
                std::thread::spawn(move || serve(stream, &state));
            }
        });
        Self { base, state }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    fn put(&self, path: &str, content: Vec<u8>) {
        self.state
            .lock()
            .unwrap()
            .files
            .insert(path.to_owned(), content);
    }

    fn with(&self, change: impl FnOnce(&mut ServerState)) {
        change(&mut self.state.lock().unwrap());
    }

    fn requests(&self) -> Vec<Request> {
        self.state.lock().unwrap().requests.clone()
    }

    fn requests_for(&self, path: &str) -> Vec<Request> {
        self.requests()
            .into_iter()
            .filter(|r| r.path == path)
            .collect()
    }
}

fn serve(stream: TcpStream, state: &Mutex<ServerState>) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut first = String::new();
    if reader.read_line(&mut first).is_err() {
        return;
    }
    let path = first.split_whitespace().nth(1).unwrap_or("/").to_owned();
    let mut range = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("range")
        {
            range = Some(value.trim().to_owned());
        }
    }
    let mut out = stream;

    let (content, start, drop_after, hold_after) = {
        let mut st = state.lock().unwrap();
        st.requests.push(Request {
            path: path.clone(),
            range: range.clone(),
        });
        if let Some(target) = st.redirects.get(&path) {
            let _ = write!(
                out,
                "HTTP/1.1 302 Found\r\nLocation: {target}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            return;
        }
        if let Some(status) = st.statuses.get(&path) {
            let _ = write!(
                out,
                "HTTP/1.1 {status} Nope\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            return;
        }
        let Some(content) = st.files.get(&path).cloned() else {
            let _ = write!(
                out,
                "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            return;
        };
        let start = match (&range, st.ignore_range) {
            (Some(range), false) => range
                .strip_prefix("bytes=")
                .and_then(|r| r.strip_suffix('-'))
                .and_then(|s| s.parse::<usize>().ok()),
            _ => None,
        };
        let drop_after = st.drop_after.take().or(st.drop_always);
        (content, start, drop_after, st.hold_after.take())
    };

    let len = content.len();
    let body = match start {
        Some(start) if start >= len => {
            let _ = write!(
                out,
                "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{len}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            return;
        }
        Some(start) => {
            let _ = write!(
                out,
                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{}/{len}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                len - 1,
                len - start
            );
            &content[start..]
        }
        None => {
            let _ = write!(
                out,
                "HTTP/1.1 200 OK\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n"
            );
            &content[..]
        }
    };
    if let Some(n) = drop_after {
        let _ = out.write_all(&body[..n.min(body.len())]);
        let _ = out.flush();
        let _ = out.shutdown(std::net::Shutdown::Both);
        return;
    }
    if let Some(n) = hold_after {
        let n = n.min(body.len());
        let _ = out.write_all(&body[..n]);
        let _ = out.flush();
        while !state.lock().unwrap().release {
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = out.write_all(&body[n..]);
        return;
    }
    let _ = out.write_all(body);
}

// --- Helpers -----------------------------------------------------------------------

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Deterministic content that differs at every offset.
fn content(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|i| ((i * 31 + i / 251) as u8).wrapping_add(seed))
        .collect()
}

/// A model with a large file (served through a redirect) and a small one.
struct Fixture {
    _dir: TempDir,
    root: std::path::PathBuf,
    server: Server,
    spec: ModelSpec,
    big: Vec<u8>,
    small: Vec<u8>,
}

const BIG_LEN: usize = 1_000_000;

fn fixture() -> Fixture {
    let server = Server::start();
    let big = content(BIG_LEN, 1);
    let small = content(5_000, 7);
    server.put("/cdn/big.onnx", big.clone());
    server.put("/small.txt", small.clone());
    server.with(|s| {
        s.redirects
            .insert("/big.onnx".into(), "/cdn/big.onnx".into());
    });
    let spec = ModelSpec {
        id: "test-model".into(),
        files: vec![
            ModelFile {
                name: "big.onnx".into(),
                url: server.url("/big.onnx"),
                size: big.len() as u64,
                sha256: sha256(&big),
            },
            ModelFile {
                name: "small.txt".into(),
                url: server.url("/small.txt"),
                size: small.len() as u64,
                sha256: sha256(&small),
            },
        ],
    };
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Models");
    Fixture {
        _dir: dir,
        root,
        server,
        spec,
        big,
        small,
    }
}

impl Fixture {
    fn store(&self) -> ModelStore {
        ModelStore::new(&self.root, self.spec.clone())
            .with_free_space(|_| Ok(PLENTY))
            .with_retry_delay(Duration::ZERO)
    }

    fn total(&self) -> u64 {
        (self.big.len() + self.small.len()) as u64
    }
}

fn download(store: &ModelStore) -> std::result::Result<Vec<Progress>, ModelError> {
    let seen = Mutex::new(Vec::new());
    store.download(&AtomicBool::new(false), &|p| seen.lock().unwrap().push(p))?;
    Ok(seen.into_inner().unwrap())
}

fn verify(store: &ModelStore) -> ModelStatus {
    store.verify(&AtomicBool::new(false), &|_| {}).unwrap()
}

fn state(store: &ModelStore) -> ModelState {
    store.status().unwrap().state
}

fn read(path: &Path) -> Vec<u8> {
    std::fs::read(path).unwrap()
}
