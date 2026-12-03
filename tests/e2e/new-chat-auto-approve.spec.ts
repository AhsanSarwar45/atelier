import { mkdirSync, rmSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

/**
 * Auto-approve's star is Atelier's own default for new chats: starred in one
 * chat, the next chat starts with it on, whichever account it runs on. The
 * menus mark the picked row with a check, and the Workers menu shows where the
 * worker model and effort are set even while Workers is None.
 *
 * Run: scripts/workbench-e2e.sh tests/e2e/new-chat-auto-approve.spec.ts
 * With SHOTS_ONLY=before it only takes the menu screenshots, for a build from
 * before the change.
 */

const FIXTURE = join(__dirname, '..', '.workbench-run-new-chat-auto-approve');
const SHOTS = 'tests/results/new-chat-auto-approve';
const PHASE = process.env.SHOTS_ONLY ?? 'after';

test.describe.configure({ timeout: 180_000 });

async function command(request: APIRequestContext, data: Record<string, unknown>): Promise<Record<string, unknown>> {
  const response = await request.post('/api/workbench/command', { data });
  expect(response.ok(), await response.text()).toBe(true);
  return (await response.json()) as Record<string, unknown>;
}

/** Opens the composer's More settings panel, where Workers lives. */
async function openWorkers(page: Page) {
  const panel = page.getByTestId('more-composer-settings');
  if (!(await panel.isVisible())) await page.getByTestId('more-composer-settings-button').click({ timeout: 60_000 });
  await expect(panel).toBeVisible();
  await panel.getByTestId('workers-picker').click();
  await settled(page, 'workers-picker-menu');
}

async function settled(page: Page, testid: string) {
  const menu = page.getByTestId(testid);
  await expect(menu).toBeVisible();
  await menu.evaluate((element) => Promise.all(element.getAnimations({ subtree: true }).map((one) => one.finished)));
}

test.beforeEach(async ({ page }) => {
  mkdirSync(SHOTS, { recursive: true });
  await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
    if (route.request().method() !== 'GET') return route.continue();
    const url = new URL(route.request().url());
    url.searchParams.set('include_test', 'true');
    await route.continue({ url: url.toString() });
  });
});

test('starring auto-approve on starts the next chat with it on', async ({ page, request }) => {
  rmSync(FIXTURE, { recursive: true, force: true });
  mkdirSync(FIXTURE, { recursive: true });
  const made = await request.post('/api/projects', { data: { name: 'auto-approve-default', path: FIXTURE, isTest: true } });
  expect(made.status(), await made.text()).toBe(201);
  const project = (await made.json()) as { id: string };
  const started: string[] = [];
  const start = async (title: string) => {
    const chat = await command(request, { type: 'session.start', provider: 'claude', projectId: project.id, projectPath: FIXTURE, title });
    started.push(chat.id as string);
    return chat.id as string;
  };
  try {
    const first = await start('First chat');
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`/project?id=${project.id}&tab=chat&chat=${first}`);
    const picker = page.getByTestId('desktop-composer-settings').getByTestId('auto-approve-picker');
    await expect(picker).toHaveAttribute('data-current', 'off', { timeout: 60_000 });

    // Workers first: a More settings panel opened right after another menu
    // closes on Escape shuts again by itself, which is not what this proves.
    await openWorkers(page);
    await page.screenshot({ path: `${SHOTS}/workers-menu-${PHASE}.png` });
    if (PHASE !== 'before') {
      // Workers is None, so where the worker model and effort live is shown but cannot be used yet.
      await expect(page.getByTestId('workers-effort-picker')).toHaveAttribute('data-disabled');
      await expect(page.getByTestId('workers-model-picker')).toHaveAttribute('data-disabled');
    }
    await page.keyboard.press('Escape');
    await page.getByTestId('more-composer-settings-button').click();
    await expect(page.getByTestId('more-composer-settings')).toBeHidden();

    await picker.click();
    await settled(page, 'auto-approve-picker-menu');
    await page.screenshot({ path: `${SHOTS}/auto-approve-menu-${PHASE}.png` });
    if (PHASE === 'before') return;

    await page.getByTestId('auto-approve-picker-default-on').click();
    await expect(page.getByTestId('auto-approve-picker-default-on')).toHaveAttribute('data-default', 'true');
    const saved = await (await request.get('/api/settings/new-chat')).json();
    expect(saved.autoApprove).toBe(true);
    await page.keyboard.press('Escape');

    const second = await start('Second chat');
    await page.goto(`/project?id=${project.id}&tab=chat&chat=${second}`);
    await expect(page.getByTestId('desktop-composer-settings').getByTestId('auto-approve-picker'))
      .toHaveAttribute('data-current', 'on', { timeout: 60_000 });
    await page.getByTestId('desktop-composer-settings').screenshot({ path: `${SHOTS}/second-chat-bar-after.png` });

    // Starred off again, the next chat starts off.
    await page.getByTestId('desktop-composer-settings').getByTestId('auto-approve-picker').click();
    await page.getByTestId('auto-approve-picker-default-off').click();
    await expect.poll(async () => (await (await request.get('/api/settings/new-chat')).json()).autoApprove).toBe(false);
    await page.keyboard.press('Escape');
    const third = await start('Third chat');
    await page.goto(`/project?id=${project.id}&tab=chat&chat=${third}`);
    await expect(page.getByTestId('desktop-composer-settings').getByTestId('auto-approve-picker'))
      .toHaveAttribute('data-current', 'off', { timeout: 60_000 });
  } finally {
    for (const sessionId of started) await request.post('/api/workbench/command', { data: { type: 'session.stop', sessionId } });
    await request.delete(`/api/projects/${project.id}`);
    rmSync(FIXTURE, { recursive: true, force: true });
  }
});
