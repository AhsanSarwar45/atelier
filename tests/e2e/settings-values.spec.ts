import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { expect, test } from '@playwright/test';

/**
 * A control offers what the provider accepts, and writes what it accepts.
 *
 * The audit drove every control on both providers' screens and found that the
 * round trip was sound — what was written came back — while several of the
 * values written were ones the provider rejects, and one control could destroy
 * what was already in the file (docs/audits/settings-2026-09-18.md). These are
 * those cases (bw-6ecp.8 through .15).
 *
 * Run: scripts/workbench-e2e.sh tests/e2e/settings-values.spec.ts
 */

const results = 'tests/results/settings-values';
const claudeDir = process.env.CLAUDE_CONFIG_DIR!;
const codexHome = process.env.CODEX_HOME!;

// Several of these edit the same account's settings file, so they take turns.
test.describe.configure({ mode: 'serial' });

test.beforeAll(() => {
  mkdirSync(results, { recursive: true });
});

const claudeSettings = () => JSON.parse(readFileSync(join(claudeDir, 'settings.json'), 'utf8'));

test('the unsandboxed-retry setting writes the boolean Claude Code reads', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/settings?section=claude&tab=permissions');
  const control = page.locator('[id$="-setting-claude-sandbox-allowUnsandboxedCommands"]');
  await expect(control).toBeVisible();
  // Not "retry" or "forbid", neither of which Claude Code accepts.
  await control.click();
  await page.getByRole('option', { name: 'Off' }).click();
  await expect.poll(() => claudeSettings().sandbox?.allowUnsandboxedCommands).toBe(false);
  await control.click();
  await page.getByRole('option', { name: 'On' }).click();
  await expect.poll(() => claudeSettings().sandbox?.allowUnsandboxedCommands).toBe(true);
  await page.screenshot({ path: join(results, 'desktop-claude-sandbox.png') });
});

test('the Codex model list is the one its CLI reports, not a list of the app\'s own', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  // The list is asked of the CLI, which takes a few seconds the first time.
  test.setTimeout(180_000);
  // What the installed CLI offers this account, read the way a person would.
  const catalog = JSON.parse(
    execFileSync('codex', ['debug', 'models'], { env: { ...process.env, CODEX_HOME: codexHome }, encoding: 'utf8', timeout: 60_000 }),
  ) as { models: { slug: string; display_name: string; visibility: string }[] };
  const offered = catalog.models.filter((model) => model.visibility === 'list');
  expect(offered.length).toBeGreaterThan(0);
  await page.goto('/settings?section=codex');
  const control = page.locator('[id$="-setting-codex-model"]');
  for (const model of offered) {
    await expect(async () => {
      await control.click();
      await expect(page.getByRole('option', { name: model.display_name, exact: true })).toBeVisible({ timeout: 2_000 });
    }).toPass({ timeout: 90_000 });
    await page.keyboard.press('Escape');
  }
  await control.click();
  await expect(page.getByRole('option', { name: offered[0].display_name, exact: true })).toBeVisible();
  // A model the CLI hides is not offered.
  for (const hidden of catalog.models.filter((model) => model.visibility !== 'list')) {
    await expect(page.getByRole('option', { name: hidden.display_name, exact: true })).toHaveCount(0);
  }
  await page.waitForFunction(() => document.getAnimations().length === 0);
  await page.screenshot({ path: join(results, 'desktop-codex-models.png') });
  await page.keyboard.press('Escape');
  // Its efforts are the CLI's too, not a list of the app's own.
  await page.locator('[id$="-setting-codex-model_reasoning_effort"]').click();
  await expect(page.getByRole('option', { name: 'Provider default' })).toBeVisible();
  await expect.poll(async () => page.getByRole('option').count(), { timeout: 30_000 }).toBeGreaterThan(1);
  await page.waitForFunction(() => document.getAnimations().length === 0);
  await page.screenshot({ path: join(results, 'desktop-codex-efforts.png') });
});

