// Builds trama-mcp and puts it where the bundle takes it from (bundle.externalBin in
// src-tauri/tauri.bundle.conf.json): target/sidecar/trama-mcp-<target triple>, with
// `.exe` on Windows, at the repository root. Tauri copies it next to the app's
// executable: Trama.app/Contents/MacOS/trama-mcp on macOS (signed with the app), the
// install folder on Windows.
//
//   node scripts/build-mcp-sidecar.mjs            release build
//   node scripts/build-mcp-sidecar.mjs --debug    debug build
//
// The bundle scripts run it; a plain `cargo build` or `cargo test` does not need it,
// since only `tauri build --config src-tauri/tauri.bundle.conf.json` asks for the file.
// The binary is built wherever Cargo builds (CARGO_TARGET_DIR included); only the copy
// the bundle reads goes to target/sidecar.
import { spawnSync } from 'node:child_process';
import { copyFileSync, mkdirSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

/** apps/desktop, where the npm scripts run. */
export const appDir = resolve(dirname(fileURLToPath(import.meta.url)), '..');
/** The repository root. */
export const repoRoot = resolve(appDir, '..', '..');

/** `.exe` on Windows, nothing elsewhere. */
export const exeSuffix = process.platform === 'win32' ? '.exe' : '';

/** Runs a command, printing its output; stops the script if it fails. */
export function run(command, args, options = {}) {
  const result = spawnSync(command, args, { stdio: 'inherit', ...options });
  if (result.error) {
    fail(`Cannot run ${command}: ${result.error.message}`);
  }
  if (result.status !== 0) {
    process.exit(result.status ?? 1);
  }
}

/** Runs a command and returns what it printed on stdout, trimmed. */
function output(command, args, options = {}) {
  const result = spawnSync(command, args, {
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'inherit'],
    maxBuffer: 64 * 1024 * 1024,
    ...options,
  });
  if (result.error || result.status !== 0) {
    fail(`${command} ${args.join(' ')} failed.`);
  }
  return result.stdout.trim();
}

/** Prints the message on stderr and stops with an error. */
export function fail(message) {
  console.error(message);
  process.exit(1);
}

/** Where Cargo builds: `target` at the root, or CARGO_TARGET_DIR (or its config). */
export function cargoTargetDir() {
  const metadata = output('cargo', ['metadata', '--format-version', '1', '--no-deps'], {
    cwd: repoRoot,
  });
  return JSON.parse(metadata).target_directory;
}

/** The triple Rust builds for by default: the app is built for the host, so the server is too. */
function hostTriple() {
  return output('rustc', ['--print', 'host-tuple']);
}

/** Builds trama-mcp for `profile` (`release` or `debug`); returns the path of the copy. */
export function buildSidecar(profile) {
  const cargoArgs = ['build', '-p', 'trama-mcp', '--locked'];
  if (profile === 'release') {
    cargoArgs.push('--release');
  }
  run('cargo', cargoArgs, { cwd: repoRoot });

  const triple = hostTriple();
  const built = join(cargoTargetDir(), profile, `trama-mcp${exeSuffix}`);
  const sidecarDir = join(repoRoot, 'target', 'sidecar');
  const copy = join(sidecarDir, `trama-mcp-${triple}${exeSuffix}`);
  mkdirSync(sidecarDir, { recursive: true });
  copyFileSync(built, copy);
  console.log(`trama-mcp (${profile}, ${triple}): ${copy}`);
  return copy;
}

if (import.meta.main) {
  const [option, ...rest] = process.argv.slice(2);
  if (rest.length > 0 || (option !== undefined && option !== '--debug')) {
    console.error(`Unknown option: ${process.argv.slice(2).join(' ')} (use --debug or nothing)`);
    process.exit(2);
  }
  buildSidecar(option === '--debug' ? 'debug' : 'release');
}
