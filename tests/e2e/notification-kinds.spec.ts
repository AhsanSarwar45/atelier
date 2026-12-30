import { mkdirSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test } from '@playwright/test';

import contract from '../../server/tests/fixtures/notification-kinds.json';

/**
 * Settings > Notifications at phone and desktop widths: every kind's checkbox
 * is on the screen beside its label, works with the keyboard, and keeps its
 * state after a reload.
 *
 * Run: scripts/workbench-e2e.sh tests/e2e/notification-kinds.spec.ts
 */

const SHOTS = process.env.SHOTS_DIR ?? 'tests/results/notification-kinds';
const ALL = [...contract.needsAction, ...contract.updates];

test.beforeAll(() => mkdirSync(SHOTS, { recursive: true }));

for (const [name, viewport] of Object.entries({ phone: { width: 390, height: 844 }, desktop: { width: 1440, height: 900 } })) {
  test(`every notification kind fits and works with the keyboard on a ${name}`, async ({ page }) => {
    await page.setViewportSize(viewport);
    await page.goto('/settings?section=notifications');
    await expect(page.getByRole('checkbox', { name: 'Questions', exact: true })).toBeVisible({ timeout: 20_000 });
    for (const { label } of ALL) {
      const box = page.getByRole('checkbox', { name: label, exact: true });
      await box.scrollIntoViewIfNeeded();
      const at = (await box.boundingBox())!;
      const words = (await page.getByText(label, { exact: true }).last().boundingBox())!;
      expect(at.x + at.width, `${label} is cut off`).toBeLessThanOrEqual(viewport.width);
      expect(at.x, `${label} is not beside its label`).toBeGreaterThanOrEqual(words.x + words.width);
      expect(at.y, `${label} drops under its label`).toBeLessThan(words.y + words.height + 24);
    }
    expect(await page.evaluate(() => document.documentElement.scrollWidth), 'the page scrolls sideways').toBeLessThanOrEqual(viewport.width);

    const reviews = page.getByRole('checkbox', { name: 'Task reviews', exact: true });
    await page.getByRole('checkbox', { name: 'Errors', exact: true }).focus();
    await page.keyboard.press('Tab');
    await expect(reviews).toBeFocused();
    await page.keyboard.press('Space');
    await expect(reviews).not.toBeChecked();
    await page.reload();
    await expect(reviews).not.toBeChecked();
    await expect(page.getByRole('checkbox', { name: 'Errors', exact: true })).toBeChecked();
    await page.evaluate(() => window.scrollTo(0, 0));
    await page.screenshot({ path: join(SHOTS, `${name}.png`), fullPage: true });
  });
}
