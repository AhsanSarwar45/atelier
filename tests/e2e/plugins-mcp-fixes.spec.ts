import { execFileSync } from 'node:child_process';
import { cpSync, existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { expect, test } from '@playwright/test';

/**
 * Three faults on the Plugins and Connectors tabs.
 *
 * 1. The Codex Plugins tab gave up after 10 s: `codex plugin list` downloads
 *    a stale remote catalogue first, which takes minutes. The page now lists
 *    at once and fills in the rest when the download ends.
 * 2. A Codex project had no Plugins tab. It now lists the account's plugins,
 *    fixed, with a link to the account page.
 * 3. Two synced plugins bring the same Slack server; Claude runs only the
 *    first. The second is marked as a duplicate.
 *
 * Case 1 needs the real Codex account (BEADS_E2E_LIVE_PROVIDERS=1); it copies
 * its plugin settings and installed plugins, but not the catalogue cache.
 *
 * Run: BEADS_E2E_LIVE_PROVIDERS=1 scripts/workbench-e2e.sh tests/e2e/plugins-mcp-fixes.spec.ts
 */

const results = 'tests/results/plugins-mcp-fixes';
const codexHome = process.env.CODEX_HOME!;
const realCodex = (JSON.parse(process.env.BEADS_E2E_REAL_HOMES ?? '{}') as Record<string, string>).codex;
const claudeDir = process.env.CLAUDE_CONFIG_DIR!;
const bucket = join(claudeDir, 'plugins/synced/e2e-shared');

// One worker: the copy in beforeAll must not run twice at once.
test.describe.configure({ mode: 'serial' });

test.beforeAll(() => {
  mkdirSync(results, { recursive: true });
  for (const part of ['config.toml', '.tmp/marketplaces', 'plugins']) {
    const from = join(realCodex, part);
    const to = join(codexHome, part);
    // Once per run: a worker started again after a failure finds it copied.
    if (existsSync(from) && !existsSync(to)) cpSync(from, to, { recursive: true, filter: (path) => !path.includes('/.git') });
  }
  // `design` and `engineering`, both bringing Slack at one address.
  mkdirSync(bucket, { recursive: true });
  writeFileSync(
    join(bucket, 'manifest.json'),
    JSON.stringify({ plugins: [{ name: 'design', version: '1.0.0' }, { name: 'engineering', version: '1.0.0' }] }),
  );
  for (const name of ['design', 'engineering']) {
    mkdirSync(join(bucket, name, '.claude-plugin'), { recursive: true });
    writeFileSync(join(bucket, name, '.claude-plugin/plugin.json'), JSON.stringify({ name }));
    writeFileSync(join(bucket, name, '.mcp.json'), JSON.stringify({ mcpServers: { slack: { type: 'http', url: 'https://mcp.slack.com/mcp' } } }));
  }
});

test.afterAll(() => {
  rmSync(bucket, { recursive: true, force: true });
});

test('the Codex Plugins tab lists at once while the remote catalogue downloads', async ({ page }) => {
  test.skip(!existsSync(join(codexHome, 'auth.json')), 'needs BEADS_E2E_LIVE_PROVIDERS=1');
  test.setTimeout(400_000);
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/settings?section=codex&tab=plugins&account=system');
  await expect(page.getByTestId('extensions-plugins')).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText('Extensions unavailable')).toHaveCount(0);
  await expect(page.getByTestId('plugin-catalogue-refreshing')).toBeVisible();
  await expect(page.locator('[data-testid^="extension-plugins-"]').first()).toBeVisible();
  await page.screenshot({ path: join(results, 'codex-account-refreshing.png') });
  // When the download ends, the note goes and the list stays.
  await expect(page.getByTestId('plugin-catalogue-refreshing')).toHaveCount(0, { timeout: 360_000 });
  await expect(page.locator('[data-testid^="extension-plugins-"]').first()).toBeVisible();
  await page.screenshot({ path: join(results, 'codex-account.png') });
});

test('a Codex project has a Plugins tab with the account plugins, fixed', async ({ page, request }) => {
  const dir = mkdtempSync(join(tmpdir(), 'plugins-mcp-fixes-'));
  execFileSync('git', ['init', '-q', '-b', 'main', dir]);
  const made = await request.post('/api/projects', { data: { name: 'plugins-mcp-fixes', path: dir } });
  expect(made.ok()).toBeTruthy();
  const project = (await made.json()) as { id: string };
  test.setTimeout(90_000);
  try {
    await page.setViewportSize({ width: 1280, height: 900 });
    await page.goto(`/project?id=${project.id}&settings=codex&ptab=plugins`);
    await expect(page.getByTestId('extensions-plugins')).toBeVisible({ timeout: 30_000 });
    await expect(page.getByTestId('plugins-account-link')).toHaveAttribute('href', /section=codex/);
    await expect(page.getByTestId('plugin-install')).toHaveCount(0);
    await expect(page.locator('[data-testid^="plugin-enabled-"]')).toHaveCount(0);
    await page.screenshot({ path: join(results, 'codex-project.png') });
  } finally {
    // The project lives in this run's own data, which the next run clears.
    rmSync(dir, { recursive: true, force: true });
  }
});

test('a plugin server Claude does not run is marked as a duplicate', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/settings?section=claude&tab=connectors');
  await expect(page.getByTestId('mcp-server-plugin:engineering:slack')).toBeVisible({ timeout: 30_000 });
  await expect(page.getByTestId('mcp-duplicate-plugin:engineering:slack')).toHaveText('Duplicate');
  await expect(page.getByTestId('mcp-duplicate-plugin:design:slack')).toHaveCount(0);
  await page.getByTestId('mcp-server-plugin:engineering:slack').scrollIntoViewIfNeeded();
  await page.screenshot({ path: join(results, 'claude-mcp.png') });
});
