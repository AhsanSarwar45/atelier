/**
 * Topic ledgers and watchers, end to end, through the real `atelier tool
 * ledger` and `atelier tool watcher` commands and the chat's details
 * (docs/designs/ledgers-and-watchers.md).
 *
 * - An agent's chat makes a topic, attaches to it and records entries.
 * - The chat's details show a Watchers section; a watcher added from the
 *   command line appears there and can be paused and resumed.
 * - The Ledger view shows the charter and the entries, filters them by
 *   type, and opens the chat an entry came from.
 * - At phone width nothing in either overflows the screen.
 *
 *   BEADS_E2E_ACP_ADAPTERS="$PWD/tests/fixtures/acp-adapters" \
 *     scripts/workbench-e2e.sh tests/e2e/ledger-and-watchers.spec.ts
 */
import { execFileSync } from 'node:child_process';
import { mkdirSync, rmSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

type Project = { id: string; path: string };

const ROOT = join(__dirname, '..', '.workbench-run-ledger');
const SHOTS = 'tests/results/ledger-and-watchers';
const ATELIER = join(__dirname, '..', '..', 'server', 'target', 'debug', 'atelier');

test.skip(
  !process.env.BEADS_E2E_ACP_ADAPTERS?.includes('tests/fixtures/acp-adapters'),
  'needs the scripted ACP agent; see the comment above',
);

test.describe.configure({ mode: 'serial' });

let project: Project | undefined;

test.beforeAll(async ({ request }) => {
  rmSync(ROOT, { recursive: true, force: true });
  mkdirSync(join(ROOT, 'src'), { recursive: true });
  require('node:fs').writeFileSync(join(ROOT, 'src', 'tiles.rs'), 'fn lookup() {}\n');
  const git = (...args: string[]) =>
    execFileSync('git', ['-C', ROOT, '-c', 'user.name=Test', '-c', 'user.email=t@example.test', '-c', 'commit.gpgsign=false', ...args]);
  git('init', '-q', '-b', 'main');
  git('add', '-A');
  git('commit', '-qm', 'start');
  const made = await request.post('/api/projects', { data: { name: 'ledger fixture', path: ROOT, isTest: true } });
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

/** `atelier tool AREA ARGS` run as chat `chat` in the project's folder; its output. */
function tool(chat: string, area: string, args: string[], input = ''): string {
  return execFileSync(ATELIER, ['tool', area, ...args], {
    input,
    cwd: ROOT,
    encoding: 'utf8',
    env: { ...process.env, ATELIER_PORT: process.env.BEADS_WEB_PORT, ATELIER_CHAT_SESSION_ID: chat },
  });
}

async function command(request: APIRequestContext, data: Record<string, unknown>) {
  const answer = await request.post('/api/workbench/command', { data });
  expect(answer.ok(), await answer.text()).toBe(true);
  return answer.json();
}

/** Open the chat's details unless they are: a wide screen starts with them open. */
async function openDetails(page: Page) {
  const show = page.getByRole('button', { name: 'Show chat details' });
  if (await show.isVisible()) await show.click();
}

test('a chat records a ledger, shows its watchers, and the ledger view filters and links', async ({ page, request }) => {
  test.setTimeout(240_000);
  mkdirSync(SHOTS, { recursive: true });
  const start = async (title: string) =>
    ((await command(request, { type: 'session.start', projectId: project!.id, projectPath: project!.path, brand: 'claude', title })) as { id: string }).id;
  const tiles = await start('Tiles');
  const bench = await start('Bench');
  const head = execFileSync('git', ['-C', ROOT, 'rev-parse', 'HEAD'], { encoding: 'utf8' }).trim();

  // 1. Agents make a topic, attach, and record entries from two chats.
  expect(tool(tiles, 'ledger', ['topic', 'create', 'tiles', '--name', 'Tile lookup speed'])).toContain('tiles');
  tool(tiles, 'ledger', ['attach', 'tiles']);
  tool(bench, 'ledger', ['attach', 'tiles']);
  // The agent only proposes the charter; the owner approves it in the Ledger view.
  expect(tool(tiles, 'ledger', ['charter', 'set'], JSON.stringify({
    goal: 'Tile lookup below 2 ms', done_when: ['bench median below 2 ms'], constraints: [], non_goals: ['Not rewriting the renderer'],
  }))).toContain('Proposed');
  tool(tiles, 'ledger', ['add', 'tiles'], JSON.stringify({
    type: 'tried', approach: 'Cache the tile index in a HashMap', commit: head, expected: 'below 2 ms', actual: '9 ms',
    evidence: 'cargo bench tile_lookup: median 9.1 ms over 20 runs',
    explanation: 'The profile shows 80% of the time hashing 64-byte keys', verdict: 'discarded', files: ['src/tiles.rs'],
  }));
  tool(bench, 'ledger', ['add', 'tiles'], JSON.stringify({
    type: 'measured', metric: 'tile lookup', unit: 'ms', input: 'city.map', method: 'cargo bench tile_lookup',
    hardware: 'test box', build: 'release', commit: head, files: ['src/tiles.rs'],
    result: { runs: 20, warmup: 3, min: 8.7, median: 9.1, max: 9.6 },
  }));
  expect(tool(tiles, 'ledger', ['search', 'tiles', 'HashMap'])).toContain('Cache the tile index in a HashMap');

  // 2. A watcher added from the command line shows in the chat's details.
  tool(tiles, 'watcher', ['add', 'redundancy']);
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(`/project?id=${project!.id}&tab=chat&chat=${tiles}`);
  await page.getByTestId('chat-tab').waitFor({ timeout: 120_000 });
  await openDetails(page);
  const section = page.getByRole('region', { name: 'Watchers' });
  const guard = section.getByRole('listitem', { name: 'Redundancy guard' });
  await expect(guard).toBeVisible({ timeout: 15_000 });
  await expect(guard).toContainText('Not run yet');
  await page.screenshot({ path: `${SHOTS}/1-watchers.png`, fullPage: true });
  await guard.getByRole('button', { name: 'Pause' }).click();
  // A paused watcher goes behind the toggle finished subagents use.
  await section.getByRole('button', { name: 'Show 1 paused' }).click();
  await expect(guard).toContainText('Paused');
  expect(tool(tiles, 'watcher', ['list'])).toMatch(/redundancy\s+paused/);
  await guard.getByRole('button', { name: 'Resume' }).click();
  await expect(guard).not.toContainText('Paused');

  // 3. The Ledger view: charter, entries, filter, link to the source chat.
  await page.getByRole('tab', { name: 'Ledger' }).click();
  const charter = page.getByRole('region', { name: 'Charter' });
  await expect(charter).toContainText('No charter');
  await charter.getByRole('button', { name: 'Approve' }).click();
  await expect(charter.getByRole('button', { name: 'Approve' })).toHaveCount(0);
  expect(tool(tiles, 'ledger', ['charter', 'show'])).toContain('Tile lookup below 2 ms');
  await expect(charter).toContainText('Tile lookup below 2 ms');
  await expect(charter).toContainText('Not rewriting the renderer');
  const entries = page.getByRole('list', { name: 'Entries' }).getByRole('listitem');
  await expect(entries).toHaveCount(2);
  await page.screenshot({ path: `${SHOTS}/2-ledger.png`, fullPage: true });
  await page.getByRole('radio', { name: 'Measured' }).click();
  await expect(entries).toHaveCount(1);
  await entries.first().getByRole('link', { name: 'Bench' }).click();
  await expect(page).toHaveURL(new RegExp(`chat=${bench}`));

  // 4. At phone width, nothing in the details overflows the screen.
  await page.goto(`/project?id=${project!.id}&tab=chat&chat=${tiles}`);
  await page.setViewportSize({ width: 390, height: 844 });
  await page.getByTestId('chat-tab').waitFor({ timeout: 60_000 });
  await openDetails(page);
  for (const view of ['Agents', 'Ledger']) {
    await page.getByRole('tab', { name: view }).click();
    const overflow = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
    expect(overflow, `${view} view overflows at phone width`).toBeLessThanOrEqual(0);
    await page.screenshot({ path: `${SHOTS}/3-phone-${view.toLowerCase()}.png`, fullPage: true });
  }

  // 5. Keyboard: the watcher's controls are reached and used with the keyboard.
  await page.getByRole('tab', { name: 'Agents' }).click();
  const pause = page.getByRole('region', { name: 'Watchers' }).getByRole('button', { name: 'Pause' });
  await pause.focus();
  await page.keyboard.press('Enter');
  const paused = page.getByRole('region', { name: 'Watchers' }).getByRole('button', { name: 'Show 1 paused' });
  await paused.focus();
  await page.keyboard.press('Enter');
  await expect(page.getByRole('region', { name: 'Watchers' }).getByRole('listitem', { name: 'Redundancy guard' })).toContainText('Paused');
});
