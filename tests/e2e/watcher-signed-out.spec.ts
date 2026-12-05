/**
 * A watcher whose account cannot run it (docs/designs/ledgers-and-watchers.md),
 * end to end through the real app: its runs fail for the account, it is not
 * paused, and its card says why it cannot run.
 *
 *   BEADS_E2E_ACP_ADAPTERS="$PWD/tests/fixtures/acp-adapters" \
 *   CLAUDE_PATH="$PWD/server/tests/fixtures/watchers/claude-signed-out" \
 *     scripts/workbench-e2e.sh tests/e2e/watcher-signed-out.spec.ts
 */
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type APIRequestContext } from '@playwright/test';

type Project = { id: string; path: string };

const ROOT = join(__dirname, '..', '.workbench-run-watcher-signed-out');
const SHOTS = 'tests/results/watcher-signed-out';

test.skip(
  !process.env.BEADS_E2E_ACP_ADAPTERS?.includes('tests/fixtures/acp-adapters') || !process.env.CLAUDE_PATH?.includes('claude-signed-out'),
  'needs the scripted ACP agent and the signed-out watcher stand-in; see the comment above',
);

let project: Project | undefined;

test.beforeAll(async ({ request }) => {
  rmSync(ROOT, { recursive: true, force: true });
  mkdirSync(ROOT, { recursive: true });
  writeFileSync(join(ROOT, 'README.md'), 'fixture\n');
  const made = await request.post('/api/projects', { data: { name: 'watcher signed out fixture', path: ROOT, isTest: true } });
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

async function post(request: APIRequestContext, path: string, data: Record<string, unknown>) {
  const answer = await request.post(path, { data });
  expect(answer.ok(), await answer.text()).toBe(true);
  return answer.json();
}

test('a watcher its account cannot run is not paused and says why', async ({ page, request }) => {
  test.setTimeout(240_000);
  mkdirSync(SHOTS, { recursive: true });
  const chat = ((await post(request, '/api/workbench/command', {
    type: 'session.start', projectId: project!.id, projectPath: project!.path, provider: 'claude', title: 'Tiles',
  })) as { id: string }).id;
  await post(request, '/api/workbench/watchers', { action: 'add', session: chat, preset: 'verification', triggers: { cooldownSeconds: 0 } });
  const list = async () => (await post(request, '/api/workbench/watchers', { action: 'list', session: chat })).watchers[0];
  const runs = async () => (await post(request, '/api/workbench/watchers', { action: 'runs', session: chat, watcher: 'verification' })).runs.length;
  for (let n = 1; n <= 3; n += 1) {
    await post(request, '/api/workbench/watchers', { action: 'run', session: chat, watcher: 'verification' });
    await expect.poll(runs, { timeout: 30_000 }).toBeGreaterThanOrEqual(n);
    await expect.poll(async () => (await list()).status, { timeout: 30_000 }).not.toBe('checking');
  }
  expect((await list()).paused).toBe(false);

  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(`/project?id=${project!.id}&tab=chat&chat=${chat}`);
  await page.getByTestId('chat-tab').waitFor({ timeout: 120_000 });
  const show = page.getByRole('button', { name: 'Show chat details' });
  if (await show.isVisible()) await show.click();
  const card = page.getByRole('region', { name: 'Watchers' }).getByRole('listitem', { name: 'Verification guard' });
  await expect(card).toBeVisible({ timeout: 15_000 });
  await page.waitForTimeout(500);
  await card.screenshot({ path: `${SHOTS}/${process.env.SHOT_NAME ?? 'card'}.png` });
  await expect(card.locator('[data-slot="watcher-unavailable-reason"]')).toContainText('OAuth session expired');
  await post(request, '/api/workbench/command', { type: 'session.stop', sessionId: chat }).catch(() => undefined);
});
