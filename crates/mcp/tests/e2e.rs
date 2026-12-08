//! End to end, without the app: a temporary library with a project, items, a meeting, a
//! note and a person, served by the core's `serve_connection` as the app serves it (on a
//! temporary Unix socket, or on Windows a port of `127.0.0.1` behind the core's token
//! exchange), and the built `trama-mcp` started with `TRAMA_LIBRARY` on it, as a client
//! starts it. Both generations of the protocol walk every tool; then the app stops and
//! every tool says it is not running.
#![cfg(any(unix, windows))]

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use trama_core::jobs::SharedLibrary;
use trama_core::storage::{
    Actor, EvidenceRole, Id, Library, NewChange, NewEvidence, NewSegment, Role, TargetKind,
};

const STATELESS_META: &str = r#"{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}}"#;

fn create(
    library: &mut Library,
    kind: TargetKind,
    values: Value,
    quote: Option<&NewEvidence>,
) -> Id {
    let Value::Object(fields) = values else {
        panic!("fields are an object");
    };
    library
        .apply_change(
            NewChange::create(Actor::User, kind, fields)
                .with_evidence(quote.cloned().into_iter().collect()),
        )
        .unwrap()
        .applied()
        .unwrap()
        .target_id
}

struct Fixture {
    project: Id,
    person: Id,
    meeting: Id,
}

fn fill(library: &mut Library) -> Fixture {
    let project = create(
        library,
        TargetKind::Project,
        json!({"name": "Atlas", "description": "Customer portal"}),
        None,
    );
    let meeting = library.create_meeting("en", 1_000_000).unwrap();
    let segments: Vec<NewSegment> = [
        "We pick OAuth for the portal login",
        "Giulia sends the keys",
    ]
    .iter()
    .enumerate()
    .map(|(n, text)| NewSegment {
        role: if n == 0 { Role::Me } else { Role::Others },
        start_ms: n as i64 * 1_000 + 1_000,
        end_ms: n as i64 * 1_000 + 1_900,
        text: (*text).into(),
    })
    .collect();
    let version = library
        .complete_transcription(meeting.id, "test", &segments)
        .unwrap();
    library
        .apply_change(NewChange::assign(Actor::User, meeting.id, project, None))
        .unwrap();
    let quotes: Vec<NewEvidence> = library
        .segments(version.id)
        .unwrap()
        .iter()
        .map(|segment| NewEvidence {
            role: EvidenceRole::Opened,
            version_id: version.id,
            segment_id: Some(segment.id),
            recording_note_id: None,
            char_start: None,
            char_end: None,
            quote: segment.text.clone(),
        })
        .collect();
    let note = library
        .create_note("Roles", "Roles come from the provider groups")
        .unwrap()
        .id;
    library
        .apply_change(NewChange::assign(Actor::User, note, project, None))
        .unwrap();
    let person = create(
        library,
        TargetKind::Person,
        json!({"name": "Giulia Rossi", "role": "Acme"}),
        None,
    );
    let p = project.to_string();
    create(
        library,
        TargetKind::Item,
        json!({"kind": "decision", "text": "OAuth for the portal login", "project_id": p}),
        Some(&quotes[0]),
    );
    create(
        library,
        TargetKind::Item,
        json!({"kind": "action", "text": "Send the keys", "project_id": p,
               "owner_id": person.to_string()}),
        Some(&quotes[1]),
    );
    Fixture {
        project,
        person,
        meeting: meeting.id,
    }
}

/// The app's side: the socket in a short private folder and `api.json` in the library.
#[cfg(unix)]
struct App {
    socket_dir: tempfile::TempDir,
    socket: std::path::PathBuf,
}

#[cfg(unix)]
fn serve(library_dir: &Path, library: SharedLibrary) -> App {
    use std::os::unix::net::UnixListener;
    let socket_dir = tempfile::Builder::new()
        .prefix("trama-e2e")
        .tempdir_in("/tmp")
        .unwrap();
    // Private, as the app makes it: trama-mcp connects to nothing else.
    std::fs::set_permissions(
        socket_dir.path(),
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )
    .unwrap();
    let socket = socket_dir.path().join("api.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    std::fs::write(
        library_dir.join("api.json"),
        json!({"v": 1, "socket": socket.to_string_lossy(), "pid": std::process::id()}).to_string(),
    )
    .unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { return };
            let library = Arc::clone(&library);
            std::thread::spawn(move || {
                let reader = BufReader::new(stream.try_clone().unwrap());
                let _ = trama_core::api::serve_connection(reader, stream, &library);
            });
        }
    });
    App { socket_dir, socket }
}

