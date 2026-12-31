import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { expect, type Locator, test } from '@playwright/test';

/**
 * On a phone, an MCP server or plugin row keeps its name readable: what stands
 * beside the name is not drawn over it, over each other or over the row's
 * buttons.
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

/**
 * The same for the row of a server: what overlaps of its name and the parts
 * beside it, whether the name is cut, and the name's drawn width.
 */
async function serverLaidOut(row: Locator) {
  return row.evaluate((el) => {
    const name = el.querySelector('p')!;
    const parts = [name.parentElement!];
    // The button that opens the row covers all of it, so it stands beside nothing.
    for (let at = parts[0]; at !== el; at = at.parentElement!) {
      for (const c of at.parentElement!.children) if (c !== at && getComputedStyle(c).position !== 'absolute') parts.push(c as HTMLElement);
    }
    const boxes = parts.map((c) => c.getBoundingClientRect()).filter((r) => r.width > 0);
    const hit = (a: DOMRect, b: DOMRect) => a.left < b.right - 1 && b.left < a.right - 1 && a.top < b.bottom - 1 && b.top < a.bottom - 1;
    const overlaps = boxes.flatMap((one, i) => boxes.slice(i + 1).filter((other) => hit(one, other))).length;
    return { overlaps, beside: boxes.length - 1, cut: name.scrollWidth > name.clientWidth, name: name.getBoundingClientRect().width };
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
    // An account's own server, and one of the repository.
    for (const [address, testId, shot] of [
      ['/settings?section=claude&tab=connectors', 'mcp-server-plugin:engineering:pagerduty', 'phone-account-servers.png'],
      [`/project?id=${id}&settings=connectors`, 'repository-server-skilltap-workspace', 'phone-repository-servers.png'],
    ]) {
      await page.goto(address);
      const row = page.getByTestId(testId);
      await expect(row).toBeVisible({ timeout: 30_000 });
      await page.screenshot({ path: join(results, shot), fullPage: true });
      const shape = await serverLaidOut(row);
      expect(shape.overlaps, `${testId} overlapping parts`).toBe(0);
      expect(shape.beside, `${testId} parts beside the name`).toBeGreaterThan(1);
      expect(shape.cut, `${testId} name is cut`).toBe(false);
      expect(shape.name, `${testId} name width`).toBeGreaterThan(60);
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
