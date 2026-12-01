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

Trama writes a daily diagnostic log on the Mac, in `~/Library/Logs/Trama`, kept for
seven days and never sent anywhere. A line holds the time, the level, the Rust module,
the operation, and technical identifiers, counts and error codes. It never holds the
text of your meetings and notes, quotes, titles or names, API keys, a provider's reply,
device names, or file paths, with one exception: if deleting the library fails after it
was moved to the Trash, the log says where it is in the Trash, so you can find it.
Settings › Data and privacy shows the folder, with *Show in Finder*. If you attach a log
to a report, read it first; it is plain text.
