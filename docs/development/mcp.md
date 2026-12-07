# MCP server (`trama-mcp`)

`trama-mcp` lets an AI agent (Claude Code, Claude Desktop, another MCP client) read the
library while Trama runs: the brief of a project, a brief for a task, search, a source
and a person. It is read-only. The decision and its reasons are in ADR 0011 (*A read-only
MCP server next to the running app*); the work is tracked in
[#285](https://github.com/lorenzotricaricoo/Trama/issues/285) (the local API) and
[#286](https://github.com/lorenzotricaricoo/Trama/issues/286) (this binary).

This is a prototype: it works end to end from a development build, but the app does not
ship it yet (see [Not done yet](#not-done-yet)).

## How it is wired

```text
MCP client ──stdio──▶ trama-mcp ──Unix socket──▶ Trama (local API) ──▶ library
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
  `libraryDir` in `~/Library/Application Support/io.github.lorenzotricaricoo.trama/settings.json`,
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

## Tools

| Tool | Arguments | Answers |
|------|-----------|---------|
| `list_projects` | — | The projects, with state, description and counts |
| `project_brief` | `project` | The brief: goal, requirements, decisions, open actions, open questions, people, with numbered citations |
| `task_brief` | `project`, `task` | Only the brief's items and the sources' passages that share words with the task (full-text matching) |
| `search` | `query`, `limit` (1–50, default 10) | Sources with excerpts, and matching projects, people and items |
| `read_source` | `source`, `page` (default 1) | A meeting, note or document: summary and transcript or text, in pages |
| `person` | `person` | Role, other names, projects, open actions, sources |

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

## Try it from a development build

1. Build the binary: `cargo build -p trama-mcp` (it is
   `target/debug/trama-mcp`; `cargo build -p trama-mcp --release` for
   `target/release/trama-mcp`).
2. Turn the setting on. There is no toggle in Settings yet: with Trama closed, add
   `"agentsReadLibrary": true` to the app's `settings.json`, then open Trama. A
   development run (`npm run dev:app`) uses
   `~/Library/Application Support/io.github.lorenzotricaricoo.trama.dev/settings.json`.
3. Add it to the client. For Claude Code:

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

With `--eval` the example serves instead the library of the search evaluation (the 26
synthetic sources of `evals/curator/data` and the knowledge of their truth), and
`--search every|any` picks the form of `search`; see "An agent in front of the tools" in
[search-eval.md](search-eval.md).

It was tried with Claude Code 2.1.337 without changing its configuration:
`claude -p "…" --mcp-config <file> --strict-mcp-config --allowedTools "mcp__trama__…"`, with
the JSON above in `<file>` (the server named `trama` there). Every tool answered. This client gives the model the
structured answer (`structuredContent`), not the Markdown text, so the data must say
everything the text says: names next to ids, the owner and project of each action.

## Tests

- `cargo test -p trama-core --lib api`: every method and error of the local API on a
  temporary library, and the wire format over an in-memory stream and a Unix socket.
- `cargo test -p trama-desktop --lib local_api`: the listener's folder, socket and
  `api.json`, their rights, what stopping removes, the stale file and the setting. The
  ignored `measure_a_brief_over_the_socket` times a brief over the socket, idle and while
  another thread holds the library (`-- --ignored --nocapture`).
- `cargo test -p trama-mcp`: the protocol line by line for both generations, and
  `tests/e2e.rs`, which serves a temporary library on a temporary socket with the core's
  `serve_connection` and drives the built binary through every tool, then without the
  app. Nothing launches Trama.

## Not done yet

- The toggle *Let agents read this library* in Settings, and the line that adds
  `trama-mcp` to a client.
- Shipping `trama-mcp` inside `Trama.app` (the bundle script and `tauri.conf.json` are
  unchanged).
- Windows: the local API there will be a named pipe; on Windows `trama-mcp` always says
  Trama is not running.
- Write tools (add a note, close an action): each needs the user's confirmation in the
  app, a design of its own.
- Known: after a crash the private socket folder (`trama-<pid>-<n>` in the temporary
  folder) is left behind; the next start removes only the stale `api.json`. The system
  clears the temporary folder in time.
