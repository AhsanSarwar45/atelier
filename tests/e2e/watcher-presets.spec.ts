import { execFileSync } from 'node:child_process';
import { mkdirSync, rmSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

/**
 * Watcher presets live in Settings > Watchers, built like Workflows: a list,
 * then an editor of settings rows. "Edit presets…" in the chat's Add watcher
 * menu opens the project's Watchers settings. A built-in is changed for the
 * project and reset to its default; a preset made in the app settings is
 * offered to the chat and deleted. `atelier tool watcher preset` sees the same
 * presets.
 *
 * Run: scripts/workbench-e2e.sh tests/e2e/watcher-presets.spec.ts
 */

const ROOT = join(__dirname, '..', '.workbench-run-watcher-presets');
const SHOTS = 'tests/results/watcher-presets';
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
    chat = (await command(request, { type: 'session.start', provider: 'claude', projectId: project.id, projectPath: ROOT, title: 'Presets' })).id;
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`/project?id=${project.id}&tab=chat&chat=${chat}`);
    await page.getByTestId('chat-tab').waitFor({ timeout: 120_000 });
    const show = page.getByRole('button', { name: 'Show chat details' });
    if (await show.isVisible()) await show.click();
    const section = page.getByRole('region', { name: 'Watchers' });
    const openMenu = async () => {
      await section.getByRole('button', { name: 'Add watcher' }).click();
      await settled(page, page.getByRole('menu'));
    };

    // 1. Edit presets… opens the project's Watchers settings: the list.
    await openMenu();
    await page.screenshot({ path: `${SHOTS}/add-watcher-menu.png` });
    await page.getByRole('menuitem', { name: 'Edit presets…' }).click();
    await expect(page).toHaveURL(/settings=watchers/);
    const presets = page.getByTestId('watcher-presets-settings');
    const scribeRow = presets.getByTestId('watcher-preset-row-scribe');
    await expect(scribeRow).toContainText('Built in');
    await expect(scribeRow).toContainText('Scribe · compaction · chat stopped · every 10 min');
    await page.screenshot({ path: `${SHOTS}/settings-list.png` });

    // 2. A built-in shows its prompt, kind and every setting it runs with as settings rows.
    await scribeRow.click();
    const prompt = presets.getByLabel('Prompt');
    await expect(prompt).toHaveValue(/^You are the scribe/);
    await expect(presets.getByRole('radio', { name: 'Scribe' })).toHaveAttribute('data-state', 'on');
    await expect(presets.getByLabel('When a turn ends')).toHaveAttribute('data-state', 'unchecked');
    await expect(presets.getByLabel('When a compaction starts')).toHaveAttribute('data-state', 'checked');
    await expect(presets.getByLabel('When the chat stops')).toHaveAttribute('data-state', 'checked');
    await expect(presets.getByLabel('Every')).toHaveValue('10');
    await expect(presets.getByLabel('Cooldown')).toHaveValue('5');
    await expect(presets.getByLabel('Ledger entries')).toHaveAttribute('data-state', 'checked');
    await expect(presets.getByLabel('Questions')).toHaveAttribute('data-state', 'checked');
    await expect(presets.getByLabel('Concerns')).toHaveAttribute('data-state', 'unchecked');
    await page.screenshot({ path: `${SHOTS}/settings-editor.png` });
    await presets.getByLabel('When a turn ends').evaluate((el) => el.scrollIntoView({ block: 'center' }));
    await page.screenshot({ path: `${SHOTS}/settings-runs.png` });

    // 3. Changed for this project; the command line sees the change.
    await prompt.fill('Record only benchmark results.');
    await presets.getByLabel('Cooldown').fill('10');
    await presets.getByLabel('Questions').click();
    await presets.getByRole('button', { name: 'Save' }).click();
    await expect(presets.getByRole('status')).toHaveText('Saved');
    const shown = watcher(chat, ['preset', 'show', 'scribe']);
    expect(JSON.parse(shown).prompt).toBe('Record only benchmark results.');
    expect(JSON.parse(shown).kind).toBe('scribe');
    expect(JSON.parse(shown).triggers).toEqual({ events: ['compaction', 'stopped'], intervalSeconds: 600, toolCalls: 0, cooldownSeconds: 600, reportWaitSeconds: 0 });
    expect(JSON.parse(shown).returns).toEqual(['entries']);
    await page.reload();
    await expect(presets.getByLabel('Cooldown')).toHaveValue('10');
    await expect(presets.getByLabel('Questions')).toHaveAttribute('data-state', 'unchecked');
    expect(watcher(chat, ['presets'])).toMatch(/scribe\s+Scribe\s+\(project preset, overrides the built-in preset\)/);
    await presets.getByTestId('back-to-list').click();
    await expect(scribeRow).toContainText('Edited');

    // 4. Reset to default brings the built-in back.
    await scribeRow.click();
    await presets.getByRole('button', { name: 'More actions' }).click();
    await page.getByRole('menuitem', { name: 'Reset to default' }).click();
    await page.getByRole('alertdialog').getByRole('button', { name: 'Reset' }).click();
    await expect(prompt).toHaveValue(/^You are the scribe/);
    expect(watcher(chat, ['presets'])).toMatch(/scribe\s+Scribe\s+\(built in\)/);

    // 5. A preset made in the app settings, for every project.
    await page.goto('/settings?section=watchers');
    const app = page.getByTestId('watcher-presets-settings');
    await app.getByRole('button', { name: 'New preset' }).click();
    await app.getByLabel('Name').fill('API guard');
    await app.getByLabel('Prompt').fill('Warn when the chat changes the public API.');
    await app.getByLabel('Watch workers').click();
    await app.getByRole('button', { name: 'Save' }).click();
    await expect(app.getByRole('status')).toHaveText('Saved');
    expect(watcher(chat, ['presets'])).toMatch(/api-guard\s+API guard\s+\(global preset\)/);
    expect(JSON.parse(watcher(chat, ['preset', 'show', 'api-guard'])).scope).toBe('chat');

    // 6. The chat is offered it and adds it.
    await page.goto(`/project?id=${project.id}&tab=chat&chat=${chat}`);
    await page.getByTestId('chat-tab').waitFor({ timeout: 120_000 });
    if (await show.isVisible()) await show.click();
    await openMenu();
    await page.getByRole('menuitem', { name: 'API guard' }).click();
    await expect(section.getByRole('listitem', { name: 'API guard' })).toBeVisible({ timeout: 15_000 });

    // 7. Deleted in the app settings; the watcher already added keeps its copy.
    await page.goto('/settings?section=watchers');
    await app.getByTestId('watcher-preset-row-api-guard').click();
    await app.getByRole('button', { name: 'More actions' }).click();
    await page.getByRole('menuitem', { name: 'Delete' }).click();
    await page.getByRole('alertdialog').getByRole('button', { name: 'Delete' }).click();
    await expect(app.getByTestId('watcher-preset-row-api-guard')).toHaveCount(0);
    expect(watcher(chat, ['presets'])).not.toContain('api-guard');

    // 8. One saved from the command line shows in the project's settings.
    watcher(chat, ['preset', 'save', '--scope', 'project'], JSON.stringify({
      id: 'docs-guard', name: 'Docs guard', prompt: 'Warn when code changes without its docs.',
      kind: 'guard', returns: ['warnings'], triggers: { cooldownSeconds: 120 },
    }));
    await page.goto(`/project?id=${project.id}&tab=chat&chat=${chat}&settings=watchers`);
    await expect(presets.getByTestId('watcher-preset-row-docs-guard')).toContainText('Custom', { timeout: 60_000 });
    await presets.getByTestId('watcher-preset-row-docs-guard').click();
    await expect(prompt).toHaveValue('Warn when code changes without its docs.');
    await expect(presets.getByRole('radio', { name: 'Guard' })).toHaveAttribute('data-state', 'on');
    await expect(presets.getByLabel('Cooldown')).toHaveValue('2');
  } finally {
    if (chat) await request.post('/api/workbench/command', { data: { type: 'session.stop', sessionId: chat } });
    // Global presets live outside the test project.
    if (chat) {
      for (const id of ['api-guard', 'scribe']) {
        try {
          watcher(chat, ['preset', 'delete', id, '--scope', 'install']);
        } catch {
          // Couldn't save there.
        }
      }
    }
    await request.delete(`/api/projects/${project.id}`);
    rmSync(ROOT, { recursive: true, force: true });
  }
});
