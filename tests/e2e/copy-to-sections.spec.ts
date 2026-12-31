import { existsSync, mkdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type APIRequestContext } from '@playwright/test';

/**
 * Copy to… copies the sections that were ticked, and only those (bw-6ecp.5).
 *
 * It used to copy whichever settings page happened to be open, with no list of
 * what would move and no way to move the account's plugins. Now the sheet lists
 * every section with a checkbox, and an unticked section is not touched in the
 * target. Connectors are not a section: one is already on any number of accounts.
 *
 * Run: scripts/workbench-e2e.sh tests/e2e/copy-to-sections.spec.ts
 */

const results = 'tests/results/copy-to-sections';

test.describe.configure({ mode: 'serial' });

test.beforeAll(() => {
  mkdirSync(results, { recursive: true });
});

const command = async (request: APIRequestContext, data: Record<string, unknown>) => {
  const r = await request.post('/api/workbench/command', { data });
  expect(r.ok(), await r.text()).toBeTruthy();
  return r.json() as Promise<Record<string, unknown>>;
};

const account = (provider: string, id: string) => join(process.env.ATELIER_DATA_DIR!, 'profiles', provider, id);
const text = (file: string) => (existsSync(file) ? readFileSync(file, 'utf8') : '');

test('a Claude account gives another its defaults, and leaves the rest alone', async ({ page, request }) => {
  // A name no other case uses: every case runs against one instance, and the
  // server refuses a second account of the same provider and name (bw-6ecp.18).
  const { profile } = (await command(request, { type: 'profile.create', provider: 'claude', name: 'Target' })) as { profile: { id: string } };
  const id = profile.id;

  // Something of the target's own, in a section that will NOT be ticked.
  await command(request, {
    type: 'provider-settings.write',
    provider: 'claude',
    scope: 'account',
    profileId: id,
    layer: 'user',
    patch: { 'permissions.defaultMode': 'plan' },
  });

  // Something to copy.
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/settings?section=claude&account=system');
  await page.locator('[id$="-setting-claude-effortLevel"]').click();
  await page.getByRole('option', { name: /^Medium/ }).click();
  await expect(page.locator('[id$="-setting-claude-effortLevel"]')).toContainText('Medium');

  // Every section is on the sheet, each with a box of its own.
  await page.getByTestId('copy-to-accounts-claude').click();
  const sheet = page.getByTestId('copy-to-accounts-dialog');
  await expect(sheet).toBeVisible();
  for (const section of ['defaults', 'permissions', 'plugins']) {
    await expect(page.getByTestId(`copy-section-${section}`)).toBeVisible();
  }
  await expect(page.getByTestId('copy-to-sections')).not.toContainText('Connectors');
  // The page being looked at starts ticked; the others do not.
  await expect(page.getByTestId('copy-section-defaults')).toBeChecked();
  await expect(page.getByTestId('copy-section-permissions')).not.toBeChecked();

  await page.getByTestId(`copy-to-${id}`).click();
  await page.screenshot({ path: join(results, 'claude-sections.png') });
  await page.getByTestId('copy-to-accounts-confirm').click();
  await expect(sheet).toHaveCount(0);

  const settings = () => {
    try {
      return JSON.parse(readFileSync(join(account('claude', id), 'settings.json'), 'utf8')) as Record<string, unknown>;
    } catch {
      return {};
    }
  };
  // The ticked page arrived…
  await expect.poll(() => settings().effortLevel).toBe('medium');
  // …and the unticked one was not touched, neither copied nor cleared.
  expect((settings().permissions as Record<string, unknown>).defaultMode).toBe('plan');
});

test('a Codex account is offered the same sheet, plugins included', async ({ page, request }) => {
  const { profile } = (await command(request, { type: 'profile.create', provider: 'codex', name: 'Target' })) as { profile: { id: string } };
  const id = profile.id;

  // Something to copy.
  await command(request, { type: 'provider-settings.write', provider: 'codex', scope: 'account', profileId: 'system', layer: 'user', patch: { sandbox_mode: 'read-only' } });

  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/settings?section=codex&tab=permissions&account=system');
  await page.getByTestId('copy-to-accounts-codex').click();
  // A Codex account has plugins too (bw-anxb.3), so they are offered.
  await expect(page.getByTestId('copy-section-plugins')).toBeVisible();
  // The section already ticked is the tab the sheet was opened from.
  await expect(page.getByTestId('copy-section-permissions')).toBeChecked();
  await expect(page.getByTestId('copy-section-defaults')).not.toBeChecked();

  await page.getByTestId(`copy-to-${id}`).click();
  await page.screenshot({ path: join(results, 'codex-sections.png') });
  await page.getByTestId('copy-to-accounts-confirm').click();
  await expect(page.getByTestId('copy-to-accounts-dialog')).toHaveCount(0);

  await expect.poll(() => text(join(account('codex', id), 'config.toml'))).toContain('sandbox_mode = "read-only"');
});
