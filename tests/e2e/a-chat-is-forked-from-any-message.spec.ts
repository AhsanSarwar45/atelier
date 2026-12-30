import { mkdirSync, rmSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type Locator, type Page } from '@playwright/test';

import { quadrantPng } from './fixture-png';

/**
 * A chat is forked from an earlier message while its agent works, from a
 * message with an image, on another provider, and whole from the chat list.
 * Each fork answers from its own past and the source goes on.
 *
 * Needs both real providers: run with BEADS_E2E_LIVE_PROVIDERS=1.
 */
const FIXTURE = join(__dirname, '..', '.workbench-run-fork-chat');
const WORD = 'ZEBRA-731';
const ASK = 'What code word did I ask you to remember? Reply with only the code word, or NONE.';

async function send(page: Page, text: string) {
  await page.getByTestId('composer-frame').locator('.cm-content').click();
  await page.keyboard.type(text);
  await page.getByTestId('send-button').click();
}

/** Send, wait for the turn to end, and return the last reply. */
async function say(page: Page, text: string): Promise<string> {
  const replies = page.getByTestId('assistant-message');
  const before = await replies.count();
  await send(page, text);
  await expect.poll(() => replies.count(), { timeout: 180_000 }).toBeGreaterThan(before);
  await expect(page.getByTestId('send-button')).toBeVisible({ timeout: 180_000 });
  return replies.last().innerText();
}

const chatOf = (page: Page) => new URL(page.url()).searchParams.get('chat')!;

/** Choose an item of a message's menu, and wait for the fork to open. */
async function forkAt(page: Page, message: Locator, item: string) {
  await message.click({ button: 'right', position: { x: 12, y: 12 } });
  await page.getByTestId('message-menu').getByRole('menuitem', { name: item }).click();
}

async function forked(page: Page, source: string): Promise<string> {
  await expect.poll(() => chatOf(page), { timeout: 90_000 }).not.toBe(source);
  await expect(page.getByTestId('composer-frame')).toBeVisible({ timeout: 60_000 });
  return chatOf(page);
}

test('a chat is forked from any message, with any provider', async ({ page, request }) => {
  test.skip(process.env.BEADS_E2E_LIVE_PROVIDERS !== '1', 'needs real Claude and Codex logins');
  test.setTimeout(900_000);
  rmSync(FIXTURE, { recursive: true, force: true });
  mkdirSync(FIXTURE, { recursive: true });
  await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
    if (route.request().method() !== 'GET') return route.continue();
    const url = new URL(route.request().url());
    url.searchParams.set('include_test', 'true');
    await route.continue({ url: url.toString() });
  });
  // The update notices of the computer this runs on cover the Send button.
  await page.route('**/api/providers/updates*', (route) => route.fulfill({ json: [] }));
  await page.route('**/api/version/check*', (route) => route.abort());
  const made = await request.post('/api/projects', { data: { name: 'fork-chat', path: FIXTURE, isTest: true } });
  expect(made.status(), await made.text()).toBe(201);
  const project = await made.json() as { id: string; path: string };
  try {
    const started = await request.post('/api/workbench/command', {
      data: { type: 'session.start', projectId: project.id, projectPath: project.path, provider: 'claude' },
    });
    expect(started.ok(), await started.text()).toBeTruthy();
    const source = (await started.json() as { id: string }).id;
    const open = (chat: string) => page.goto(`/project?id=${project.id}&tab=chat&chat=${chat}`);
    await open(source);
    await expect(page.getByTestId('composer-frame')).toBeVisible({ timeout: 120_000 });
    await say(page, `Remember the code word ${WORD}. Reply with only: OK`);
    await page.getByTestId('image-input').setInputFiles({ name: 'shot.png', mimeType: 'image/png', buffer: quadrantPng() });
    await say(page, 'How many colours are in this image? Reply with only the number.');

    // From an earlier reply, while the source works.
    await send(page, 'Write a story about a lighthouse, 600 words. Use no tools.');
    await expect(page.getByTestId('stop-button')).toBeVisible({ timeout: 60_000 });
    await forkAt(page, page.getByTestId('assistant-message').first(), 'Fork in new chat');
    const early = await forked(page, source);
    await expect(page.getByTestId('user-message')).toHaveCount(1);
    expect(await say(page, ASK)).toContain(WORD);
    await open(source);
    await expect(page.getByTestId('send-button')).toBeVisible({ timeout: 180_000 });
    await expect(page.getByTestId('user-message')).toHaveCount(3);

    // From a message with an image: it is in the message input, not yet sent.
    await forkAt(page, page.getByTestId('user-message').nth(1), 'Fork in new chat');
    await forked(page, source);
    await expect(page.getByTestId('user-message')).toHaveCount(1);
    await expect(page.getByTestId('composer-frame')).toContainText('How many colours');
    await expect(page.getByTestId('composer-image-badge')).toHaveCount(1);
    await page.reload();
    await expect(page.getByTestId('assistant-message')).toHaveCount(1);
    await expect(page.getByTestId('composer-image-badge')).toHaveCount(1);
    expect(await say(page, ' ')).toContain('4');

    // With another provider.
    await open(source);
    await forkAt(page, page.getByTestId('assistant-message').first(), 'Fork with another provider…');
    const dialog = page.getByTestId('fork-dialog');
    await expect(dialog.getByTestId('new-chat-provider-claude')).toHaveAttribute('data-state', 'off');
    await dialog.getByTestId('new-chat-provider-codex').click();
    await dialog.getByTestId('fork-confirm').click();
    const moved = await forked(page, source);
    await expect(dialog).toBeHidden();
    await expect(page.locator(`[data-testid="restore-row"][data-row-key="${moved}"]`)).toHaveAttribute('data-provider', 'codex');
    await expect(page.locator(`[data-testid="restore-row"][data-row-key="${moved}"]`)).toContainText('Fork: ');
    await expect(page.getByTestId('user-message')).toHaveCount(1);
    expect(await say(page, ASK)).toContain(WORD);

    // Whole, from the chat list, and back onto the first provider.
    await page.locator(`[data-testid="restore-row"][data-row-key="${moved}"]`).click({ button: 'right' });
    await page.getByTestId('chat-context-menu').getByRole('menuitem', { name: 'Fork in new chat' }).click();
    const again = await forked(page, moved);
    await expect(page.getByTestId('user-message')).toHaveCount(2);
    expect(await say(page, ASK)).toContain(WORD);
    await page.locator(`[data-testid="restore-row"][data-row-key="${source}"]`).click({ button: 'right' });
    await page.getByTestId('chat-context-menu').getByRole('menuitem', { name: 'Fork in new chat' }).click();
    expect(await forked(page, again)).not.toBe(source);
    await expect(page.getByTestId('user-message')).toHaveCount(3);
    expect(await say(page, ASK)).toContain(WORD);
    await expect(page.getByTestId('user-message')).toHaveCount(4);

    // What is in a fork stays there, and stays after a reload.
    await open(early);
    await expect(page.getByTestId('user-message')).toHaveCount(2, { timeout: 60_000 });
    await expect(page.locator(`[data-testid="restore-row"]`)).toHaveCount(6);
  } finally {
    await request.delete(`/api/projects/${project.id}`);
    rmSync(FIXTURE, { recursive: true, force: true });
  }
});
