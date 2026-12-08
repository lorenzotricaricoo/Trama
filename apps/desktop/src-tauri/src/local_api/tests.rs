//! The listener on a temporary library and a temporary socket folder: what it creates and
//! with which rights, the answers over the socket (on Windows the port, after the token),
//! what stopping removes, the stale file, the setting, and (ignored) how long a brief takes
//! over the socket.

use std::io::{BufRead, BufReader, Read, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tauri::Manager;
use trama_core::storage::{Actor, Id, Library, NewChange, TargetKind};

use super::*;

/// A short folder for sockets, as `socket_parent` picks in the app.
#[cfg(unix)]
fn socket_folder() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("trama-test")
        .tempdir_in("/tmp")
        .unwrap()
}

/// A folder for the endpoint: on Windows it is not used.
#[cfg(windows)]
fn socket_folder() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

fn create(library: &mut Library, kind: TargetKind, values: Value) -> Id {
    let Value::Object(fields) = values else {
        panic!("fields are an object");
    };
    library
        .apply_change(NewChange::create(Actor::User, kind, fields))
        .unwrap()
        .applied()
        .unwrap()
        .target_id
}

/// A library with a project of a few items, in a temporary folder.
fn library() -> (tempfile::TempDir, SharedLibrary, Id) {
    let (dir, mut library) = crate::test_support::test_library();
    let project = create(
        &mut library,
        TargetKind::Project,
        json!({"name": "Atlas", "description": "Customer portal"}),
    );
    for n in 0..20 {
        create(
            &mut library,
            TargetKind::Item,
            json!({"kind": "decision", "text": format!("Decision {n} of the portal"),
                   "project_id": project.to_string()}),
        );
    }
    (dir, Arc::new(Mutex::new(library)), project)
}

/// Sends `request` on `stream` and reads the answer.
fn call(stream: &mut Stream, reader: &mut impl BufRead, request: &Value) -> Value {
    let mut line = request.to_string();
    line.push('\n');
    stream.write_all(line.as_bytes()).unwrap();
    let mut answer = String::new();
    reader.read_line(&mut answer).unwrap();
    serde_json::from_str(&answer).unwrap()
}

#[cfg(unix)]
fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[cfg(unix)]
#[test]
fn the_socket_parent_leaves_room_for_the_socket() {
    use socket::{MAX_SOCKET_PATH, SOCKET_NAME};
    let parent = socket_parent();
    let longest = parent.join("trama-4294967295-99").join(SOCKET_NAME);
    assert!(longest.as_os_str().len() <= MAX_SOCKET_PATH);
}

#[cfg(unix)]
#[test]
fn it_listens_in_a_private_folder_and_says_where() {
    use socket::MAX_SOCKET_PATH;
    let (dir, library, _) = library();
    let sockets = socket_folder();
    let api = LocalApi::start(dir.path(), library, sockets.path(), Limits::default()).unwrap();

    let socket = api.endpoint().socket().to_path_buf();
    assert!(socket.as_os_str().len() <= MAX_SOCKET_PATH);
    assert_eq!(mode(socket.parent().unwrap()), 0o700);
    assert_eq!(mode(&socket), 0o600);

    let file = dir.path().join(API_FILE);
    assert_eq!(mode(&file), 0o600);
    let written: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(
        written,
        json!({"v": 1, "socket": socket.to_string_lossy(), "pid": std::process::id()})
    );
    api.stop();
}

#[test]
fn it_answers_on_the_socket_and_stopping_removes_everything() {
    let (dir, library, project) = library();
    let sockets = socket_folder();
    let api = LocalApi::start(dir.path(), library, sockets.path(), Limits::default()).unwrap();

    let mut stream = api.endpoint().connect().unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let listed = call(
        &mut stream,
        &mut reader,
        &json!({"v": 1, "id": 1, "method": "list_projects"}),
    );
    assert_eq!(listed["id"], 1);
    assert_eq!(
        listed["result"]["data"]["projects"][0]["id"],
        project.to_string()
    );
    // Two connections at once.
    let mut other = api.endpoint().connect().unwrap();
    let mut other_reader = BufReader::new(other.try_clone().unwrap());
    let brief = call(
        &mut other,
        &mut other_reader,
        &json!({"v": 1, "method": "project_brief", "params": {"project": project.to_string()}}),
    );
    assert!(brief["result"]["text"].as_str().unwrap().contains("Atlas"));

    #[cfg(unix)]
    let socket = api.endpoint().socket().to_path_buf();
    #[cfg(windows)]
    let address = api.endpoint().address();
    api.stop();
    assert!(!dir.path().join(API_FILE).exists());
    #[cfg(unix)]
    {
        assert!(!socket.exists());
        assert!(!socket.parent().unwrap().exists());
    }
    // The open connections are closed: reading ends (the timeout, set before, only keeps
    // a failure from hanging).
    let mut rest = String::new();
    assert_eq!(reader.read_to_string(&mut rest).unwrap(), 0);
    #[cfg(unix)]
    assert!(std::os::unix::net::UnixStream::connect(&socket).is_err());
    #[cfg(windows)]
    assert!(std::net::TcpStream::connect(address).is_err());
}

