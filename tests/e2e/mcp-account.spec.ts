import { existsSync, mkdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test } from '@playwright/test';

import { addOwnServer, localServer } from './fixture-own-server';

/**
 * A server in an account's own settings belongs to that account, and an import
 * makes it a connector that another account can have too (bw-6ecp.2).
 *
 * Each account keeps its own servers — the system account in the directory the
 * server booted with, every other in its own profile directory — and a chat is
 * launched pointed at that account's directory, so the agent loads that
 * account's servers and no others. The Connectors tab lists them under "Only on
 * this account". Imported, one is a connector: every account lists it, with a
 * switch of its own, and no account's file changes.
 *
 * Run: scripts/workbench-e2e.sh tests/e2e/mcp-account.spec.ts
 */

const results = 'tests/results/mcp-account';
const claudeDir = process.env.CLAUDE_CONFIG_DIR!;
const dataDir = process.env.ATELIER_DATA_DIR!;
// The name is this case's own: every case runs against one instance (bw-6ecp.17).
const PROBE = 'elsewhereProbe';

test.beforeAll(() => {
  mkdirSync(results, { recursive: true });
});

/** The names of the servers in one account's own file — the file a chat on it is pointed at. */
const servers = (file: string): string[] => (existsSync(file) ? Object.keys(JSON.parse(readFileSync(file, 'utf8')).mcpServers ?? {}) : []);

test('a server on one account is on no other, until it is imported and switched on there', async ({ page, request }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  // A second Claude account, made without the sign-in that follows adding one on screen.
  // A name no other case uses: the server refuses a second account of the same
  // provider and name (bw-6ecp.18).
  const made = await request.post('/api/workbench/command', { data: { type: 'profile.create', provider: 'claude', name: 'Elsewhere' } });
  expect(made.ok(), await made.text()).toBeTruthy();
  const id = ((await made.json()) as { profile: { id: string } }).profile.id;
  const systemFile = join(claudeDir, '.claude.json');
  const otherFile = join(dataDir, 'profiles', 'claude', id, '.claude.json');

  // The System account has it. A `claude` the app ran to list sessions writes
  // .claude.json back from its own memory when it exits, dropping a server
  // added meanwhile; add it again.
  await page.goto('/settings?section=claude&tab=connectors');
  await expect
    .poll(
      async () => {
        if (!servers(systemFile).includes(PROBE)) await addOwnServer(request, { provider: 'claude', id: PROBE, config: localServer(PROBE) });
        await page.reload();
        await expect(page.getByTestId('account-connectors')).toBeVisible();
        return servers(systemFile).includes(PROBE);
      },
      { timeout: 30_000 },
    )
    .toBe(true);
  await expect(page.getByText('Only on this account')).toBeVisible();
  await expect(page.getByTestId(`mcp-server-${PROBE}`)).toBeVisible();
  await page.screenshot({ path: join(results, 'desktop-only-on-this-account.png') });

  // The other account does not, neither on its tab nor in its file.
  await page.goto(`/settings?section=claude&tab=connectors&account=${id}`);
  const connectors = page.getByTestId('account-connectors');
  await expect(connectors).toBeVisible();
  await expect(page.getByText('Loading…')).toHaveCount(0);
  await expect(page.getByText(PROBE)).toHaveCount(0);
  expect(servers(otherFile)).not.toContain(PROBE);

  // Imported from its row, it is a connector of the account that had it…
  await page.goto('/settings?section=claude&tab=connectors');
  await page.getByTestId(`mcp-import-${PROBE}`).click();
  const onAccount = connectors.getByRole('switch', { name: new RegExp(PROBE) });
  await expect(onAccount).toBeChecked({ timeout: 30_000 });

  // …which the other account lists, off, and one click puts there.
  await page.goto(`/settings?section=claude&tab=connectors&account=${id}`);
  await expect(onAccount).not.toBeChecked();
  await onAccount.click();
  await expect(onAccount).toBeChecked();
  await page.screenshot({ path: join(results, 'desktop-on-the-other-account.png') });
  await page.reload();
  await expect(onAccount).toBeChecked();

  // The connector is Atelier's: neither account's own file changed.
  expect(servers(systemFile)).toContain(PROBE);
  expect(servers(otherFile)).not.toContain(PROBE);
});
