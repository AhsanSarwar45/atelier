import { mkdirSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type Page } from '@playwright/test';

/**
 * An MCP server that Atelier has no service for is found by a search in the Add
 * connector sheet, and its form is filled in (bw-6ecp.6).
 *
 * Adding one used to mean knowing the package name and the flags it wants. The
 * search finds it by name below Atelier's own services, and choosing it fills
 * the form for a custom server.
 *
 * The answer comes from the bundled set, which is compiled into the binary and
 * is the same on every machine, and from the official registry, whose answer
 * this machine cannot promise. What is asserted holds with and without it: the
 * servers chosen here are of the bundled set, and no published one has their name.
 *
 * Run: scripts/workbench-e2e.sh tests/e2e/mcp-catalogue.spec.ts
 */

const results = 'tests/results/mcp-catalogue';

test.describe.configure({ mode: 'serial' });

test.beforeAll(() => {
  mkdirSync(results, { recursive: true });
});

/** Types a search in the Add connector sheet, and waits for the answer to it. */
async function search(page: Page, wanted: string) {
  await page.getByTestId('connector-search').fill(wanted);
  const more = page.getByTestId('connector-more');
  await expect(more).toHaveAttribute('aria-busy', 'false', { timeout: 30_000 });
  return more;
}

test('typing finds a server by name, and choosing it fills in the form', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/settings?section=connectors');
  await page.getByTestId('connector-add-button').click();
  // Before a search there are Atelier's own services alone.
  await expect(page.getByTestId('connector-services').getByRole('listitem').first()).toBeVisible();
  await expect(page.getByTestId('connector-more')).toHaveCount(0);

  const more = await search(page, 'duckduckgo');
  await expect(more.getByRole('listitem').first()).toContainText(/duckduckgo/i);
  await page.screenshot({ path: join(results, 'searched.png') });

  // Nothing is published under this, from either source.
  await expect(await search(page, 'zzzqqqnotathing')).toContainText('No matches');

  // One of the bundled set: the form has the command that starts it.
  await search(page, 'inspektor gadget');
  await page.getByTestId('connector-more-inspektor-gadget').click();
  await expect(page.getByTestId('connector-custom-name')).toHaveValue('Inspektor Gadget');
  await expect(page.getByTestId('connector-custom-command')).toHaveValue('docker');
  await expect(page.getByTestId('connector-custom-args')).toHaveValue('run -i --rm mcp/inspektor-gadget');
  await expect(page.getByTestId('connector-submit')).toBeEnabled();
});

test('a server that cannot start without a key asks for it before it is added', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/settings?section=connectors');
  await page.getByTestId('connector-add-button').click();
  await search(page, 'iaptic');
  await page.getByTestId('connector-more-iaptic').click();

  // The form names the key, and Connect waits for it.
  await expect(page.getByTestId('connector-env-name-0')).toHaveValue('IAPTIC_API_KEY');
  await expect(page.getByTestId('connector-submit')).toBeDisabled();
  await page.screenshot({ path: join(results, 'needs.png') });
  await page.getByTestId('connector-env-value-0').fill('a-test-key');
  await expect(page.getByTestId('connector-submit')).toBeEnabled();
});

test('on a phone what a search finds is in a sheet on the bottom edge', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto('/settings?section=connectors');
  await page.getByTestId('connector-add-button').click();

  const sheet = page.getByTestId('connector-add');
  await expect(await search(page, 'duckduckgo')).toContainText(/duckduckgo/i);
  await expect
    .poll(async () => {
      const box = await sheet.boundingBox();
      return box ? Math.round(box.y + box.height) : -1;
    })
    .toBe(844);
  const box = (await sheet.boundingBox())!;
  expect(box.x).toBe(0);
  expect(box.width).toBe(390);
  await page.screenshot({ path: join(results, 'phone.png') });
});