#[test]
fn dropping_the_listener_stops_it() {
    let (dir, library, _) = library();
    let sockets = socket_folder();
    {
        let api = LocalApi::start(dir.path(), library, sockets.path(), Limits::default()).unwrap();
        #[cfg(unix)]
        let socket = api.endpoint().socket().to_path_buf();
        drop(api);
        #[cfg(unix)]
        assert!(!socket.exists());
    }
    assert!(!dir.path().join(API_FILE).exists());
}

#[test]
fn a_stale_file_is_removed() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(API_FILE);
    fs::write(&file, r#"{"v":1,"socket":"/tmp/gone/api.sock","pid":1}"#).unwrap();
    let temporary = dir.path().join(API_FILE_TEMPORARY);
    fs::write(&temporary, "{").unwrap();
    remove_stale(dir.path());
    assert!(!file.exists());
    assert!(!temporary.exists());
    // Nothing to remove is fine.
    remove_stale(dir.path());
}

/// The app's state as `apply` reads it: the settings and the core of `dir`.
fn mock_app(dir: &Path, library: SharedLibrary, on: bool) -> tauri::App<tauri::test::MockRuntime> {
    mock_app_in(dir, dir, library, on)
}

/// [`mock_app`] with the library in `library_dir` and the settings file in `data_dir`.
fn mock_app_in(
    library_dir: &Path,
    data_dir: &Path,
    library: SharedLibrary,
    on: bool,
) -> tauri::App<tauri::test::MockRuntime> {
    let app = tauri::test::mock_app();
    let mut config = trama_core::config::AppConfig::default();
    config.agents_read_library = on;
    app.manage(crate::settings::Settings {
        path: data_dir.join("settings.json"),
        config: Mutex::new(config),
        open_library: library_dir.to_path_buf(),
        default_library: library_dir.to_path_buf(),
        library_overridden: false,
        home: None,
        save_blocked: false,
        notices: Vec::new(),
    });
    let sink: Arc<dyn trama_core::jobs::EventSink> = Arc::new(|_: trama_core::jobs::JobEvent| {});
    let runner = trama_core::jobs::Runner::start(Arc::clone(&library), Vec::new(), sink);
    app.manage(crate::jobs::Core { library, runner });
    app.manage(Listener::default());
    app
}

fn running(app: &tauri::App<tauri::test::MockRuntime>) -> bool {
    app.state::<Listener>()
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .is_some()
}

#[test]
fn the_setting_starts_and_stops_it() {
    let (dir, library, _) = library();
    // Off, as by default: no socket, no file.
    assert!(!trama_core::config::AppConfig::default().agents_read_library);
    let app = mock_app(dir.path(), library, false);
    apply(app.handle()).unwrap();
    assert!(!running(&app));
    assert!(!dir.path().join(API_FILE).exists());

    app.state::<crate::settings::Settings>()
        .config()
        .agents_read_library = true;
    apply(app.handle()).unwrap();
    assert!(running(&app));
    assert!(dir.path().join(API_FILE).exists());
    // Applying again keeps the same listener.
    apply(app.handle()).unwrap();
    assert!(running(&app));

    app.state::<crate::settings::Settings>()
        .config()
        .agents_read_library = false;
    apply(app.handle()).unwrap();
    assert!(!running(&app));
    assert!(!dir.path().join(API_FILE).exists());

    app.state::<crate::settings::Settings>()
        .config()
        .agents_read_library = true;
    apply(app.handle()).unwrap();
    stop(app.handle());
    assert!(!running(&app));
    assert!(!dir.path().join(API_FILE).exists());
    app.state::<crate::jobs::Core>().runner.stop();
}

