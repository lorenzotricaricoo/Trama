# TypeScript bindings

The frontend does not declare the shape of what the shell sends. The types of every
command's arguments and reply, the error codes and the payloads of the main events are
generated from the Rust code into
[`apps/desktop/src/bindings.ts`](../../apps/desktop/src/bindings.ts), with
[tauri-specta](https://github.com/specta-rs/tauri-specta)
([#247](https://github.com/lorenzotricaricoo/Trama/issues/247)). The file is committed:
never edit it by hand.

## Regenerate

After changing a command, its arguments or a type it sends or receives, from the
repository root:

```sh
TRAMA_WRITE_BINDINGS=1 cargo test -p trama-desktop --lib bindings
```

Then run `npm run typecheck` in `apps/desktop`: a renamed field or a changed argument
fails there, at every place that uses it.

The doc comments (`///`) of the commands, of the types and of their fields are copied
into `bindings.ts`, so editing one also needs a regenerate.

Without `TRAMA_WRITE_BINDINGS=1` the same test compares the file with what the code
generates (ignoring `\r`, for a Windows clone) and fails when they differ. CI runs it in
the `Rust` job (*Check the TypeScript bindings*), so a pull request that changes a type
without regenerating the file does not pass. The same job checks the app as it ships
(`cargo check -p trama-desktop`), with the `specta` feature off.

Two more tests keep the error codes honest:

- every code the shell or the core can reject with is in the `CommandError` union. The
  shell's codes are named `pub const`s listed there, and each core error enum is walked
  by a `match` with no `_` arm, so a new variant does not compile until it is listed;
- no `CommandError::new("…")` (or `from`, `code_of`) is written with a literal outside a
  module's tests: give a new code a `pub const` and add it to the list.

The bindings' features are on in test builds only, so switching between
`npm run dev:app` (or `tauri dev`) and `cargo test` recompiles tauri, the core and the
shell each time.

Lint stops a direct `invoke` import from `@tauri-apps/api/core` outside tests
(`no-restricted-imports`): a command is called through `commands`.

## How it is wired

- **Only in tests.** specta, specta-typescript and tauri-specta are dev-dependencies of
  the shell, and the core's `specta` dependency is behind its `specta` feature, which
  only that dev-dependency turns on. The app is built and registers its commands with
  `tauri::generate_handler!` exactly as before: none of them is in its dependency tree
  (`cargo tree -p trama-desktop -e normal`).
- **One list of commands.** `commands!` in `src-tauri/src/lib.rs` lists every command
  once. The app hands it to `generate_handler!`, the bindings test to
  `tauri_specta::collect_commands!`, so a command can't be registered without a binding or
  the other way round. A command generic over the runtime is written `name<Wry>` there.
- **Derives.** Every command has `#[cfg_attr(test, specta::specta)]`; every type it takes
  or returns has `#[cfg_attr(test, derive(specta::Type))]` in the shell and
  `#[cfg_attr(feature = "specta", derive(specta::Type))]` in the core. specta reads the
  serde attributes, so the TypeScript follows the JSON: `rename_all = "camelCase"`, a
  `flatten`, and a field with `skip_serializing_if` becomes optional (`?:`).
- **Unions for strings.** Many views send a `&'static str` taken from a closed set. The
  `ts_union!` macro (in `trama-core`) declares a type that exists only for the bindings,
  with the values Rust sends; the field points at it with
  `#[cfg_attr(feature = "specta", specta(type = unions::Name))]` (`cfg_attr(test, …)` in
  the shell). The core's unions are in `knowledge/views/mod.rs`, the shell's in
  `src-tauri/src/bindings.rs`. When a list of these values also exists in Rust (a `const`
  slice, an enum), keep the union next to it in step; the error codes are checked by a
  test.
- **Generation options.** Timestamps are `i64` milliseconds and become `number`; each
  Rust type is one TypeScript type (no separate input and output shapes); a command
  resolves to its value and rejects with the error code, as before. A command with no
  reply resolves to `null`.

## In the frontend

Screens keep importing from each module's `api.ts`. It calls the generated `commands`
and re-exports the generated types, often under the name the screens already used
(`Project` for `ProjectView`). Only types that exist in the frontend alone (form state,
props, a list read page by page) are written by hand.

A list of the values of a union, for a menu or a templated message id, is written with
`allValues` (`src/lib/values.ts`): it fails to compile when it misses a value or has one
the union does not. `errorCode` (`src/lib/error.ts`) returns the `CommandError` union.

The generated argument types are only as narrow as the Rust parameter: a parameter that
is a `String` checked by the command (a theme, a retention, a task) is `string` in the
binding, and `api.ts` keeps the narrower union in its own signature.

Events keep their hand-written names (`RECORDING_STATE_EVENT`, `'knowledge'`, …): typed
tauri-specta events would need it at runtime. Their payloads are generated
(`RecordingStatePayload`, `LevelPayload`, `NoticePayload`, `KnowledgeEvent`, the job and
model payloads) and passed to `listen<T>`.

## Values on the wire

The convention for a value that names a state, a kind or a code is **snake_case**
(`page_writing`, `no_budget`, `library_recording`), as the database, `settings.json`, the
logs and the provider prompts already store them.

Some values the views send are camelCase. They are left as they are on purpose:

| Union | camelCase values |
|---|---|
| `ItemKind` | `openQuestion` |
| `DoubtKind` | `newProject`, `samePerson`, `sameProject`, `closeAction`, `replaceDecision` |
| `CuratorState` | `waitingModel` |
| `HistoryTarget` | `curatorNote` |
| `HistoryReason` | `sourceTrashed`, `sourceRestored`, `sourcePurged`, `sourceEdited` |
| `HistoryFieldKey` | `dueOn`, `decidedOn`, `mergedInto`, `replacedBy`, `closedBy` |
| `SearchHitKind` | `recordingNote` |

The database stores these in snake_case (`open_question`, `curator_note`,
`source_trashed`, `new_project`, `recording_note`); only the views and the shell
translate them. Renaming them would change the golden view file
(`crates/core/tests/golden/views.json`) and the screens and messages that compare
them, which #247 does not do. Values that are stored, written
to a file, logged or sent to a provider never change their form without a migration.
