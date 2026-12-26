import { chmodSync, mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type Page } from '@playwright/test';

/**
 * Provider CLI updates.
 *
 * When a newer release of a provider's CLI is out, the app says so in a
 * notice, the way it does for its own updates, and lists it in Dependencies
 * settings. Either place updates the CLI by running the CLI's own update.
 *
 * The stack's `claude` and `codex` are stand-ins, and so is the npm registry
 * that names the latest releases (tests/e2e/provider-updates/run.sh), so the
 * test updates them for real without touching the user's tools.
 *
 * Run: tests/e2e/provider-updates/run.sh
 */

const results = 'tests/results/provider-cli-updates';
const fakes = process.env.PROVIDER_FAKES ?? '';

/** The stand-in CLIs as each case starts: Claude Code 1.0.0 with 2.0.0 out,
 *  Codex CLI 0.5.0 with 0.6.0 out and an update that fails. */
function resetFakes() {
  if (!fakes) throw new Error('run this spec with tests/e2e/provider-updates/run.sh');
  chmodSync(join(fakes, 'bin'), 0o755);
  chmodSync(join(fakes, 'bin/claude'), 0o755);
  writeFileSync(join(fakes, 'bin/claude.version'), '1.0.0');
  writeFileSync(join(fakes, 'bin/claude.next'), '2.0.0');
  writeFileSync(join(fakes, 'bin/claude.failure'), '');
  // `opus` is an alias: the update points it at a newer model, and lists the
  // one it meant before under its own name.
  const recommended = { value: 'default', resolvedModel: 'claude-opus-5-5', name: 'Opus 5.5' };
  const kept = 'claude-fable-5-2';
  writeFileSync(join(fakes, 'bin/claude.models'), JSON.stringify([recommended, { value: 'opus', resolvedModel: 'claude-opus-5-5', name: 'Opus 5.5' }, kept]));
  writeFileSync(join(fakes, 'bin/claude.models.next'), JSON.stringify([recommended, { value: 'opus', resolvedModel: 'claude-opus-5-6', name: 'Opus 5.6' }, 'claude-opus-5-5', kept]));
  writeFileSync(join(fakes, 'bin/codex.models'), JSON.stringify(['gpt-6.3-astra']));
  writeFileSync(join(fakes, 'bin/codex.models.next'), JSON.stringify(['gpt-6.3-astra']));
  writeFileSync(join(fakes, 'bin/codex.version'), '0.5.0');
  writeFileSync(join(fakes, 'bin/codex.next'), '0.6.0');
  writeFileSync(join(fakes, 'bin/codex.failure'), "EACCES: permission denied, open '/usr/lib/node_modules/@openai/codex'");
}

async function clearSkips(page: Page) {
  for (const provider of ['claude', 'codex']) {
    await page.request.put(`/api/providers/${provider}/update/skip`, { data: { version: null } });
  }
}

/** A screenshot once everything has finished fading in or out. */
async function capture(page: Page, options: { path: string; fullPage?: boolean }) {
  await page.evaluate(async () => {
    const ending = document.getAnimations().filter((one) => one.effect?.getComputedTiming().endTime !== Infinity);
    await Promise.all(ending.map((one) => one.finished.catch(() => undefined)));
  });
  await page.screenshot(options);
}

// Every case installs into the same stand-in CLIs, so they run one at a time.
test.describe.configure({ mode: 'default' });

test.beforeAll(() => {
  mkdirSync(results, { recursive: true });
});

test.beforeEach(async ({ page }) => {
  resetFakes();
  await clearSkips(page);
  // The server keeps a check for an hour; each case starts from the CLIs as
  // they are now.
  const fresh = await page.request.get('/api/providers/updates?refresh=true');
  expect(fresh.ok()).toBeTruthy();
});

test.afterEach(async ({ page }) => {
  await page.unrouteAll({ behavior: 'ignoreErrors' });
  await clearSkips(page);
});