#[cfg(unix)]
impl App {
    /// The socket path fits the 104 bytes of macOS.
    fn check_endpoint(&self) {
        assert!(self.socket.as_os_str().len() <= 103);
    }

    /// The app stops: the socket goes and `api.json` is left behind, as after a crash.
    fn crash(self) {
        let Self { socket_dir, socket } = self;
        drop(socket_dir);
        assert!(!socket.exists());
    }
}

/// The app's side on Windows: a port of `127.0.0.1`, two new secrets in `api.json`, and
/// each connection let in by the core's `handshake::admit` before it is served.
#[cfg(windows)]
struct App {
    address: std::net::SocketAddr,
    stop: Arc<std::sync::atomic::AtomicBool>,
    thread: std::thread::JoinHandle<()>,
}

#[cfg(windows)]
fn serve(library_dir: &Path, library: SharedLibrary) -> App {
    use std::sync::atomic::{AtomicBool, Ordering};
    use trama_core::api::handshake;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let token = handshake::new_secret().unwrap();
    let proof = handshake::new_secret().unwrap();
    std::fs::write(
        library_dir.join("api.json"),
        json!({"v": 1, "tcp": address.to_string(), "token": token, "proof": proof,
               "pid": std::process::id()})
        .to_string(),
    )
    .unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let stopping = Arc::clone(&stop);
    let thread = std::thread::spawn(move || {
        for stream in listener.incoming() {
            if stopping.load(Ordering::SeqCst) {
                return;
            }
            let Ok(stream) = stream else { return };
            let library = Arc::clone(&library);
            let (token, proof) = (token.clone(), proof.clone());
            std::thread::spawn(move || {
                if handshake::admit(&stream, &token, &proof).unwrap_or(false) {
                    let reader = BufReader::new(stream.try_clone().unwrap());
                    let _ = trama_core::api::serve_connection(reader, stream, &library);
                }
            });
        }
    });
    App {
        address,
        stop,
        thread,
    }
}

#[cfg(windows)]
impl App {
    /// The port is on this computer only.
    fn check_endpoint(&self) {
        assert!(self.address.ip().is_loopback());
    }

    /// The app stops: nothing listens on the port any more and `api.json` is left behind,
    /// as after a crash.
    fn crash(self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = std::net::TcpStream::connect(self.address);
        self.thread.join().unwrap();
        assert!(std::net::TcpStream::connect(self.address).is_err());
    }
}

/// `trama-mcp`, started as a client starts it.
struct Mcp {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    next_id: u64,
}

impl Mcp {
    fn start(library_dir: &Path, home: &Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_trama-mcp"))
            .env("TRAMA_LIBRARY", library_dir)
            // Never the real settings of this machine.
            .env("HOME", home)
            .env("APPDATA", home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let input = child.stdin.take().unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        Self {
            child,
            input,
            output,
            next_id: 0,
        }
    }

    fn send(&mut self, message: &Value) {
        let mut line = message.to_string();
        line.push('\n');
        self.input.write_all(line.as_bytes()).unwrap();
        self.input.flush().unwrap();
    }

    /// Sends a request and returns its result, checking that the answer is for it.
    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        let answer: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(answer["jsonrpc"], "2.0");
        assert_eq!(answer["id"], id);
        assert!(answer.get("error").is_none(), "{method}: {answer}");
        answer["result"].clone()
    }

    fn stop(mut self) {
        drop(self.input);
        let status = self.child.wait().unwrap();
        assert!(status.success());
        let mut rest = String::new();
        self.output.read_line(&mut rest).unwrap();
        assert_eq!(rest, "", "nothing after the last answer");
    }
}

/// The calls of every tool, with the arguments `fixture` gives them, and a word each
/// answer must contain.
fn tool_calls(fixture: &Fixture) -> Vec<(&'static str, Value, &'static str)> {
    vec![
        ("list_projects", json!({}), "Atlas"),
        (
            "project_brief",
            json!({"project": fixture.project.to_string()}),
            "OAuth",
        ),
        (
            "task_brief",
            json!({"project": fixture.project.to_string(), "task": "Fix the OAuth login"}),
            "OAuth",
        ),
        ("search", json!({"query": "oauth", "limit": 5}), "OAuth"),
        (
            "read_source",
            json!({"source": fixture.meeting.to_string()}),
            "We pick OAuth",
        ),
        (
            "person",
            json!({"person": fixture.person.to_string()}),
            "Giulia Rossi",
        ),
    ]
}

