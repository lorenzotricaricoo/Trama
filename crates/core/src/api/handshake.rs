//! The two secrets of a local API that listens on a loopback TCP port (Windows, ADR 0011,
//! "The Windows transport"), with no transport either: [`new_secret`] makes one, and
//! [`admit`] is the first exchange of a connection, before [`super::serve_connection`].
//!
//! A port on `127.0.0.1` can be reached by every process of the computer, whoever runs
//! it, so the connection proves both ends: the client sends the `token` of `api.json` as
//! its first line, and only when it matches does the app answer with the `proof`, which
//! the client compares with its own copy before it sends a request. Both are read from
//! `api.json`, which only the user can read; a client that cannot read it gets nothing,
//! and a program that took the port of an app no longer running cannot give the proof.

use std::io::{self, Read, Write};

/// The random bytes of a secret: 256 bits, written as 64 lowercase hexadecimal digits.
pub const SECRET_BYTES: usize = 32;

/// The longest first line read from a client, newline excluded: a secret and some room.
pub const MAX_TOKEN_LINE: usize = 2 * SECRET_BYTES + 16;

/// A new secret from the system's random source, as 64 hexadecimal digits.
pub fn new_secret() -> io::Result<String> {
    let mut bytes = [0_u8; SECRET_BYTES];
    getrandom::fill(&mut bytes).map_err(|err| io::Error::other(err.to_string()))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Whether `a` and `b` are the same, in a time that does not depend on where they differ.
/// Only their length, which is public, can end it early.
pub fn same_secret(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0_u8, |diff, (x, y)| diff | (x ^ y)) == 0
}

/// The first exchange of a connection: reads the client's first line (at most
/// [`MAX_TOKEN_LINE`] bytes, a byte at a time, so nothing after it is taken from the
/// stream) and, when it is `token`, answers `proof` on a line of its own. `false` when the
/// line is another one, too long, or missing: the caller closes the connection without a
/// word.
pub fn admit(mut stream: impl Read + Write, token: &str, proof: &str) -> io::Result<bool> {
    let mut line = Vec::with_capacity(MAX_TOKEN_LINE);
    let mut byte = [0_u8; 1];
    loop {
        match stream.read(&mut byte) {
            Ok(0) => return Ok(false),
            Ok(_) if byte[0] == b'\n' => break,
            Ok(_) if line.len() == MAX_TOKEN_LINE => return Ok(false),
            Ok(_) => line.push(byte[0]),
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) => return Err(err),
        }
    }
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    if !same_secret(&line, token.as_bytes()) {
        return Ok(false);
    }
    stream.write_all(format!("{proof}\n").as_bytes())?;
    stream.flush()?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    /// A stream that reads `input` and keeps what is written.
    struct Duplex {
        input: Cursor<Vec<u8>>,
        output: Vec<u8>,
    }

    impl Duplex {
        fn new(input: &[u8]) -> Self {
            Self {
                input: Cursor::new(input.to_vec()),
                output: Vec::new(),
            }
        }
    }

    impl Read for Duplex {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.input.read(buf)
        }
    }

    impl Write for Duplex {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.output.write(buf)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn secrets_are_long_random_and_hexadecimal() {
        let a = new_secret().unwrap();
        let b = new_secret().unwrap();
        assert_eq!(a.len(), 64);
        assert!(
            a.bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
        );
        assert_ne!(a, b);
    }

    #[test]
    fn secrets_are_compared_whole() {
        assert!(same_secret(b"abcd", b"abcd"));
        assert!(!same_secret(b"abcd", b"abce"));
        assert!(!same_secret(b"abcd", b"abc"));
        assert!(!same_secret(b"", b"a"));
    }

    #[test]
    fn the_right_token_gets_the_proof_and_nothing_more_is_read() {
        let mut stream = Duplex::new(b"tok\n{\"v\":1}\n");
        assert!(admit(&mut stream, "tok", "prf").unwrap());
        assert_eq!(stream.output, b"prf\n");
        // The request after the token is left for `serve_connection`.
        assert_eq!(stream.input.position(), 4);
        // A client that ends its lines with CRLF.
        let mut stream = Duplex::new(b"tok\r\n");
        assert!(admit(&mut stream, "tok", "prf").unwrap());
    }

    #[test]
    fn anything_else_gets_nothing() {
        let long = vec![b'a'; MAX_TOKEN_LINE + 1];
        for input in [
            &b"tok2\n"[..],
            b"to\n",
            b"\n",
            b"tok",
            b"",
            b"{\"v\":1,\"method\":\"list_projects\"}\n",
            &long,
        ] {
            let mut stream = Duplex::new(input);
            assert!(!admit(&mut stream, "tok", "prf").unwrap());
            assert!(stream.output.is_empty());
        }
    }
}