test('the notice offers a provider CLI update and takes it', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto('/');

  const notice = page.getByTestId('provider-update-banner');
  await expect(notice).toContainText('Claude Code update available');
  await expect(notice).toContainText('v2.0.0');
  await expect(notice).toContainText('You’re running v1.0.0');
  await expect(notice).toContainText('Codex CLI update available');
  await capture(page, { path: join(results, 'notice-desktop.png') });

  await notice.getByRole('button', { name: 'Update Claude Code' }).click();
  await expect(notice.getByText('Updating Claude Code…')).toBeVisible();
  await expect(notice.getByText(/Claude Code updated to v2\.0\.0/)).toBeVisible({ timeout: 20_000 });
  await capture(page, { path: join(results, 'notice-updated.png') });

  const rows = await (await page.request.get('/api/providers/updates')).json();
  const claude = rows.find((row: { provider: string }) => row.provider === 'claude');
  expect(claude.installed).toBe('2.0.0');
  expect(claude.updateAvailable).toBe(false);
});

test('a failed update says what the CLI said', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto('/');

  const notice = page.getByTestId('provider-update-banner');
  await notice.getByRole('button', { name: 'Update Codex CLI' }).click();
  await expect(notice.getByText(/EACCES: permission denied/)).toBeVisible({ timeout: 20_000 });
  await expect(notice.getByRole('button', { name: 'Try updating Codex CLI again' })).toBeEnabled();
  await capture(page, { path: join(results, 'notice-failed.png') });
});

test('an update of a CLI only root can change asks for the password', async ({ page }) => {
  // The CLIs' folder is read-only, as one made by `sudo npm install -g` is.
  chmodSync(join(fakes, 'bin/claude'), 0o555);
  chmodSync(join(fakes, 'bin'), 0o555);
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto('/');

  const notice = page.getByTestId('provider-update-banner');
  await notice.getByRole('button', { name: 'Update Claude Code' }).click();
  await expect(notice.getByText('Waiting for your password in the system window')).toBeVisible({ timeout: 20_000 });
  await capture(page, { path: join(results, 'notice-password.png') });
  await expect(notice.getByText(/Claude Code updated to v2\.0\.0/)).toBeVisible({ timeout: 20_000 });
  await expect(notice.getByText('Waiting for your password in the system window')).toHaveCount(0);
});

test('settings lists each provider CLI update and updates it from the keyboard', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto('/settings?section=dependencies');

  const claude = page.getByTestId('provider-update-claude');
  await expect(claude).toContainText('v1.0.0');
  const update = claude.getByRole('button', { name: 'Update Claude Code to v2.0.0' });
  await expect(update).toBeEnabled();
  await expect(page.getByTestId('provider-update-codex')).toContainText('v0.6.0');
  await expect(page.getByRole('button', { name: 'Check for updates' })).toBeVisible();
  await capture(page, { path: join(results, 'settings-desktop.png'), fullPage: true });

  await update.focus();
  await page.keyboard.press('Enter');
  await expect(claude.getByText(/Claude Code updated to v2\.0\.0/)).toBeVisible({ timeout: 20_000 });
  await capture(page, { path: join(results, 'settings-updated.png'), fullPage: true });
});

test('on a phone the notice fits the screen and stacks with the app update notice', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.route('**/api/version/check*', async (route) => {
    const said = (await (await route.fetch()).json()) as Record<string, unknown>;
    await route.fulfill({
      contentType: 'application/json',
      body: JSON.stringify({
        ...said, current: '0.15.0', latest: '0.16.0', update_available: true, skipped_version: null,
        asset_url: 'https://example.invalid/asset', checksums_url: 'https://example.invalid/sums',
      }),
    });
  });
  await page.goto('/');

  const app = page.getByTestId('update-banner');
  const providers = page.getByTestId('provider-update-banner');
  await expect(app).toBeVisible();
  await expect(providers).toBeVisible();
  await capture(page, { path: join(results, 'notices-phone.png') });

  const a = (await app.boundingBox())!;
  const b = (await providers.boundingBox())!;
  const overlap = a.y < b.y + b.height && b.y < a.y + a.height && a.x < b.x + b.width && b.x < a.x + a.width;
  expect(overlap, 'the two notices do not cover each other').toBe(false);
  for (const box of [a, b]) {
    expect(box.x).toBeGreaterThanOrEqual(0);
    expect(box.x + box.width).toBeLessThanOrEqual(390);
    expect(box.y).toBeGreaterThanOrEqual(0);
  }
  const width = await page.evaluate(() => document.documentElement.scrollWidth);
  expect(width).toBeLessThanOrEqual(390);
});

