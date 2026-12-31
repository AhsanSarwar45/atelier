import { mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type Page } from '@playwright/test';

/**
 * A file opened on a phone can be downloaded to it, and nothing on the screen
 * starts a program on the server's computer instead.
 *
 * The phone is told apart by the address a proxy forwards. The page is opened at
 * 127.0.0.2 because a page at localhost is always on the server's computer.
 *
 * Run: BEADS_WEB_HOST=127.0.0.2 scripts/workbench-e2e.sh tests/e2e/a-file-downloads-on-a-phone.spec.ts
 */
const WAIT = 60_000;
const SHOTS = `tests/results/file-download-phone/${process.env.FILE_DOWNLOAD_STAGE ?? 'now'}`;
const BYTES = Buffer.from([0x50, 0x4b, 3, 4, 0, 255, 128, 13, 10, 0]);
const LONG = `${'a-very-long-file-name-'.repeat(6)}release.apk`;

async function openFile(page: Page, name: string, run: (file: string) => Promise<void>, { bytes = BYTES, shown = 'file-viewer-binary' } = {}) {
  const root = join(process.cwd(), 'tests', `.workbench-run-phone-download-${test.info().workerIndex}`);
  const file = join(root, 'Downloads', name);
  mkdirSync(join(root, 'Downloads'), { recursive: true });
  mkdirSync(SHOTS, { recursive: true });
  writeFileSync(file, bytes);
  const made = await page.request.post('/api/projects', { data: { name: 'Phone download', path: root, isTest: true } });
  expect(made.status(), await made.text()).toBe(201);
  const { id } = (await made.json()) as { id: string };
  await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
    const url = new URL(route.request().url());
    url.searchParams.set('include_test', 'true');
    await route.continue({ url: url.toString() });
  });
  try {
    await page.goto(`/project?id=${id}&tab=files&file=${encodeURIComponent(file)}`);
    await expect(page.getByTestId(shown)).toBeVisible({ timeout: WAIT });
    await run(file);
  } finally {
    await page.request.delete(`/api/projects/${id}`);
    rmSync(root, { recursive: true, force: true });
  }
}

async function insideTheScreen(page: Page) {
  const width = page.viewportSize()!.width;
  const buttons = page.getByRole('button', { name: 'Download', exact: true });
  await expect(buttons, 'the Download buttons are missing').toHaveCount(2, { timeout: 5_000 });
  for (const button of await buttons.all()) {
    const box = (await button.boundingBox())!;
    expect(box.x).toBeGreaterThanOrEqual(0);
    expect(box.x + box.width, 'a Download button is cut off').toBeLessThanOrEqual(width);
  }
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width);
}

test.describe('on a phone', () => {
  test.use({
    viewport: { width: 390, height: 844 }, deviceScaleFactor: 2, hasTouch: true, isMobile: true,
    extraHTTPHeaders: { 'x-forwarded-for': '192.0.2.10' },
  });

  test('a binary file downloads with its own bytes', async ({ page }) => {
    await openFile(page, 'room-panel.apk', async (file) => {
      await page.screenshot({ path: `${SHOTS}/phone.png` });
      await insideTheScreen(page);
      const crumb = page.getByTestId('file-viewer-breadcrumb');
      const [path, name] = [await crumb.boundingBox(), await crumb.getByText('room-panel.apk', { exact: true }).boundingBox()];
      expect(name!.width, 'the file name is shortened').toBeGreaterThan(80);
      expect(name!.x + name!.width, 'the file name is cut off').toBeLessThanOrEqual(path!.x + path!.width + 1);
      await expect(page.getByTestId('file-viewer-open-editor')).toHaveCount(0);
      await expect(page.getByTestId('file-viewer-reveal')).toHaveCount(0);
      const pending = page.waitForEvent('download');
      await page.getByTestId('file-viewer-binary').getByRole('button', { name: 'Download' }).tap();
      const saved = await pending;
      expect(saved.suggestedFilename()).toBe('room-panel.apk');
      expect(readFileSync((await saved.path())!)).toEqual(readFileSync(file));
    });
  });

  test('a long file name leaves Download on the screen', async ({ page }) => {
    await openFile(page, LONG, async () => {
      await page.screenshot({ path: `${SHOTS}/phone-long-name.png` });
      await insideTheScreen(page);
    });
  });

  test('an image has Download in its header', async ({ page }) => {
    const bytes = readFileSync(join(__dirname, '..', '..', 'public', 'icon-192.png'));
    await openFile(page, 'photo.png', async () => {
      await page.screenshot({ path: `${SHOTS}/phone-image.png` });
      const pending = page.waitForEvent('download');
      await page.getByTestId('file-viewer-download').tap();
      expect(readFileSync((await (await pending).path())!)).toEqual(bytes);
      await expect(page.getByTestId('file-viewer-reveal')).toHaveCount(0);
    }, { bytes, shown: 'file-preview-image' });
  });
});

test('the server computer keeps its own actions beside Download', async ({ page }) => {
  await openFile(page, 'room-panel.apk', async () => {
    await page.screenshot({ path: `${SHOTS}/desktop.png` });
    await insideTheScreen(page);
    await expect(page.getByTestId('file-viewer-open-editor')).toBeVisible();
    await expect(page.getByTestId('file-viewer-reveal')).toBeVisible();
  });
});
