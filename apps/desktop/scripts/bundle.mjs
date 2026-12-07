// `npm run bundle`: builds the app for distribution on this system, with trama-mcp in it
// (scripts/build-mcp-sidecar.mjs), and checks the result.
//
//   npm run bundle               release build
//   npm run bundle -- --debug    debug build (faster), named "Trama Dev" with the DEV icon
//                                and its own identifier (tauri.debug.conf.json), so its
//                                own library and settings
//
// - macOS: scripts/bundle-macos.sh, which signs Trama.app and the .dmg with a stable
//   identity and verifies the signature (docs/development/macos-signing.md).
// - Windows: an NSIS installer (`Trama_<version>_x64-setup.exe`), not signed, that
//   installs for the current user without asking for administrator rights.
//
// Both print the version, the identifier, the path of what was built and its SHA-256.
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs';
import { join } from 'node:path';
import {
  appDir,
  buildSidecar,
  cargoTargetDir,
  exeSuffix,
  fail,
  repoRoot,
  run,
} from './build-mcp-sidecar.mjs';

const RELEASE_ID = 'io.github.lorenzotricaricoo.trama';
const DEV_ID = `${RELEASE_ID}.dev`;

const args = process.argv.slice(2);
if (args.length > 1 || (args.length === 1 && args[0] !== '--debug')) {
  console.error(`Unknown option: ${args.join(' ')} (use --debug or nothing)`);
  process.exit(2);
}
const debug = args[0] === '--debug';

if (process.platform === 'darwin') {
  // The macOS script signs and verifies the bundle; it runs unchanged.
  const result = spawnSync('bash', ['scripts/bundle-macos.sh', ...args], {
    cwd: appDir,
    stdio: 'inherit',
  });
  process.exit(result.status ?? 1);
}
if (process.platform !== 'win32') {
  fail(`npm run bundle builds for macOS and Windows; ${process.platform} has no bundle yet.`);
}

const profile = debug ? 'debug' : 'release';
const appName = debug ? 'Trama Dev' : 'Trama';
const expectedId = debug ? DEV_ID : RELEASE_ID;

// SHERPA_ONNX_LIB_DIR makes crates/core/build.rs link the libraries in that folder without
// checking them. A release links only the pinned, checksum-verified ones.
if (!debug && process.env.SHERPA_ONNX_LIB_DIR !== undefined) {
  fail(
    'SHERPA_ONNX_LIB_DIR is set: a release must link the pinned, checksum-verified\n' +
      'sherpa-onnx libraries. Unset it and run again (it is for development builds only).',
  );
}

// The same version everywhere: the app, the Rust crates and the frontend package.
const readJson = (path) => JSON.parse(readFileSync(path, 'utf8'));
const tauriConfig = readJson(join(appDir, 'src-tauri', 'tauri.conf.json'));
const appVersion = tauriConfig.version;
const npmVersion = readJson(join(appDir, 'package.json')).version;
const cargoVersion = readFileSync(join(repoRoot, 'Cargo.toml'), 'utf8').match(
  /^version = "(.*)"$/m,
)?.[1];
if (!appVersion || appVersion !== npmVersion || appVersion !== cargoVersion) {
  fail(
    `Versions differ: tauri.conf.json '${appVersion}', package.json '${npmVersion}',\n` +
      `Cargo.toml '${cargoVersion}'.`,
  );
}

// The identifier names the data folder (library, models, settings). A development bundle
// with the released identifier would open the real library.
const config = debug ? readJson(join(appDir, 'src-tauri', 'tauri.debug.conf.json')) : tauriConfig;
if (config.identifier !== expectedId || config.productName !== appName) {
  fail(
    `Wrong identifier: the ${profile} build would be '${config.productName}' ` +
      `(${config.identifier}), expected '${appName}' (${expectedId}).`,
  );
}

// trama-mcp ships in the install folder, next to the app (tauri.bundle.conf.json).
buildSidecar(profile);

const tauriArgs = ['build'];
if (debug) {
  tauriArgs.push('--debug', '--config', 'src-tauri/tauri.debug.conf.json');
}
tauriArgs.push('--config', 'src-tauri/tauri.bundle.conf.json', '--bundles', 'nsis');
const tauriCli = join(appDir, 'node_modules', '@tauri-apps', 'cli', 'tauri.js');
run(process.execPath, [tauriCli, ...tauriArgs], { cwd: appDir });

const outDir = join(cargoTargetDir(), profile);
const nsisDir = join(outDir, 'bundle', 'nsis');
const installerName = `${appName}_${appVersion}_x64-setup.exe`;
const installer = join(nsisDir, installerName);
if (!existsSync(installer)) {
  const found = existsSync(nsisDir) ? readdirSync(nsisDir).join(', ') : 'nothing';
  fail(`Missing: ${installer} (found in ${nsisDir}: ${found}).`);
}

// Tauri copies the server next to the app's executable before it packs the installer,
// which installs both into the same folder.
const mcp = join(outDir, `trama-mcp${exeSuffix}`);
if (!existsSync(mcp)) {
  fail(`Missing: ${mcp} (bundle.externalBin in tauri.bundle.conf.json).`);
}

const sha256 = createHash('sha256').update(readFileSync(installer)).digest('hex');
const mebibytes = (statSync(installer).size / 1024 / 1024).toFixed(1);
console.log();
console.log(`Version:     ${appVersion}`);
console.log(`Identifier:  ${config.identifier}`);
console.log(`Installer:   ${installer} (${mebibytes} MiB, not signed)`);
console.log(`MCP server:  ${mcp}, installed next to ${appName}`);
console.log(`SHA-256:     ${sha256}`);
