#!/usr/bin/env bash
# Builds trama-mcp and puts it where the bundle takes it from (bundle.externalBin in
# src-tauri/tauri.bundle.conf.json): target/sidecar/trama-mcp-<target triple>. Tauri
# copies it into Trama.app as Contents/MacOS/trama-mcp and signs it with the app.
#
#   scripts/build-mcp-sidecar.sh            release build
#   scripts/build-mcp-sidecar.sh --debug    debug build
#
# bundle-macos.sh runs it; a plain `cargo build` or `cargo test` does not need it, since
# only `tauri build --config src-tauri/tauri.bundle.conf.json` asks for the file.
set -euo pipefail

cd "$(dirname "$0")/.."
REPO_ROOT="$(cd ../.. && pwd)"

PROFILE=release
CARGO_ARGS=(--release)
if [[ "${1:-}" == "--debug" ]]; then
  PROFILE=debug
  CARGO_ARGS=()
elif [[ -n "${1:-}" ]]; then
  echo "Unknown option: $1 (use --debug or nothing)" >&2
  exit 2
fi

# The app is built for the host (no --target), so the server is too: Tauri looks for the
# file named with the same triple.
TRIPLE="$(rustc --print host-tuple)"

cargo build -p trama-mcp --locked ${CARGO_ARGS[@]+"${CARGO_ARGS[@]}"}

mkdir -p "$REPO_ROOT/target/sidecar"
cp "$REPO_ROOT/target/$PROFILE/trama-mcp" "$REPO_ROOT/target/sidecar/trama-mcp-$TRIPLE"
echo "trama-mcp ($PROFILE, $TRIPLE): $REPO_ROOT/target/sidecar/trama-mcp-$TRIPLE"
