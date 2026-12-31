import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { expect, type Locator, type Page, test } from '@playwright/test';

/**
 * Settings screens on a phone: a switch, a checkbox or a button stays beside
 * its setting's words, while a select or a text box starts under the label and
 * is as wide as the words' column; a placeholder fits its field; a path field shows the end
 * of the path, which names the program; and a group's description is not
 * squeezed beside the group's buttons.
 *
 * Run: scripts/workbench-e2e.sh tests/e2e/settings-phone-layout.spec.ts
 */

const results = 'tests/results/settings-phone-layout';

test.beforeAll(() => mkdirSync(results, { recursive: true }));
test.beforeEach(async ({ page }) => page.setViewportSize({ width: 390, height: 844 }));

/**
 * Where a control is in its row: under the words or beside them, how far from
 * the row's right edge, and how it fills the column of the words, which begins
 * after the setting's icon.
 */
async function besideWords(control: Locator) {
  return control.evaluate((el) => {
    let row: Element | null = el;
    while (row && !(row.parentElement?.classList.contains('divide-y'))) row = row.parentElement;
    const column = row!.lastElementChild!;
    const words = column.firstElementChild!.getBoundingClientRect();
    const box = el.getBoundingClientRect();
    const frame = row!.getBoundingClientRect();
    return { under: box.top >= words.bottom - 1, right: frame.right - box.right, indent: box.left - words.left, share: box.width / column.getBoundingClientRect().width };
  });
}

async function open(page: Page, url: string, ready: Locator) {
  await page.goto(url);
  await expect(ready).toBeVisible({ timeout: 20_000 });
}

test('switches and checkboxes stay beside their words on a phone', async ({ page }) => {
  await open(page, '/settings?section=notifications', page.locator('[id$="-permission"]'));
  for (const id of ['[id$="-permission"]', '[id$="-worker"]', '[id$="-finished"]']) {
    const at = await besideWords(page.locator(id));
    expect(at.under, `${id} drops under its words`).toBe(false);
    expect(at.right).toBeLessThan(20);
  }
  await page.screenshot({ path: join(results, 'notifications.png') });

  await open(page, '/settings?section=limits', page.getByTestId('limit-auto-resume'));
  expect((await besideWords(page.getByTestId('limit-auto-resume'))).under).toBe(false);
  await page.screenshot({ path: join(results, 'limits.png') });

  await open(page, '/settings?section=default-agents', page.getByTestId('new-chat-auto-approve'));
  expect((await besideWords(page.getByTestId('new-chat-auto-approve'))).under).toBe(false);
  await page.screenshot({ path: join(results, 'default-agents.png') });
});

test('a select and a text box still take the full width under their words', async ({ page, request }) => {
  const repo = mkdtempSync(join(tmpdir(), 'settings-phone-layout-'));
  execFileSync('git', ['init', '-q', '-b', 'main', repo]);
  const made = await request.post('/api/projects', { data: { name: 'Phone layout project', path: repo } });
  const { id } = (await made.json()) as { id: string };
  try {
    for (const [section, field] of [
      ['task-types', page.getByRole('combobox', { name: 'Use tasks' })],
      ['project', page.getByLabel('Name', { exact: true })],
    ] as const) {
      await open(page, `/project?id=${id}&settings=${section}`, field);
      const at = await besideWords(field);
      expect(at.under).toBe(true);
      expect(at.share).toBeGreaterThan(0.95);
      expect(Math.abs(at.indent), `${section}: the control starts under its label`).toBeLessThanOrEqual(1);
    }
    // The folder is a long path; the field shows its end.
    const folder = page.locator('input.font-mono').first();
    const end = await folder.evaluate((el: HTMLInputElement) => ({ over: el.scrollWidth > el.clientWidth, shown: el.scrollLeft + el.clientWidth >= el.scrollWidth - 1 }));
    expect(end.over).toBe(true);
    expect(end.shown).toBe(true);
    await page.screenshot({ path: join(results, 'project.png') });
  } finally {
    await request.delete(`/api/projects/${id}`).catch(() => {});
    rmSync(repo, { recursive: true, force: true });
  }
});

/** The placeholder's drawn width fits inside the field. */
async function placeholderFits(field: Locator) {
  return field.evaluate((el: HTMLInputElement) => {
    const style = getComputedStyle(el, '::placeholder');
    const canvas = document.createElement('canvas').getContext('2d')!;
    canvas.font = `${style.fontWeight} ${style.fontSize} ${style.fontFamily}`;
    const own = getComputedStyle(el);
    const room = el.clientWidth - parseFloat(own.paddingLeft) - parseFloat(own.paddingRight) - (el.type === 'number' ? 16 : 0);
    return canvas.measureText(el.placeholder).width <= room;
  });
}

test('placeholders fit and path fields show the program name on a phone', async ({ page }) => {
  await open(page, '/settings?section=storage&tab=memory', page.getByTestId('memory-limit'));
  expect(await placeholderFits(page.getByTestId('memory-limit'))).toBe(true);
  await page.screenshot({ path: join(results, 'memory.png') });

  await open(page, '/settings?section=general', page.locator('[id$="-shell"]'));
  expect(await placeholderFits(page.locator('[id$="-shell"]'))).toBe(true);
  await page.screenshot({ path: join(results, 'general.png') });

  await open(page, '/settings?section=updates', page.getByTestId('tool-git'));
  // A tool's path is in its details.
  for (const details of await page.locator('[data-testid^="tool-"]').getByRole('button', { name: / details$/ }).all()) await details.click();
  await expect(page.getByLabel('git path')).toBeVisible();
  const paths = page.locator('input[aria-label$=" path"]');
  const long = await paths.evaluateAll((els) =>
    (els as HTMLInputElement[])
      .filter((el) => el.scrollWidth > el.clientWidth)
      .map((el) => ({ name: el.getAttribute('aria-label'), shown: el.scrollLeft + el.clientWidth >= el.scrollWidth - 1 })),
  );
  for (const field of long) expect(field.shown, `${field.name} hides its end`).toBe(true);
  await page.screenshot({ path: join(results, 'updates.png') });
});

test('a group description keeps the full width beside the group buttons', async ({ page }) => {
  await open(page, '/settings?section=storage&tab=cleanup', page.getByTestId('storage-rules'));
  const lines = await page.getByTestId('storage-rules').evaluate((el) => {
    const p = el.querySelector(':scope > div > p')!;
    return Math.round(p.getBoundingClientRect().height / parseFloat(getComputedStyle(p).lineHeight));
  });
  expect(lines).toBe(1);
  await page.screenshot({ path: join(results, 'storage.png') });
});
