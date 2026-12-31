import { mkdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test } from '@playwright/test';

/**
 * Settings that have a known set of answers are dropdowns, such as language.
 * Output styles are in Agent guidance, which the provider's page links to. The
 * install guide link of a tool in Updates is readable (bw-nin9.4, bw-nin9.5).
 *
 * Run: scripts/workbench-e2e.sh tests/e2e/settings-choices.spec.ts
 */

const results = 'tests/results/settings-choices';
const claudeDir = process.env.CLAUDE_CONFIG_DIR!;

test.beforeAll(() => {
  mkdirSync(results, { recursive: true });
});

test('language is chosen from a list, and output styles are in Agent guidance', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto('/settings?section=claude');
  await page.locator('[id$="-setting-claude-language"]').click();
  await page.getByRole('option', { name: 'Japanese' }).click();
  await expect.poll(() => JSON.parse(readFileSync(join(claudeDir, 'settings.json'), 'utf8')).language).toBe('Japanese');

  await page.getByRole('link', { name: 'Output styles', exact: true }).click();
  await expect(page).toHaveURL(/section=library&tab=output_style/);
  await expect(page.getByRole('combobox', { name: 'Selected output style' })).toBeVisible();
});

test('the install guide link is readable', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto('/settings?section=updates');
  await page.getByRole('button', { name: 'Git details' }).click();
  const link = page.getByRole('link', { name: /Install guide/ }).first();
  await expect(link).toBeVisible();
  const colour = await link.evaluate((el) => getComputedStyle(el).color);
  // The old accent ink on the dark skin was near the panel's own colour.
  expect(colour).not.toBe('rgb(39, 39, 42)');
  await page.screenshot({ path: join(results, 'desktop-updates.png') });
});
