/**
 * "Copy link to message", pasted into the composer, names that message and not
 * just its chat: it becomes `@chat:<chat>#<message>`, drawn as the chat's badge
 * marked as a message, and the agent is given that message's text. The badge
 * opens the chat, and `atelier tool chat read CHAT --message ID` prints the
 * message alone.
 *
 *   BEADS_E2E_ACP_ADAPTERS="$PWD/tests/fixtures/acp-adapters" \
 *     scripts/workbench-e2e.sh tests/e2e/a-message-link-names-the-message.spec.ts
 */
import { mkdirSync, rmSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

type Project = { id: string; path: string };

const ROOT = join(__dirname, '..', '.workbench-run-message-link');
const SHOTS = 'tests/results/a-message-link-names-the-message';
const MARKER = 'KIWI-SEVEN';

test.skip(
  !process.env.BEADS_E2E_ACP_ADAPTERS?.includes('tests/fixtures/acp-adapters'),
  'needs the scripted ACP agent; see the comment above',
);

let project: Project | undefined;

async function aChat(request: APIRequestContext): Promise<string> {
  const started = await request.post('/api/workbench/command', {
    data: {
      type: 'session.start',
      projectId: project!.id,
      projectPath: project!.path,
      provider: 'claude',
      permissionMode: 'bypassPermissions',
    },
  });
  expect(started.ok(), await started.text()).toBe(true);
  return ((await started.json()) as { id: string }).id;
}

async function openChat(page: Page, chat: string) {
  await page.goto(`/project?id=${project!.id}&tab=chat&chat=${chat}`);
  await page.getByTestId('chat-tab').waitFor({ timeout: 120_000 });
}

test.beforeAll(async ({ request }) => {
  rmSync(ROOT, { recursive: true, force: true });
  mkdirSync(ROOT, { recursive: true });
  const made = await request.post('/api/projects', { data: { name: 'message link fixture', path: ROOT, isTest: true } });
  expect(made.status(), await made.text()).toBe(201);
  project = (await made.json()) as Project;
});

test.afterAll(async ({ request }) => {
  if (project) await request.delete(`/api/projects/${project.id}`, { timeout: 10_000 }).catch(() => undefined);
  rmSync(ROOT, { recursive: true, force: true });
});

test('a pasted message link names that message, and the agent is given its text', async ({ page, context, request }) => {
  test.setTimeout(240_000);
  mkdirSync(SHOTS, { recursive: true });
  await context.grantPermissions(['clipboard-read', 'clipboard-write']);
  // The provider update notice of the computer this runs on covers the foot of the page.
  await page.route('**/api/providers/updates*', (route) => route.fulfill({ json: [] }));
  await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
    if (route.request().method() !== 'GET') return route.continue();
    const url = new URL(route.request().url());
    url.searchParams.set('include_test', 'true');
    await route.continue({ url: url.toString() });
  });

  // A reply in one chat, and its link copied from its menu.
  const first = await aChat(request);
  await openChat(page, first);
  await page.getByTestId('composer').fill(`Hello, say you read this. ${MARKER}`);
  await page.getByTestId('send-button').click();
  const reply = page.getByTestId('assistant-message').filter({ hasText: MARKER });
  await expect(reply).toHaveCount(1, { timeout: 60_000 });
  await reply.click({ button: 'right', position: { x: 40, y: 12 } });
  await page.getByTestId('message-menu-copy-link').click();
  await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toContain('&message=');
  const link = new URL(await page.evaluate(() => navigator.clipboard.readText()));
  const message = link.searchParams.get('message')!;
  expect(link.searchParams.get('chat')).toBe(first);

  // Pasted into another chat's composer, it is that message's reference.
  const second = await aChat(request);
  await openChat(page, second);
  await page.getByTestId('composer-frame').locator('.cm-content').click();
  await page.keyboard.press('ControlOrMeta+V');
  await expect(page.getByTestId('composer')).toHaveValue(`@chat:${first}#${message} `);
  const drawn = page.getByTestId('composer-frame').getByTestId('composer-reference');
  await expect(drawn).toHaveCount(1);
  await expect(drawn).toContainText('· message');
  await page.screenshot({ path: `${SHOTS}/pasted.png` });

  // The agent is given the message's text, not only the chat's name.
  await page.keyboard.type('say you read this.');
  await page.getByTestId('send-button').click();
  const told = page.getByTestId('assistant-message').filter({ hasText: 'This message is what the user points at' });
  await expect(told).toHaveCount(1, { timeout: 60_000 });
  // The echo draws the reference as its badge, so it reads as the chat's name.
  await expect(told).toContainText("· message — one message, the assistant's, in Atelier chat");
  await expect(told).toContainText(`Its text:Agent`);
  await expect(told).toContainText(`read: Hello, say you read this. ${MARKER}`);
  await page.screenshot({ path: `${SHOTS}/agent-told.png` });

  // The command the agent was given prints the message alone.
  const read = await request.get(`/api/workbench/chat-text?session=${first}&message=${encodeURIComponent(message)}`);
  expect(read.ok(), await read.text()).toBe(true);
  const text = await read.text();
  expect(text).toContain(`Message ${message} in chat ${first}`);
  expect(text).toContain(`Assistant: `);
  expect(text).toContain(MARKER);
  expect(text).not.toContain('User: Hello');

  // The badge in the sent message opens the chat it names.
  await page.getByTestId('transcript-rows').getByTestId('mention-chat').first().click();
  await expect.poll(() => new URL(page.url()).searchParams.get('chat')).toBe(first);
  await expect(page.getByTestId('assistant-message').filter({ hasText: MARKER })).toHaveCount(1);
});
