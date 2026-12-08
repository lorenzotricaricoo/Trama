//! A demo library to try `trama-mcp` with a real MCP client, without the app:
//!
//! ```sh
//! cargo run -p trama-mcp --example demo_library -- /tmp/trama-demo
//! ```
//!
//! ```powershell
//! cargo run -p trama-mcp --example demo_library -- $env:TEMP\trama-demo
//! ```
//!
//! It creates a library in the folder given (a new or empty folder: it refuses one that
//! holds anything, and never uses the app's library), fills it with an invented library
//! in Italian (two projects, two people, a meeting and a note), and serves the local API
//! as the app does: on Unix a socket (`0600`) in a private folder (`0700`) in the
//! temporary folder, on Windows a port of `127.0.0.1` behind the token exchange of the
//! core (`trama_core::api::handshake`), and `api.json` in the library folder. Then it
//! waits: Enter or Ctrl-D (Ctrl-Z then Enter on Windows) stops it and removes `api.json`
//! (and the socket with its folder).
//!
//! The listener here is a minimal one built on the core's `serve_connection`: the real
//! one is the app's, `apps/desktop/src-tauri/src/local_api.rs`, which this crate cannot
//! use (it would depend on the shell). Unlike the app's, the demo's `api.json` on Windows
//! keeps the rights of the folder it is in: the library is invented. Without a
//! signal-handling crate (none is a dependency here), Ctrl-C kills the process without
//! cleaning up: the next run removes the socket folders of demos nobody listens on, and
//! the library folder is thrown away.

#[cfg(any(unix, windows))]
fn main() {
    if let Err(message) = demo::run() {
        eprintln!("demo_library: {message}");
        std::process::exit(1);
    }
}

#[cfg(not(any(unix, windows)))]
fn main() {
    eprintln!("demo_library: the local API exists on Unix and Windows only.");
    std::process::exit(1);
}

