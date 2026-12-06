//! `trama-mcp` (ADR 0011): a read-only MCP server that an agent's client starts. It holds
//! no data and never opens the library: each tool call becomes one request to the local
//! API of the running Trama app, which it finds through `api.json` in the library folder.

pub mod client;
pub mod library;
pub mod protocol;
pub mod tools;

use std::io::{self, BufRead, Write};

use client::Backend;
use protocol::Server;

/// Answers the messages of `input`, one per line, on `output`, until `input` ends.
pub fn serve(input: impl BufRead, mut output: impl Write, backend: impl Backend) -> io::Result<()> {
    let server = Server::new(backend);
    for line in input.split(b'\n') {
        let line = line?;
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        if let Some(answer) = server.answer_line(&line) {
            let mut text = answer.to_string();
            text.push('\n');
            output.write_all(text.as_bytes())?;
            output.flush()?;
        }
    }
    Ok(())
}
