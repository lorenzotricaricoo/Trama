//! `trama-mcp` (ADR 0011): a read-only MCP server that an agent's client starts. It holds
//! no data and never opens the library: each tool call becomes one request to the local
//! API of the running Trama app, which it finds through `api.json` in the library folder.

pub mod client;
pub mod library;
pub mod protocol;
pub mod tools;

use std::io::{self, BufRead, Read, Write};

use client::Backend;
use protocol::Server;

/// The longest message read on stdin: 1 MiB. A tool call is a few hundred bytes.
pub const MAX_MESSAGE: usize = 1 << 20;

/// One line read with [`read_line`].
#[derive(Debug, PartialEq)]
pub enum Line {
    /// A line, without its `\n`.
    Text(Vec<u8>),
    /// A line longer than the limit: it was read to its end and dropped.
    TooLong,
    /// The input ended.
    End,
}

/// Reads one line of `input`, keeping at most `max` bytes of it: a longer line is read
/// to its end (so the next one starts clean) and given as [`Line::TooLong`].
pub fn read_line(input: &mut impl BufRead, max: usize) -> io::Result<Line> {
    let mut line = Vec::new();
    let limit = u64::try_from(max).unwrap_or(u64::MAX).saturating_add(1);
    input.by_ref().take(limit).read_until(b'\n', &mut line)?;
    if line.is_empty() {
        return Ok(Line::End);
    }
    if line.last() == Some(&b'\n') {
        line.pop();
        return Ok(Line::Text(line));
    }
    if line.len() <= max {
        // The last line, without a `\n`.
        return Ok(Line::Text(line));
    }
    // Over the limit: drop the rest of the line without keeping it.
    loop {
        let buffer = input.fill_buf()?;
        if buffer.is_empty() {
            break;
        }
        match buffer.iter().position(|&byte| byte == b'\n') {
            Some(end) => {
                input.consume(end + 1);
                break;
            }
            None => {
                let all = buffer.len();
                input.consume(all);
            }
        }
    }
    Ok(Line::TooLong)
}

/// Answers the messages of `input`, one per line, on `output`, until `input` ends. A
/// message longer than [`MAX_MESSAGE`] gets an "Invalid Request" error.
pub fn serve(
    mut input: impl BufRead,
    mut output: impl Write,
    backend: impl Backend,
) -> io::Result<()> {
    let server = Server::new(backend);
    loop {
        let answer = match read_line(&mut input, MAX_MESSAGE)? {
            Line::End => return Ok(()),
            Line::TooLong => Some(protocol::too_long()),
            Line::Text(line) if line.iter().all(u8::is_ascii_whitespace) => None,
            Line::Text(line) => server.answer_line(&line),
        };
        if let Some(answer) = answer {
            let mut text = answer.to_string();
            text.push('\n');
            output.write_all(text.as_bytes())?;
            output.flush()?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_over_the_limit_is_dropped_and_the_next_one_read() {
        let mut input = io::Cursor::new(b"abc\nabcdefgh\nxy\nlast".to_vec());
        let mut input = io::BufReader::with_capacity(2, &mut input);
        assert_eq!(
            read_line(&mut input, 4).unwrap(),
            Line::Text(b"abc".to_vec())
        );
        assert_eq!(read_line(&mut input, 4).unwrap(), Line::TooLong);
        assert_eq!(
            read_line(&mut input, 4).unwrap(),
            Line::Text(b"xy".to_vec())
        );
        assert_eq!(
            read_line(&mut input, 4).unwrap(),
            Line::Text(b"last".to_vec())
        );
        assert_eq!(read_line(&mut input, 4).unwrap(), Line::End);
        // Exactly at the limit is kept.
        let mut input = io::Cursor::new(b"abcd\n".to_vec());
        assert_eq!(
            read_line(&mut input, 4).unwrap(),
            Line::Text(b"abcd".to_vec())
        );
    }

    #[test]
    fn a_message_over_the_limit_gets_an_error_and_the_server_goes_on() {
        struct Nobody;
        impl Backend for Nobody {
            fn call(&self, _: &str, _: serde_json::Value) -> client::Answer {
                client::Answer::Unavailable
            }
        }
        let mut input = vec![b'x'; MAX_MESSAGE + 1];
        input.extend_from_slice(b"\n{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}\n");
        let mut output = Vec::new();
        serve(input.as_slice(), &mut output, Nobody).unwrap();
        let lines: Vec<serde_json::Value> = output
            .split(|&byte| byte == b'\n')
            .filter(|line| !line.is_empty())
            .map(|line| serde_json::from_slice(line).unwrap())
            .collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["error"]["code"], protocol::code::INVALID_REQUEST);
        assert_eq!(lines[0]["id"], serde_json::Value::Null);
        assert_eq!(lines[1]["id"], 2);
        assert!(lines[1]["result"].is_object());
    }
}
