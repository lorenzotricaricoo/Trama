# Releasing

How a version of Trama is published, as decided in
[ADR 0008](../adr/0008-distribution-without-notarization.md): a GitHub Release with a
`.dmg` signed with the project's stable identity and not notarized and, since 0.2.8, an
installer for Windows that is not signed. The `.dmg` is built and signed on the
maintainer's Mac and the installer on a Windows PC, never in CI.

## Versions

[Semantic Versioning](https://semver.org/), from `0.1.0` for phase 1. Pre-releases add a
suffix (`0.1.0-alpha.1`, `0.1.0-beta.1`) and are published as GitHub pre-releases. The
tag is the version with a `v` in front (`v0.1.0-alpha.1`).

A phase ends with a minor version (`0.1.0`, `0.2.0`); the next minor (`0.3.0`) is reserved
for the next phase. Between phases, fixes ship as patch releases (`0.2.1`, `0.2.2`, ...).
Milestones follow the stages of the [roadmap](../../ROADMAP.md), not each patch: a
release ships what is done, and is not a bucket to fill.

The version is written in three places, and `npm run bundle` stops if they differ:

| File | Field |
|------|-------|
| `Cargo.toml` (repository root) | `[workspace.package] version` |
| `apps/desktop/src-tauri/tauri.conf.json` | `version` |
| `apps/desktop/package.json` | `version`, plus `package-lock.json` (`npm install` updates it) |

## Steps

1. On a branch from an issue, set the new version in the three files and run `cargo
   check` so `Cargo.lock` follows.
2. Add the version to [CHANGELOG.md](../../CHANGELOG.md), written from the Conventional
   Commits merged since the previous tag (`git log --oneline v<previous>..main`): what a
   user notices, not the internals.
3. Check that what describes the product matches the version being released:
   - `README.md`: the features, the Platforms row and the screenshots;
   - `SECURITY.md`: the supported versions;
   - the repository's About: description and topics;
   - the Wiki: Home and Labels and Milestones;
   - the Dependabot milestone in `.github/dependabot.yml`.

   The About, the Wiki and the Dependabot milestone (created on GitHub, then its number set
   in the file) are the maintainer's to change.
4. Open the PR, let CI pass, merge it. The `Rust` check runs on Linux and is the one
   required to merge; it does not build the macOS-only code. Before tagging, `Rust
   (macOS)` must be green on the merged `main`, or `cargo clippy --workspace
   --all-targets --locked -- -D warnings` and `cargo test --workspace --locked` must pass
   on your Mac (see [CI](#ci)).
5. On the merged `main`, build and sign from `apps/desktop` (on a Mac; a Windows
   installer is built the same way, see [Windows build](#windows-build)):

   ```sh
   npm ci
   npm run bundle
   ```

   The script builds `trama-mcp` first and ships it in the app as
   `Contents/MacOS/trama-mcp` ([MCP server](mcp.md#in-the-bundle)). It prints the
   version, the signing certificate, the designated requirement, the SHA-256 of the
   `.dmg` and the path of the MCP server. The designated requirement must be the same as the
   previous release's, or macOS will ask for the audio permissions again.

   A release links only the pinned sherpa-onnx libraries, whose checksums
   `crates/core/build.rs` verifies. `SHERPA_ONNX_LIB_DIR` skips that check: `build.rs`
   refuses it only when `CI` is set, so the script stops if it is set in your shell.
   Unset it before building; it is for development builds only (`npm run bundle --
   --debug` still accepts it).
6. Run the [manual checks](#manual-checks) on the built app, and the
   [checks of the Windows installer](#windows-build) on the installed one.
7. Tag and publish, attaching the `.dmg` and the Windows installer, both built from the
   tagged commit:

   ```sh
   git tag -a v0.1.0 -m "Trama 0.1.0"
   git push origin v0.1.0
   gh release create v0.1.0 --verify-tag \
     --title "Trama 0.1.0" --notes-file <notes> \
     ../../target/release/bundle/dmg/Trama_0.1.0_aarch64.dmg \
     <path>/Trama_0.1.0_x64-setup.exe
   ```

   The notes are the version's section of the changelog, the [install](../../README.md#install)
   steps and the SHA-256 of each file. Add `--prerelease` for a pre-release. A file built
   later on the other computer is added with `gh release upload v0.1.0 <file>`.
8. Download the `.dmg` from the release page and open it once more: the download is
   quarantined, so this is the path users take, Gatekeeper step included. The same for the
   installer on Windows, SmartScreen step included.
9. Open the **post-release review**: a new issue from the
   [Post-release review](../../.github/ISSUE_TEMPLATE/post_release_review.yml) template,
   with this version and the previous one, in the milestone the release closed. It looks
   back at the slice of work just shipped (technical debt, duplicated and dead code,
   consistency between the layers, docs and Wiki) and ends with a refactor plan; the
   chosen refactors become their own issues.

   **When.** The review is done once per phase: after the release that closes a phase
   (`0.1.0` for phase 1, `0.2.0` for phase 2), comparing it with the previous phase's
   release. Pre-releases and patch releases inside a phase have none. If a review is
   skipped, the next one covers the whole codebase, not only the changes since the
   previous version: the review of `0.1.0`, skipped when it was released, covers the whole
   codebase.

## Windows build

Since 0.2.8 the installer is attached to the GitHub Release, next to the `.dmg`. It is
not signed and Trama has no updater: a new version is installed over the old one. It is
built on a Windows x64 machine with the [requirements](../../README.md#requirements),
from `apps/desktop` on the merged `main` (PowerShell, the Command Prompt or Git Bash):

```sh
npm ci
npm run bundle
```

`npm run bundle` is `scripts/bundle.mjs`, the same command as on macOS; on Windows it
does what `bundle-macos.sh` does there, without the signature:

1. stops if the three versions differ, or if `SHERPA_ONNX_LIB_DIR` is set for a release;
2. builds `trama-mcp.exe` (`scripts/build-mcp-sidecar.mjs`) and copies it to
   `target/sidecar/trama-mcp-x86_64-pc-windows-msvc.exe`, where `bundle.externalBin`
   expects it;
3. runs `tauri build --config src-tauri/tauri.bundle.conf.json --bundles nsis`, with the
   NSIS settings of `tauri.windows.conf.json` (installs for the current user, no
   administrator rights; downloads the WebView2 runtime if it is missing). The first run
   downloads NSIS into Tauri's cache;
4. checks that the installer and `trama-mcp.exe` were built, and prints the version, the
   identifier, the installer's path, size and SHA-256.

The installer is `target/release/bundle/nsis/Trama_<version>_x64-setup.exe` (or under
`CARGO_TARGET_DIR`, when it is set). `npm run bundle -- --debug` builds
`Trama Dev_<version>_x64-setup.exe`, a debug build with the `.dev` identifier, the DEV icon
and its own data folder.

The release links the pinned sherpa-onnx libraries for Windows x64, which
`crates/core/build.rs` verifies as on macOS. The installer is not signed: SmartScreen
warns about a copy that was downloaded or copied from another computer
([install](../../README.md#windows)).

Checked by hand, on the installed app (there is no CI job that builds or runs it):

- [ ] The installer opens without asking for administrator rights; the app is in the
      Start menu as **Trama** with the Ordito icon, and *Settings › Apps › Installed apps*
      shows it with the version.
- [ ] `trama-mcp.exe` is in the install folder, next to the app.
- [ ] The first launch opens the onboarding; the data folder is
      `%APPDATA%\io.github.lorenzotricaricoo.trama`, and the log is in
      `%LOCALAPPDATA%\Trama\logs`.
- [ ] A meeting records the microphone and the system audio on two tracks, transcribes
      and summarizes (F2), with a provider key saved in the Credential Manager.
- [ ] The window has one bar, Trama's, with the three buttons of Windows: it moves the
      window, a double click maximizes it, and the edges resize it.
- [ ] Trama's icon is in the notification area and shows on a dark and on a light
      taskbar. A click opens the panel above it; a second click, Esc or a click outside
      closes it; a right click opens the system's menu, with Quit.
- [ ] The global shortcut starts and stops a recording from another app; closing the
      window during a recording leaves Trama in the notification area and the recording
      goes on.
- [ ] Settings › Claude (MCP): *Let agents read this library* is off on a new install;
      turned on, the copied line adds `trama-mcp.exe` to Claude Code, and `list_projects`
      answers ([MCP server](mcp.md#on-windows)).
- [ ] Installing the new version over the previous one keeps the library.
- [ ] Uninstalling from *Installed apps* with *Delete the application data* unchecked
      removes the app and keeps the data folder (checked, Tauri's uninstaller deletes
      `%APPDATA%\io.github.lorenzotricaricoo.trama`, library included).

## CI

What each job of [ci.yml](../../.github/workflows/ci.yml) covers:

| Job | Runs on | Required | Covers |
|-----|---------|----------|--------|
| `Frontend` | Linux | yes | format, lint, typecheck, [knip](https://knip.dev) (unused files, exports, types and dependencies), tests and build of the web app, and a warning (never a failure) listing the source files over 800 lines ([`scripts/long-files.py`](../../scripts/long-files.py)) |
| `Rust` | Linux | yes | `cargo fmt`, [`cargo machete`](https://github.com/bnjbvr/cargo-machete) (dependencies that no code uses), `clippy` and `test` on the workspace, without the macOS-only code: the audio capture, the Keychain, the system Trash and the ScreenCaptureKit fallback are not built |
| `Rust (macOS)` | macOS (Apple Silicon) | no | the same, on the target platform, plus `clippy` and the core's tests with the ScreenCaptureKit fallback |
| `Rust (Windows)` | Windows | no | `cargo fmt`, `clippy` and `test` on the workspace with the Windows-only code: the Credential Manager, the Recycle Bin and the paths. No other job builds it |
| `Curator eval` | Linux | no | the curator's test set, unit tests and a run against the mock provider |

`Rust` runs on Linux because GitHub does not always assign a macOS runner, and a required
check that waits for one blocks every merge. For the same reason `Rust (macOS)` can be
cancelled without a runner: it is not required, so a merge does not wait for it, and
that makes it easy to forget. **Before tagging a release it must be green on `main`**, or
else `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo clippy -p
trama-core --all-targets --locked --features screencapturekit -- -D warnings`, `cargo
test -p trama-core --locked --features screencapturekit` and `cargo test --workspace
--locked` must pass on a Mac: the Linux job cannot catch a break in the macOS code.

## Manual checks

On the bundle built in step 5, installed in `/Applications`. The flows are those of the
[information architecture](../design/information-architecture.md#main-flows); what a version
does not have yet is skipped.

**F1 · First launch**

- [ ] Downloaded copy only: the `.dmg`, and then the app if macOS blocks it again, open
      after **Privacy & Security → Open Anyway**.
- [ ] On a new install (another macOS account, or no `settings.json` and no library) the
      onboarding opens; *Not now* and *Skip setup* work, and the next start resumes at
      the step reached. An existing install does not show it.
- [ ] Settings → Transcription: the model downloads, resumes after a pause and is
      reported ready.
- [ ] Settings → Providers: a provider is added, its key is saved, the connection test
      passes, and a model is chosen for the summary.

**F2 · Record a meeting**

- [ ] The first recording asks for the microphone and the system audio; after allowing
      them, both levels move.
- [ ] Notes taken in the recording window end up on the meeting page.
- [ ] After stopping, transcription shows its progress, then the title and the summary
      appear.
- [ ] A meeting of at least 60 minutes records, transcribes and summarizes.
- [ ] The global shortcut (⌥⌘R) starts and stops a recording from another app, and so
      does the menu bar item.
- [ ] Closing the window during a recording leaves Trama in the menu bar and the
      recording goes on; opening it again brings back the window and the Dock icon.
- [ ] Quitting during a recording asks first.

**F3 · Write a note**

- [ ] ⌘N opens a new note; what is typed is still there after quitting and reopening.
- [ ] A Markdown or text file dropped on the window, or chosen with ⌘O, becomes a note.

**F4 · Review a meeting**

- [ ] The meeting page shows the summary, the key points and the transcript.
- [ ] The player plays both tracks together; a key point or a line jumps to its moment.
- [ ] Editing the summary and renaming the meeting survive a restart.
- [ ] Sources lists meetings and notes; a word said in a meeting is found and opens the
      meeting at that minute; ⌘K finds it too.
- [ ] Home shows the latest meetings, the recent notes and what is being processed.

**Curator** (from phase 2)

- [ ] After the summary of a meeting or a note, the curator runs: the source gets its
      projects and people, and its page lists what was extracted, each item with its
      quote.
- [ ] A meeting of at least 60 minutes is curated without errors.
- [ ] A project page and a person page show the overview with citations; a citation
      opens the meeting at that minute.
- [ ] **F5 · Clear the doubts**: the counter next to Doubts matches the queue; answering
      one applies it and shows the next; a new project accepted with another name keeps
      that name.
- [ ] **F7 · Undo a curator change**: *Undo* in a page's history reverts the change, and
      the page updates.
- [ ] **F8 · Correct the curator**: an action closed by hand shows "closed by you", and a
      note to the curator appears in the history.
- [ ] **F12 · Move a source to the trash**: from the page, from Sources and with ⌫; the
      notice's *Undo* restores it; Sources › Trash restores and deletes for good.
- [ ] Settings › Providers and models: the recommended model of each task is marked, and
      an uncalibrated one says so.
- [ ] **F13 · Start over**, on a copy of a library (`TRAMA_LIBRARY` pointing to a temp
      folder, never the real one): during a recording both actions in Settings › Data and
      privacy › Library are disabled with the reason. *Clear what the curator knows…*
      asks first with the counts and *Cancel* focused, then Home says the sources are
      read again; projects, people and doubts are empty, the profile and the sources are
      still there, and the top bar shows *Reading earlier sources*. *Delete the library…*
      moves the folder to the Trash (it can be put back from the Finder), Home starts
      empty without the first launch, and the profile, the providers with their keys, the
      model per task and the transcription model are still there.
- [ ] Settings › Data and privacy › Diagnostic logs shows `~/Library/Logs/Trama`
      (`Trama Dev` for the development build); *Show in Finder* opens it, and today's
      `trama-YYYY-MM-DD.log` has lines with ids and codes only.

**Agents (MCP)** (from phase 3)

- [ ] `Trama.app/Contents/MacOS/trama-mcp` is there, and the script printed it.
- [ ] Settings › Claude (MCP): *Let agents read this library* is off on a new install;
      turned on, the copied line (`claude mcp add trama -- …/Trama.app/Contents/MacOS/trama-mcp`)
      adds the server to Claude Code, and `list_projects` answers; turned off, the tools say
      Trama is not running.

**Appearance**

- [ ] Changing the accent changes the Dock icon while Trama is open; the menu bar icon
      is monochrome and turns red only while recording.

**Update**

- [ ] Installing the new version over the previous one keeps the library and does not
      ask for the audio permissions again.
- [ ] Over a library from the previous phase, the earlier sources are processed in the
      background, with their progress in Settings and Home.