test('a skipped provider version stays skipped after a reload', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto('/');

  const notice = page.getByTestId('provider-update-banner');
  await notice.getByRole('button', { name: 'Skip Claude Code v2.0.0' }).click();
  await expect(notice).not.toContainText('Claude Code');
  await expect(notice).toContainText('Codex CLI update available');

  await page.reload();
  await expect(page.getByTestId('provider-update-banner')).toContainText('Codex CLI update available');
  await expect(page.getByTestId('provider-update-banner')).not.toContainText('Claude Code');
});

test('an open model menu follows the update and the star stays on its model', async ({ page }) => {
  test.setTimeout(120_000);
  // Wide enough that the message input shows the model button itself.
  await page.setViewportSize({ width: 1600, height: 1000 });
  await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
    if (route.request().method() !== 'GET') return route.continue();
    const url = new URL(route.request().url());
    url.searchParams.set('include_test', 'true');
    await route.continue({ url: url.toString() });
  });
  const folder = join(fakes, 'project');
  mkdirSync(folder, { recursive: true });
  const made = await page.request.post('/api/projects', { data: { name: 'provider-updates', path: folder, isTest: true } });
  expect(made.status(), await made.text()).toBe(201);
  const project = (await made.json()) as { id: string };
  try {
    const start = async () => {
      const response = await page.request.post('/api/workbench/command', {
        data: { type: 'session.start', projectId: project.id, projectPath: folder, cwd: folder, provider: 'claude' },
      });
      expect(response.ok(), await response.text()).toBeTruthy();
      return ((await response.json()) as { id: string }).id;
    };
    const open = async (chat: string) => {
      await page.goto(`/project?id=${project.id}&tab=chat&chat=${chat}`);
      await page.getByTestId('model-picker').click({ timeout: 30_000 });
    };
    const menu = page.getByTestId('model-picker-menu');
    const starred = menu.locator('[data-testid^="model-picker-default-"][data-default="true"]');
    const picked = menu.locator('[data-testid="model-picker-option"][data-picked="true"]');

    await open(await start());
    await expect(menu).toContainText('Recommended model');
    await expect(menu, 'the recommended row is not called the default').not.toContainText('Default model');
    await menu.getByRole('button', { name: 'Make Opus 5.5 the default' }).click();
    await expect(starred).toHaveCount(1);
    await expect(starred).toHaveAccessibleName('Opus 5.5 is the default');
    await page.keyboard.press('Escape');

    const chat = await start();
    await open(chat);
    await expect(picked).toContainText('Opus 5.5');
    await expect(menu).not.toContainText('Opus 5.6');
    await capture(page, { path: join(results, 'models-before.png') });

    // The menu stays open, and the chat is neither reloaded nor sent anything.
    expect((await page.request.post('/api/providers/claude/update')).status()).toBe(202);
    await expect(menu).toContainText('Opus 5.6', { timeout: 30_000 });
    await expect(picked).toContainText('Opus 5.5');
    await expect(starred).toHaveCount(1);
    await expect(starred).toHaveAccessibleName('Opus 5.5 is the default');
    await expect(page.getByTestId('provider-update-banner'), 'an update made elsewhere is no longer offered').not.toContainText('Claude Code update available');
    await capture(page, { path: join(results, 'models-after.png') });

    await open(await start());
    await expect(picked, 'a new chat runs the starred model').toContainText('Opus 5.5');
    await expect(starred).toHaveAccessibleName('Opus 5.5 is the default');
  } finally {
    await page.request.post('/api/workbench/command', { data: { type: 'provider-defaults.write', provider: 'claude', kind: 'model', value: 'default' } });
    await page.request.delete(`/api/projects/${project.id}`);
    rmSync(folder, { recursive: true, force: true });
  }
});
