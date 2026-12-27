/** Sift stays removable: scripts/sift-boundary.py names each use of it outside its own folders and the five allowed places. */
import { spawnSync } from 'node:child_process';
import { cpSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';

import { afterAll, beforeAll, describe, expect, it } from 'vitest';

const ROOT = resolve(__dirname, '../..');
const CHECK = join(ROOT, 'scripts/sift-boundary.py');
let copy: string;

function check(folder: string) {
  const { status, stdout, stderr } = spawnSync('python3', [CHECK, folder], { encoding: 'utf8' });
  return { status, said: stdout + stderr };
}

beforeAll(() => {
  copy = mkdtempSync(join(tmpdir(), 'sift-boundary-'));
  for (const folder of ['src', 'server/src', 'public']) cpSync(join(ROOT, folder), join(copy, folder), { recursive: true });
});
afterAll(() => rmSync(copy, { recursive: true, force: true }));

describe('the boundary of Sift', () => {
  /// given: the repository
  /// when: the script reads it
  /// then: it finds the five allowed uses and no other
  it('holds in this repository', () => {
    const { status, said } = check(ROOT);
    expect(said).toMatch(/\b5 allowed uses\b/);
    expect(status, said).toBe(0);
  });

  /// given: a copy of the sources with one more use of Sift, in the server, a page, a component or a public file
  /// when: the script reads the copy
  /// then: it fails and names the file and line
  it.each([
    ['server/src/workbench/planted.rs', 'use crate::sift::queue;\n'],
    ['server/src/routes/planted.rs', '// one\nlet place = "/api/sift/videos";\n'],
    ['src/components/planted.tsx', "import { Card } from '@/sift/card';\n"],
    ['src/workbench/planted.ts', "export const page = '/sift/video';\n"],
    ['public/planted.js', "fetch('/api/sift/status');\n"],
  ])('finds a use planted in %s', (file, text) => {
    mkdirSync(dirname(join(copy, file)), { recursive: true });
    writeFileSync(join(copy, file), text);
    const { status, said } = check(copy);
    rmSync(join(copy, file));
    expect(status).toBe(1);
    expect(said).toContain(`${file}:${text.trimEnd().split('\n').length}`);
  });
});
