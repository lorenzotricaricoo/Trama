//! The Tauri npm packages and the `tauri` crate on the same major and minor version.
//!
//! `tauri build` refuses to build when they differ ("Found version mismatched Tauri
//! packages"), and CI never runs it: Dependabot bumps the npm packages and the crates in
//! separate pull requests, so this test is what fails when one moves without the other.

use std::path::Path;

/// `major.minor` of a version such as `2.13.0`.
fn minor(version: &str) -> &str {
    let mut dots = version.match_indices('.');
    let end = dots.nth(1).map_or(version.len(), |(i, _)| i);
    &version[..end]
}

/// The version of `name` in `Cargo.lock`, which must hold it exactly once.
fn locked_crate(lock: &str, name: &str) -> String {
    let header = format!("name = \"{name}\"\nversion = \"");
    let mut found = lock.match_indices(&header).map(|(at, _)| {
        let rest = &lock[at + header.len()..];
        rest[..rest.find('"').expect("a closed version")].to_owned()
    });
    let version = found
        .next()
        .unwrap_or_else(|| panic!("{name} not in Cargo.lock"));
    assert!(found.next().is_none(), "{name} locked more than once");
    version
}

/// The version of the npm package `name` installed by `package-lock.json`.
fn locked_package(lock: &serde_json::Value, name: &str) -> String {
    lock["packages"][format!("node_modules/{name}")]["version"]
        .as_str()
        .unwrap_or_else(|| panic!("{name} not in package-lock.json"))
        .to_owned()
}

#[test]
fn tauri_npm_packages_and_crate_share_a_minor_version() {
    let desktop = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let cargo_lock = std::fs::read_to_string(desktop.join("../../Cargo.lock"))
        .unwrap()
        .replace("\r\n", "\n");
    let npm_lock: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(desktop.join("package-lock.json")).unwrap())
            .unwrap();

    let tauri = locked_crate(&cargo_lock, "tauri");
    for package in ["@tauri-apps/api", "@tauri-apps/cli"] {
        let version = locked_package(&npm_lock, package);
        assert_eq!(
            minor(&version),
            minor(&tauri),
            "{package} {version} and the tauri crate {tauri} must be on the same minor \
             version, or `tauri build` refuses to build: bump both together"
        );
    }
}

#[test]
fn minor_versions() {
    assert_eq!(minor("2.13.0"), "2.13");
    assert_eq!(minor("2.12.7"), "2.12");
    assert_eq!(minor("2.13.0-rc.1"), "2.13");
    assert_eq!(minor("3"), "3");
}
