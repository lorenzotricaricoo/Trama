<p align="center">
  <img src="apps/desktop/src-tauri/icons/128x128@2x.png" alt="Trama icon" width="128" height="128" />
</p>

<h1 align="center">Trama</h1>

<p align="center">
  <a href="https://github.com/lorenzotricaricoo/Trama/actions/workflows/ci.yml"><img src="https://github.com/lorenzotricaricoo/Trama/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/lorenzotricaricoo/Trama?style=flat" alt="License: MIT" /></a>
  <img src="https://img.shields.io/badge/platform-macOS%2014.2%2B%20%C2%B7%20Windows%2010%20and%2011-lightgrey?style=flat" alt="Platform: macOS 14.2+ on Apple silicon, Windows 10 and 11 on x64" />
  <a href="https://github.com/lorenzotricaricoo/Trama/releases"><img src="https://img.shields.io/github/v/release/lorenzotricaricoo/Trama?style=flat&include_prereleases&sort=semver" alt="Latest release" /></a>
  <a href="https://github.com/lorenzotricaricoo/Trama/releases"><img src="https://img.shields.io/github/downloads/lorenzotricaricoo/Trama/total?style=flat&color=blue" alt="Downloads" /></a>
</p>

<p align="center">
  Record and transcribe your meetings, keep your notes, and let Trama<br/>
  keep your projects and people up to date: on your computer, with your own AI provider.
</p>

<p align="center">
  <a href="https://github.com/lorenzotricaricoo/Trama/releases/latest">Download</a> &middot;
  <a href="#install">Install</a> &middot;
  <a href="CHANGELOG.md">Changelog</a> &middot;
  <a href="docs/vision.md">Vision</a> &middot;
  <a href="#documentation">Documentation</a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/meeting-dark.png" />
    <img src="docs/assets/readme/meeting-light.png" alt="A meeting in Trama: the summary with key points tied to the moment they were said, and the transcript" width="900" />
  </picture>
</p>

---

Trama records your meetings on two aligned tracks, your microphone and the other
participants, transcribes them **locally**, and writes a title and a summary with key
points you can jump to. Notes live next to the meetings, and one search finds a word
said in a call or written in a note. Since 0.2.0 a **curator** reads every meeting and
note and keeps pages for your projects and people, with the decisions, actions,
requirements and open questions found in them, each citing where it was said. It is the
second step towards a **second brain that organizes itself** ([vision](docs/vision.md)).

## Features

- **Projects and people, kept by the curator**: after each meeting or note, Trama finds
  the projects and the people, and opens, updates and closes decisions, actions (with
  owner and due date), requirements and open questions. Each project and person has a
  page written from your sources, where every statement cites the meeting or note it
  comes from.
- **The last word is yours**: the curator asks only about projects and people, in the
  doubts queue, with the evidence and its proposal; the rest it records with how sure
  it is. Every change is in the page's history and can be undone; you can close an
  action by hand or write a note to the curator, and later runs respect it.
- **Meeting recording**: microphone and system audio on two aligned tracks, with a
  small recording window for the timer, the levels and notes taken during the call.
- **Local transcription**: both tracks become one timeline, in the background; the audio
  never leaves your computer.
- **Summaries with your AI provider**: title, summary and key points tied to the moment
  they were said, editable. Any OpenAI-compatible provider, local servers included; keys
  stay in the macOS Keychain or in the Windows Credential Manager.
- **Search everything**: full-text search across transcripts, summaries, notes, projects,
  people and items; a result opens the meeting at the minute something was said. ⌘K
  searches too.
- **Ask** (since 0.2.8): a question about your meetings, notes and documents, answered
  in short sentences, each with the numbered sources it was said in; a number opens the
  meeting at the minute, or the note or document at the passage. What the model wrote
  without a source is left out, and the answer says how much. Conversations are kept.
- **Notes in Markdown**, saved as you type; import existing `.md` and `.txt` files by
  dropping them on the window.
- **Documents** (since 0.2.8): drop a Word file or a PDF on the window and it becomes a
  document the curator reads like a meeting or a note. Trama keeps a copy of the file and
  opens it, a citation says the page of a PDF, and on Windows the scanned pages of a PDF
  are read by the system's text recognition.
- **Claude can read it** (since 0.2.7, a first version): with a switch in Settings, Claude
  Code, Claude Desktop or another MCP client reads a project's brief, searches your
  sources and reads a meeting or a person's page while Trama is open. It only reads, on
  your computer, never over the network ([MCP server](docs/development/mcp.md)).
