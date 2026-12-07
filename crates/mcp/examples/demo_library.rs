//! A demo library to try `trama-mcp` with a real MCP client, without the app:
//!
//! ```sh
//! cargo run -p trama-mcp --example demo_library -- /tmp/trama-demo
//! cargo run -p trama-mcp --example demo_library -- --eval --search any /tmp/trama-eval
//! ```
//!
//! It creates a library in the folder given (a new or empty folder: it refuses one that
//! holds anything, and never uses the app's library), fills it with an invented library
//! in Italian (two projects, two people, a meeting and a note), and serves the local API
//! on a Unix socket as the app does: a private folder (`0700`) in the temporary folder,
//! the socket (`0600`), and `api.json` in the library folder. Then it waits: Enter or
//! Ctrl-D stops it and removes the socket, its folder and `api.json`.
//!
//! With `--eval` it fills the library instead with the question set of the search
//! evaluation (#287, #324): the 26 synthetic sources of `evals/curator/data` and the
//! knowledge of their truth, built by the same code as `crates/core/tests/search_eval.rs`
//! (`crates/core/tests/eval_library`). It also writes `eval-keys.json` in the folder: the
//! ids of the library by the keys the questions use (`S19-d2`, names, `S07`), and the form
//! of `search`. `--search every` (the default, what the app serves) or `--search any`
//! picks how the API's `search` reads a query: every word, or any word ranked
//! (`trama_core::api::SearchForm`). The tool's schema is the same either way.
//!
//! The listener here is a minimal one built on the core's `serve_connection_with`: the
//! real one is the app's, `apps/desktop/src-tauri/src/local_api.rs`, which this crate
//! cannot use (it would depend on the shell). Without a signal-handling crate (none is a
//! dependency here), Ctrl-C kills the process without cleaning up: the next run removes
//! the socket folders of demos nobody listens on, and the library folder is thrown away.

#[cfg(unix)]
#[path = "../../core/tests/eval_library/mod.rs"]
mod eval_library;

#[cfg(unix)]
fn main() {
    if let Err(message) = demo::run() {
        eprintln!("demo_library: {message}");
        std::process::exit(1);
    }
}

#[cfg(not(unix))]
fn main() {
    eprintln!("demo_library: the local API is a Unix socket; Windows is not supported yet.");
    std::process::exit(1);
}

