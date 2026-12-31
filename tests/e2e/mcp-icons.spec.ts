import { mkdirSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test } from '@playwright/test';

import { addOwnServer } from './fixture-own-server';

/**
 * An MCP server and a plugin are known by their own icon wherever they are
 * listed, and a row says what the thing is for (bw-6ecp.16).
 *
 * A row used to open with its raw launch command — `npx -y
 * @modelcontextprotocol/server-memory` — which is all a settings file holds and
 * tells a reader nothing about what the server is. Now a server already on an
 * account is matched back to the catalogue by what starts it, and wears that
 * record's name and icon; the command is on the server's page.
 *
 * Run: scripts/workbench-e2e.sh tests/e2e/mcp-icons.spec.ts
 */

const results = 'tests/results/mcp-icons';

test.describe.configure({ mode: 'serial' });

test.beforeAll(() => {
  mkdirSync(results, { recursive: true });
});

test('a server on the account wears its catalogue record, with the command demoted', async ({ page, request }) => {
  // The name in the settings file says nothing: it is known by what starts it.
  await addOwnServer(request, { provider: 'codex', id: 'web', config: { command: 'docker', args: ['run', '-i', '--rm', 'mcp/inspektor-gadget'] } });
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/settings?section=codex&tab=connectors&account=system');

  // The row says what it is, not how it starts.
  const listed = page.getByTestId('mcp-server-web');
  await expect(listed).toContainText('Inspektor Gadget');
  await expect(listed).not.toContainText('docker run');
  await expect(listed.locator('img, svg').first()).toBeVisible();
  await page.screenshot({ path: join(results, 'server-row.png') });

  // The command is still one click away, and exact.
  await page.getByTestId('mcp-open-web').click();
  await expect(page.getByTestId('mcp-page-details')).toContainText('docker run -i --rm mcp/inspektor-gadget');
});

test('a server the catalogue has never heard of keeps its own name', async ({ page, request }) => {
  await addOwnServer(request, { provider: 'codex', id: 'homeGrown', config: { command: 'python3', args: ['./my-own-server.py'] } });
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/settings?section=codex&tab=connectors&account=system');

  const listed = page.getByTestId('mcp-server-homeGrown');
  // Nothing was invented about it.
  await expect(listed).toContainText('homeGrown');
  // And it still has a mark of its kind rather than an empty hole.
  await expect(listed.locator('svg').first()).toBeVisible();
  await page.screenshot({ path: join(results, 'unknown-row.png') });
  await page.getByTestId('mcp-open-homeGrown').click();
  await expect(page.getByTestId('mcp-page-details')).toContainText('python3 ./my-own-server.py');
});

test('a plugin and a marketplace each carry a mark of their kind', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/settings?section=claude&tab=plugins&account=system');
  await expect(page.getByTestId('extensions-plugins')).toBeVisible();

  await page.getByTestId('marketplace-add').click();
  await page.getByTestId('marketplace-add-input').fill(process.cwd() + '/tests/fixtures/plugin-marketplace');
  await page.getByTestId('marketplace-add-submit').click();
  const market = page.getByTestId('extension-marketplaces-atelier-fixture');
  await expect(market).toBeVisible({ timeout: 60_000 });
  await expect(market.locator('svg').first()).toBeVisible();

  await page.getByTestId('plugin-browse').click();
  await page.getByTestId('plugin-catalogue-search').fill('tidy');
  await page.getByTestId('plugin-catalogue-install-tidy-notes@atelier-fixture').click();
  const plugin = page.getByTestId('extension-plugins-tidy-notes@atelier-fixture');
  await expect(plugin).toBeVisible({ timeout: 60_000 });
  await expect(plugin.locator('svg').first()).toBeVisible();
  await page.screenshot({ path: join(results, 'plugin-rows.png') });
});
