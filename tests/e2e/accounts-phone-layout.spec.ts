import { mkdirSync } from 'node:fs';
import { join } from 'node:path';

import { expect, type Locator, test } from '@playwright/test';

/**
 * The Accounts settings page on a phone keeps each account readable: the full
 * name and standing line have the width of the row, and the controls stay
 * inside it. Desktop keeps its compact row.
 *
 * Run: scripts/workbench-e2e.sh tests/e2e/accounts-phone-layout.spec.ts
 */

const results = 'tests/results/accounts-phone-layout';
const PHONE = { width: 390, height: 844 };
const DESKTOP = { width: 1280, height: 800 };

test.beforeAll(() => mkdirSync(results, { recursive: true }));

async function shape(row: Locator) {
  return row.evaluate((el) => {
    const rect = el.getBoundingClientRect();
    const standing = el.querySelector('[data-testid^="account-standing-"]') as HTMLElement | null;
    const standingBox = standing?.getBoundingClientRect();
    const pieces = [...el.querySelectorAll('span, p')]
      .filter((node) => node.textContent?.trim() && node.getBoundingClientRect().width > 0)
      .map((node) => {
        const box = node.getBoundingClientRect();
        return {
          text: (node.textContent ?? '').trim().slice(0, 80),
          left: box.left,
          right: box.right,
          scrollWidth: node.scrollWidth,
          clientWidth: node.clientWidth,
          textOverflow: getComputedStyle(node).textOverflow,
        };
      });
    return {
      rect: { left: rect.left, right: rect.right, width: rect.width },
      standing: standing && standingBox
        ? {
            width: standingBox.width,
            height: standingBox.height,
            scrollWidth: standing.scrollWidth,
            clientWidth: standing.clientWidth,
          }
        : null,
      pieces,
    };
  });
}

async function expectReadable(row: Locator) {
  const at = await shape(row);
  expect(at.standing, 'the standing line is drawn').not.toBeNull();
  expect(at.standing!.width, 'the standing line has most of the row').toBeGreaterThan(at.rect.width * 0.55);
  expect(at.standing!.scrollWidth, 'the standing line is not cut off').toBeLessThanOrEqual(at.standing!.clientWidth + 1);
  for (const piece of at.pieces) {
    expect(piece.left, `${piece.text} stays inside the row`).toBeGreaterThanOrEqual(at.rect.left - 1);
    expect(piece.right, `${piece.text} stays inside the row`).toBeLessThanOrEqual(at.rect.right + 1);
    expect(piece.scrollWidth, `${piece.text} is not cut off`).toBeLessThanOrEqual(piece.clientWidth + 1);
    expect(piece.textOverflow, `${piece.text} has no ellipsis over it`).not.toBe('ellipsis');
  }
}

test('phone account rows give the name and standing line the full width', async ({ page, request }) => {
  const made = await request.post('/api/workbench/command', {
    data: { type: 'profile.create', provider: 'claude', name: 'Personal account for work' },
  });
  expect(made.ok(), await made.text()).toBeTruthy();
  const { profile } = (await made.json()) as { profile: { id: string } };

  await page.setViewportSize(PHONE);
  await page.goto('/settings?section=accounts');
  await expect(page.getByTestId('accounts-claude')).toBeVisible({ timeout: 20_000 });
  await expect(page.getByTestId('account-claude-system')).toBeVisible();
  await expect(page.getByTestId(`account-claude-${profile.id}`)).toBeVisible();

  for (const id of ['system', profile.id]) {
    const row = page.getByTestId(`account-claude-${id}`);
    await expect.poll(async () => (await shape(row)).standing?.width ?? 0, { message: 'the phone layout is drawn' }).toBeGreaterThan(100);
    await expectReadable(row);
  }
  expect(await page.evaluate(() => document.documentElement.scrollWidth), 'nothing is wider than the phone').toBeLessThanOrEqual(PHONE.width);
  await page.screenshot({ path: join(results, 'phone-accounts.png') });

  await page.setViewportSize(DESKTOP);
  await expect
    .poll(async () => (await shape(page.getByTestId('account-claude-system'))).rect.width, { message: 'the desktop layout is drawn' })
    .toBeGreaterThan(600);
  await expectReadable(page.getByTestId('account-claude-system'));
  await expectReadable(page.getByTestId(`account-claude-${profile.id}`));
  await page.screenshot({ path: join(results, 'desktop-accounts.png') });
});

test('a long account name wraps without breaking the row', async ({ page, request }) => {
  const name = 'A very long account name for the phone layout check';
  const made = await request.post('/api/workbench/command', {
    data: { type: 'profile.create', provider: 'claude', name },
  });
  expect(made.ok(), await made.text()).toBeTruthy();
  const { profile } = (await made.json()) as { profile: { id: string } };

  await page.setViewportSize(PHONE);
  await page.goto('/settings?section=accounts');
  const row = page.getByTestId(`account-claude-${profile.id}`);
  await expect(row).toBeVisible({ timeout: 20_000 });
  const written = row.getByText(name, { exact: true });
  await expect(written).toBeVisible();
  const text = await written.evaluate((el) => ({
    scrollWidth: el.scrollWidth,
    clientWidth: el.clientWidth,
    textOverflow: getComputedStyle(el).textOverflow,
  }));
  expect(text.scrollWidth, 'the long name is not cut off').toBeLessThanOrEqual(text.clientWidth + 1);
  expect(text.textOverflow, 'the long name has no ellipsis over it').not.toBe('ellipsis');
  expect(await row.evaluate((el) => el.scrollWidth <= el.clientWidth + 1), 'the row does not overflow').toBe(true);
  expect(await page.evaluate(() => document.documentElement.scrollWidth), 'nothing is wider than the phone').toBeLessThanOrEqual(PHONE.width);
  await page.screenshot({ path: join(results, 'phone-long-name.png') });
});
