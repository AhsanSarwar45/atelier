import { execFileSync } from 'node:child_process';
import { mkdirSync, rmSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

/**
 * Every part of a watcher's behaviour is a setting
 * (docs/designs/watchers-and-topics.md §4). A chat's own watcher is changed
 * from Settings on its card, without changing its preset; `atelier tool
 * watcher show` and `set` read and change the same settings; a setting that
 * leaves nothing to start a run is refused.
 *
 * Run: scripts/workbench-e2e.sh tests/e2e/watcher-settings.spec.ts
 */

const ROOT = join(__dirname, '..', '.workbench-run-watcher-settings');
const SHOTS = 'tests/results/watcher-settings';
const ATELIER = process.env.ATELIER_BINARY ?? join(__dirname, '..', '..', 'server', 'target', 'debug', 'atelier');

test.describe.configure({ timeout: 240_000 });

function watcher(chat: string, args: string[]): string {
  return execFileSync(ATELIER, ['tool', 'watcher', ...args], {
    cwd: ROOT,
    encoding: 'utf8',
    env: { ...process.env, ATELIER_PORT: process.env.BEADS_WEB_PORT, ATELIER_CHAT_SESSION_ID: chat },
    stdio: ['pipe', 'pipe', 'pipe'],
  });
}

/** The JSON object `show` and `set` print after their heading, if any. */
function settingsIn(text: string) {
  return JSON.parse(text.slice(text.indexOf('{'))) as { triggers: Record<string, unknown>; delivery: Record<string, unknown> };
}

async function command(request: APIRequestContext, data: Record<string, unknown>) {
  const answer = await request.post('/api/workbench/command', { data });
  expect(answer.ok(), await answer.text()).toBe(true);
  return (await answer.json()) as { id: string };
}

async function settled(page: Page, locator: ReturnType<Page['getByRole']>) {
  await expect(locator).toBeVisible();
  await locator.evaluate((element) => Promise.all(element.getAnimations({ subtree: true }).map((one) => one.finished)));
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

test("a chat's watcher is changed from its card and from the command line", async ({ page, request }) => {
  rmSync(ROOT, { recursive: true, force: true });
  mkdirSync(ROOT, { recursive: true });
  const made = await request.post('/api/projects', { data: { name: 'watcher-settings', path: ROOT, isTest: true } });
  expect(made.status(), await made.text()).toBe(201);
  const project = (await made.json()) as { id: string };
  let chat = '';
  try {
    chat = (await command(request, { type: 'session.start', provider: 'claude', projectId: project.id, projectPath: ROOT, title: 'Settings' })).id;
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`/project?id=${project.id}&tab=chat&chat=${chat}`);
    await page.getByTestId('chat-tab').waitFor({ timeout: 120_000 });
    const show = page.getByRole('button', { name: 'Show chat details' });
    if (await show.isVisible()) await show.click();
    const section = page.getByRole('region', { name: 'Watchers' });

    // 1. Added from its preset, the Verification guard runs on a timer as well as at turn ends.
    await section.getByRole('button', { name: 'Add watcher' }).click();
    await settled(page, page.getByRole('menu'));
    await page.getByRole('menuitem', { name: 'Verification guard' }).click();
    const card = section.getByRole('listitem', { name: 'Verification guard' });
    await expect(card).toBeVisible({ timeout: 15_000 });
    const first = settingsIn(watcher(chat, ['show', 'verification']));
    expect(first.triggers).toMatchObject({ events: ['turn-end', 'worker-report'], intervalSeconds: 300, toolCalls: 0, cooldownSeconds: 120 });
    await card.screenshot({ path: `${SHOTS}/1-card.png` });

    // 2. Settings on its card shows the same values, and saves a change for this watcher.
    await card.getByRole('button', { name: 'Settings' }).click();
    const dialog = page.getByRole('dialog');
    await settled(page, dialog);
    await expect(dialog.getByLabel('Every', { exact: true })).toHaveValue('5');
    await expect(dialog.getByLabel('When a turn ends', { exact: true })).toHaveAttribute('data-state', 'checked');
    await page.screenshot({ path: `${SHOTS}/2-card-settings.png` });
    await dialog.getByLabel('After', { exact: true }).fill('20');
    await dialog.getByLabel('When its turn ends').click();
    await dialog.getByRole('button', { name: 'Save' }).click();
    await expect(dialog).toHaveCount(0);
    const changed = settingsIn(watcher(chat, ['show', 'verification']));
    expect(changed.triggers).toMatchObject({ intervalSeconds: 300, toolCalls: 20 });
    expect(changed.delivery).toMatchObject({ when: 'turn-end' });
    // The preset it came from is unchanged.
    expect(JSON.parse(watcher(chat, ['preset', 'show', 'verification'])).triggers.toolCalls).toBe(0);

    // 3. Nothing left to start a run is refused, in the dialog and on the command line.
    await card.getByRole('button', { name: 'Settings' }).click();
    await settled(page, dialog);
    for (const label of ['When a turn ends', 'When a worker reports']) await dialog.getByLabel(label, { exact: true }).click();
    await dialog.getByLabel('Every', { exact: true }).fill('0');
    await dialog.getByLabel('After', { exact: true }).fill('0');
    await dialog.getByRole('button', { name: 'Save' }).click();
    await expect(dialog.getByRole('alert')).toHaveText('Choose at least one event, a timer or a tool-call count');
    await page.screenshot({ path: `${SHOTS}/3-refused.png` });
    await dialog.getByRole('button', { name: 'Cancel' }).click();
    expect(() => watcher(chat, ['set', 'verification', '--events', 'none', '--every', '0', '--tool-calls', '0'])).toThrow();

    // 4. Set from the command line; the card's Settings reads it.
    settingsIn(watcher(chat, ['set', 'verification', '--every', '600', '--notes-to', 'chat']));
    await card.getByRole('button', { name: 'Settings' }).click();
    await settled(page, dialog);
    await expect(dialog.getByLabel('Every', { exact: true })).toHaveValue('10', { timeout: 10_000 });
    await expect(dialog.getByLabel('After', { exact: true })).toHaveValue('20');
    await expect(dialog.getByRole('radio', { name: 'The chat itself' })).toHaveAttribute('data-state', 'checked');
    await dialog.getByRole('button', { name: 'Cancel' }).click();

    // 5. Settings > Watchers lists each preset by its own triggers.
    await page.goto(`/project?id=${project.id}&tab=chat&chat=${chat}&settings=watchers`);
    const presets = page.getByTestId('watcher-presets-settings');
    await expect(presets.getByTestId('watcher-preset-row-redundancy')).toContainText('Guard · turn end · worker report · every 5 min · every 30 tool calls', { timeout: 60_000 });
    await expect(presets.getByTestId('watcher-preset-row-verification')).toContainText('Guard · turn end · worker report · every 5 min');
    await presets.getByTestId('watcher-preset-row-verification').click();
    await expect(presets.getByLabel('Every', { exact: true })).toHaveValue('5');
    await page.screenshot({ path: `${SHOTS}/4-editor.png` });
    await presets.getByLabel('When a turn ends', { exact: true }).evaluate((el) => el.scrollIntoView({ block: 'start' }));
    await page.screenshot({ path: `${SHOTS}/5-editor-settings.png` });
    await presets.getByRole('button', { name: 'Advanced' }).click();
    await presets.getByLabel('Activity read').evaluate((el) => el.scrollIntoView({ block: 'center' }));
    await page.screenshot({ path: `${SHOTS}/6-editor-limits.png` });
  } finally {
    if (chat) await request.post('/api/workbench/command', { data: { type: 'session.stop', sessionId: chat } });
    await request.delete(`/api/projects/${project.id}`);
    rmSync(ROOT, { recursive: true, force: true });
  }
});
