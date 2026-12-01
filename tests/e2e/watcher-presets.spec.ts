import { execFileSync } from 'node:child_process';
import { mkdirSync, rmSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

/**
 * Watcher presets are editable: the Add watcher menu opens an editor where a
 * built-in shows its prompt and triggers, is changed for this project and
 * reset to its default, and a copy is saved for every project, offered in the
 * menu and deleted. `atelier tool watcher preset` sees the same presets.
 *
 * Run: scripts/workbench-e2e.sh tests/e2e/watcher-presets.spec.ts
 * With SHOTS_ONLY=before it only takes the menu picture, for a build from
 * before the change.
 */

const ROOT = join(__dirname, '..', '.workbench-run-watcher-presets');
const SHOTS = 'tests/results/watcher-presets';
const PHASE = process.env.SHOTS_ONLY ?? 'after';
const ATELIER = process.env.ATELIER_BINARY ?? join(__dirname, '..', '..', 'server', 'target', 'debug', 'atelier');

test.describe.configure({ timeout: 240_000 });

/** `atelier tool watcher ARGS` run as chat `chat`; its output. */
function watcher(chat: string, args: string[], input = ''): string {
  return execFileSync(ATELIER, ['tool', 'watcher', ...args], {
    input,
    cwd: ROOT,
    encoding: 'utf8',
    env: { ...process.env, ATELIER_PORT: process.env.BEADS_WEB_PORT, ATELIER_CHAT_SESSION_ID: chat },
    stdio: ['pipe', 'pipe', 'pipe'],
  });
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

test('presets are edited, reset, copied and deleted from the Watchers section', async ({ page, request }) => {
  rmSync(ROOT, { recursive: true, force: true });
  mkdirSync(ROOT, { recursive: true });
  const made = await request.post('/api/projects', { data: { name: 'watcher-presets', path: ROOT, isTest: true } });
  expect(made.status(), await made.text()).toBe(201);
  const project = (await made.json()) as { id: string };
  let chat = '';
  try {
    chat = (await command(request, { type: 'session.start', brand: 'claude', projectId: project.id, projectPath: ROOT, title: 'Presets' })).id;
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`/project?id=${project.id}&tab=chat&chat=${chat}`);
    await page.getByTestId('chat-tab').waitFor({ timeout: 120_000 });
    const show = page.getByRole('button', { name: 'Show chat details' });
    if (await show.isVisible()) await show.click();
    const section = page.getByRole('region', { name: 'Watchers' });
    await section.getByRole('button', { name: 'Add watcher' }).click();
    const menu = page.getByRole('menu');
    await settled(page, menu);
    await page.screenshot({ path: `${SHOTS}/add-watcher-menu-${PHASE}.png` });
    if (PHASE === 'before') return;

    // 1. A built-in shows its prompt and triggers.
    await menu.getByRole('menuitem', { name: 'Edit presets…' }).click();
    const dialog = page.getByRole('dialog', { name: 'Watcher presets' });
    await settled(page, dialog);
    await dialog.getByRole('button', { name: /^Scribe/ }).click();
    const prompt = dialog.getByLabel('Prompt');
    await expect(prompt).toHaveValue(/^You are the scribe/);
    await expect(dialog.getByLabel('A turn ends')).toBeChecked();
    await expect(dialog.getByLabel('Every N minutes')).toHaveValue('10');
    await expect(dialog.getByLabel('After N tool calls')).toHaveValue('30');
    await page.screenshot({ path: `${SHOTS}/editor-built-in-${PHASE}.png` });

    // 2. Changed for this project; the command line sees the change.
    await prompt.fill('Record only benchmark results.');
    await dialog.getByLabel('The chat compacts').uncheck();
    await dialog.getByLabel('Every N minutes').fill('5');
    await dialog.getByRole('button', { name: 'Save' }).click();
    await expect(dialog.getByRole('button', { name: /^Scribe/ })).toContainText('Edited');
    const shown = watcher(chat, ['preset', 'show', 'scribe']);
    expect(shown).toContain('Record only benchmark results.');
    expect(JSON.parse(shown).triggers).toEqual({ events: ['turn-end', 'worker-report'], intervalSeconds: 300, toolCalls: 30 });
    expect(watcher(chat, ['presets'])).toMatch(/scribe\s+Scribe\s+\(saved for this project, replaces the built-in\)/);
    await page.screenshot({ path: `${SHOTS}/editor-edited-${PHASE}.png` });

    // 3. Reset to default brings the built-in back.
    await dialog.getByRole('button', { name: 'Reset to default' }).click();
    await expect(prompt).toHaveValue(/^You are the scribe/);
    await expect(dialog.getByLabel('The chat compacts')).toBeChecked();
    expect(watcher(chat, ['presets'])).toMatch(/scribe\s+Scribe\s+\(built in\)/);

    // 4. A copy of the drift guard, saved for every project.
    await dialog.getByRole('button', { name: /^Drift guard/ }).click();
    await dialog.getByRole('button', { name: 'Duplicate' }).click();
    await dialog.getByLabel('Name').fill('API guard');
    await prompt.fill('Warn when the chat changes the public API.');
    await dialog.getByLabel('Watch its workers too').click();
    await dialog.getByRole('radio', { name: 'All projects' }).click();
    await dialog.getByRole('button', { name: 'Save' }).click();
    await expect(dialog.getByRole('button', { name: /^API guard/ })).toContainText('All projects');
    expect(watcher(chat, ['presets'])).toMatch(/api-guard\s+API guard\s+\(saved for every project\)/);
    expect(JSON.parse(watcher(chat, ['preset', 'show', 'api-guard'])).scope).toBe('chat');
    await page.screenshot({ path: `${SHOTS}/editor-copy-${PHASE}.png` });
    await page.keyboard.press('Escape');
    await expect(dialog).toBeHidden();

    // 5. The copy is offered in the menu and added as a watcher.
    await section.getByRole('button', { name: 'Add watcher' }).click();
    await page.getByRole('menuitem', { name: 'API guard' }).click();
    await expect(section.getByRole('listitem', { name: 'API guard' })).toBeVisible({ timeout: 15_000 });

    // 6. Deleted from the editor; the watcher already added keeps its copy.
    await section.getByRole('button', { name: 'Add watcher' }).click();
    await page.getByRole('menuitem', { name: 'Edit presets…' }).click();
    await dialog.getByRole('button', { name: /^API guard/ }).click();
    await dialog.getByRole('button', { name: 'Delete' }).click();
    await expect(dialog.getByRole('button', { name: /^API guard/ })).toHaveCount(0);
    expect(watcher(chat, ['presets'])).not.toContain('api-guard');
    await page.keyboard.press('Escape');
    await expect(section.getByRole('listitem', { name: 'API guard' })).toBeVisible();

    // 7. One saved from the command line shows in the editor.
    watcher(chat, ['preset', 'save', '--scope', 'project'], JSON.stringify({
      id: 'docs-guard', name: 'Docs guard', prompt: 'Warn when code changes without its docs.',
      triggers: { events: ['turn-end'], intervalSeconds: 0, toolCalls: 0 },
    }));
    await section.getByRole('button', { name: 'Add watcher' }).click();
    await page.getByRole('menuitem', { name: 'Edit presets…' }).click();
    await dialog.getByRole('button', { name: /^Docs guard/ }).click();
    await expect(prompt).toHaveValue('Warn when code changes without its docs.');
    await expect(dialog.getByLabel('Every N minutes')).toHaveValue('');
  } finally {
    if (chat) await request.post('/api/workbench/command', { data: { type: 'session.stop', sessionId: chat } });
    // Presets saved for every project live outside the test project.
    if (chat) {
      for (const id of ['api-guard', 'scribe']) {
        try {
          watcher(chat, ['preset', 'delete', id, '--scope', 'install']);
        } catch {
          // Not saved there.
        }
      }
    }
    await request.delete(`/api/projects/${project.id}`);
    rmSync(ROOT, { recursive: true, force: true });
  }
});
