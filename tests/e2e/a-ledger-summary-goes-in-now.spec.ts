/**
 * A line Atelier leaves waiting shows its label in the queue. (A ledger
 * summary for a busy chat now goes in after its current tool call; the
 * integration tests cover that.)
 *
 * - A message an orchestrator queues for its busy worker (`worker send
 *   --queue`) waits in the worker's queue under its label, not its raw text.
 * - At phone width neither overflows the screen.
 *
 *   BEADS_E2E_ACP_ADAPTERS="$PWD/tests/fixtures/acp-adapters" \
 *     scripts/workbench-e2e.sh tests/e2e/a-ledger-summary-goes-in-now.spec.ts
 */
import { execFileSync } from 'node:child_process';
import { mkdirSync, rmSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

type Project = { id: string; path: string };

const ROOT = join(__dirname, '..', '.workbench-run-ledger-now');
const SHOTS = 'tests/results/ledger-now';
const ATELIER = join(__dirname, '..', '..', 'server', 'target', 'debug', 'atelier');
const LONG = 'Please run the long command.';
const QUEUED = 'Say you read this after the tests.';

test.skip(
  !process.env.BEADS_E2E_ACP_ADAPTERS?.includes('tests/fixtures/acp-adapters'),
  'needs the scripted ACP agent; see the comment above',
);

test.describe.configure({ mode: 'serial' });

let project: Project | undefined;

test.beforeAll(async ({ request }) => {
  rmSync(ROOT, { recursive: true, force: true });
  mkdirSync(ROOT, { recursive: true });
  const made = await request.post('/api/projects', { data: { name: 'ledger now fixture', path: ROOT, isTest: true } });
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

function worker(chat: string, args: string[], input = ''): string {
  return execFileSync(ATELIER, ['tool', 'worker', ...args], {
    input,
    encoding: 'utf8',
    env: { ...process.env, ATELIER_PORT: process.env.BEADS_WEB_PORT, ATELIER_CHAT_SESSION_ID: chat },
  });
}

/** Close the chat's details if they are open: on a phone they cover the chat. */
async function closeDetails(page: Page) {
  const hide = page.getByRole('button', { name: 'Hide chat details' });
  if (await hide.isVisible()) await hide.click();
}

async function overflow(page: Page) {
  return page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
}

test('a line an orchestrator queues for its busy worker shows its label in the queue', async ({ page, request }) => {
  test.setTimeout(180_000);
  mkdirSync(SHOTS, { recursive: true });
  const { id: orchestrator } = (await command(request, {
    type: 'session.start', projectId: project!.id, projectPath: project!.path, provider: 'claude',
  })) as { id: string };
  await command(request, { type: 'session.workers', sessionId: orchestrator, workers: { provider: 'claude' } });

  const started = worker(orchestrator, ['start', '--title', 'tests'], LONG);
  const tests = /Started worker (\S+)\./.exec(started)?.[1];
  expect(tests, started).toBeTruthy();
  await expect.poll(() => worker(orchestrator, ['list']).split('\n').find((row) => row.startsWith(tests!))?.split(/\s+/)[1], { timeout: 60_000 })
    .toBe('running_tool');
  const queued = worker(orchestrator, ['send', tests!, '--queue'], QUEUED);
  expect(queued).toContain('Queued.');

  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(`/project?id=${project!.id}&tab=chat&chat=${tests}`);
  await page.getByTestId('chat-tab').waitFor({ timeout: 60_000 });
  const card = page.getByTestId('queued-message');
  await expect(card).toHaveCount(1, { timeout: 15_000 });
  await expect(card.getByTestId('queued-message-text')).toHaveText('Message from the main chat');
  await expect(card).not.toContainText(QUEUED);
  await card.scrollIntoViewIfNeeded();
  await page.screenshot({ path: `${SHOTS}/3-desktop-queue-shows-label.png` });

  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto(`/project?id=${project!.id}&tab=chat&chat=${tests}`);
  await page.getByTestId('chat-tab').waitFor({ timeout: 60_000 });
  await closeDetails(page);
  await expect(card).toHaveCount(1, { timeout: 15_000 });
  await card.scrollIntoViewIfNeeded();
  await page.waitForTimeout(800);
  await expect(card).toBeVisible();
  expect(await overflow(page), 'queue overflows at phone width').toBeLessThanOrEqual(0);
  const box = await card.boundingBox();
  expect(box && box.x >= 0 && box.x + box.width <= 390, `card box ${JSON.stringify(box)}`).toBe(true);
  await page.screenshot({ path: `${SHOTS}/4-phone-queue-shows-label.png` });
  worker(orchestrator, ['stop', tests!]);
});