- **Always at hand**: Trama's icon in the menu bar, or in the notification area on
  Windows, opens a small panel to record, write a note and see what is being processed;
  a global shortcut (⌥⌘R on the Mac) starts and stops a recording from any app, and
  recording goes on with the window closed.
- **Yours to keep**: audio retention you choose, data in a folder on your computer, a
  verified backup every day that you can restore from Settings, a meeting, a note, a page
  or the whole library saved as Markdown files, an interface in English and Italian, light
  and dark, with the accent colour you like.

<table>
  <tr>
    <td width="50%">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/project-dark.png" />
        <img src="docs/assets/readme/project-light.png" alt="A project page: the overview with citations, the decisions, actions, requirements and open questions, and the people" />
      </picture>
      <p align="center"><sub>A project page, written from the sources, every statement cited</sub></p>
    </td>
    <td width="50%">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/doubts-dark.png" />
        <img src="docs/assets/readme/doubts-light.png" alt="The doubts queue: a question from the curator with the quotes it is based on and its proposal" />
      </picture>
      <p align="center"><sub>Doubts: the curator asks, with the evidence, when it is not sure</sub></p>
    </td>
  </tr>
  <tr>
    <td width="50%">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/home-dark.png" />
        <img src="docs/assets/readme/home-light.png" alt="Home: pending doubts, active projects, the latest meetings and the curator's recent changes" />
      </picture>
      <p align="center"><sub>Home: latest meetings, doubts, projects and recent changes</sub></p>
    </td>
    <td width="50%">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/search-dark.png" />
        <img src="docs/assets/readme/search-light.png" alt="Search: a phrase found in two meetings and a note, with the minute it was said" />
      </picture>
      <p align="center"><sub>Search: a phrase found in meetings and notes, with the minute it was said</sub></p>
    </td>
  </tr>
</table>

<sub>Screenshots with sample data.</sub>

## Platforms

