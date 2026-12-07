//! The wire format of the local API, with no transport: one JSON object per line in each
//! direction, over whatever stream the caller accepted.

use std::io::{self, BufRead, Write};

use serde_json::Value;

use super::{ApiError, ErrorCode, Options, Request, Response, handle_with, logged_ids, method};
use crate::jobs::{SharedLibrary, lock};

/// The longest request line read, newline excluded: requests are a method and a few ids.
/// A longer line is skipped to its end and answered with `too_long`.
pub const MAX_LINE_BYTES: usize = 64 * 1024;

/// A line read by [`read_line`].
enum Line {
    Text(Vec<u8>),
    TooLong,
    End,
}

/// The next line of `reader`, at most [`MAX_LINE_BYTES`] of it kept.
fn read_line(reader: &mut impl BufRead) -> io::Result<Line> {
    let mut line = Vec::new();
    let mut too_long = false;
    loop {
        let buffer = match reader.fill_buf() {
            Ok(buffer) => buffer,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        };
        if buffer.is_empty() {
            return Ok(match (too_long, line.is_empty()) {
                (true, _) => Line::TooLong,
                (false, true) => Line::End,
                (false, false) => Line::Text(line),
            });
        }
        let (part, used, ended) = match buffer.iter().position(|&byte| byte == b'\n') {
            Some(end) => (&buffer[..end], end + 1, true),
            None => (buffer, buffer.len(), false),
        };
        if !too_long {
            if line.len() + part.len() > MAX_LINE_BYTES {
                too_long = true;
                line = Vec::new();
            } else {
                line.extend_from_slice(part);
            }
        }
        reader.consume(used);
        if ended {
            return Ok(if too_long {
                Line::TooLong
            } else {
                Line::Text(line)
            });
        }
    }
}

/// The answer to one line, and what the log says of it: the method (only a known one) and
/// the ids it names.
fn answer_line(
    line: &[u8],
    library: &SharedLibrary,
    options: Options,
) -> (Response, &'static str, Vec<String>) {
    let invalid =
        |id, message: &str| Response::error(id, ApiError::new(ErrorCode::InvalidRequest, message));
    let value: Value = match serde_json::from_slice(line) {
        Ok(value) => value,
        Err(_) => return (invalid(None, "The line is not JSON."), "-", Vec::new()),
    };
    let id = value.get("id").cloned();
    let request: Request = match serde_json::from_value(value) {
        Ok(request) => request,
        Err(_) => {
            let message = "A request is an object with `v` and `method`.";
            return (invalid(id, message), "-", Vec::new());
        }
    };
    let logged = method::ALL
        .iter()
        .find(|known| **known == request.method)
        .copied()
        .unwrap_or("unknown");
    let ids = logged_ids(&request);
    // The library is held only while the request is answered, not while it is read or
    // the answer written.
    let response = {
        let library = lock(library);
        handle_with(&library, request, options)
    };
    (response, logged, ids)
}

/// Answers the requests of one connection until `reader` ends: each line a request, each
/// answer a line, in order. A line that is not a request gets an error line; only an I/O
/// error of the stream ends it early. Each call is logged with its method, the ids it
/// names, the code of its answer and the answer's size, never its text.
pub fn serve_connection(
    reader: impl BufRead,
    writer: impl Write,
    library: &SharedLibrary,
) -> io::Result<()> {
    serve_connection_with(reader, writer, library, Options::default())
}

/// [`serve_connection`], answering as `options` say (an evaluation, not the app).
pub fn serve_connection_with(
    mut reader: impl BufRead,
    mut writer: impl Write,
    library: &SharedLibrary,
    options: Options,
) -> io::Result<()> {
    loop {
        let (response, method, ids) = match read_line(&mut reader)? {
            Line::End => return Ok(()),
            Line::TooLong => (
                Response::error(
                    None,
                    ApiError::new(
                        ErrorCode::TooLong,
                        format!("A request is at most {MAX_LINE_BYTES} bytes."),
                    ),
                ),
                "-",
                Vec::new(),
            ),
            Line::Text(line) if line.iter().all(u8::is_ascii_whitespace) => continue,
            Line::Text(line) => answer_line(&line, library, options),
        };
        let mut text = serde_json::to_string(&response).unwrap_or_else(|_| {
            r#"{"v":1,"error":{"code":"internal","message":"The answer could not be written."}}"#
                .to_owned()
        });
        text.push('\n');
        let outcome = response
            .error
            .as_ref()
            .map_or("ok", |err| err.code.as_str());
        crate::diagnostic!(
            "INFO",
            "api {method} [{}] {outcome}, {} bytes",
            ids.join(","),
            text.len()
        );
        writer.write_all(text.as_bytes())?;
        writer.flush()?;
    }
}
