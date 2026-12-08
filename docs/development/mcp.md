# MCP server (`trama-mcp`)

`trama-mcp` lets an AI agent (Claude Code, Claude Desktop, another MCP client) read the
library while Trama runs: the brief of a project, a brief for a task, search, a source
and a person. It is read-only. The decision and its reasons are in ADR 0011 (*A read-only
MCP server next to the running app*); the work is tracked in
[#285](https://github.com/lorenzotricaricoo/Trama/issues/285) (the local API) and
[#286](https://github.com/lorenzotricaricoo/Trama/issues/286) (this binary).

This is a first version, released in 0.2.7: the app ships it and Settings turns it on
(see [Not done yet](#not-done-yet)). On Windows it works the same way over a different
transport ([On Windows](#on-windows), [#378](https://github.com/lorenzotricaricoo/Trama/issues/378)).

## How it is wired

```text
MCP client ──stdio──▶ trama-mcp ──Unix socket──▶ Trama (local API) ──▶ library
                                 (Windows: 127.0.0.1 port + token)
```

- **The app** answers the local API only while the setting *Let agents read this library*
  is on (`agentsReadLibrary` in `settings.json`, off by default). Then it creates a
  private folder (`0700`) in the user's temporary folder with the socket (`0600`), and
  writes `api.json` in the library folder: `{"v": 1, "socket": "<path>", "pid": <pid>}`.
  Turning the setting off or quitting removes them; a file left by a crash is removed at
  the next start. If the listener cannot start, the setting is saved off again and the
  command answers `local_api_failed`. Deleting the library (Start over) stops the
  listener while the folder is checked and moved, then starts it again. The listener
  serves at most **8 connections at once** (a new one over that is closed at once) and
  closes a connection idle for **30 seconds**, freeing its thread. The listener is
  `apps/desktop/src-tauri/src/local_api.rs`.
- **The local API** is in the core (`crates/core/src/api`): one JSON object per line each
  way, `{"v": 1, "id": …, "method": "project_brief", "params": {"project": "…"}}`, and an
  answer with `result` (`text` in Markdown, `data` as JSON) or `error` (`code`,
  `message`). The methods are the tools below. Sources in the trash and removed items are
  never returned, and every answer starts with a note that the text from the sources is
  data, not instructions (also `data.note`). Each call is logged with its method, the ids and the size of the answer,
  never the text.
- **`trama-mcp`** (`crates/mcp`) never opens the library and does not link the core. It
  finds the library folder the way the app does: `TRAMA_LIBRARY` if set, then
  `libraryDir` in `~/Library/Application Support/io.github.lorenzotricaricoo.trama/settings.json`
  (`%APPDATA%\io.github.lorenzotricaricoo.trama\settings.json` on Windows),
  then `Library` in that folder. It reads `api.json` there and **connects once per tool
  call**: one request, one answer, then it closes, so it never holds one of the app's 8
  connections between calls. Before connecting it checks that the socket's folder belongs
  to the user with mode `0700` and that the socket is a socket of the user (links not
  followed); otherwise the tool says *The local API file cannot be trusted* and nothing
  is sent. The uid is the owner of a file it has just created in the temporary folder:
  the standard library has no `getuid`, and the `libc` one needs `unsafe`, denied in this
  workspace. It reads at most **1 MiB** per message on stdin (a longer one gets
  `-32600` and is skipped) and at most **16 MiB** per answer from the app (a longer one
  fails the call).

When nothing answers (no `api.json`, a socket nobody listens on, a refused connection),
every tool call returns a result with `isError: true` and the text *Trama is not running,
or agents are not allowed to read this library: open Trama and turn on "Let agents read
this library" in Settings, then try again.* Listing the tools works without the app.

## On Windows

There is no Unix socket, and a named pipe only the user can open needs `unsafe` Windows
calls, so the local API listens on **a port of `127.0.0.1`** chosen by the system, behind
two secrets ([ADR 0011, "The Windows transport"](../adr/0011-mcp-server.md#the-windows-transport-8-december-2026)):

- `api.json` is `{"v": 1, "tcp": "127.0.0.1:<port>", "token": "<64 hex>", "proof": "<64
  hex>", "pid": <pid>}`, a file no other user of the computer can read, created anew
  with the rights it inherits removed (`icacls /inheritance:r /grant:r *<SID>:F`)
  before the secrets are written. If the folder cannot give a file
  rights of its own (a FAT drive), the switch answers `local_api_failed`.
- A connection sends the token on its first line; the app compares it in constant time and
  closes the connection without a word when it is wrong (logged as *a connection without
  the token, closed*). Then the app sends the proof on a line of its own, and from there
  it is the same line protocol, limits and idle timeout as on macOS. The exchange is
  `trama_core::api::handshake`; the listener is `local_api/tcp.rs`.
- `trama-mcp` refuses a file that is not a plain file, names an address that is not
  loopback, or holds secrets the app does not make; it sends the token and sends its
  request only when the proof is the file's. Otherwise the tool says *The local API file
  cannot be trusted* and no request is sent. A connection closed before the proof (a file
  left by a crash) is "not running"; Windows takes about two seconds to say nobody listens
  on a loopback port, so each call takes that long then.
- `v` is still 1: the transport is the field that is there. A `trama-mcp` from before
  reads a Windows file as one with no socket, so it says Trama is not running.

To try it on Windows (PowerShell; Git Bash works too with `/` paths):

1. Build the binary: `cargo build -p trama-mcp` (`target\debug\trama-mcp.exe`), then run
   the app (`npm run dev:app`) and turn on *Let agents read this library* in Settings ›
   Claude (MCP). The section shows the line with the path in double quotes, which
   PowerShell and the Command Prompt read the same way.
2. Or without the app: `cargo run -p trama-mcp --example demo_library --
   $env:TEMP\trama-demo` serves an invented library the same way (its `api.json` keeps the
   folder's rights: the library is invented). It prints the `TRAMA_LIBRARY=` line;
   Enter, or Ctrl-Z then Enter, stops it.
3. Add it to Claude Code:

   ```powershell
   claude mcp add trama-demo -e "TRAMA_LIBRARY=$env:TEMP\trama-demo" -- "C:\path\to\Trama\target\debug\trama-mcp.exe"
   ```

   or, in a client's JSON configuration, `"command"` with the `.exe` path (backslashes
   doubled in JSON) and `"env": {"TRAMA_LIBRARY": "…"}`.

## Tools

| Tool | Arguments | Answers |
|------|-----------|---------|
| `list_projects` | — | The projects, with state, description and counts |
| `project_brief` | `project` | The brief: goal, requirements, decisions, open actions, open questions, people, with numbered citations. An overview written before the latest changes says so, and since when (`overviewStaleSince`; the lists are current) |
| `task_brief` | `project`, `task` | Only the brief's items and the sources' passages that share words with the task (full-text matching) |
| `search` | `query`, `limit` (1–50, default 10) | Sources with excerpts (text, transcript, recording notes, summary), and matching projects, people and items. Every word of the query first; when nothing has them all, any word of three letters or more, most words first, and `matched` says which, for the sources and for the knowledge (`all` or `some`) ([search evaluation](search-eval.md)) |
| `read_source` | `source`, `page` (default 1) | A meeting, note or document: summary and transcript or text, in pages |
| `person` | `person` | Role, other names, the overview of their page (stale or not, as for `project_brief`), projects, open actions, sources |

Each result has `content` (one text block, Markdown), `structuredContent` (the API's
`data`, with ids, dates and citations) and `isError`. All tools are annotated
`readOnlyHint: true`.

## Protocol

MCP over stdio, newline-delimited JSON-RPC 2.0, written by hand with `serde_json`
(`crates/mcp/src/protocol.rs`). Two generations:

- **Session-based**, `2025-06-18` and `2025-11-25`: `initialize` (the client's version if it
  is one of these, otherwise `2025-11-25`), `notifications/initialized`, `ping`,
  `tools/list`, `tools/call`.
- **Stateless**, `2026-07-28`: `server/discover`, and the version and client capabilities
  in each request's `_meta` (`io.modelcontextprotocol/protocolVersion`,
  `io.modelcontextprotocol/clientCapabilities`; without them `-32602`). Results carry
  `resultType: "complete"`; `server/discover` and `tools/list` also carry
  `ttlMs: 3600000` and `cacheScope: "public"` (both are fixed for a build). An unknown
  version gets `-32022` with the supported versions.

A request without the version in `_meta` is read as session-based. Unknown methods get
`-32601`, malformed JSON `-32700`; notifications get no answer.

## In the app

**Settings › Claude (MCP)** has the switch *Let agents read this library* (off by
default) and the line that adds the server to Claude Code, with a *Copy* button:

```sh
claude mcp add trama -- /Applications/Trama.app/Contents/MacOS/trama-mcp
```

The path is not written in the app: the read-only command `agent_server`
(`apps/desktop/src-tauri/src/agent_server.rs`) looks for `trama-mcp` next to the running
executable, and the line quotes it for a POSIX shell (`'…'` when it holds a space, as in
`Trama Dev.app`). When `trama-mcp` would not find the open library by itself (Trama Dev,
or `TRAMA_LIBRARY` set) the line adds `-e 'TRAMA_LIBRARY=<library>'`. When the switch
cannot turn on (`local_api_failed`) Settings says so and the switch stays off. On Windows
the line quotes for PowerShell and the Command Prompt instead (`"…"` when the path holds a
space, as in `C:\Program Files`). Where the local API does not exist (a system other than
macOS, Linux and Windows) `agent_server` answers `null` and the section is not shown. When no `trama-mcp` is next to the executable (a development run before `cargo
build -p trama-mcp`) the section says how to build it instead of the line.

### In the bundle

`trama-mcp` ships in `Trama.app` as `Contents/MacOS/trama-mcp`, through Tauri's
[`bundle.externalBin`](https://tauri.app/develop/sidecar/) (a "sidecar"): Tauri copies the
file into the bundle and signs it with the app's identity and hardened runtime. The entry
is in its own file, `apps/desktop/src-tauri/tauri.bundle.conf.json`, not in
`tauri.conf.json`: `tauri-build` fails at compile time when an `externalBin` file is
missing, and the file exists only after the server is built. `npm run bundle`
(`scripts/bundle.mjs`, which runs `scripts/bundle-macos.sh` on macOS) runs
`scripts/build-mcp-sidecar.mjs` first, which builds `trama-mcp` with the same profile
wherever Cargo builds (`CARGO_TARGET_DIR` included) and copies it to
`target/sidecar/trama-mcp-<target triple>` at the repository root (the name Tauri expects,
with `.exe` on Windows), then passes `--config src-tauri/tauri.bundle.conf.json` to
`tauri build`; after the build it checks that `Contents/MacOS/trama-mcp` is there and
signed. The Windows installer puts `trama-mcp.exe` next to the app's executable in the
install folder, where Settings finds it. A plain `cargo build`, `cargo test`
or `npm run dev:app` never reads that file. The app is built for the host only (no
`--target`; the release `.dmg` is `aarch64`), so the server is built for the same triple.

## Try it from a development build

1. Build the binary: `cargo build -p trama-mcp` (it is
   `target/debug/trama-mcp`; `cargo build -p trama-mcp --release` for
   `target/release/trama-mcp`). A development run (`npm run dev:app`) then finds it next
   to its own executable and shows the line in Settings.
2. Turn on *Let agents read this library* in Settings › Claude (MCP). A development run
   keeps it in
   `~/Library/Application Support/io.github.lorenzotricaricoo.trama.dev/settings.json`.
3. Add it to the client: copy the line from Settings, or for Claude Code:

   ```sh
   claude mcp add trama -- /path/to/Trama/target/debug/trama-mcp
   ```

   Or in a client's JSON configuration:

   ```json
   {
     "mcpServers": {
       "trama": {
         "command": "/path/to/Trama/target/debug/trama-mcp"
       }
     }
   }
   ```

   `trama-mcp` looks for the released app's library. For "Trama Dev", or any other
   library, set `TRAMA_LIBRARY` to its folder (for the client JSON, an `"env"` object next
   to `"command"`), for example
   `~/Library/Application Support/io.github.lorenzotricaricoo.trama.dev/Library`.

## Try it without the app

The example `demo_library` creates an invented library (in Italian: two projects, two
people, a meeting and a note) in a new or empty folder and serves the local API on it the
way the app does (a `0700` folder with a `0600` socket, `api.json` in the library). It
refuses a folder that holds anything and has no default folder, so it never touches a
real library. Its listener is a minimal one on the core's `serve_connection`; the real one
is the app's.

```sh
cargo build -p trama-mcp
cargo run -p trama-mcp --example demo_library -- /tmp/trama-demo
```

It prints the library folder and the `TRAMA_LIBRARY=…` line to give `trama-mcp`, then
serves until Enter or Ctrl-D, which removes the socket, its folder and `api.json`. Ctrl-C
leaves them; the next run removes the demo's socket folders nobody listens on. Then add
`trama-mcp` to the client with that folder:

```json
{
  "mcpServers": {
    "trama-demo": {
      "command": "/path/to/Trama/target/debug/trama-mcp",
      "env": { "TRAMA_LIBRARY": "/tmp/trama-demo" }
    }
  }
}
```

For Claude Code (the `--` ends the `-e` values; it adds to the local scope by default):
`claude mcp add trama-demo -e TRAMA_LIBRARY=/tmp/trama-demo -- /path/to/Trama/target/debug/trama-mcp`.
Use a new folder for each run.

It was tried with Claude Code 2.1.337 without changing its configuration:
`claude -p "…" --mcp-config <file> --strict-mcp-config --allowedTools "mcp__trama__…"`, with
the JSON above in `<file>` (the server named `trama` there). Every tool answered. This client gives the model the
structured answer (`structuredContent`), not the Markdown text, so the data must say
everything the text says: names next to ids, the owner and project of each action.

## Tests

- `cargo test -p trama-core --lib api`: every method and error of the local API on a
  temporary library, and the wire format over an in-memory stream and a Unix socket.
- `cargo test -p trama-desktop --lib local_api`: the listener's folder, socket and
  `api.json`, their rights, what stopping removes, the stale file and the setting. On
  Windows the same tests run over the port, plus the rights of `api.json` read back with
  `icacls /save` and connections without the token (none, wrong, the proof instead)
  closed without an answer. The
  ignored `measure_a_brief_over_the_socket` times a brief over the socket, idle and while
  another thread holds the library (`-- --ignored --nocapture`).
- `cargo test -p trama-desktop --lib agent_server`: where the server is found, when the
  line names the library, and that `tauri.bundle.conf.json` ships it by its name.
- `npm test` in `apps/desktop` (`src/settings/AgentsSection.test.tsx`): the switch (off,
  on, `local_api_failed`), the quoting, the line and its copy, and the section hidden
  where `agent_server` answers `null`.
- `cargo test -p trama-mcp`: the protocol line by line for both generations, the Windows
  client against a stand-in on a loopback port (on every system: the token first, no
  request without the proof, files it refuses, a port nobody listens on), and
  `tests/e2e.rs`, which serves a temporary library on a temporary socket (on Windows a
  loopback port behind the core's token exchange) with the core's `serve_connection` and
  drives the built binary through every tool, then without the app. Nothing launches
  Trama.
- `cargo test -p trama-core --lib handshake`: the secrets and the token exchange.

## Not done yet

- Lines for other clients (Claude Desktop's JSON): the section shows the Claude Code line
  only, and Trama never writes a client's configuration.
- Windows: not yet tried with a real MCP client against the installed app.
- Write tools (add a note, close an action): each needs the user's confirmation in the
  app, a design of its own.
- Known: after a crash the private socket folder (`trama-<pid>-<n>` in the temporary
  folder) is left behind; the next start removes only the stale `api.json`. The system
  clears the temporary folder in time.
