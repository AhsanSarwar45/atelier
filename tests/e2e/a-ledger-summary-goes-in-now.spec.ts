/**
 * A ledger summary goes into a busy chat at once, and a line Atelier leaves
 * waiting shows its label in the queue.
 *
 * - A chat in a long turn is attached to a topic with one entry: its turn is
 *   interrupted, the transcript shows one automated row "Ledger summary:
 *   <slug>, 1 entry", and the queue above the message input never holds it.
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

/** What `atelier tool ledger` posts: one ledger action. */
async function ledger(request: APIRequestContext, data: Record<string, unknown>) {
  const answer = await request.post('/api/workbench/ledger', { data });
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

/** Record, from now on, every time a queue card containing `text` is on the page. */
async function watchQueueFor(page: Page, text: string) {
  await page.evaluate((text) => {
    const seen: string[] = [];
    const look = () => {
      for (const card of document.querySelectorAll('[data-testid="queued-message"]')) {
        const said = card.textContent ?? '';
        if (said.includes(text) && !seen.includes(said)) seen.push(said);
      }
    };
    look();
    new MutationObserver(look).observe(document.body, { childList: true, subtree: true, characterData: true });
    (window as unknown as { queueSeen: string[] }).queueSeen = seen;
  }, text);
}

test('a ledger summary interrupts a busy chat and never waits in its queue', async ({ page, request }) => {
  test.setTimeout(180_000);
  mkdirSync(SHOTS, { recursive: true });
  const { id: chat } = (await command(request, {
    type: 'session.start', projectId: project!.id, projectPath: project!.path, provider: 'claude', permissionMode: 'bypassPermissions',
  })) as { id: string };

  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(`/project?id=${project!.id}&tab=chat&chat=${chat}`);
  await page.getByTestId('chat-tab').waitFor({ timeout: 120_000 });
  await command(request, { type: 'prompt.send', sessionId: chat, text: LONG });
  await expect(page.getByTestId('assistant-message').filter({ hasText: 'Running the tests in agent' })).toHaveCount(1, { timeout: 60_000 });
  await expect(page.getByTestId('stop-button')).toBeVisible();

  await ledger(request, { action: 'topic.create', session: chat, slug: 'tiles', name: 'Tile lookup speed' });
  await ledger(request, {
    action: 'add', session: chat, topic: 'tiles',
    entry: {
      type: 'tried', approach: 'Cache the tile index in a HashMap', expected: 'below 2 ms', actual: '9 ms',
      evidence: 'cargo bench tile_lookup: median 9.1 ms over 20 runs',
      explanation: 'Most of the time goes to hashing 64-byte keys', verdict: 'discarded', files: [],
    },
  });
  await watchQueueFor(page, 'Ledger');
  const attachedAt = Date.now();
  const attached = await ledger(request, { action: 'attach', session: chat, topic: 'tiles' });
  expect(attached.attached).toBe(true);

  // Read straight away: the long command runs for three minutes, so a row
  // and the agent's next answer inside twenty seconds mean the turn was cut.
  // The topic picker attached the chat to a topic before its first turn, so
  // the line may name that one too.
  const row = page.getByTestId('automated-message').filter({ hasText: /Ledger summary: (.*; )?tiles, 1 entry/ });
  await expect(row).toHaveCount(1, { timeout: 20_000 });
  expect(Date.now() - attachedAt).toBeLessThan(20_000);
  // The scripted agent answers any other prompt with its question form: it
  // read the summary as its next prompt.
  await expect(page.getByText('Prompt for the passphrase in the UI').first()).toBeVisible({ timeout: 20_000 });
  await page.waitForTimeout(2_000);
  await expect(page.getByTestId('queued-message').filter({ hasText: 'Ledger' })).toHaveCount(0);
  const queueSeen = await page.evaluate(() => (window as unknown as { queueSeen: string[] }).queueSeen);
  expect(queueSeen, 'a queue card for the ledger summary was drawn').toEqual([]);
  await expect(row).toHaveCount(1);

  await row.getByTestId('automated-message-toggle').click();
  await expect(row.getByTestId('automated-message-full')).toContainText('Continue with what you were doing.');
  await row.getByTestId('automated-message-toggle').click();
  await row.scrollIntoViewIfNeeded();
  await page.screenshot({ path: `${SHOTS}/1-desktop-ledger-summary-row.png` });

  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto(`/project?id=${project!.id}&tab=chat&chat=${chat}`);
  await page.getByTestId('chat-tab').waitFor({ timeout: 60_000 });
  await closeDetails(page);
  await expect(row).toHaveCount(1, { timeout: 15_000 });
  await row.scrollIntoViewIfNeeded();
  await page.waitForTimeout(800);
  await expect(row).toBeVisible();
  expect(await overflow(page), 'transcript overflows at phone width').toBeLessThanOrEqual(0);
  const box = await row.boundingBox();
  expect(box && box.x >= 0 && box.x + box.width <= 390, `row box ${JSON.stringify(box)}`).toBe(true);
  await page.screenshot({ path: `${SHOTS}/2-phone-ledger-summary-row.png` });
  await command(request, { type: 'session.stop', sessionId: chat }).catch(() => undefined);
});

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
