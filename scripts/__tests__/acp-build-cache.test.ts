import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { appendFileSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';

import { afterEach, describe, expect, it } from 'vitest';

const SCRIPTS = resolve(process.cwd(), 'scripts');
const TARGET = 'x86_64-unknown-linux-gnu';
// A provider whose own program speaks ACP has no adapter to build.
const PROVIDERS = readdirSync(join(SCRIPTS, 'providers'))
  .filter(id => existsSync(join(SCRIPTS, 'providers', id, 'adapter'))).sort();
const PINS = Object.fromEntries(PROVIDERS.map(id => [
  id, JSON.parse(readFileSync(join(SCRIPTS, 'providers', id, 'adapter', 'pin.json'), 'utf8')) as Record<'program' | 'version' | 'commit', string>,
]));
const FILES = Object.values(PINS).map(pin => pin.program);
let roots: string[] = [];

function sha256(path: string): string {
  return createHash('sha256').update(readFileSync(path)).digest('hex');
}

function folder(): string {
  const root = mkdtempSync(join(tmpdir(), 'atelier-acp-cache-test-'));
  roots.push(root);
  return root;
}

function run(output: string, mode: '--cache-only' | '--cache-info', cache?: string, scripts = SCRIPTS) {
  const result = spawnSync(process.execPath, [join(scripts, 'build-acp-adapters.mjs'), TARGET, output, mode], {
    encoding: 'utf8',
    env: { ...process.env, ...(cache ? { ATELIER_ACP_BUILD_CACHE: cache } : {}) },
  });
  if (result.error) throw result.error;
  return result;
}

interface Info { builderFingerprint: string; reusable: string[]; cargoTargets: Record<string, string> }

function info(output: string, cache?: string, scripts?: string): Info {
  const result = run(output, '--cache-info', cache, scripts);
  expect(result.status, result.stderr).toBe(0);
  return JSON.parse(result.stdout) as Info;
}

function completeBundle(root: string, fingerprint = info(join(root, 'none')).builderFingerprint): string {
  const output = join(root, 'bundle');
  mkdirSync(output, { recursive: true });
  for (const file of FILES) writeFileSync(join(output, file), `complete ${file}\n`);
  writeFileSync(join(output, 'manifest.json'), `${JSON.stringify({
    schema: 2,
    target: TARGET,
    builderFingerprint: fingerprint,
    adapters: Object.fromEntries(Object.entries(PINS).map(([id, { version, commit }]) => [id, { version, commit }])),
    files: Object.fromEntries(FILES.map(file => [file, { sha256: sha256(join(output, file)) }])),
  })}\n`);
  return output;
}

afterEach(() => {
  for (const root of roots) rmSync(root, { recursive: true, force: true });
  roots = [];
});

describe('the local ACP build cache', () => {
  it('reuses a complete bundle only while every executable and builder input matches', () => {
    const root = folder();
    const output = completeBundle(root);

    const hit = run(output, '--cache-only');
    expect(hit.status, hit.stderr).toBe(0);
    expect(hit.stdout).toContain('ACP adapter bundle is current');

    for (const file of FILES) {
      completeBundle(root);
      writeFileSync(join(output, file), 'tampered\n');
      const changedFile = run(output, '--cache-only');
      expect(changedFile.status, file).toBe(3);
      expect(changedFile.stderr).toContain('cache miss');
    }

    const stale = completeBundle(root, 'old-builder');
    const changedBuilder = run(stale, '--cache-only');
    expect(changedBuilder.status).toBe(3);
  });

  it('counts the builder and every file of an adapter as an input', () => {
    const root = folder();
    const scripts = join(root, 'scripts');
    cpSync(join(SCRIPTS, 'providers'), join(scripts, 'providers'), { recursive: true });
    cpSync(join(SCRIPTS, 'build-acp-adapters.mjs'), join(scripts, 'build-acp-adapters.mjs'));
    const inputs = ['build-acp-adapters.mjs', ...PROVIDERS.flatMap(id =>
      readdirSync(join(scripts, 'providers', id, 'adapter')).map(name => join('providers', id, 'adapter', name)))];
    const seen = new Set([info(join(root, 'none'), undefined, scripts).builderFingerprint]);
    for (const input of inputs) {
      appendFileSync(join(scripts, input), '\n');
      seen.add(info(join(root, 'none'), undefined, scripts).builderFingerprint);
    }
    expect(inputs.length).toBeGreaterThan(PROVIDERS.length * 2);
    expect(seen.size).toBe(inputs.length + 1);
  });

  it('keeps Cargo artifacts outside disposable sources and keys them by target and revision', () => {
    const root = folder();
    const cache = join(root, 'persistent');
    const first = info(join(root, 'one'), cache).cargoTargets;
    expect(first).toEqual(info(join(root, 'two'), cache).cargoTargets);
    expect(Object.keys(first)).toEqual(['local']);
    for (const [id, path] of Object.entries(first)) {
      expect(path).toContain(cache);
      expect(path).toContain(TARGET);
      expect(path.endsWith(PINS[id].commit)).toBe(true);
    }
  });

  it('reuses an unpatched executable independently when another adapter input changes', () => {
    const root = folder();
    const output = completeBundle(root, 'changed-bundle-builder');
    expect(info(output).reusable).toEqual(['local']);

    writeFileSync(join(output, PINS.local.program), 'tampered\n');
    expect(info(output).reusable).toEqual([]);

    completeBundle(root, 'changed-bundle-builder');
    const manifestPath = join(output, 'manifest.json');
    const manifest = JSON.parse(readFileSync(manifestPath, 'utf8'));
    manifest.adapters.local.commit = 'different-pin';
    writeFileSync(manifestPath, JSON.stringify(manifest));
    expect(info(output).reusable).toEqual([]);
  });
});
