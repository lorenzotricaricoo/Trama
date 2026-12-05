//! Helpers shared by the integration tests.

#![allow(dead_code)] // Each test file uses a different subset.

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use tempfile::TempDir;
use trama_core::storage::{Clock, Library, Timestamp};

pub const MINUTE: i64 = 60 * 1000;
pub const DAY: i64 = 24 * 60 * MINUTE;

/// A clock the test moves by hand.
#[derive(Clone)]
pub struct ManualClock(Arc<AtomicI64>);

impl ManualClock {
    pub const START: Timestamp = 1_800_000_000_000;

    pub fn new() -> Self {
        Self(Arc::new(AtomicI64::new(Self::START)))
    }

    pub fn advance(&self, ms: i64) {
        self.0.fetch_add(ms, Ordering::SeqCst);
    }

    pub fn now(&self) -> Timestamp {
        self.0.load(Ordering::SeqCst)
    }
}

impl Clock for ManualClock {
    fn now(&self) -> Timestamp {
        ManualClock::now(self)
    }
}

/// A new library in a temporary folder, with a manual clock.
pub fn library() -> (TempDir, ManualClock, Library) {
    let dir = TempDir::new().unwrap();
    let clock = ManualClock::new();
    let library = Library::open_with_clock(dir.path(), Box::new(clock.clone())).unwrap();
    (dir, clock, library)
}

pub mod events;
pub mod http;
pub mod knowledge;
pub mod llm;

/// A new library in a temporary folder, on the system clock.
pub fn open() -> (TempDir, Library) {
    let dir = TempDir::new().unwrap();
    let library = Library::open(dir.path()).unwrap();
    (dir, library)
}

/// The start of a [`Ticking`] clock: every timestamp of a golden fixture follows from it.
pub const T0: Timestamp = 1_800_000_000_000;

/// A clock that moves a minute at each reading: a fixture's timestamps are the same at
/// every run.
pub struct Ticking(pub Arc<AtomicI64>);

impl Clock for Ticking {
    fn now(&self) -> Timestamp {
        self.0.fetch_add(60_000, Ordering::SeqCst)
    }
}

/// Compares the payloads with the golden file, or writes it when `TRAMA_UPDATE_GOLDEN`
/// is exactly `1` (any other value, `0` included, compares).
pub fn check_golden(path: &std::path::Path, payloads: serde_json::Value) {
    let text = serde_json::to_string_pretty(&payloads).unwrap() + "\n";
    if std::env::var("TRAMA_UPDATE_GOLDEN").as_deref() == Ok("1") {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
        return;
    }
    let golden = std::fs::read_to_string(path).expect("the golden file exists");
    let golden: serde_json::Value = serde_json::from_str(&golden).unwrap();
    for (key, expected) in golden.as_object().unwrap() {
        assert_eq!(&payloads[key], expected, "payload {key}");
    }
    assert_eq!(payloads, golden);
}

/// The words of `text` of 4 letters or more, in lowercase: what the user or a provider
/// wrote, cut at anything that is not a letter.
fn fixture_words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphabetic())
        .filter(|word| word.chars().count() >= 4)
        .map(str::to_lowercase)
        .collect()
}

/// Whether `token` is an id (`8-4-4-4-12` hex digits): its letters are not words.
fn is_id(token: &str) -> bool {
    let bytes = token.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => *b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

/// Fails when the diagnostic log holds any word of 4 letters or more from `fixtures`
/// (the text of the sources, titles, names, quotes, the key, the provider's reply),
/// other than the words in `allowed` that the log uses on its own (#195). Words are
/// compared whole and ignoring case; ids are left out.
#[track_caller]
pub fn assert_no_fixture_words(log: &str, fixtures: &[&str], allowed: &[&str]) {
    assert!(!log.trim().is_empty(), "the log is empty");
    let allowed: Vec<String> = allowed.iter().map(|w| w.to_lowercase()).collect();
    let banned: std::collections::BTreeSet<String> = fixtures
        .iter()
        .flat_map(|text| fixture_words(text))
        .filter(|word| !allowed.contains(word))
        .collect();
    let mut leaked = std::collections::BTreeSet::new();
    for line in log.lines() {
        let tokens = line
            .split(|c: char| !(c.is_alphanumeric() || c == '-'))
            .filter(|token| !is_id(token))
            .flat_map(|token| token.split('-'));
        for token in tokens {
            let word = token.to_lowercase();
            if banned.contains(&word) {
                leaked.insert(word);
            }
        }
    }
    assert!(
        leaked.is_empty(),
        "fixture words reached the log: {leaked:?}\n{log}"
    );
}
