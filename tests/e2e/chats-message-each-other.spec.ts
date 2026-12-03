/**
 * Chats working as a team, end to end, through the real `atelier tool chat`
 * command (docs/designs/team-chats.md).
 *
 * - `chat who` run in one chat lists the project's other active chat.
 * - `chat send` from one plain chat reaches another, and the receiving chat
 *   draws it as an automated message from that chat, the way worker reports
 *   are drawn.
 *
 *   BEADS_E2E_ACP_ADAPTERS="$PWD/tests/fixtures/acp-adapters" \
 *     scripts/workbench-e2e.sh tests/e2e/chats-message-each-other.spec.ts
 */
import { execFileSync } from 'node:child_process';
import { mkdirSync, rmSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type APIRequestContext } from '@playwright/test';

type Project = { id: string; path: string };

const ROOT = join(__dirname, '..', '.workbench-run-team');
const SHOTS = 'tests/results/chats-message-each-other';
const ATELIER = join(__dirname, '..', '..', 'server', 'target', 'debug', 'atelier');

test.skip(
  !process.env.BEADS_E2E_ACP_ADAPTERS?.includes('tests/fixtures/acp-adapters'),
  'needs the scripted ACP agent; see the comment above',
);

let project: Project | undefined;

test.beforeAll(async ({ request }) => {
  rmSync(ROOT, { recursive: true, force: true });
  mkdirSync(ROOT, { recursive: true });
  const made = await request.post('/api/projects', { data: { name: 'team fixture', path: ROOT, isTest: true } });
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

/** `atelier tool chat ARGS` run as chat `chat`; its output. */
function chatTool(chat: string, args: string[], input = ''): string {
  return execFileSync(ATELIER, ['tool', 'chat', ...args], {
    input,
    encoding: 'utf8',
    env: { ...process.env, ATELIER_PORT: process.env.BEADS_WEB_PORT, ATELIER_CHAT_SESSION_ID: chat },
  });
}

async function startChat(request: APIRequestContext, title: string): Promise<string> {
  const answer = await request.post('/api/workbench/command', {
    data: { type: 'session.start', projectId: project!.id, projectPath: project!.path, provider: 'claude' },
  });
  expect(answer.ok(), await answer.text()).toBe(true);
  const { id } = (await answer.json()) as { id: string };
  const renamed = await request.post('/api/workbench/command', { data: { type: 'session.rename', sessionId: id, title } });
  expect(renamed.ok(), await renamed.text()).toBe(true);
  return id;
}

test('a plain chat finds another with who and messages it, and the message is drawn as from that chat', async ({ page, request }) => {
  test.setTimeout(180_000);
  mkdirSync(SHOTS, { recursive: true });
  const alpha = await startChat(request, 'auth rename');
  const beta = await startChat(request, 'settings page');

  await expect.poll(() => chatTool(alpha, ['who']), { timeout: 30_000 }).toContain(beta);
  expect(chatTool(alpha, ['who'])).toContain('settings page');

  const sent = chatTool(alpha, ['send', beta], 'I renamed login() to sign_in() in src/auth.ts.');
  expect(sent).toMatch(/Sent\.|Queued\./);

  await page.setViewportSize({ width: 1200, height: 900 });
  await page.goto(`/project?id=${project!.id}&tab=chat&chat=${beta}`);
  await page.getByTestId('chat-tab').waitFor({ timeout: 120_000 });
  const message = page.locator('[data-testid="automated-message"][data-from="chat"]');
  await expect(message).toHaveCount(1, { timeout: 60_000 });
  await expect(message).toContainText('auth rename');
  await expect(page.getByTestId('user-message').filter({ hasText: 'sign_in()' })).toHaveCount(0);
  await message.getByTestId('automated-message-toggle').click();
  const card = message.getByTestId('automated-message-full');
  await expect(card).toContainText('sign_in()');
  // The card shows what was sent, not the raw text the agent was given.
  await expect(card).not.toContainText('<atelier_chat_message>');
  await expect(card).not.toContainText('Reply with:');
  await expect(card.getByTestId('automated-message-meta')).toContainText(/m-[0-9a-f]{8}/);
  await page.screenshot({ path: `${SHOTS}/message-from-another-chat.png`, fullPage: true });

  // At phone width the card stays inside the screen.
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto(`/project?id=${project!.id}&tab=chat&chat=${beta}`);
  await page.getByTestId('chat-tab').waitFor({ timeout: 120_000 });
  await message.getByTestId('automated-message-toggle').click();
  await expect(card).toBeVisible();
  await expect(card).toBeInViewport({ ratio: 1 });
  // Panels slide shut on load at this width; let them settle before the screenshot.
  await page.waitForFunction(() => document.getAnimations().every((a) => !(a instanceof CSSTransition) || a.playState !== 'running'));
  const box = await card.boundingBox();
  expect(box, 'the card is drawn').not.toBeNull();
  expect(box!.x).toBeGreaterThanOrEqual(0);
  expect(box!.x + box!.width).toBeLessThanOrEqual(390);
  await page.screenshot({ path: `${SHOTS}/message-from-another-chat-phone.png`, fullPage: true });
});
