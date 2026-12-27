#!/usr/bin/env node

/**
 * Build the ACP adapters that ship with Atelier, one standalone program each.
 *
 * A provider whose agent needs one has a folder `scripts/providers/<id>/adapter/`:
 *
 *   pin.json    the program's name, and the repository, commit and version it
 *               is built from
 *   index.mjs   `verify(source)`  fails when the source no longer has what
 *                                 Atelier relies on
 *               `patch(source)`   Atelier's changes, if it needs any
 *               `typecheck`       the npm script that checks a TypeScript
 *                                 source; it is compiled with Bun
 *               `cargo`           or the package and binary of a Rust source
 *               `manifest`        what the bundle's manifest says about it
 *
 * Every file in that folder is an input of the build.
 */

import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { chmodSync, cpSync, existsSync, mkdtempSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { basename, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const TARGETS = Object.freeze({
  'aarch64-apple-darwin': {
    bun: 'bun-darwin-arm64', exe: '',
  },
  'x86_64-apple-darwin': {
    bun: 'bun-darwin-x64-baseline', exe: '',
  },
  'x86_64-unknown-linux-gnu': {
    bun: 'bun-linux-x64-baseline', exe: '',
  },
  'x86_64-pc-windows-msvc': {
    bun: 'bun-windows-x64-baseline', exe: '.exe',
  },
});
const WIRE = 1;
const BUILDER = fileURLToPath(import.meta.url);
const PROVIDERS = fileURLToPath(new URL('./providers/', import.meta.url));

const adapters = await Promise.all(readdirSync(PROVIDERS).sort()
  .map(id => ({ id, folder: join(PROVIDERS, id, 'adapter') }))
  .filter(({ folder }) => existsSync(folder))
  .map(async ({ id, folder }) => ({
    id,
    inputs: readdirSync(folder).sort().map(name => join(folder, name)),
    pin: JSON.parse(readFileSync(join(folder, 'pin.json'), 'utf8')),
    ...(await import(pathToFileURL(join(folder, 'index.mjs')).href)).default,
  })));

function run(command, args, cwd, env = process.env) {
  const result = spawnSync(command, args, { cwd, env, stdio: 'inherit', shell: false });
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error(`${command} ${args.join(' ')} failed with ${result.status}`);
}

function acpWireVersion(source) {
  const result = spawnSync(process.execPath, ['-e', 'console.log(require("@agentclientprotocol/sdk").PROTOCOL_VERSION)'], {
    cwd: source, encoding: 'utf8', shell: false,
  });
  if (result.status !== 0) throw new Error(`could not read ACP wire version from ${source}: ${result.stderr}`);
  return result.stdout.trim();
}

function clonePinned({ pin, cargo }, destination) {
  run('git', ['clone', '--filter=blob:none', '--no-checkout', pin.repository, destination]);
  run('git', ['checkout', '--detach', pin.commit], destination);
  if (cargo) return;
  // These repositories are source inputs to Bun, not npm-delivered runtime
  // applications. Running transitive lifecycle scripts here lets unrelated
  // host tools affect a supposedly pinned release (esbuild's installer will,
  // for example, accept an executable from PATH and then reject its version).
  // Bun compilation below is the authoritative dependency check.
  run('npm', ['ci', '--ignore-scripts'], destination);
  const wire = acpWireVersion(destination);
  if (wire !== String(WIRE)) {
    throw new Error(`${pin.program} speaks ACP wire version ${wire}; audit and upgrade the Rust connector before release`);
  }
}

function sha256(path) {
  return createHash('sha256').update(readFileSync(path)).digest('hex');
}

function executable({ pin }) {
  return `${pin.program}${platform.exe}`;
}

function readManifest() {
  try {
    const manifest = JSON.parse(readFileSync(join(output, 'manifest.json'), 'utf8'));
    return manifest.schema === 2 && manifest.target === target ? manifest : null;
  } catch {
    return null;
  }
}

/** Whether the bundle holds the executable its manifest was written for. */
function isIntact(manifest, adapter) {
  const file = executable(adapter);
  return typeof manifest.files?.[file]?.sha256 === 'string'
    && existsSync(join(output, file))
    && sha256(join(output, file)) === manifest.files[file].sha256;
}

/**
 * The builder and the adapters' folders contain every pin and compatibility
 * patch, so their digest is the complete local bundle input. A hit is accepted
 * only when every promised executable still has the digest recorded when it was
 * built.
 */
function bundleIsCurrent(manifest) {
  return manifest?.builderFingerprint === builderFingerprint
    && adapters.every(adapter => isIntact(manifest, adapter));
}

/**
 * A change to the builder or to another adapter must not rebuild an executable
 * whose own source is unchanged. Without patches the pin is the whole input, so
 * the pin and the recorded digest must agree before reuse.
 */
function isReusable(manifest, adapter) {
  const built = manifest?.adapters?.[adapter.id];
  return !adapter.patch
    && built?.version === adapter.pin.version
    && built.commit === adapter.pin.commit
    && isIntact(manifest, adapter);
}

/**
 * The source clone is disposable; compiled Rust dependencies are not. Cargo owns
 * invalidation inside a cache separated by target and pinned revision, so a
 * changed pin cannot borrow incompatible artifacts.
 */
function cargoTarget({ pin }) {
  const base = process.env.XDG_CACHE_HOME
    ? resolve(process.env.XDG_CACHE_HOME)
    : join(homedir(), '.cache');
  const root = process.env.ATELIER_ACP_BUILD_CACHE
    ? resolve(process.env.ATELIER_ACP_BUILD_CACHE)
    : join(base, 'atelier', 'acp-build');
  return join(root, basename(pin.repository, '.git'), target, pin.commit);
}

function compile(adapter, source, file) {
  if (!adapter.cargo) {
    run('bun', ['build', 'src/index.ts', '--minify', '--compile', `--target=${platform.bun}`, `--outfile=${file}`], source);
    return;
  }
  const { package: name, bin } = adapter.cargo;
  const built = cargoTarget(adapter);
  mkdirSync(built, { recursive: true });
  run(
    'cargo',
    ['build', '--release', '--locked', '--target', target, '-p', name, '--bin', bin],
    source,
    { ...process.env, CARGO_TARGET_DIR: built },
  );
  cpSync(join(built, target, 'release', `${bin}${platform.exe}`), file);
}

const target = process.argv[2];
const output = resolve(process.argv[3] ?? 'dist/atelier-adapters');
const cacheOnly = process.argv[4] === '--cache-only';
const cacheInfo = process.argv[4] === '--cache-info';
const platform = TARGETS[target];
if (!platform) {
  throw new Error(`usage: build-acp-adapters.mjs <${Object.keys(TARGETS).join('|')}> [output]`);
}
const builderFingerprint = [BUILDER, ...adapters.flatMap(({ inputs }) => inputs)]
  .reduce((digest, path) => digest.update(readFileSync(path)), createHash('sha256'))
  .digest('hex');
const previous = readManifest();
if (cacheInfo) {
  console.log(JSON.stringify({
    builderFingerprint,
    reusable: adapters.filter(adapter => isReusable(previous, adapter)).map(({ id }) => id),
    cargoTargets: Object.fromEntries(adapters.filter(({ cargo }) => cargo).map(adapter => [adapter.id, cargoTarget(adapter)])),
    target,
  }));
  process.exit(0);
}
if (bundleIsCurrent(previous)) {
  console.log(`ACP adapter bundle is current: ${output}`);
  process.exit(0);
}
if (cacheOnly) {
  console.error(`ACP adapter bundle cache miss: ${output}`);
  process.exit(3);
}

const scratch = mkdtempSync(join(tmpdir(), 'atelier-acp-build-'));
try {
  const kept = join(scratch, 'kept');
  mkdirSync(kept);
  const reused = new Set(adapters.filter(adapter => isReusable(previous, adapter)));
  for (const adapter of reused) cpSync(join(output, executable(adapter)), join(kept, executable(adapter)));

  const sources = new Map(adapters.map(adapter => [adapter, join(scratch, adapter.id)]));
  for (const [adapter, source] of sources) clonePinned(adapter, source);
  for (const [adapter, source] of sources) adapter.verify(source);
  for (const [adapter, source] of sources) adapter.patch?.(source);
  // Bun deliberately transpiles without type-checking. These adapters are
  // patched at pinned source revisions, so make their own compiler contracts
  // part of the release build before producing any executable artifacts.
  for (const [adapter, source] of sources) {
    if (adapter.typecheck) run('npm', ['run', adapter.typecheck], source);
  }

  rmSync(output, { recursive: true, force: true });
  mkdirSync(output, { recursive: true });
  for (const [adapter, source] of sources) {
    const file = join(output, executable(adapter));
    if (reused.has(adapter)) {
      cpSync(join(kept, executable(adapter)), file);
      console.log(`Reused ${adapter.pin.program} ${adapter.pin.version} from the existing bundle.`);
    } else {
      compile(adapter, source, file);
    }
    if (!platform.exe) chmodSync(file, 0o755);
  }

  writeFileSync(join(output, 'manifest.json'), `${JSON.stringify({
    schema: 2,
    target,
    builderFingerprint,
    adapters: Object.fromEntries(adapters.map(({ id, pin, manifest }) => [
      id, { version: pin.version, commit: pin.commit, wireProtocol: WIRE, ...manifest },
    ])),
    files: Object.fromEntries(adapters.map(adapter => [
      executable(adapter), { sha256: sha256(join(output, executable(adapter))) },
    ])),
  }, null, 2)}\n`);
} finally {
  rmSync(scratch, { recursive: true, force: true });
}