#[cfg(any(unix, windows))]
mod demo {
    use std::fs;
    use std::io::{self, BufRead};
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};

    use serde_json::{Value, json};
    use trama_core::api::API_FILE;
    use trama_core::jobs::SharedLibrary;
    use trama_core::storage::{
        Actor, EvidenceRole, Id, Library, NewChange, NewEvidence, NewSegment, Role, TargetKind,
        TitleOrigin,
    };

    /// When the meeting took place: 25 November 2026, 09:30 UTC.
    const MEETING_AT: i64 = 1_795_599_000_000;

    pub fn run() -> Result<(), String> {
        let mut args = std::env::args_os().skip(1);
        let (Some(folder), None) = (args.next(), args.next()) else {
            return Err(
                "give the folder of the new demo library, and nothing else: \
                 cargo run -p trama-mcp --example demo_library -- <folder>"
                    .into(),
            );
        };
        let folder = new_library_folder(Path::new(&folder))?;
        let mut library =
            Library::open(&folder).map_err(|err| format!("cannot create the library: {err}"))?;
        fill(&mut library).map_err(|err| format!("cannot fill the library: {err}"))?;
        let library: SharedLibrary = Arc::new(Mutex::new(library));

        let api_file = folder.join(API_FILE);
        let cleanup = serve::start(&api_file, library)?;

        println!("Demo library: {}", folder.display());
        println!("Give trama-mcp: TRAMA_LIBRARY={}", folder.display());
        eprintln!("Serving the local API. Press Enter or Ctrl-D to stop.");
        let mut line = String::new();
        let _ = io::stdin().lock().read_line(&mut line);
        cleanup();
        eprintln!("Stopped: {} is removed.", serve::WHAT);
        Ok(())
    }

    /// The folder for the new library, absolute: created if missing, refused if it holds
    /// anything (a library, or anything else).
    fn new_library_folder(folder: &Path) -> Result<PathBuf, String> {
        match fs::read_dir(folder) {
            Ok(mut entries) => {
                if entries.next().is_some() {
                    return Err(format!(
                        "{} is not empty: give a new or empty folder",
                        folder.display()
                    ));
                }
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                fs::create_dir_all(folder)
                    .map_err(|err| format!("cannot create {}: {err}", folder.display()))?;
            }
            Err(err) => return Err(format!("cannot read {}: {err}", folder.display())),
        }
        fs::canonicalize(folder).map_err(|err| format!("cannot find {}: {err}", folder.display()))
    }

    /// The local API on a Unix socket, as the app serves it.
    #[cfg(unix)]
    mod serve {
        use std::fs;
        use std::io::{self, BufReader};
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        use std::os::unix::net::{UnixListener, UnixStream};
        use std::path::{Path, PathBuf};
        use std::sync::Arc;

        use serde_json::json;
        use trama_core::api::{API_FILE, VERSION};
        use trama_core::jobs::SharedLibrary;

        /// The prefix of the demo's socket folders in the temporary folder.
        const SOCKET_PREFIX: &str = "trama-demo-";
        const SOCKET_NAME: &str = "api.sock";
        /// The longest socket path macOS takes (`sun_path` is 104 bytes with its NUL).
        const MAX_SOCKET_PATH: usize = 103;
        /// What stopping removes.
        pub const WHAT: &str = "the socket and api.json";

        /// Listens and writes `api_file`; what removes both.
        pub fn start(api_file: &Path, library: SharedLibrary) -> Result<impl FnOnce(), String> {
            remove_stale_sockets();
            let (socket_dir, listener) =
                listen().map_err(|err| format!("cannot listen on a socket: {err}"))?;
            let socket = socket_dir.join(SOCKET_NAME);
            if let Err(err) = write_api_file(api_file, &socket) {
                let _ = fs::remove_file(api_file);
                let _ = fs::remove_dir_all(&socket_dir);
                return Err(format!("cannot write {API_FILE}: {err}"));
            }
            std::thread::spawn(move || accept(&listener, &library));
            let api_file = api_file.to_path_buf();
            Ok(move || {
                let _ = fs::remove_file(&api_file);
                let _ = fs::remove_dir_all(&socket_dir);
            })
        }

        /// Removes the socket folders of earlier demos that nobody listens on any more (a demo
        /// stopped with Ctrl-C). Only this demo's folders, and only this user's.
        fn remove_stale_sockets() {
            let Ok(entries) = fs::read_dir(std::env::temp_dir()) else {
                return;
            };
            for entry in entries.flatten() {
                let is_demo = entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| name.starts_with(SOCKET_PREFIX));
                let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
                if is_demo && is_dir && UnixStream::connect(entry.path().join(SOCKET_NAME)).is_err()
                {
                    let _ = fs::remove_dir_all(entry.path());
                }
            }
        }

        /// A new private folder (`0700`) in the temporary folder, with the socket (`0600`).
        fn listen() -> io::Result<(PathBuf, UnixListener)> {
            let parent = std::env::temp_dir();
            let pid = std::process::id();
            for n in 0..100 {
                let dir = parent.join(format!("{SOCKET_PREFIX}{pid}-{n}"));
                match fs::DirBuilder::new().mode(0o700).create(&dir) {
                    Ok(()) => {
                        let listened = (|| {
                            fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
                            let socket = dir.join(SOCKET_NAME);
                            if socket.as_os_str().len() > MAX_SOCKET_PATH {
                                return Err(io::Error::from(io::ErrorKind::InvalidFilename));
                            }
                            let listener = UnixListener::bind(&socket)?;
                            fs::set_permissions(&socket, fs::Permissions::from_mode(0o600))?;
                            Ok(listener)
                        })();
                        return match listened {
                            Ok(listener) => Ok((dir, listener)),
                            Err(err) => {
                                let _ = fs::remove_dir_all(&dir);
                                Err(err)
                            }
                        };
                    }
                    Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(err) => return Err(err),
                }
            }
            Err(io::Error::from(io::ErrorKind::AlreadyExists))
        }

        /// `api.json` (`0600`), as the app writes it.
        fn write_api_file(path: &Path, socket: &Path) -> io::Result<()> {
            use std::io::Write;
            use std::os::unix::fs::OpenOptionsExt;
            let text = json!({"v": VERSION, "socket": socket.to_string_lossy(), "pid": std::process::id()});
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(path)?
                .write_all(text.to_string().as_bytes())
        }

        /// One thread per connection, each served by the core until the client closes.
        fn accept(listener: &UnixListener, library: &SharedLibrary) {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { return };
                let library = Arc::clone(library);
                std::thread::spawn(move || {
                    let Ok(reader) = stream.try_clone() else {
                        return;
                    };
                    let _ =
                        trama_core::api::serve_connection(BufReader::new(reader), stream, &library);
                });
            }
        }
    }

    /// The local API on a port of `127.0.0.1`, as the app serves it on Windows: two new
    /// secrets in `api.json`, and each connection let in by the core's token exchange.
    #[cfg(windows)]
    mod serve {
        use std::fs;
        use std::io::BufReader;
        use std::net::TcpListener;
        use std::path::Path;
        use std::sync::Arc;

        use serde_json::json;
        use trama_core::api::{API_FILE, VERSION, handshake};
        use trama_core::jobs::SharedLibrary;

        /// What stopping removes.
        pub const WHAT: &str = "api.json";

        /// Listens and writes `api_file`; what removes it.
        pub fn start(api_file: &Path, library: SharedLibrary) -> Result<impl FnOnce(), String> {
            let listen = || -> std::io::Result<_> {
                let listener = TcpListener::bind("127.0.0.1:0")?;
                let address = listener.local_addr()?;
                Ok((
                    listener,
                    address,
                    handshake::new_secret()?,
                    handshake::new_secret()?,
                ))
            };
            let (listener, address, token, proof) =
                listen().map_err(|err| format!("cannot listen on a port: {err}"))?;
            let text = json!({"v": VERSION, "tcp": address.to_string(), "token": token,
                              "proof": proof, "pid": std::process::id()});
            if let Err(err) = fs::write(api_file, text.to_string()) {
                let _ = fs::remove_file(api_file);
                return Err(format!("cannot write {API_FILE}: {err}"));
            }
            std::thread::spawn(move || accept(&listener, &library, &token, &proof));
            let api_file = api_file.to_path_buf();
            Ok(move || {
                let _ = fs::remove_file(&api_file);
            })
        }

        /// One thread per connection: the token exchange, then the core until the client
        /// closes.
        fn accept(listener: &TcpListener, library: &SharedLibrary, token: &str, proof: &str) {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { return };
                let library = Arc::clone(library);
                let (token, proof) = (token.to_owned(), proof.to_owned());
                std::thread::spawn(move || {
                    let Ok(reader) = stream.try_clone() else {
                        return;
                    };
                    if handshake::admit(&stream, &token, &proof).unwrap_or(false) {
                        let _ = trama_core::api::serve_connection(
                            BufReader::new(reader),
                            stream,
                            &library,
                        );
                    }
                });
            }
        }
    }

    fn create(
        library: &mut Library,
        kind: TargetKind,
        values: Value,
        quote: Option<&NewEvidence>,
    ) -> trama_core::storage::Result<Id> {
        let Value::Object(fields) = values else {
            unreachable!("the fields are an object");
        };
        let change = NewChange::create(Actor::User, kind, fields)
            .with_evidence(quote.cloned().into_iter().collect());
        let applied = library.apply_change(change)?.applied();
        Ok(applied.expect("a new record is applied").target_id)
    }

    /// An invented library: every name, company and fact is made up.
    fn fill(library: &mut Library) -> trama_core::storage::Result<()> {
        let portal = create(
            library,
            TargetKind::Project,
            json!({"name": "Portale Fornitori Lumen",
                   "description": "Obiettivo: un portale unico per gli ordini dei fornitori \
                                   di Lumen (azienda inventata), in pilota entro marzo 2027."}),
            None,
        )?;
        let archive = create(
            library,
            TargetKind::Project,
            json!({"name": "Archivio Orsa",
                   "description": "Obiettivo: spostare l'archivio documenti di Orsa \
                                   (azienda inventata) sul nuovo storage senza fermi."}),
            None,
        )?;
        let ottavia = create(
            library,
            TargetKind::Person,
            json!({"name": "Ottavia Pennarola", "role": "Product owner di Lumen"}),
            None,
        )?;
        let gualtiero = create(
            library,
            TargetKind::Person,
            json!({"name": "Gualtiero Sbrinzi", "role": "Sviluppatore, fornitore esterno"}),
            None,
        )?;

        let meeting = library.create_meeting("it", MEETING_AT)?;
        library.set_title(
            meeting.id,
            "Allineamento portale fornitori",
            TitleOrigin::User,
        )?;
        let lines = [
            (
                Role::Me,
                "Per il login scegliamo OAuth con il provider aziendale di Lumen.",
            ),
            (
                Role::Others,
                "Va bene. Le chiavi OAuth le mando io entro il dodici dicembre.",
            ),
            (Role::Me, "Partiamo con un pilota di tre fornitori."),
            (
                Role::Others,
                "Resta aperto un punto: serve la firma digitale sugli ordini?",
            ),
        ];
        let segments: Vec<NewSegment> = lines
            .iter()
            .zip(0_i64..)
            .map(|((role, text), n)| NewSegment {
                role: *role,
                start_ms: n * 6_000,
                end_ms: n * 6_000 + 5_000,
                text: (*text).into(),
            })
            .collect();
        let version = library.complete_transcription(meeting.id, "demo", &segments)?;
        library.apply_change(NewChange::assign(Actor::User, meeting.id, portal, None))?;
        let quotes: Vec<NewEvidence> = library
            .segments(version.id)?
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

        let note = library.create_note(
            "Ruoli nel portale",
            "I ruoli del portale vengono dai gruppi del provider: fornitore, buyer, \
             amministratore. Gli ordini restano consultabili per dieci anni.",
        )?;
        library.apply_change(NewChange::assign(Actor::User, note.id, portal, None))?;

        let p = portal.to_string();
        let items = [
            (
                json!({"kind": "decision", "project_id": p, "decided_on": "2026-11-25",
                       "text": "Login con OAuth tramite il provider aziendale di Lumen"}),
                Some(&quotes[0]),
            ),
            (
                json!({"kind": "decision", "project_id": p, "decided_on": "2026-11-25",
                       "text": "Pilota con tre fornitori prima dell'apertura a tutti"}),
                Some(&quotes[2]),
            ),
            (
                json!({"kind": "action", "project_id": p, "owner_id": gualtiero.to_string(),
                       "due_on": "2026-12-12", "text": "Inviare le chiavi OAuth al team"}),
                Some(&quotes[1]),
            ),
            (
                json!({"kind": "action", "project_id": p, "owner_id": ottavia.to_string(),
                       "due_on": "2026-12-18",
                       "text": "Scegliere i tre fornitori del pilota"}),
                None,
            ),
            (
                json!({"kind": "open_question", "project_id": p,
                       "text": "Serve la firma digitale sugli ordini?"}),
                Some(&quotes[3]),
            ),
            (
                json!({"kind": "requirement", "project_id": p,
                       "text": "Gli ordini restano consultabili per dieci anni"}),
                None,
            ),
            (
                json!({"kind": "decision", "project_id": archive.to_string(),
                       "decided_on": "2026-11-10",
                       "text": "Copia notturna dei documenti durante la migrazione"}),
                None,
            ),
            (
                json!({"kind": "action", "project_id": archive.to_string(),
                       "owner_id": gualtiero.to_string(), "due_on": "2026-12-20",
                       "text": "Stimare lo spazio necessario sul nuovo storage"}),
                None,
            ),
        ];
        for (fields, quote) in items {
            create(library, TargetKind::Item, fields, quote)?;
        }
        Ok(())
    }
}