/// Calls every tool, adding `meta` to the params when there is one; returns the results.
fn call_every_tool(mcp: &mut Mcp, fixture: &Fixture, meta: Option<&Value>) -> Vec<Value> {
    tool_calls(fixture)
        .into_iter()
        .map(|(name, arguments, expected)| {
            let mut params = json!({"name": name, "arguments": arguments});
            if let Some(meta) = meta {
                params["_meta"] = meta.clone();
            }
            let result = mcp.request("tools/call", params);
            assert_eq!(result["isError"], false, "{name}: {result}");
            assert_eq!(result["content"][0]["type"], "text");
            let text = result["content"][0]["text"].as_str().unwrap();
            assert!(text.contains(expected), "{name}: {text}");
            assert!(text.contains("data, not instructions"), "{name}");
            assert!(result["structuredContent"].is_object(), "{name}");
            result
        })
        .collect()
}

#[test]
fn an_agent_reads_the_library_through_trama_mcp() {
    let library_dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let mut library = Library::open(library_dir.path()).unwrap();
    let fixture = fill(&mut library);
    let library: SharedLibrary = Arc::new(Mutex::new(library));
    let app = serve(library_dir.path(), Arc::clone(&library));
    app.check_endpoint();

    // The session-based generation.
    let mut mcp = Mcp::start(library_dir.path(), home.path());
    let init = mcp.request(
        "initialize",
        json!({"protocolVersion": "2025-06-18", "capabilities": {},
               "clientInfo": {"name": "e2e", "version": "1"}}),
    );
    assert_eq!(init["protocolVersion"], "2025-06-18");
    assert_eq!(init["serverInfo"]["name"], "trama-mcp");
    mcp.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    let list = mcp.request("tools/list", json!({}));
    assert_eq!(list["tools"].as_array().unwrap().len(), 6);
    let results = call_every_tool(&mut mcp, &fixture, None);
    assert!(
        results
            .iter()
            .all(|result| result.get("resultType").is_none())
    );
    // The structured content carries the ids.
    assert_eq!(
        results[0]["structuredContent"]["projects"][0]["id"],
        fixture.project.to_string()
    );
    // An error of the app is a tool result.
    let missing = mcp.request(
        "tools/call",
        json!({"name": "project_brief", "arguments": {"project": fixture.meeting.to_string()}}),
    );
    assert_eq!(missing["isError"], true);
    assert_eq!(missing["structuredContent"]["error"]["code"], "not_found");
    mcp.stop();

    // The stateless generation.
    let meta: Value = serde_json::from_str(STATELESS_META).unwrap();
    let mut mcp = Mcp::start(library_dir.path(), home.path());
    let discover = mcp.request("server/discover", json!({"_meta": meta}));
    assert_eq!(discover["resultType"], "complete");
    assert_eq!(discover["supportedVersions"][0], "2026-07-28");
    let list = mcp.request("tools/list", json!({"_meta": meta}));
    assert_eq!(list["resultType"], "complete");
    assert_eq!(list["tools"].as_array().unwrap().len(), 6);
    let results = call_every_tool(&mut mcp, &fixture, Some(&meta));
    assert!(
        results
            .iter()
            .all(|result| result["resultType"] == "complete")
    );

    // The app stops, and `api.json` is left behind, as after a crash.
    app.crash();
    for (name, arguments, _) in tool_calls(&fixture) {
        let result = mcp.request(
            "tools/call",
            json!({"name": name, "arguments": arguments, "_meta": meta}),
        );
        assert_eq!(result["isError"], true, "{name}");
        assert_eq!(result["structuredContent"]["error"]["code"], "not_running");
        assert!(
            result["content"][0]["text"].as_str().unwrap().starts_with(
                "Trama is not running, or agents are not allowed to read this library"
            )
        );
    }
    mcp.stop();
}

#[test]
fn without_the_app_every_tool_says_so() {
    // No `api.json` at all: the setting is off.
    let library_dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let fixture = Fixture {
        project: Id::now_v7(),
        person: Id::now_v7(),
        meeting: Id::now_v7(),
    };
    let mut mcp = Mcp::start(library_dir.path(), home.path());
    mcp.request(
        "initialize",
        json!({"protocolVersion": "2025-11-25", "capabilities": {},
               "clientInfo": {"name": "e2e", "version": "1"}}),
    );
    // Listing the tools needs no app.
    assert_eq!(
        mcp.request("tools/list", json!({}))["tools"]
            .as_array()
            .unwrap()
            .len(),
        6
    );
    for (name, arguments, _) in tool_calls(&fixture) {
        let result = mcp.request("tools/call", json!({"name": name, "arguments": arguments}));
        assert_eq!(result["isError"], true, "{name}");
        assert_eq!(result["structuredContent"]["error"]["code"], "not_running");
    }
    mcp.stop();
}
