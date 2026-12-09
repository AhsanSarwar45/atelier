import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { expect, type Locator, test } from '@playwright/test';

/**
 * On a phone, an MCP server or plugin row keeps its name readable: its badges
 * wrap onto their own lines instead of being drawn over the name, over each
 * other and over the row's buttons.
 *
 * Run: scripts/workbench-e2e.sh tests/e2e/settings-rows-phone.spec.ts
 */

const results = 'tests/results/settings-rows-phone';
const claudeDir = process.env.CLAUDE_CONFIG_DIR!;
const bucket = join(claudeDir, 'plugins/synced/e2e-phone');

test.beforeAll(() => {
  mkdirSync(results, { recursive: true });
  mkdirSync(join(bucket, 'engineering/.claude-plugin'), { recursive: true });
  writeFileSync(join(bucket, 'manifest.json'), JSON.stringify({ plugins: [{ name: 'engineering', version: '1.0.0' }] }));
  writeFileSync(join(bucket, 'engineering/.claude-plugin/plugin.json'), JSON.stringify({ name: 'engineering' }));
  writeFileSync(
    join(bucket, 'engineering/.mcp.json'),
    JSON.stringify({ mcpServers: { pagerduty: { type: 'http', url: 'https://mcp.pagerduty.com/mcp' }, datadog: { type: 'http', url: 'https://mcp.datadoghq.com/mcp' } } }),
  );
});

test.afterAll(() => {
  rmSync(bucket, { recursive: true, force: true });
});

/**
 * How a row is laid out: the parts of its name line (name and badges) that
 * overlap each other or one of the row's buttons, and the name's drawn width.
 */
async function laidOut(row: Locator) {
  return row.evaluate((el) => {
    const line = el.querySelector('[role="button"] > div:first-child');
    const parts = line ? [...line.children].map((c) => c.getBoundingClientRect()).filter((r) => r.width > 0) : [];
    const buttons = [...el.querySelectorAll(':scope > button, :scope > [data-slot="button"]')].map((b) => b.getBoundingClientRect());
    const hit = (a: DOMRect, b: DOMRect) => a.left < b.right - 1 && b.left < a.right - 1 && a.top < b.bottom - 1 && b.top < a.bottom - 1;
    let overlaps = 0;
    for (let i = 0; i < parts.length; i++) {
      for (let j = i + 1; j < parts.length; j++) if (hit(parts[i], parts[j])) overlaps++;
      for (const b of buttons) if (hit(parts[i], b)) overlaps++;
    }
    const text = el.querySelector('[role="button"]')?.getBoundingClientRect().width ?? 0;
    return { overlaps, name: parts[0]?.width ?? 0, share: text / el.getBoundingClientRect().width };
  });
}

test('MCP server and plugin rows stay readable on a phone', async ({ page, request }) => {
  const repo = mkdtempSync(join(tmpdir(), 'settings-rows-phone-'));
  execFileSync('git', ['init', '-q', '-b', 'main', repo]);
  writeFileSync(
    join(repo, '.mcp.json'),
    JSON.stringify({ mcpServers: { 'skilltap-workspace': { type: 'http', url: 'https://mcp.skilltap.example/mcp' } } }),
  );
  const made = await request.post('/api/projects', { data: { name: 'settings-rows-phone', path: repo } });
  expect(made.status(), await made.text()).toBe(201);
  const { id } = (await made.json()) as { id: string };
  try {
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto(`/project?id=${id}&settings=claude&ptab=mcp`);
    const row = page.getByTestId('mcp-server-plugin:engineering:pagerduty');
    await expect(row).toBeVisible({ timeout: 30_000 });
    await page.screenshot({ path: join(results, 'phone-mcp.png'), fullPage: true });
    // Remove is on the server's own page; the row keeps only what a phone needs.
    await expect(page.getByTestId('mcp-remove-skilltap-workspace')).toBeHidden();
    for (const testId of ['mcp-server-plugin:engineering:pagerduty', 'mcp-server-skilltap-workspace']) {
      const shape = await laidOut(page.getByTestId(testId));
      expect(shape.overlaps, `${testId} overlapping parts`).toBe(0);
      expect(shape.name, `${testId} name width`).toBeGreaterThan(60);
      // The name and its badges have most of the row; the row's controls are few and small.
      expect(shape.share, `${testId} share of the row`).toBeGreaterThan(0.65);
    }

    await page.goto(`/project?id=${id}&settings=codex&ptab=plugins`);
    await expect(page.getByTestId('extensions-plugins')).toBeVisible({ timeout: 30_000 });
    await page.screenshot({ path: join(results, 'phone-plugins.png'), fullPage: true });
    for (const row of await page.locator('[data-testid^="extension-plugins-"]').all()) {
      const shape = await laidOut(row);
      expect(shape.overlaps).toBe(0);
    }
  } finally {
    rmSync(repo, { recursive: true, force: true });
  }
});
