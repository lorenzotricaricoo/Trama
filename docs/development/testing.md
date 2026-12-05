# Test helpers

Shared helpers for the tests live in one place per suite, so a new test starts from them
rather than from a copy ([#248](https://github.com/lorenzotricaricoo/Trama/issues/248)).

## Core (`crates/core/tests/common/`)

Each file in `crates/core/tests/` is its own crate and starts with `mod common;`.

| File | What it has |
|---|---|
| `mod.rs` | `open()` for a library in a temporary folder, the fixed clock `T0` and `Ticking`, `check_golden` |
| `events.rs` | `Events`, a sink for job events (`Events::sink()`) or model events (`Events::model_sink`) with `wait_for`, `wait_for_one`, `wait_until`, `next_within`; `observe_knowledge` |
| `llm.rs` | the mock provider (`mock_provider`, `config`), chat replies and the curator's steps (`chat`, `step`, `keep_all`, `links`, `summary`, `person`) |
| `knowledge.rs` | meetings, notes, quotes and fields of a source (`meeting`, `note`, `quote`, `fields`, `applied`, `proposed`, `ask`) |

A test that needs a different behaviour keeps its own helper next to the tests, with a
comment that says why (a different patience, token counts, model name).

## Shell (`apps/desktop/src-tauri/src/test_support.rs`)

`test_library()` opens a library in a temporary folder for the unit tests of the shell.

## Frontend (`apps/desktop/src/test/`)

| File | What it has |
|---|---|
| `core.ts` | the fake core: `coreModule` and `eventModule` for `vi.mock`, `fakeCore(state, respond)` for the answers of each suite, `commands`, `listener`, `emit`, `changed`, `unexpected` |
| `fixtures.ts` | rows for sources, people and projects (`sourceRow`, `personRow`, `project`, `projectRow`) |
| `dom.ts` | `visible(element)` |

A suite uses the fake core with:

```ts
vi.mock('@tauri-apps/api/core', () => import('../test/core').then((m) => m.coreModule));
vi.mock('@tauri-apps/api/event', () => import('../test/core').then((m) => m.eventModule));
```

A suite whose mock behaves differently keeps it, with a comment that says why.
