/**
 * Messages other chats send a busy chat wait as one card and go as one
 * message when its turn ends: six messages from two chats cost one turn.
 *
 * - A chat runs a long command. Two other chats send it three messages each
 *   with `atelier tool chat send --queue`.
 * - The queue shows one card naming both senders, and it unfolds to the six
 *   messages. The user's own queued message stays a card of its own.
 * - When the turn ends, the transcript gets one automated row for the six,
 *   and the agent answers once before the user's message goes.
 *
 *   BEADS_E2E_ACP_ADAPTERS="$PWD/tests/fixtures/acp-adapters" BEADS_E2E_ACP_LONG_COMMAND_MS=20000 \
 *     scripts/workbench-e2e.sh tests/e2e/messages-from-chats-go-as-one.spec.ts
 */
import { execFileSync } from 'node:child_process';
import { mkdirSync, rmSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type APIRequestContext } from '@playwright/test';

type Project = { id: string; path: string };

const ROOT = join(__dirname, '..', '.workbench-run-messages-as-one');
const SHOTS = 'tests/results/messages-as-one';
const ATELIER = join(__dirname, '..', '..', 'server', 'target', 'debug', 'atelier');

test.skip(
  !process.env.BEADS_E2E_ACP_ADAPTERS?.includes('tests/fixtures/acp-adapters'),
  'needs the scripted ACP agent; see the comment above',
);

let project: Project | undefined;

test.beforeAll(async ({ request }) => {
  rmSync(ROOT, { recursive: true, force: true });
  mkdirSync(ROOT, { recursive: true });
  const made = await request.post('/api/projects', { data: { name: 'messages as one fixture', path: ROOT, isTest: true } });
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

/** `atelier tool chat send --queue` from chat `from` to chat `to`. */
function send(from: string, to: string, text: string): string {
  return execFileSync(ATELIER, ['tool', 'chat', 'send', to, '--queue', '--text', text], {
    cwd: ROOT,
    encoding: 'utf8',
    env: { ...process.env, ATELIER_PORT: process.env.BEADS_WEB_PORT, ATELIER_CHAT_SESSION_ID: from },
  });
}

test('six messages from two chats wait as one card and go as one message', async ({ page, request }) => {
  test.setTimeout(240_000);
  mkdirSync(SHOTS, { recursive: true });
  const start = async (title: string) =>
    ((await command(request, {
      type: 'session.start', projectId: project!.id, projectPath: project!.path, provider: 'claude', title,
      permissionMode: 'bypassPermissions',
    })) as { id: string }).id;
  const busy = await start('Physics engine');
  const tiles = await start('Tiles');
  const solver = await start('Solver');

  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(`/project?id=${project!.id}&tab=chat&chat=${busy}`);
  await page.getByTestId('chat-tab').waitFor({ timeout: 120_000 });
  await command(request, { type: 'prompt.send', sessionId: busy, text: 'Please run the long command.' });
  await expect(page.getByTestId('assistant-message').filter({ hasText: 'Running the tests in agent' })).toHaveCount(1, { timeout: 60_000 });

  for (let n = 1; n <= 3; n += 1) {
    expect(send(tiles, busy, `Tiles update ${n}: the lookup is at ${10 - n} ms, say you read this.`)).toContain('Queued.');
    expect(send(solver, busy, `Solver update ${n}: step ${n} converged, say you read this.`)).toContain('Queued.');
  }
  await command(request, { type: 'prompt.queue', sessionId: busy, text: 'Now say you read this after the updates.' });

  // One card for the six, one for the user's own message.
  const cards = page.getByTestId('queued-message');
  await expect(cards).toHaveCount(2, { timeout: 15_000 });
  const group = cards.first();
  await expect(group.getByTestId('queued-message-text')).toHaveText(
    '6 messages: Message from chat "Tiles" (×3), Message from chat "Solver" (×3)',
  );
  await expect(cards.nth(1).getByTestId('queued-message-text')).toHaveText('Now say you read this after the updates.');
  await group.scrollIntoViewIfNeeded();
  await page.screenshot({ path: `${SHOTS}/1-one-card-for-six-messages.png` });
  await group.getByRole('button', { name: 'Show the 6 messages' }).click();
  await expect(group.getByTestId('queued-message-part')).toHaveCount(6);
  await group.evaluate((node) => Promise.all(node.getAnimations({ subtree: true }).map((animation) => animation.finished)));
  await page.screenshot({ path: `${SHOTS}/2-the-card-unfolded.png` });
  // Each message in the group opens in full.
  await group.getByTestId('queued-message-part').first().getByRole('button', { name: 'Show full message' }).click();
  const dialog = page.getByRole('dialog', { name: 'Queued message' });
  await expect(dialog).toContainText('Tiles update 1: the lookup is at 9 ms');
  await page.keyboard.press('Escape');
  await expect(dialog).toHaveCount(0);
  await expect(group.getByTestId('queued-message-part')).toHaveCount(6);

  // The long command ends; the six go as one message, answered once.
  const rows = page.getByTestId('automated-message').filter({ hasText: '6 messages' });
  await expect(rows).toHaveCount(1, { timeout: 90_000 });
  await rows.first().getByTestId('automated-message-toggle').click();
  const full = rows.first().getByTestId('automated-message-full');
  for (const line of ['Tiles update 1', 'Tiles update 3', 'Solver update 1', 'Solver update 3']) {
    await expect(full).toContainText(line);
  }
  await expect(page.getByTestId('automated-message').filter({ hasText: 'Message from chat' })).toHaveCount(1);
  // Then the user's own message goes on its own.
  await expect(page.getByTestId('assistant-message').filter({ hasText: 'read: Now say you read this after the updates.' })).toHaveCount(1, { timeout: 60_000 });
  await expect(page.getByTestId('queued-message')).toHaveCount(0);
  await rows.first().scrollIntoViewIfNeeded();
  await page.screenshot({ path: `${SHOTS}/3-one-message-in-the-transcript.png` });
  for (const chat of [busy, tiles, solver]) await command(request, { type: 'session.stop', sessionId: chat }).catch(() => undefined);
});
