/**
 * A watcher is a side chat of its own (docs/designs/ledgers-and-watchers.md),
 * end to end through the real app and the scripted ACP agent:
 *
 * - Added from the chat's details, it runs on the chat's account and model.
 * - Run now starts its chat; the card opens that chat, which holds the check
 *   the watcher was asked, and the chat stays out of the sidebar and out of
 *   the Workers list.
 * - Delete, after a confirmation, removes the watcher and its chat.
 * - Nothing on a card runs past its edge, at desktop or phone width.
 *
 *   BEADS_E2E_ACP_ADAPTERS="$PWD/tests/fixtures/acp-adapters" \
 *     scripts/workbench-e2e.sh tests/e2e/watcher-side-chats.spec.ts
 */
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

type Project = { id: string; path: string };

const ROOT = join(__dirname, '..', '.workbench-run-watcher-chats');
const SHOTS = 'tests/results/watcher-side-chats';

test.skip(
  !process.env.BEADS_E2E_ACP_ADAPTERS?.includes('tests/fixtures/acp-adapters'),
  'needs the scripted ACP agent; see the comment above',
);

test.describe.configure({ mode: 'serial' });

let project: Project | undefined;

test.beforeAll(async ({ request }) => {
  rmSync(ROOT, { recursive: true, force: true });
  mkdirSync(ROOT, { recursive: true });
  writeFileSync(join(ROOT, 'README.md'), 'fixture\n');
  const made = await request.post('/api/projects', { data: { name: 'watcher chats fixture', path: ROOT, isTest: true } });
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

test("a watcher runs in a chat of its own, opens it, and is deleted with it", async ({ page, request }) => {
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

  // 2. Run now starts its chat; the card opens it.
  await guard.getByRole('button', { name: 'Run now' }).click();
  let chat: string | null = null;
  await expect.poll(async () => {
    chat = (await watchers(request, { action: 'list', session: tiles })).watchers[0].chat ?? null;
    return chat;
  }, { timeout: 30_000 }).not.toBeNull();
  await expect.poll(async () => (await watchers(request, { action: 'list', session: tiles })).watchers[0].status, { timeout: 30_000 }).not.toBe('checking');
  expect(await cardsRunningOver(page)).toEqual([]);
  await page.screenshot({ path: `${SHOTS}/1-watcher-card.png`, fullPage: true });
  // The card learns its chat on its next read of the list.
  await expect(async () => {
    await guard.getByRole('button', { name: 'Open Redundancy guard' }).click();
    await expect(page).toHaveURL(new RegExp(`chat=${chat}`), { timeout: 1000 });
  }).toPass({ timeout: 15_000 });
  // The check is an automated message: its label, then the whole prompt on Show full message.
  const tab = page.getByTestId('chat-tab');
  await expect(tab).toContainText('Redundancy guard check', { timeout: 30_000 });
  await tab.getByRole('button', { name: 'Show full message' }).first().click();
  await expect(tab).toContainText('You are the redundancy guard', { timeout: 10_000 });
  await page.screenshot({ path: `${SHOTS}/2-watcher-chat.png`, fullPage: true });

  // Its chat is the watcher's: not in the sidebar, not a worker.
  await page.goto(`/project?id=${project!.id}&tab=chat&chat=${tiles}`);
  await page.getByTestId('chat-tab').waitFor({ timeout: 60_000 });
  await openDetails(page);
  await expect(page.getByTestId('chat-sidebar').getByText('Redundancy guard')).toHaveCount(0);
  await expect(page.getByRole('region', { name: 'Workers' })).toHaveCount(0);

  // 3. At phone width nothing on the card runs over.
  await page.setViewportSize({ width: 390, height: 844 });
  await openDetails(page);
  await page.getByRole('tab', { name: 'Agents' }).click();
  const overflow = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
  expect(overflow).toBeLessThanOrEqual(0);
  expect(await cardsRunningOver(page)).toEqual([]);
  await page.screenshot({ path: `${SHOTS}/3-phone.png`, fullPage: true });

  // 4. Delete asks first, then removes the watcher and its chat.
  const card = page.getByRole('region', { name: 'Watchers' }).getByRole('listitem', { name: 'Redundancy guard' });
  await card.getByRole('button', { name: 'Delete watcher' }).click();
  await page.getByRole('alertdialog').getByRole('button', { name: 'Delete' }).click();
  await expect(card).toHaveCount(0);
  expect((await watchers(request, { action: 'list', session: tiles })).watchers).toEqual([]);
  const ids = async () =>
    ((await (await request.get(`/api/workbench/restore?project=${project!.id}&local=1`)).json()) as { sessionId: string }[]).map((one) => one.sessionId);
  // Its chat closes first, then goes.
  await expect.poll(ids, { timeout: 10_000 }).not.toContain(chat);
});