#[cfg(unix)]
mod demo {
    use std::fs;
    use std::io::{self, BufRead, BufReader};
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};

    use serde_json::{Value, json};
    use trama_core::api::{API_FILE, Options, SearchForm, VERSION};
    use trama_core::jobs::SharedLibrary;
    use trama_core::storage::{
        Actor, EvidenceRole, Id, Library, NewChange, NewEvidence, NewSegment, Role, TargetKind,
        TitleOrigin,
    };

    /// The prefix of the demo's socket folders in the temporary folder.
    const SOCKET_PREFIX: &str = "trama-demo-";
    const SOCKET_NAME: &str = "api.sock";
    /// The longest socket path macOS takes (`sun_path` is 104 bytes with its NUL).
    const MAX_SOCKET_PATH: usize = 103;
    /// When the meeting took place: 25 November 2026, 09:30 UTC.
    const MEETING_AT: i64 = 1_795_599_000_000;
    /// When the first meeting of the question set took place, as in the test: 15 January
    /// 2027; the others follow a day apart.
    const EVAL_START: i64 = 1_800_000_000_000;
    /// The map from the keys of the question set to the ids of the library.
    const EVAL_KEYS: &str = "eval-keys.json";
    const USAGE: &str = "give the folder of the new library, after the options: \
        cargo run -p trama-mcp --example demo_library -- [--eval] [--search every|any] <folder>";

    /// What the command line asks for.
    struct Args {
        folder: PathBuf,
        eval: bool,
        search: SearchForm,
    }

    fn parse(args: impl Iterator<Item = std::ffi::OsString>) -> Result<Args, String> {
        let mut eval = false;
        let mut search = SearchForm::EveryWord;
        let mut args = args.peekable();
        while let Some(arg) = args.next() {
            match arg.to_str() {
                Some("--eval") => eval = true,
                Some("--search") => {
                    search = match args.next().as_ref().and_then(|value| value.to_str()) {
                        Some("every") => SearchForm::EveryWord,
                        Some("any") => SearchForm::AnyWordRanked,
                        _ => return Err("--search is `every` or `any`".into()),
                    };
                }
                Some(flag) if flag.starts_with("--") => {
                    return Err(format!("unknown option {flag}: {USAGE}"));
                }
                _ if args.peek().is_none() => {
                    return Ok(Args {
                        folder: PathBuf::from(arg),
                        eval,
                        search,
                    });
                }
                _ => return Err(USAGE.into()),
            }
        }
        Err(USAGE.into())
    }

    pub fn run() -> Result<(), String> {
        let args = parse(std::env::args_os().skip(1))?;
        let folder = new_library_folder(&args.folder)?;
        let mut library =
            Library::open(&folder).map_err(|err| format!("cannot create the library: {err}"))?;
        if args.eval {
            fill_eval(&mut library, &folder, args.search)?;
        } else {
            fill(&mut library).map_err(|err| format!("cannot fill the library: {err}"))?;
        }
        let library: SharedLibrary = Arc::new(Mutex::new(library));
        let options = Options {
            search: args.search,
        };

        remove_stale_sockets();
        let (socket_dir, listener) =
            listen().map_err(|err| format!("cannot listen on a socket: {err}"))?;
        let socket = socket_dir.join(SOCKET_NAME);
        let api_file = folder.join(API_FILE);
        let cleanup = || {
            let _ = fs::remove_file(&api_file);
            let _ = fs::remove_dir_all(&socket_dir);
        };
        if let Err(err) = write_api_file(&api_file, &socket) {
            cleanup();
            return Err(format!("cannot write {API_FILE}: {err}"));
        }
        std::thread::spawn(move || accept(&listener, &library, options));

        if args.eval {
            println!("Question set library: {}", folder.display());
            println!("Keys: {}", folder.join(EVAL_KEYS).display());
        } else {
            println!("Demo library: {}", folder.display());
        }
        println!("Search: {}", search_name(args.search));
        println!("Give trama-mcp: TRAMA_LIBRARY={}", folder.display());
        eprintln!("Serving the local API. Press Enter or Ctrl-D to stop.");
        let mut line = String::new();
        let _ = io::stdin().lock().read_line(&mut line);
        cleanup();
        eprintln!("Stopped: the socket and {API_FILE} are removed.");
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
            if is_demo && is_dir && UnixStream::connect(entry.path().join(SOCKET_NAME)).is_err() {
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
        let text =
            json!({"v": VERSION, "socket": socket.to_string_lossy(), "pid": std::process::id()});
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)?
            .write_all(text.to_string().as_bytes())
    }

    /// One thread per connection, each served by the core until the client closes.
    fn accept(listener: &UnixListener, library: &SharedLibrary, options: Options) {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { return };
            let library = Arc::clone(library);
            std::thread::spawn(move || {
                let Ok(reader) = stream.try_clone() else {
                    return;
                };
                let _ = trama_core::api::serve_connection_with(
                    BufReader::new(reader),
                    stream,
                    &library,
                    options,
                );
            });
        }
    }

    /// How `search` reads a query: the word `eval-keys.json` records, and what is printed.
    const fn search_name(search: SearchForm) -> &'static str {
        match search {
            SearchForm::EveryWord => "every",
            SearchForm::AnyWordRanked => "any",
        }
    }

    /// The question set of the search evaluation, and `eval-keys.json` (`0600`): the ids
    /// by the keys of the truth, the form of `search`, and the set it comes from. The test
    /// set is checked by the tests, so a broken one panics here.
    fn fill_eval(library: &mut Library, folder: &Path, search: SearchForm) -> Result<(), String> {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let built =
            crate::eval_library::build(library, &crate::eval_library::data_root(), EVAL_START);
        let mut keys = built.keys();
        keys["set"] = json!("evals/curator/data");
        keys["search"] = json!(search_name(search));
        let text = serde_json::to_string_pretty(&keys).map_err(|err| err.to_string())?;
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(folder.join(EVAL_KEYS))
            .and_then(|mut file| file.write_all(text.as_bytes()))
            .map_err(|err| format!("cannot write {EVAL_KEYS}: {err}"))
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
