# 0011. A read-only MCP server next to the running app

- **Status:** Accepted
- **Date:** 2026-12-06

## Context

The [vision](../vision.md#ai-agents) says what an AI agent gets from Trama: the **project
brief** (goal, requirements, decisions with date and reason, open actions, open questions,
people, glossary, each with links to sources), a **task brief** with only what a task
needs, and **search and read** on the sources for the exact detail. Phase 3 starts here:
the knowledge the curator built in phase 2 is used from outside the app before a chat is
built inside it.

[ADR 0007](0007-tech-stack.md) already fixed the shape: the MCP server and the CLI are
"separate binaries that talk to the running core through a local API (Unix socket on
macOS, named pipe on Windows). They never open the database", which is
[principle A2](../principles.md#a2--one-owner-of-the-data). None of it exists yet. The
audit in [#256](https://github.com/lorenzotricaricoo/Trama/issues/256#issuecomment-7465400022)
found what the code has today:

- `Library::open` takes an exclusive lock on the library folder, runs migrations and
  recovers jobs. A second process gets `StorageError::Locked`, and there is no read-only
  way to open a library. The app holds the only `Library`.
- The read models an agent needs exist in the core (`knowledge::views`): the project page with its
  items and citations, the person page, the knowledge of a source, the lists of projects
  and people. Full-text search (FTS5) covers transcripts, notes and the names and texts of
  knowledge. There are no vectors.
- The project brief exists, but it is composed in the frontend
  (`apps/desktop/src/knowledge/brief.ts`), so only the UI can produce it.
- The core is blocking (threads, no async runtime) and has no JSON-RPC, socket or MCP
  code. No MCP crate is in `Cargo.lock`.

The Model Context Protocol changed shape while this was planned. The versions clients use
today (`2025-06-18`, `2025-11-25`) open a session with `initialize`; the newest one
(`2026-07-28`) is stateless: the server answers `server/discover` and every request
carries its protocol version.

What an agent reads is the content of the user's meetings. It leaves the machine as soon
as the agent's model is remote, so the user must have asked for it.

## Decision

### Shape

- A separate binary, **`trama-mcp`**, in a new crate `crates/mcp`. An MCP client (Claude
  Code, Claude Desktop, another agent) starts it and speaks MCP with it over **stdio**.
- `trama-mcp` holds no data and never opens the database. Each tool call becomes one
  request to the **local API** of the running app, over a Unix socket. On Windows the same
  API will use a named pipe, when Windows ships.
- **The app must be running.** If it is not, every tool answers with a plain error that
  says so ("Trama is not running: open it and try again"). `trama-mcp` does not start the
  app and does not open the library on its own. A headless owner of the library is a later
  decision (see the alternatives).
- Version 1 is **read-only**. No tool creates, changes or deletes anything.

### The local API

- The rules live in the core, in a module `api` with no transport in it: a `Request` and a
  `Response` type (serde) and one function that answers a request from a `&Library`. It is
  tested without a socket.
- The shell owns the listener: a thread accepts connections on the socket and answers
  each request with the app's `Library`, under the same mutex the UI commands use.
  Requests are short reads. How long a call waits while a job (transcription, the
  curator) is running is one of the things measured before this is accepted.
- The wire format is one JSON object per line in each direction, with a version number
  (`"v": 1`) in every request. An unknown version or method gets an error, never a guess.
- **Where the socket is.** A Unix socket path is limited to 104 bytes on macOS, and the
  default library path with a file name after it is longer. The app creates the socket in
  a short private folder and writes its path in `api.json` inside the library folder.
  `trama-mcp` finds the library folder the way the app does (`TRAMA_LIBRARY`, the
  settings, the default), reads `api.json` and connects. A file left behind by a crash
  points to a socket nobody answers: that is the "not running" error.
- **Who can connect.** The socket and its folder are readable and writable by the user
  only (`0600`, `0700`). The API never listens on TCP, not even on localhost.
- **Which socket `trama-mcp` trusts.** `api.json` can outlive the app (a crash) or sit in
  a folder someone else can write. Before it sends anything, `trama-mcp` checks that the
  socket's folder is the user's with mode `0700` and that the socket is a socket of the
  user; otherwise it answers with an error and sends nothing.
- **Bounds.** A request line is at most 64 KB; the app serves a few connections at once
  and closes an idle one.

### The tools

All read-only, all answering with Markdown text for the model and the same content as
structured data (ids, dates, citations) for clients that read it.

| Tool | Answers |
|------|---------|
| `list_projects` | The projects with their state and a one-line description, to choose from |
| `project_brief` | The brief of one project: goal, requirements, decisions with their date, open actions with owner and due date, open questions, people, each with its citations |
| `task_brief` | For a project and a task described in words, only the items and passages that match |
| `search` | Full-text search on sources and knowledge, with excerpts and where they come from |
| `read_source` | One source: its summary and its transcript or text, in pages of a bounded size |
| `person` | What is known about a person: role, projects, open actions |

- A citation names the source, its date and, for a meeting, the minute. It carries the
  source id, so the agent can call `read_source` for the exact words.
- `task_brief` starts with full-text matching on the project's items and sources. Whether
  that is enough is measured on a question set before anything else is added; vectors
  ([ADR 0007](0007-tech-stack.md)) are a later step, decided on those numbers.
- The brief does not yet have what the data model does not record: the **reason** of a
  decision as its own field, and a **glossary**. They are listed as missing, not invented.

### The brief is built in the core

The rules of the project brief (what goes in, in which order, what is left out, how a
citation is numbered) move from the frontend to the core
([principle A1](../principles.md#a1--the-core-is-independent-of-the-ui)). The core returns
the brief as data; the app and `trama-mcp` each render it. The "Copy brief" action of the
app keeps giving the same text.

### What an agent may read

- **Off by default.** A setting, *Let agents read this library*, turns the local API on.
  With it off the app creates no socket and no `api.json`.
- Sources in the trash and items the user removed are never returned.
- Items the curator recorded with less confidence are returned with that label, as the
  pages show them ([ADR 0010](0010-curator-asks-only-about-people-and-projects.md)).
- Every answer that carries text from a source says that the text is data, not
  instructions, as the curator's prompts already do for the same text. The note comes
  before the text, and is in the structured answer too.
- Each call is logged with the tool, the ids and the size of the answer, never the text.

### Protocol

- JSON-RPC is written by hand with `serde_json`, already a dependency: no MCP SDK. The
  server needs four methods and no async runtime, and the Rust SDK would bring one in.
- `trama-mcp` speaks both generations of the protocol: `initialize` for the clients of
  today, `server/discover` and the per-request version for `2026-07-28`. A version it does
  not know gets the protocol's own error.
- The binary ships inside the `.app` bundle. Settings shows the line to add it to a
  client.

## Consequences

- An agent gets Trama's knowledge only while the app is open. For a desktop app that sits
  in the menu bar this is the usual case, and the error says what to do otherwise.
- The app gains a listener and a setting. With the setting off nothing new runs.
- Reads from agents wait on the same lock as the UI. This has to be measured: if an agent
  that calls in a loop makes the interface slow, the API gets its own read connection
  inside the app's process, which keeps one owner of the data.
- Moving the brief to the core changes working frontend code; the existing tests of the
  brief move with it.
- The local API is the one the CLI of ADR 0007 will use too.
- Two protocol generations are two code paths to test. The older one is removed when the
  clients in use have moved on.
- Nothing here needs a model or a download: the first version can be built and measured
  with what the library already has.

Before this is accepted, three things are checked on a prototype and recorded here: the
socket path and its permissions on a real install, a real MCP client reading a brief end
to end, and the time a tool call takes while the app is busy.

### Measured on the prototype (6 December 2026)

The prototype is in three draft pull requests: the brief in the core
([#296](https://github.com/lorenzotricaricoo/Trama/pull/296)), the local API
([#304](https://github.com/lorenzotricaricoo/Trama/pull/304)) and `trama-mcp`
([#305](https://github.com/lorenzotricaricoo/Trama/pull/305)). Everything below comes from
their tests on one Mac; the app was not run.

- **Socket path and permissions.** The socket is `<TMPDIR>trama-<pid>-<n>/api.sock`. On
  macOS `$TMPDIR` is per user and 49 bytes long, so the path is about 71 bytes and at most
  77, under the limit of 103. If `$TMPDIR` were too long the folder goes in `/tmp`. The
  folder is `0700`, the socket and `api.json` are `0600`, and all three are removed when
  the setting is turned off or the app quits. **Not checked:** an installed, signed app.
- **Time of a tool call.** `project_brief` on a project with 20 items, 50 calls through
  the socket: 1.08 ms median, 4.49 ms the slowest, with nothing else running. Sent 10 ms
  into a 200 ms hold of the library by another thread: 203 ms. So a call waits for
  whatever holds the library and adds about a millisecond. **Not checked:** how long the
  transcription and the curator hold the library in the running app, which is what
  decides whether the API needs its own read connection.
- **A real MCP client.** Checked once without the app, on 7 December. An example in #305
  fills a library with invented data and serves the local API on it with the core's own
  code. Claude Code 2.1.337 (`claude -p`, model Claude Haiku 5.5, session-based protocol)
  started `trama-mcp`, listed the six tools and called `list_projects`, `project_brief`,
  `search`, `read_source` and `person`; its answer matched the data. Two things came out
  of it. This client gives the model the structured answer, not the Markdown, so the
  structured answer has to stand on its own. And in `person` the open actions had no
  owner and no project in the structured answer, which the model read as a doubt: fixed
  in #305. An end-to-end test also speaks both generations of the protocol to the built
  binary. **Not checked:** the app's own listener with the setting on, Claude Desktop,
  and a client of the stateless generation.
- **Is full-text search enough for `task_brief`?** Measured on 39 questions over the 26
  synthetic sources ([#300](https://github.com/lorenzotricaricoo/Trama/pull/300)). Of the
  33 that have an answer, the search finds what the answer needs in its first 10 results
  for 5% when the question is typed as it is, 19% with all its content words, 79% with any
  of them (87% following the links the data already has), and then 83% of what comes back
  is noise. Word forms ("punti", "punto"), paraphrases and a question in another language
  are what it misses. The core's search had no "any word" mode: a draft adds one
  ([#314](https://github.com/lorenzotricaricoo/Trama/pull/314)), ranked by FTS5 `bm25`
  with stop words left out. On the same questions it finds 82% in the first 10 results
  and 70% in the first 5, and 83% of what comes back is still noise: one query instead of
  one per word, not more found. The set is synthetic and the stop words were chosen after
  reading it. An MCP client writes its own key words, so two models (Claude Haiku 5.5
  and Claude Sonnet 5.5, one run each) wrote up to three queries per question without
  seeing the sources: the first query finds 85% and 84% in the first 10 results, all
  the queries together 86% and 92%, at about 22 results to read per question, more
  than 80% of them noise. What no form finds is mostly who owns an action and what
  role a person has: neither is in what the index holds, and they are questions for
  `person` and `project_brief`, not for `search`. A second round, in which the agent
  reads the results and searches again, and whether a model answers right from what it
  reads, were then measured with an agent in front of the tools
  ([#326](https://github.com/lorenzotricaricoo/Trama/pull/326)), one run each on
  7 December 2026, the answers judged by Claude Sonnet 5.5 where a check without a model
  could not decide. With the `search` of the prototype, which asks for every word of the
  query, Haiku answers 38 of the 39 questions right and Sonnet 36 of 38 (one timed
  out); with any word Haiku answers 35. The agent searches more than once with its own
  words (83 searches for 39 questions) and reads 96% of what the answers need; on the 6
  questions with no answer every run says it does not know. The questions about who
  owns an action are answered right, through the action or through `person`. With one
  run each, 38 against 35 is within what a second run could reverse: the numbers give
  no reason to change the form of `search`, or to put owner and role in the index, now.
  The library is synthetic and holds the knowledge as the truth words it, not as the
  curator would: the numbers do not decide whether `task_brief` needs vectors on a real
  library.

A security review of the prototype (in #304) found two things to fix before the setting
is turned on, both fixed there: `api.json` in the library folder made "Delete the library"
fail, and `trama-mcp` trusted any socket the file named.

Still open in the prototype: the toggle in Settings (the setting exists, off, with its
command), the binary inside the `.app` bundle, the named pipe on Windows.

### The Windows transport (8 December 2026)

On Windows the local API is **a TCP port on `127.0.0.1` with a token**, not the named pipe
that [ADR 0007](0007-tech-stack.md) names and the decision above expects, and not the
"never on TCP" of *Who can connect*, which still holds on macOS and Linux
([#378](https://github.com/lorenzotricaricoo/Trama/issues/378)). Everything else is the
same: off by default, the same requests and answers (`serve_connection`), the 64 KB line,
8 connections at once, 30 seconds of idle, `api.json` in the library folder removed when
the listener stops and at the next start after a crash, and the listener stopped while
*Delete the library* works on the folder.

**Why not the named pipe.** A pipe only the user can open needs a security descriptor
passed to `CreateNamedPipeW` (with `PIPE_REJECT_REMOTE_CLIENTS`), the handles wrapped into
the standard library's types, and on the client the pipe's owner read with
`GetSecurityInfo`: tens of lines of foreign calls, all `unsafe`, which the workspace
denies except for a handful of justified lines. Nothing maintained in the tree does it for
blocking threads: `windows` and `windows-sys` are bindings (every call still `unsafe`),
`interprocess` is not in the tree, and Tokio's named pipes need its runtime and still take
the security attributes through an `unsafe` function. The port needs only the standard
library.

**Who can connect.**

- The app listens on `127.0.0.1` with a port the system chooses, never on another address:
  no other computer can reach it. It also checks that each connection comes from the
  loopback address.
- Any program of any user of the computer can open a connection to the port, so the port
  alone admits no one. At each start the app makes two secrets of 256 random bits from
  the system's random source (`getrandom`): the **token** and the **proof**, written in
  `api.json` as `{"v": 1, "tcp": "127.0.0.1:<port>", "token": …, "proof": …, "pid": …}`.
  A connection must send the token as its first line; the app compares it in a time that
  does not depend on where it differs and, when it is wrong, too long or missing within
  the idle time, closes the connection without a word. Only then does the app answer with
  the proof, and only then does it read requests. The secrets travel in clear over the
  loopback interface, which only the computer's own programs see; another account cannot
  bind the same address and port while Trama's listener holds them (Windows' rules for
  shared ports), so it cannot sit between the two.
- No other user of the computer can read `api.json`: the app creates it anew and empty
  (a file left there is removed, never reused), removes the rights it inherits from the
  folder and gives the user full control
  (`icacls /inheritance:r /grant:r *<the user's SID>:F`, the system's own tool by its
  full path, the SID from `whoami /user`), and only then writes the secrets into it. In
  an ordinary folder the user's rule is then the only one, `D:PAI(A;;FA;;;<SID>)`. In a
  folder that passes no rights on, Windows gives a new file the rights of the program
  that made it, which also name the system and the administrators or the user's own
  session: those rules stay. A test reads the rights back (`icacls /save`) and accepts
  nothing inherited and no one else.
  Where a file cannot have rights of its own (a FAT drive, some network shares) this
  fails and the setting stays off: the API does not start with secrets others could read.
  Administrators and the system can read any file of the user; on macOS root can open the
  socket too. A process of the same user can read `api.json`, as on macOS it can open the
  socket: the API protects the library from other users and other computers, not from
  the user's own programs.

**How `trama-mcp` knows it is Trama.** It reads `api.json` from the library folder it
finds as on macOS. It refuses (*cannot be trusted*, no request sent) a file that is not a
plain file, an address that is not a loopback one, or secrets that are not 64 hexadecimal
digits or are the same. It connects, sends the token, and sends its request only after
the app answers with the proof of the file, compared in constant time. A program that took
the port after Trama quit cannot give the proof, because it cannot read the file; it only
learns a token that no running Trama accepts, since every start makes new ones. A
connection closed before the proof (a file left by a crash, an earlier run) answers "not
running". Windows connects to a port of `127.0.0.1` that nobody listens on only after
about two seconds, so after a crash each call takes that long to say Trama is not running.

**`v` stays 1.** It is the version of the requests, which have not changed. The transport
is said by which field is there, `socket` or `tcp`: a client that knows only the socket
(every `trama-mcp` before this one) finds no `socket` in a Windows file and answers "not
running" without connecting, and the Windows client answers the same for a Unix file. A
test checks both.

**Keeping the computer awake.** In the same change, Windows does not idle-sleep while
Trama records or a meeting is transcribed or summarized: a thread of the app holds
`SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED)` and gives it back when
nothing needs it (one `unsafe` call, documented). It is a thread, not a process, so
it ends with the app, crash included; on macOS `caffeinate -w` is unchanged.

## Alternatives considered

- **`trama-mcp` opens the database read-only** (SQLite in WAL mode allows it): works with
  the app closed and needs no API. It breaks A2: a second process reads tables whose
  shape belongs to the core's migrations, and every schema change has to keep an older
  binary in mind. The lock in `Library::open` exists to prevent exactly this.
- **A headless owner**: `trama-mcp` opens the library itself when the app is not running.
  It would run migrations and job recovery in a process the user did not start, and the
  app would then find the library locked. A background service that owns the library for
  both would solve it, and is a much larger change than phase 3 needs first.
- **An HTTP MCP server inside the app**: no second binary, but a listening port on
  localhost that any local program and any web page that guesses it can try, and clients
  that still expect stdio would need a bridge anyway.
- **The Rust MCP SDK**: less protocol code to write, in exchange for an async runtime in
  a workspace that has none and a dependency that tracks a protocol still changing.
- **Write tools in the first version** (add a note, close an action): useful, but every
  write from outside needs the user's confirmation in the app, which is a design of its
  own. Reading comes first.
- **Vectors before the first version**: the embedding model is a download and a choice of
  provider ([ADR 0003](0003-hybrid-ai-providers.md)). Full-text search is measured first.
