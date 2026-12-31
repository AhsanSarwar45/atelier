import { mkdirSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test } from '@playwright/test';

/**
 * The system account can be renamed from Accounts, shows its system marker in
 * brackets, survives a reload, and appears with that marker in account pickers.
 * It still cannot be deleted.
 *
 * Run: scripts/workbench-e2e.sh tests/e2e/system-account-rename.spec.ts
 */

const results = 'tests/results/system-account-rename';

test.beforeAll(() => mkdirSync(results, { recursive: true }));

test('a system account is renamed and keeps its system marker', async ({ page, request }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto('/settings?section=accounts');
  const row = page.getByTestId('account-claude-system');
  await expect(row).toBeVisible({ timeout: 20_000 });
  await expect(row).toContainText('System');
  await expect(page.getByTestId('account-remove-claude-system')).toHaveCount(0);

  try {
    await page.getByTestId('account-rename-claude-system').click();
    const input = page.getByTestId('account-rename-input-claude-system');
    await expect(input).toHaveValue('System');
    await input.fill('Work');
    await page.keyboard.press('Enter');
    await expect(row).toContainText('Work (System)');
    await expect(row).not.toContainText('Work (System) (System)');
    await page.screenshot({ path: join(results, 'renamed-system.png') });

    await page.reload();
    await expect(page.getByTestId('account-claude-system')).toContainText('Work (System)');

    const listed = await request.post('/api/workbench/command', {
      data: { type: 'profiles.list', provider: 'claude' },
    });
    expect(listed.ok(), await listed.text()).toBeTruthy();
    const { profiles } = (await listed.json()) as { profiles: { id: string; name: string; system: boolean }[] };
    expect(profiles.find((one) => one.id === 'system')).toMatchObject({ name: 'Work', system: true });

    // A renamed system account is still not removable.
    await expect(page.getByTestId('account-remove-claude-system')).toHaveCount(0);

    await page.goto('/settings?section=claude');
    await page.getByTestId('account-picker-claude').click();
    await expect(page.getByRole('option', { name: /Work \(System\)/ })).toBeVisible();
    await page.keyboard.press('Escape');
  } finally {
    await request.post('/api/workbench/command', {
      data: { type: 'profile.rename', provider: 'claude', profileId: 'system', name: 'System' },
    });
  }
});