test('the two modes a project file cannot enable are offered only on the account', async ({ page, request }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/settings?section=claude&tab=permissions');
  await page.locator('[id$="-setting-claude-permissions-defaultMode"]').click();
  await expect(page.getByRole('option', { name: /^Auto/ })).toBeVisible();
  await expect(page.getByRole('option', { name: /^Bypass/ })).toBeVisible();
  await page.keyboard.press('Escape');

  const repo = mkdtempSync(join(tmpdir(), 'atelier-modes-'));
  execFileSync('git', ['init', '-q', '-b', 'main', repo]);
  const made = await request.post('/api/projects', { data: { name: 'Modes', path: repo } });
  expect(made.status(), await made.text()).toBe(201);
  const { id } = (await made.json()) as { id: string };
  await page.goto(`/project?id=${id}&settings=claude&ptab=permissions`);
  await page.locator('[id$="-setting-claude-permissions-defaultMode"]').click();
  // Claude Code ignores these two from a project or local file, without a word.
  await expect(page.getByRole('option', { name: /^Auto/ })).toHaveCount(0);
  await expect(page.getByRole('option', { name: /^Bypass/ })).toHaveCount(0);
  // The rest of the list is honoured there and is still offered.
  await expect(page.getByRole('option', { name: /Accept edits/ })).toBeVisible();
  await expect(page.getByRole('option', { name: /Plan/ })).toBeVisible();
  await page.screenshot({ path: join(results, 'desktop-project-modes.png') });
});

test('a mistyped environment line refuses rather than emptying the variables', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/settings?section=claude');
  const env = page.locator('[id$="-setting-claude-env"]');
  await env.fill('FOO=1\nBAR=2');
  await env.blur();
  await expect.poll(() => claudeSettings().env).toEqual({ FOO: '1', BAR: '2' });

  // The typo: no `=`. This used to drop the line without a word, and a box of
  // nothing but typos wrote `{}` over everything that was there.
  await env.fill('FOO=1\nBAR');
  await env.blur();
  await expect(page.getByTestId('setting-env').getByTestId('setting-wrong')).toContainText('Use NAME=value');
  expect(claudeSettings().env).toEqual({ FOO: '1', BAR: '2' });
  await page.screenshot({ path: join(results, 'desktop-claude-env-refused.png') });

  // Corrected, it writes.
  await env.fill('FOO=1\nBAR=3');
  await env.blur();
  await expect.poll(() => claudeSettings().env).toEqual({ FOO: '1', BAR: '3' });
});

test('transcripts can be kept for longer than the limit this screen invented', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/settings?section=claude');
  const days = page.locator('[id$="-setting-claude-cleanupPeriodDays"]');
  await expect(days).toHaveAttribute('min', '1');
  // Claude Code documents a minimum of 1 and no maximum.
  await expect(days).not.toHaveAttribute('max', /./);
  await days.fill('5000');
  await days.blur();
  await expect.poll(() => claudeSettings().cleanupPeriodDays).toBe(5000);
});

test('an approval policy written as a table is shown, not flattened', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  // What the reference calls the granular form.
  writeFileSync(join(codexHome, 'config.toml'), '[approval_policy.granular]\nsandbox_approval = true\nrules = false\n');
  await page.goto('/settings?section=codex&tab=permissions');
  const policy = page.getByTestId('setting-approval_policy');
  await expect(policy).toBeVisible();
  await expect(page.getByTestId('setting-approval_policy').getByTestId('setting-table')).toContainText('granular');
  // Reading the page does not rewrite it.
  expect(readFileSync(join(codexHome, 'config.toml'), 'utf8')).toContain('[approval_policy.granular]');
  await page.screenshot({ path: join(results, 'desktop-codex-granular.png') });

  // Replacing it is a deliberate click, and then the choice writes as usual.
  await page.getByTestId('setting-approval_policy').getByTestId('setting-replace').click();
  await page.locator('[id$="-setting-codex-approval_policy"]').click();
  await page.getByRole('option', { name: 'Never' }).click();
  await expect.poll(() => readFileSync(join(codexHome, 'config.toml'), 'utf8')).toContain('approval_policy = "never"');
});

test('the sandbox and the permission profile say not to be combined', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/settings?section=codex&tab=permissions');
  await expect(page.getByTestId('settings-group-sandbox')).toContainText('Cannot be combined with a permission profile');
  await expect(page.getByTestId('settings-group-profile')).toContainText('Cannot be combined with sandbox settings');
});
