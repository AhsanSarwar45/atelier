/**
 * The Ledger view and the Watchers list say "Loading…" while their first
 * read is on its way, never "No entries" or "No watchers", and offer Retry
 * when that read fails.
 *
 * The reads are delayed here so the wait can be seen; a slow server or a
 * long ledger does the same in real use.
 *
 *     scripts/workbench-e2e.sh tests/e2e/the-ledger-says-it-is-loading.spec.ts
 */
import { execFileSync } from 'node:child_process';
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type Route } from '@playwright/test';

type Project = { id: string; path: string };

const ROOT = join(__dirname, '..', '.workbench-run-ledger-loading');
const SHOTS = 'tests/results/the-ledger-says-it-is-loading';
const ATELIER = join(__dirname, '..', '..', 'server', 'target', 'debug', 'atelier');

test.describe.configure({ mode: 'serial' });

let project: Project | undefined;

test.beforeAll(async ({ request }) => {
  rmSync(ROOT, { recursive: true, force: true });
  mkdirSync(ROOT, { recursive: true });
  writeFileSync(join(ROOT, 'README.md'), 'fixture\n');
  const git = (...args: string[]) =>
    execFileSync('git', ['-C', ROOT, '-c', 'user.name=Test', '-c', 'user.email=t@example.test', '-c', 'commit.gpgsign=false', ...args]);
  git('init', '-q', '-b', 'main');
  git('add', '-A');
  git('commit', '-qm', 'start');
  const made = await request.post('/api/projects', { data: { name: 'ledger loading fixture', path: ROOT, isTest: true } });
  expect(made.status(), await made.text()).toBe(201);
  project = (await made.json()) as Project;
});

test.afterAll(async ({ request }) => {
  if (project) await request.delete(`/api/projects/${project.id}`, { timeout: 10_000 }).catch(() => undefined);
  rmSync(ROOT, { recursive: true, force: true });
});

test.beforeEach(async ({ page }) => {
  await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
    if (route.request().method() !== 'GET') return route.continue();
    const url = new URL(route.request().url());
    url.searchParams.set('include_test', 'true');
    await route.continue({ url: url.toString() });
  });
});

function tool(chat: string, area: string, args: string[], input = ''): string {
  return execFileSync(ATELIER, ['tool', area, ...args], {
    input,
    cwd: ROOT,
    encoding: 'utf8',
    env: { ...process.env, ATELIER_PORT: process.env.BEADS_WEB_PORT, ATELIER_CHAT_SESSION_ID: chat },
  });
}

test('the ledger and watchers say they are loading, then show what they hold, and offer retry on failure', async ({ page, request }) => {
  test.setTimeout(240_000);
  mkdirSync(SHOTS, { recursive: true });
  const started = await request.post('/api/workbench/command', {
    data: { type: 'session.start', projectId: project!.id, projectPath: project!.path, provider: 'claude', title: 'Tiles' },
  });
  expect(started.ok(), await started.text()).toBe(true);
  const chat = ((await started.json()) as { id: string }).id;
  tool(chat, 'ledger', ['topic', 'create', 'tiles', '--name', 'Tile lookup speed']);
  tool(chat, 'ledger', ['attach', 'tiles']);
  const head = execFileSync('git', ['-C', ROOT, 'rev-parse', 'HEAD'], { encoding: 'utf8' }).trim();
  tool(chat, 'ledger', ['add', 'tiles'], JSON.stringify({
    type: 'tried', approach: 'Cache the tile index in a HashMap', commit: head, expected: 'below 2 ms', actual: '9 ms',
    evidence: 'cargo bench tile_lookup: median 9.1 ms over 20 runs',
    explanation: 'Hashing 64-byte keys takes most of the time', verdict: 'discarded', files: ['README.md'],
  }));
  tool(chat, 'watcher', ['add', 'redundancy']);

  // Hold every ledger and watcher read until released, or fail them.
  let mode: 'hold' | 'fail' | 'pass' = 'hold';
  const pending: Route[] = [];
  await page.route(/\/api\/workbench\/(ledger|watchers)$/, async (route) => {
    if (mode === 'pass') return route.continue();
    if (mode === 'fail') return route.fulfill({ status: 500, body: 'down' });
    pending.push(route);
  });

  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(`/project?id=${project!.id}&tab=chat&chat=${chat}`);
  await page.getByTestId('chat-tab').waitFor({ timeout: 120_000 });
  const show = page.getByRole('button', { name: 'Show chat details' });
  if (await show.isVisible()) await show.click();

  const watchers = page.getByRole('region', { name: 'Watchers' });
  await expect(watchers.getByRole('status')).toHaveText('Loading…', { timeout: 15_000 });
  await expect(watchers).not.toContainText('No watchers');

  await page.getByRole('tab', { name: 'Ledger' }).click();
  const ledger = page.getByTestId('ledger-view');
  await ledger.waitFor({ timeout: 15_000 });
  await page.screenshot({ path: `${SHOTS}/1-loading.png` });
  await expect(ledger.getByRole('status')).toHaveText('Loading…');
  await expect(ledger).not.toContainText('No entries');

  // The reads arrive: the entry shows.
  mode = 'pass';
  for (const route of pending.splice(0)) await route.continue();
  await expect(ledger.getByTestId('ledger-entry')).toHaveCount(1, { timeout: 15_000 });
  await expect(ledger.getByRole('status')).toHaveCount(0);
  await page.screenshot({ path: `${SHOTS}/2-loaded.png` });

  // A failed first read offers Retry, and Retry reads it.
  mode = 'fail';
  await page.reload();
  await page.getByTestId('chat-tab').waitFor({ timeout: 120_000 });
  if (await show.isVisible()) await show.click();
  await page.getByRole('tab', { name: 'Ledger' }).click();
  await expect(ledger.getByRole('alert')).toHaveText("Couldn't load the ledger", { timeout: 15_000 });
  await page.screenshot({ path: `${SHOTS}/3-failed.png` });
  mode = 'pass';
  await ledger.getByRole('button', { name: 'Retry' }).click();
  await expect(ledger.getByTestId('ledger-entry')).toHaveCount(1, { timeout: 15_000 });
});
