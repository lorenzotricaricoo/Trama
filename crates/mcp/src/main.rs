//! `trama-mcp`: MCP over stdio for the running Trama app. See `docs/development/mcp.md`.

use std::process::ExitCode;

fn main() -> ExitCode {
    let app = trama_mcp::client::App::new(trama_mcp::library::from_env());
    let stdin = std::io::stdin().lock();
    let stdout = std::io::stdout().lock();
    match trama_mcp::serve(stdin, stdout, app) {
        Ok(()) => ExitCode::SUCCESS,
        // The client went away: nothing left to answer.
        Err(_) => ExitCode::FAILURE,
    }
}
