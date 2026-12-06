//! The client of the app's local API (ADR 0011): one connection per call, one request
//! line out, one answer line back.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

use crate::library::API_FILE;

/// The version of the local API this client speaks.
pub const API_VERSION: u64 = 1;
/// How long a call waits for the app. A brief takes milliseconds; a job holding the
/// library can hold it for a while.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(30);

/// What a call to the app came back with.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    /// The answer: Markdown text, and the same as data.
    Ok { text: String, data: Value },
    /// The app answered with an error (`not_found`, `invalid_params`, …).
    Error { code: String, message: String },
    /// No app answered: not running, the setting off, or a file left by a crash.
    Unavailable,
    /// The app answered something this client does not read, or did not answer in time.
    Failed(String),
}

/// Who answers the tools: the running app, or a stand-in in tests.
pub trait Backend {
    fn call(&self, method: &str, params: Value) -> Answer;
}

/// The running app, found through `api.json` in the library folder.
pub struct App {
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

#[cfg(unix)]
impl Backend for App {
    fn call(&self, method: &str, params: Value) -> Answer {
        use std::io::{BufRead, BufReader, ErrorKind, Write};
        use std::os::unix::net::UnixStream;

        let Some(socket) = self.library_dir.as_deref().and_then(socket_path) else {
            return Answer::Unavailable;
        };
        // Refused or missing: nobody listens there (the app quit, or crashed).
        let Ok(mut stream) = UnixStream::connect(&socket) else {
            return Answer::Unavailable;
        };
        let request = json!({"v": API_VERSION, "id": 1, "method": method, "params": params});
        let mut line = request.to_string();
        line.push('\n');
        let timeouts = stream
            .set_read_timeout(Some(CALL_TIMEOUT))
            .and_then(|()| stream.set_write_timeout(Some(CALL_TIMEOUT)));
        if timeouts.is_err() || stream.write_all(line.as_bytes()).is_err() {
            return Answer::Unavailable;
        }
        let mut answer = String::new();
        match BufReader::new(stream).read_line(&mut answer) {
            Ok(0) => Answer::Unavailable,
            Ok(_) => read_answer(&answer),
            Err(err) if matches!(err.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                Answer::Failed("Trama did not answer in time: it may be busy. Try again.".into())
            }
            Err(_) => Answer::Unavailable,
        }
    }
}

/// The local API is a Unix socket; on Windows it will be a named pipe (not built yet).
#[cfg(not(unix))]
impl Backend for App {
    fn call(&self, _method: &str, _params: Value) -> Answer {
        Answer::Unavailable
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
}
