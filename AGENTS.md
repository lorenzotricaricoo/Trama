# Working on Trama

For anyone who changes this repository, people and AI agents alike. It is short on
purpose: the [roadmap](ROADMAP.md) says what to work on, the
[principles](docs/principles.md) say what must hold, and this page says how a change
gets in.

## What to work on

- **The roadmap is the plan.** Take a step from *Now*, or one the maintainer asked for.
  Anything else is an issue first.
- **A step is done when its "useful when" sentence is true** for the person who uses
  Trama, not when the code is tidy.
- **Do not start internal work with no named blocker**: refactors, file splits, renames,
  a document reshuffle. If a file blocks your change, say which change in the pull
  request, and move only what the change needs.
- **Decisions belong to the maintainer** ([P2](docs/principles.md)). A choice about the
  product, the data model or a technology goes in the roadmap's *Decisions* table with a
  proposal, or in an ADR. Do not settle it inside a pull request.
- **Real use outranks the test set.** The curator's prompts and thresholds change when a
  problem seen in use asks for it, and a prompt change needs a run on a real model before
  it is merged. The measurement goes in the pull request.

## A change

1. One issue, one branch (`feat/123-short-name`, `fix/…`, `docs/…`, `chore/…`), one pull
   request that closes it.
2. [Conventional Commits](https://www.conventionalcommits.org/). The pull request is
   squashed: its title is the commit.
3. The description starts with **what the user sees**, then what changed and why, then
   **what was checked and what was not**. "Not checked on macOS" is a useful sentence;
   leaving it out is not.
4. A line in `CHANGELOG.md` under *Unreleased* when a user would notice, written for
   them.
5. The interface text is in `locales/`, in English and Italian, with the same messages
   in both.
6. A fact lives in one place. Update the document that holds it; do not add a second one.

## Before it is pushed

From the repository root:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

From `apps/desktop` (Node from `.nvmrc`):

```sh
npm run format:check && npm run lint && npm run typecheck && npm run knip
npm test && npm run build
```

From `evals/curator`, when the curator, its prompts or the evaluation change:

```sh
python3 -I evaluate.py validate
python3 -I -m unittest discover -s tests
```

- After a change to a Tauri command or to a type that crosses to the frontend, write the
  bindings again ([bindings](docs/development/bindings.md)). Every registered command
  must be called from the frontend.
- A schema change is a new migration with its tests; never edit one that was released.
- CI runs on Linux and Windows; the macOS job often gets no runner. Code behind
  `cfg(target_os = "macos")` that you could not build is said so in the pull request.
- Several checkouts on one machine each need their own Cargo target directory: a shared
  one mixes their crates and runs the tests of the wrong code.

## What never goes in

The repository is public.

- No real names, meetings, notes, e-mail addresses, keys or tokens: tests and examples
  use invented data.
- No paths of a real machine (`/Users/<name>`, `C:\Users\<name>`), no host names.
- Nothing the model wrote from a user's sources in logs or error details: codes and
  counts only.
- No build output, installers or recordings.

## Agents

- Read the neighbouring code and write like it: plain English, comments that say why.
- Keep to the issue. What else you find goes in your report as a follow-up, not in the
  diff.
- Say what you verified with the command and its result, and what you could not verify.
- Never delete or move a user's data to make a test pass, and never weaken a test that
  protects it: ask.
