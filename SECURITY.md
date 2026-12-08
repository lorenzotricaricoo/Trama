# Security Policy

## Supported versions

Only the [latest release](https://github.com/lorenzotricaricoo/Trama/releases/latest) is
supported: security fixes are published as a new release, not backported to older ones.

## Reporting a vulnerability

Please **do not open a public issue** for security problems.

Report them privately through GitHub:
[Report a vulnerability](https://github.com/lorenzotricaricoo/Trama/security/advisories/new).

Please include:

- a description of the problem and its impact;
- the steps to reproduce it;
- the affected version or commit, if known.

You will receive an answer as soon as possible. Once the problem is confirmed and
fixed, it will be disclosed through a GitHub security advisory.

## What the diagnostic log holds

Trama writes a daily diagnostic log, in `~/Library/Logs/Trama` on the Mac and in
`%LOCALAPPDATA%\Trama\logs` on Windows: what it did and what went wrong. Files older
than seven days are removed at start and whenever the
date changes; the log is never sent anywhere. A line holds the time, the level, the Rust
module, the operation, and technical identifiers, counts and error codes. A crash logs
where it happened in Trama's source code (a source file and line, a path inside the
code, not one on your computer) and the thread, not its message. The log never holds the
text of your meetings and notes, quotes, titles or names, API keys, a provider's reply,
device names, or paths of your files, with one exception: if deleting the library fails
after it was moved to the Trash and it cannot be put back, the log says where it is in
the Trash, so you can find it.
Settings › Data and privacy shows the folder, with *Show in Finder*. If you attach a log
to a report, read it first; it is plain text.