/// Starting over checks and moves the library folder: the listener stops (and its
/// `api.json` goes) for that time, and starts again after.
#[test]
fn the_listener_stops_while_the_library_folder_is_worked_on() {
    let (dir, library, _) = library();
    let app = mock_app(dir.path(), library, true);
    apply(app.handle()).unwrap();
    assert!(dir.path().join(API_FILE).exists());
    let seen = while_stopped(app.handle(), || {
        (running(&app), dir.path().join(API_FILE).exists())
    });
    assert_eq!(seen, (false, false));
    assert!(running(&app));
    assert!(dir.path().join(API_FILE).exists());
    stop(app.handle());
    app.state::<crate::jobs::Core>().runner.stop();
}

/// When the listener cannot start, the setting is not left on, in memory or on disk.
#[test]
fn the_setting_is_turned_off_when_nothing_can_listen() {
    let (dir, library, _) = library();
    let data = tempfile::tempdir().unwrap();
    // A library folder that is gone: `api.json` cannot be written there.
    let gone = dir.path().join("gone");
    let app = mock_app_in(&gone, data.path(), library, true);
    assert!(apply_or_turn_off(app.handle()).is_err());
    assert!(!running(&app));
    assert!(
        !app.state::<crate::settings::Settings>()
            .config()
            .agents_read_library
    );
    let saved = trama_core::config::AppConfig::load(data.path().join("settings.json"));
    assert!(!saved.config.agents_read_library);
    app.state::<crate::jobs::Core>().runner.stop();
}

/// Sends a request on a new connection and waits for its answer: then it is counted.
fn served_connection(endpoint: &Endpoint) -> (Stream, BufReader<Stream>) {
    let mut stream = endpoint.connect().unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let answer = call(
        &mut stream,
        &mut reader,
        &json!({"v": 1, "method": "list_projects"}),
    );
    assert!(answer["result"].is_object());
    (stream, reader)
}

/// Reads until the end of `reader`; the count of bytes read.
fn read_to_end(reader: &mut impl Read) -> usize {
    let mut rest = Vec::new();
    reader.read_to_end(&mut rest).unwrap();
    rest.len()
}

