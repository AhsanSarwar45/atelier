/**
 * A watcher's card (docs/designs/ledgers-and-watchers.md), end to end
 * through the real app:
 *
 * - Added from the chat's details, it runs on the chat's account and model.
 * - Run now is one model call: the run is recorded, and no chat is started
 *   for it, so the card has nothing to open.
 * - Delete, after a confirmation, removes the watcher.
 * - Nothing on a card runs past its edge, at desktop or phone width.
 *
 * CLAUDE_PATH points the run at the stand-in for `claude -p`.
 *
 *   BEADS_E2E_ACP_ADAPTERS="$PWD/tests/fixtures/acp-adapters" \
 *   CLAUDE_PATH="$PWD/server/tests/fixtures/watchers/claude" \
 *     scripts/workbench-e2e.sh tests/e2e/watcher-cards.spec.ts
 */
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

type Project = { id: string; path: string };

const ROOT = join(__dirname, '..', '.workbench-run-watcher-cards');
const SHOTS = 'tests/results/watcher-cards';

test.skip(
  !process.env.BEADS_E2E_ACP_ADAPTERS?.includes('tests/fixtures/acp-adapters') || !process.env.CLAUDE_PATH?.includes('fixtures/watchers'),
  'needs the scripted ACP agent and the watcher stand-in; see the comment above',
);

test.describe.configure({ mode: 'serial' });

let project: Project | undefined;

test.beforeAll(async ({ request }) => {
  rmSync(ROOT, { recursive: true, force: true });
  mkdirSync(ROOT, { recursive: true });
  writeFileSync(join(ROOT, 'README.md'), 'fixture\n');
  const made = await request.post('/api/projects', { data: { name: 'watcher cards fixture', path: ROOT, isTest: true } });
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

async function command(request: APIRequestContext, data: Record<string, unknown>) {
  const answer = await request.post('/api/workbench/command', { data });
  expect(answer.ok(), await answer.text()).toBe(true);
  return answer.json();
}

async function watchers(request: APIRequestContext, data: Record<string, unknown>) {
  const answer = await request.post('/api/workbench/watchers', { data });
  expect(answer.ok(), await answer.text()).toBe(true);
  return answer.json();
}

async function openDetails(page: Page) {
  const show = page.getByRole('button', { name: 'Show chat details' });
  if (await show.isVisible()) await show.click();
}

/** Every card whose content is wider than the card itself. */
async function cardsRunningOver(page: Page): Promise<string[]> {
  return page.getByTestId('agent-card').evaluateAll((cards) =>
    cards
      .filter((card) => [card, ...Array.from(card.querySelectorAll('*'))].some((el) => el.scrollWidth > el.clientWidth + 1 && getComputedStyle(el).overflowX !== 'hidden' && !el.className.toString().includes('truncate')) || card.scrollWidth > card.clientWidth + 1)
      .map((card) => card.getAttribute('aria-label') ?? '?'),
  );
}

async function chatIds(request: APIRequestContext): Promise<string[]> {
  const listed = (await (await request.get(`/api/workbench/restore?project=${project!.id}&local=1`)).json()) as { sessionId: string }[];
  return listed.map((one) => one.sessionId);
}

test('a watcher runs as one model call, starts no chat, and is deleted from its card', async ({ page, request }) => {
  test.setTimeout(240_000);
  mkdirSync(SHOTS, { recursive: true });
  const tiles = ((await command(request, {
    type: 'session.start', projectId: project!.id, projectPath: project!.path, provider: 'claude', title: 'Tiles', model: 'claude-opus-4-1', effort: 'high',
  })) as { id: string }).id;

  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(`/project?id=${project!.id}&tab=chat&chat=${tiles}`);
  await page.getByTestId('chat-tab').waitFor({ timeout: 120_000 });
  await openDetails(page);

  // 1. Added from the details, on the chat's own model.
  const section = page.getByRole('region', { name: 'Watchers' });
  await section.getByRole('button', { name: 'Add watcher' }).click();
  await page.getByRole('menuitem', { name: 'Redundancy guard' }).click();
  const guard = section.getByRole('listitem', { name: 'Redundancy guard' });
  await expect(guard).toBeVisible({ timeout: 15_000 });
  const row = (await watchers(request, { action: 'list', session: tiles })).watchers[0];
  // What the chat runs on, as its agent reported it.
  const listedChats = (await (await request.get(`/api/workbench/restore?project=${project!.id}&local=1`)).json()) as { sessionId: string; model?: string | null; effort?: string | null }[];
  const own = listedChats.find((one) => one.sessionId === tiles)!;
  expect(row.model).toBeTruthy();
  expect(row.model).toBe(own.model);
  expect(row.effort ?? null).toBe(own.effort ?? null);
  await expect(guard.locator('[data-slot="agent-card-model"]')).not.toHaveText('');

  // 2. Run now is one model call: a run is recorded and no chat starts.
  const before = await chatIds(request);
  await guard.getByRole('button', { name: 'Run now' }).click();
  await expect.poll(async () => (await watchers(request, { action: 'runs', session: tiles, watcher: row.id })).runs.length, { timeout: 30_000 }).toBeGreaterThan(0);
  await expect.poll(async () => (await watchers(request, { action: 'list', session: tiles })).watchers[0].status, { timeout: 30_000 }).not.toBe('checking');
  const run = (await watchers(request, { action: 'runs', session: tiles, watcher: row.id })).runs[0];
  expect(run.status).not.toBe('error');
  expect(await chatIds(request)).toEqual(before);
  expect((await watchers(request, { action: 'list', session: tiles })).watchers[0].chat ?? null).toBeNull();
  await expect(guard.getByRole('button', { name: 'Open Redundancy guard' })).toHaveCount(0);
  expect(await cardsRunningOver(page)).toEqual([]);
  await page.screenshot({ path: `${SHOTS}/1-watcher-card.png`, fullPage: true });

  // 3. At phone width nothing on the card runs over.
  await page.setViewportSize({ width: 390, height: 844 });
  await openDetails(page);
  await page.getByRole('tab', { name: 'Agents' }).click();
  const overflow = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
  expect(overflow).toBeLessThanOrEqual(0);
  expect(await cardsRunningOver(page)).toEqual([]);
  await page.screenshot({ path: `${SHOTS}/2-phone.png`, fullPage: true });

  // 4. Delete asks first, then removes the watcher.
  const card = page.getByRole('region', { name: 'Watchers' }).getByRole('listitem', { name: 'Redundancy guard' });
  await card.getByRole('button', { name: 'Delete watcher' }).click();
  await page.getByRole('alertdialog').getByRole('button', { name: 'Delete' }).click();
  await expect(card).toHaveCount(0);
  expect((await watchers(request, { action: 'list', session: tiles })).watchers).toEqual([]);
  await command(request, { type: 'session.stop', sessionId: tiles }).catch(() => undefined);
});
