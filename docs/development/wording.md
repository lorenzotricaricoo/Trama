# Wording that depends on the system

All interface text is in [Fluent](https://projectfluent.org/) files, `locales/<language>/*.ftl`,
shared by the Rust side (the native menu, the tray, notifications, dialogs, the messages of
the core) and the frontend. Some sentences name something of the operating system: the Mac,
the Keychain, System Settings, the Finder, the Trash, the menu bar. They are written once
per system, in the same message.

## The convention

Every message may select on `$platform`, which is `macos`, `windows` or `linux`:

```
settings-library-reveal = { $platform ->
    [windows] Show in File Explorer
   *[other] Show in Finder
}
```

- **The default branch, `*[other]`, is the Mac's text**, exactly as it was before Windows. The
  Mac therefore reads as it always did, and so does Linux until it has words of its own (add
  a `[linux]` branch then). `[windows]` is the Windows wording.
- **Branch the whole message**, not pieces of it, so a translator sees one sentence. Fluent
  terms cannot be given `$platform` (a named argument must be a literal), so there are no terms
  for it.
- **Both languages**, with the same messages: `cargo test -p trama-core --lib i18n` checks that
  the ids match. The Italian "Cestino" is the same on both systems, so those messages have no
  Windows branch in Italian.
- Key names (`⌘`, `Ctrl`) are not in the catalogs; they come as variables (`$keyAlt`, …), see
  `platformKeys()` in `apps/desktop/src/shell/keyLabels.ts`.

Both sides give `$platform` to every message: `platformKeys()` in the frontend (from
`platform()`, `src/platform.ts`) and `Localizer::message` in the core (from `cfg!`). A test
can read another system with `Localizer::for_platform`.

## What the tests hold

- `locales/macos-baseline.json` has every message that has a Windows branch, as it read on the
  Mac before, for every combination of the values it takes. The Rust test
  (`i18n::platform_wording`) and the frontend test (`src/i18n/platform.test.ts`) format those
  messages as `macos` and compare. Changing the Mac's text on purpose means writing the file
  again: from a copy of the locales as they were, `TRAMA_BASELINE_DIR=<copy> cargo test -p
  trama-core --lib write_the_macos_baseline -- --ignored`.
- With `TRAMA_BASELINE_DIR` set, `every_message_of_the_mac_is_unchanged_since_the_baseline`
  compares every message of both languages, branched or not, with that copy.
- No message names a Mac word (Mac, macOS, Finder, Keychain, System Settings, the menu bar, ⌘)
  when formatted as `windows`.