/// Waits (at most 5 s) until `api` serves `count` connections.
fn wait_for_connections(api: &LocalApi, count: usize) {
    let start = Instant::now();
    while api.open_connections() != count {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "{} open",
            api.open_connections()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_connection_over_the_cap_is_closed() {
    let (dir, library, _) = library();
    let sockets = socket_folder();
    let limits = Limits {
        connections: 2,
        idle: Duration::from_secs(10),
    };
    let api = LocalApi::start(dir.path(), library, sockets.path(), limits).unwrap();
    let first = served_connection(api.endpoint());
    let _second = served_connection(api.endpoint());
    wait_for_connections(&api, 2);

    // The third is closed at once, without an answer.
    #[cfg(unix)]
    let mut third = std::os::unix::net::UnixStream::connect(api.endpoint().socket()).unwrap();
    #[cfg(windows)]
    let mut third = std::net::TcpStream::connect(api.endpoint().address()).unwrap();
    // The server may have closed it already: macOS then refuses to set anything on the
    // socket, and the read below ends at once (#427).
    if let Err(err) = third.set_read_timeout(Some(Duration::from_secs(5))) {
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput, "{err}");
    }
    let _ = third.write_all(b"{\"v\":1,\"method\":\"list_projects\"}\n");
    // Closed with the request unread: the stream ends, or the system reports the
    // unread request as a reset (Linux does when the request arrived first, and Windows
    // aborts a TCP connection closed with data unread).
    let mut answer = Vec::new();
    if let Err(err) = third.read_to_end(&mut answer) {
        assert!(
            matches!(
                err.kind(),
                std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted
            ),
            "{err}"
        );
    }
    assert!(answer.is_empty());

    // One closes: there is room again.
    drop(first);
    wait_for_connections(&api, 1);
    let _again = served_connection(api.endpoint());
    api.stop();
}

#[test]
fn an_idle_connection_is_closed_and_frees_its_thread() {
    let (dir, library, _) = library();
    let sockets = socket_folder();
    let limits = Limits {
        connections: 2,
        idle: Duration::from_millis(200),
    };
    let api = LocalApi::start(dir.path(), library, sockets.path(), limits).unwrap();
    let (_stream, mut reader) = served_connection(api.endpoint());
    let start = Instant::now();
    // Nothing more is sent: the app closes it after the idle time.
    assert_eq!(read_to_end(&mut reader), 0);
    assert!(start.elapsed() >= Duration::from_millis(150));
    wait_for_connections(&api, 0);
    api.stop();
}

/// The rights of `path` as `icacls /save` writes them: one SDDL string.
#[cfg(windows)]
fn sddl(path: &Path) -> String {
    let out = tempfile::tempdir().unwrap();
    let saved = out.path().join("acl");
    let status = std::process::Command::new("icacls")
        .arg(path)
        .arg("/save")
        .arg(&saved)
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
    // UTF-16: the file's name on the first line, its rights on the second.
    let bytes = fs::read(&saved).unwrap();
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    let text = String::from_utf16(&units).unwrap();
    text.lines().nth(1).unwrap().trim().to_owned()
}

/// What an SDDL string allows: whether the rights are protected from the folder's, and
/// each rule as (kind, flags, rights, who).
#[cfg(windows)]
fn rules(sddl: &str) -> (bool, Vec<[String; 4]>) {
    let (head, rest) = sddl.split_at(sddl.find('(').unwrap_or(sddl.len()));
    let protected = head
        .strip_prefix("D:")
        .is_some_and(|flags| flags.contains('P'));
    let rules = rest
        .split(['(', ')'])
        .filter(|rule| !rule.is_empty())
        .map(|rule| {
            let fields: Vec<&str> = rule.split(';').collect();
            assert_eq!(fields.len(), 6, "{rule}");
            [fields[0], fields[1], fields[2], fields[5]].map(str::to_owned)
        })
        .collect();
    (protected, rules)
}

/// Whether the rights of `path` let no other user of the computer in: nothing inherited,
/// the user in full control, and besides only who Windows adds to a new file of a folder
/// that passes no rights on (the system, the administrators, the user's own session).
#[cfg(windows)]
fn assert_no_other_user(path: &Path) {
    let sid = tcp::user_sid().unwrap();
    let text = sddl(path);
    let (protected, rules) = rules(&text);
    assert!(protected, "{text}");
    // SDDL writes the first account of the computer, which a build machine runs as, `LA`.
    let user = |who: &str| who == sid || (who == "LA" && sid.ends_with("-500"));
    assert!(
        rules
            .iter()
            .any(|[kind, _, rights, who]| kind == "A" && rights == "FA" && user(who)),
        "{text}"
    );
    for [kind, flags, _, who] in &rules {
        assert_eq!(kind, "A", "{text}");
        assert!(!flags.contains("ID"), "{text}");
        assert!(
            user(who) || who == "SY" || who == "BA" || who.starts_with("S-1-5-5-"),
            "{text}"
        );
    }
}

/// Runs `icacls` on `path` with `arguments`, as a test sets up the rights it starts from.
#[cfg(windows)]
fn icacls(path: &Path, arguments: &[&str]) {
    let status = std::process::Command::new("icacls")
        .arg(path)
        .args(arguments)
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
}

/// On Windows: in a folder that passes no rights on, a new file gets the rights of the
/// program that made it, which name more than the user. None of them is another user.
#[cfg(windows)]
#[test]
fn a_private_file_in_a_folder_that_passes_no_rights_on_lets_no_other_user_in() {
    let dir = tempfile::tempdir().unwrap();
    let sid = tcp::user_sid().unwrap();
    // The user alone, on the folder itself only: nothing for the files in it to inherit.
    icacls(
        dir.path(),
        &["/inheritance:r", "/grant:r", &format!("*{sid}:F")],
    );
    let file = dir.path().join("secrets");
    drop(tcp::private_file(&file).unwrap());
    assert_no_other_user(&file);
}

/// On Windows: a file left where the private one goes is not reused, whatever rights it
/// was given: here everyone could read it.
#[cfg(windows)]
#[test]
fn a_private_file_never_keeps_the_rights_of_a_file_left_there() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("secrets");
    fs::write(&file, "left by someone").unwrap();
    icacls(&file, &["/grant", "*S-1-1-0:R"]);
    assert!(sddl(&file).contains(";;;WD)"));

    let made = tcp::private_file(&file).unwrap();
    assert_eq!(made.metadata().unwrap().len(), 0);
    drop(made);
    assert_no_other_user(&file);
}

/// On Windows: a port of `127.0.0.1`, two different secrets, and `api.json` that no other
/// user can read, its inherited rights removed.
#[cfg(windows)]
#[test]
fn it_listens_on_loopback_and_says_where_in_a_file_only_the_user_reads() {
    let (dir, library, _) = library();
    let sockets = socket_folder();
    let api = LocalApi::start(dir.path(), library, sockets.path(), Limits::default()).unwrap();
    let address = api.endpoint().address();
    assert!(address.ip().is_loopback());
    assert_ne!(address.port(), 0);

    let file = dir.path().join(API_FILE);
    let written: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(written["v"], 1);
    assert_eq!(written["pid"], std::process::id());
    assert_eq!(written["tcp"], address.to_string());
    assert!(written.get("socket").is_none());
    let token = written["token"].as_str().unwrap();
    let proof = written["proof"].as_str().unwrap();
    assert_eq!(token.len(), 64);
    assert_eq!(proof.len(), 64);
    assert_ne!(token, proof);
    assert!(!dir.path().join(API_FILE_TEMPORARY).exists());

    assert_no_other_user(&file);
    api.stop();
}