| Platform | Status |
|----------|--------|
| macOS    | **0.2.8** — macOS 14.2 or later, Apple silicon |
| Windows  | **0.2.8**, the first release for it — Windows 10 or 11, x64. The installer is not signed ([Windows](#windows)) |

Phase 3 has started: since 0.2.7 Claude can read the library through MCP, and since 0.2.8
Trama runs on Windows. What is in progress, what comes next and in what order is in the
[roadmap](ROADMAP.md).

## Install

### macOS

Trama is signed but not notarized by Apple
([ADR 0008](docs/adr/0008-distribution-without-notarization.md)), so macOS blocks the
downloaded `.dmg` the first time, and may block the app once more. Each block is lifted
the same way:

1. Download the `.dmg` from the [latest release](https://github.com/lorenzotricaricoo/Trama/releases).
2. Open it. macOS says it cannot verify the file: click **Done**, not *Move to Trash*.
3. Open **System Settings → Privacy & Security**, scroll to *Security*, click
   **Open Anyway** next to the message about the `.dmg` and confirm.
4. In the window that opens, drag **Trama** to **Applications**.
5. Open Trama. If macOS shows the same message for Trama, repeat step 3 for it.

If you trust the file you downloaded, you can instead remove the quarantine flag macOS
puts on downloads, so neither the `.dmg` nor the app is blocked:

```sh
xattr -d com.apple.quarantine ~/Downloads/Trama_<version>_aarch64.dmg
```

From then on Trama opens normally. On the first launch, a short setup asks for the
microphone and the system audio, downloads the transcription model (about 2.5 GB) and
adds an AI provider for the summaries; every step can be postponed and done later in
Settings.

Your data stays on your Mac, in
`~/Library/Application Support/io.github.lorenzotricaricoo.trama`.

To update, download the new `.dmg` the same way and replace Trama in Applications; your
data and settings stay.

### Windows

Since 0.2.8 a release has an installer for Windows 10 and 11 (x64). It is not signed, so
Windows SmartScreen stops it the first time with *Windows protected your PC*:

1. Download `Trama_<version>_x64-setup.exe` from the
   [latest release](https://github.com/lorenzotricaricoo/Trama/releases). The release
   notes give its SHA-256: `Get-FileHash` in PowerShell shows the one of your download.
2. Open it. In the SmartScreen window click **More info**: the publisher shows as
   *Unknown publisher*.
3. Click **Run anyway**.

You can also build the installer yourself, with the
[development requirements](#requirements): `npm ci` and `npm run bundle` from
`apps/desktop` print where it is and its SHA-256.

The installer asks for no administrator rights: it installs Trama for your user only, in
`%LOCALAPPDATA%\Trama`, adds it to the Start menu, and downloads the WebView2 runtime if
Windows does not have it (Windows 11 does). On the first launch the same setup as on the
Mac starts; Windows asks no permission for the system audio, and the microphone must be
allowed for desktop apps in *Settings › Privacy & security › Microphone*.

Your data stays on your computer, in `%APPDATA%\io.github.lorenzotricaricoo.trama`. To
update, run the new installer over the old one. To uninstall, use *Settings › Apps ›
Installed apps*; leave *Delete the application data* unchecked, or the uninstaller
deletes that folder too, library included.

Claude reads the library on Windows as on the Mac: *Settings › Claude (MCP)* turns it on
and gives the line that adds `trama-mcp.exe` to Claude Code. There the connection is a
port of this computer only, guarded by a secret that only your user can read
([MCP server](docs/development/mcp.md#on-windows)).

## Development

### Requirements

- macOS with Xcode or the Command Line Tools, or Windows 10 or 11 on x64 (below)
- [Rust](https://rustup.rs/): the version is pinned in `rust-toolchain.toml` and installed
  automatically by `rustup`
- [Node.js](https://nodejs.org/): the version is pinned in `.nvmrc` (`nvm use`)

On Windows, also Visual Studio 2022 (or its Build Tools) with the "Desktop development
with C++" workload: the MSVC v143 tools and a Windows SDK. The prebuilt sherpa-onnx
libraries do not link with the MSVC tools of Visual Studio 2019. The WebView2 runtime
is part of Windows 11; on Windows 10 the installer downloads it if it is missing. The
npm commands run from PowerShell, the Command Prompt or Git Bash alike: none needs bash.
The first `npm run bundle` downloads NSIS, which Tauri uses to make the installer.
Windows has its own milestone ([Windows](https://github.com/lorenzotricaricoo/Trama/milestone/13)).

### Layout

| Path | Content |
|------|---------|
| `crates/core` | Core library, independent of the UI |
| `crates/mcp` | `trama-mcp`, the read-only MCP server for agents ([how it works](docs/development/mcp.md)) |
| `apps/desktop` | Desktop app: React frontend (`src/`) and Tauri shell (`src-tauri/`) |
| `locales` | Interface text in [Fluent](https://projectfluent.org/), one folder per language |
| `docs` | Vision, principles, design and ADRs |
| `evals/curator` | Evaluation of the curator's prompts and models on a synthetic test set ([how to run it](docs/development/curator-eval.md)) |

### Commands

From `apps/desktop`, after `npm ci`:

| Command | What it does |
|---------|--------------|
| `npm run dev:app` | Runs "Trama Dev" with hot reload, with its own identifier and data folder. `npm run tauri dev` refuses to start: it would use the released app's files |
| `npm run dev` | Runs only the interface in a browser, at `http://localhost:1420`, without the core: screens open with no data. Useful for layout checks; Claude Code starts it from `.claude/launch.json` |
| `npm run bundle` | On macOS, builds `Trama.app` and the `.dmg`, signed, in `target/release/bundle` ([signing setup](docs/development/macos-signing.md)). On Windows, builds the installer `Trama_<version>_x64-setup.exe`, not signed, in `target/release/bundle/nsis`. Both print its SHA-256; `-- --debug` builds "Trama Dev" instead |
| `npm test` | Frontend tests (Vitest) |
| `npm run lint` | ESLint, including the check for text not taken from `locales/` |
| `npm run typecheck` | TypeScript |
| `npm run knip` | [Knip](https://knip.dev): unused files, exports, types and dependencies (config in `apps/desktop/knip.jsonc`) |
| `npm run format` | Prettier |

From the repository root:

| Command | What it does |
|---------|--------------|
| `cargo test --workspace` | Rust tests, including the check that every language has the same messages |
| `cargo clippy --workspace --all-targets -- -D warnings` | Rust lints |
| `cargo fmt --all` | Rust formatting |
| `cargo machete` | Dependencies that no code uses; install it once with `cargo install cargo-machete --version 0.9.2 --locked`. A false positive goes in `[package.metadata.cargo-machete]` of its `Cargo.toml`, with the reason |
| `TRAMA_WRITE_BINDINGS=1 cargo test -p trama-desktop --lib bindings` | Writes the TypeScript types of the commands again, after a change to one ([bindings](docs/development/bindings.md)) |

The interface follows the system language (Italian or English, otherwise English). To
try another language, set `TRAMA_LOCALE`, for example `TRAMA_LOCALE=en npm run dev:app`.

The app keeps its data in `~/Library/Application Support/io.github.lorenzotricaricoo.trama/Library`.
A development run (`npm run dev:app`) is "Trama Dev": it has its own identifier,
`io.github.lorenzotricaricoo.trama.dev`, and so its own folder in `Application Support` (library,
`Models`, `settings.json`) and its own login item; it shares nothing with the installed app.
It does not share macOS permissions either (the terminal holds them). To point it at
another folder, set `TRAMA_LIBRARY`, for example `TRAMA_LIBRARY=/tmp/trama-dev npm run dev:app`
(`TRAMA_LIBRARY` does not move `settings.json`).
The transcription model (about 2.5 GB) is downloaded into `Models`, next to the library;
`TRAMA_MODELS` points development builds at another folder, so they can share one
download ([downloaded models](docs/architecture/models.md)).

On Windows the same folders are under `%APPDATA%`: `%APPDATA%\io.github.lorenzotricaricoo.trama`
for the installed app, `%APPDATA%\io.github.lorenzotricaricoo.trama.dev` for "Trama Dev". The
diagnostic logs are in `%LOCALAPPDATA%\Trama\logs` (`Trama Dev\logs` for the development
build). In PowerShell an environment variable is set before the command:
`$env:TRAMA_LIBRARY = "$env:TEMP\trama-dev"; npm run dev:app`.

The first Rust build downloads the prebuilt sherpa-onnx and ONNX Runtime libraries
(about 22 MB) used for transcription, and stops before linking if the archive or the
libraries extracted from it don't match the checksums pinned in `crates/core/build.rs` ([native libraries](docs/architecture/transcription.md#native-libraries)).
Tests that need the transcription model are ignored by default; see
[transcription tests](docs/architecture/transcription.md#tests) to run them.

## Documentation

- [Vision](docs/vision.md) — what Trama is, how it works, and the MVP scope
- [Roadmap](ROADMAP.md) — what is in progress, what comes next, and the decisions that wait
- [Information architecture](docs/design/information-architecture.md) — objects, screens, navigation and flows of the MVP
- [Visual direction](docs/design/visual-direction.md) — look, colours, type, motion and design tokens
- [Data model](docs/architecture/data-model.md) — how sources, meetings and notes are stored, versioned and searched
- [Audio capture](docs/architecture/audio-capture.md) — how a meeting is recorded on two aligned tracks ([manual checks](docs/development/audio-capture.md))
- [Downloaded models](docs/architecture/models.md) — the pinned transcription model, where it lives and how it is downloaded
- [AI providers](docs/architecture/providers.md) — providers, models per task and how calls stay robust
- [Transcription](docs/architecture/transcription.md) — the local engine, how both tracks become one timeline, the background job and its tests
- [Releasing](docs/development/releasing.md) — versions, how a release is built and published, manual checks
- [Curator evaluation](docs/development/curator-eval.md) — the synthetic test set, the mock run in CI and a real run with a budget
- [Search evaluation](docs/development/search-eval.md) — what full-text search finds on a set of questions, by kind, and what it misses
- [Wording that depends on the system](docs/development/wording.md) — one message per sentence, with the Mac's text and the Windows one, and the tests that keep the Mac's as it was
- [TypeScript bindings](docs/development/bindings.md) — the types the frontend gets from Rust, how to regenerate them and the values on the wire
- [MCP server](docs/development/mcp.md) — `trama-mcp`, the local API it reads, how to try it with a client, what is not done yet
- [Test helpers](docs/development/testing.md) — where the shared fixtures and the fake core of the tests live
- [Screenshots](docs/development/screenshots.md) — where the images of a pull request or a review live, and for how long
- [Principles](docs/principles.md) — rules for process and architecture
- [Working on Trama](AGENTS.md) — how a change gets in, for people and AI agents
- [Architecture Decision Records](docs/adr/) — decisions and their reasons

## Security

To report a vulnerability, see [SECURITY.md](SECURITY.md).

## License

Released under the [MIT License](LICENSE). Third-party models, libraries and data, with
their licenses and attributions, are listed in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