/// On Windows: a connection that does not start with the token is closed without a word
/// and frees its place; the token gets the proof, then answers.
#[cfg(windows)]
#[test]
fn a_connection_without_the_token_gets_nothing() {
    use std::net::TcpStream;
    let (dir, library, _) = library();
    let sockets = socket_folder();
    let limits = Limits {
        connections: 2,
        idle: Duration::from_millis(500),
    };
    let api = LocalApi::start(dir.path(), library, sockets.path(), limits).unwrap();
    let address = api.endpoint().address();
    let written: Value =
        serde_json::from_str(&fs::read_to_string(dir.path().join(API_FILE)).unwrap()).unwrap();
    let token = written["token"].as_str().unwrap().to_owned();
    let proof = written["proof"].as_str().unwrap().to_owned();
    // Another last character, whatever the token's is: with a fixed one, the "wrong"
    // token was the real one for one token in sixteen.
    let last = if token.ends_with('0') { '1' } else { '0' };
    let wrong = format!("{}{last}", &token[..63]);

    let refused = |first: &[u8]| {
        let mut stream = TcpStream::connect(address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let _ = stream.write_all(first);
        let mut answer = Vec::new();
        let _ = stream.read_to_end(&mut answer);
        assert!(answer.is_empty(), "{}", String::from_utf8_lossy(&answer));
    };
    // A request without the token, a wrong token, the proof in place of the token.
    refused(
        b"{\"v\":1,\"method\":\"list_projects\"}
",
    );
    refused(
        format!(
            "{wrong}
"
        )
        .as_bytes(),
    );
    refused(
        format!(
            "{proof}
"
        )
        .as_bytes(),
    );
    // Nothing at all: closed after the idle time.
    refused(b"");
    wait_for_connections(&api, 0);

    // The token, by hand: the proof, then the answers.
    let mut stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    stream
        .write_all(
            format!(
                "{token}
"
            )
            .as_bytes(),
        )
        .unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    assert_eq!(line.trim_end(), proof);
    let listed = call(
        &mut stream,
        &mut reader,
        &json!({"v": 1, "id": 7, "method": "list_projects"}),
    );
    assert_eq!(listed["id"], 7);
    api.stop();
}

/// Milliseconds of each of `rounds` calls of `project_brief` over the socket: median and
/// slowest.
fn brief_round_trips(endpoint: &Endpoint, project: Id, rounds: usize) -> (f64, f64) {
    let mut stream = endpoint.connect().unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let request =
        json!({"v": 1, "method": "project_brief", "params": {"project": project.to_string()}});
    let mut times: Vec<f64> = (0..rounds)
        .map(|_| {
            let start = Instant::now();
            let answer = call(&mut stream, &mut reader, &request);
            assert!(answer["result"].is_object());
            start.elapsed().as_secs_f64() * 1_000.0
        })
        .collect();
    times.sort_by(f64::total_cmp);
    (times[times.len() / 2], times[times.len() - 1])
}

/// How long a brief takes over the socket, idle and while a job holds the library for
/// 200 ms. Run with `cargo test -p trama-desktop --lib local_api -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement, not a check"]
fn measure_a_brief_over_the_socket() {
    let (dir, library, project) = library();
    let sockets = socket_folder();
    let api = LocalApi::start(
        dir.path(),
        Arc::clone(&library),
        sockets.path(),
        Limits::default(),
    )
    .unwrap();

    let (median, slowest) = brief_round_trips(api.endpoint(), project, 50);
    println!("idle: median {median:.2} ms, slowest {slowest:.2} ms (50 calls)");

    let held = Arc::clone(&library);
    let holder = std::thread::spawn(move || {
        let _library = trama_core::jobs::lock(&held);
        std::thread::sleep(Duration::from_millis(200));
    });
    std::thread::sleep(Duration::from_millis(10));
    let (busy, _) = brief_round_trips(api.endpoint(), project, 1);
    holder.join().unwrap();
    println!("library held 200 ms by another thread: {busy:.2} ms (1 call, sent 10 ms in)");
    api.stop();
}
