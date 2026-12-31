/**
 * Clicking a queued message opens it in full with its attachments: a centred
 * dialog on a wide screen, a bottom sheet on a phone.
 *
 *   BEADS_E2E_ACP_ADAPTERS="$PWD/tests/fixtures/acp-adapters" \
 *     scripts/workbench-e2e.sh tests/e2e/a-queued-message-opens-in-full.spec.ts
 */
import { mkdirSync, rmSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

const ROOT = join(__dirname, '..', `.workbench-run-queued-message-in-full-${process.pid}`);
const SHOTS = 'tests/results/a-queued-message-opens-in-full';
/** Capture the queue only, on a build from before the dialog. */
const BEFORE = process.env.QUEUED_BEFORE === '1';

test.skip(
  !process.env.BEADS_E2E_ACP_ADAPTERS?.includes('tests/fixtures/acp-adapters'),
  'needs the scripted ACP agent; see the comment above',
);

const LONG = [
  'Please rework the **settings screen** before the release:',
  '',
  ...Array.from({ length: 30 }, (_, n) => `${n + 1}. Check row ${n + 1} at phone and desktop widths`),
  '',
  `The build path is ${'averylongunbrokenname'.repeat(12)}`,
  '',
  'The last line of the message.',
].join('\n');

let project: { id: string; path: string } | undefined;

test.beforeAll(async ({ request }) => {
  rmSync(ROOT, { recursive: true, force: true });
  mkdirSync(ROOT, { recursive: true });
  mkdirSync(SHOTS, { recursive: true });
  const created = await request.post('/api/projects', {
    data: { name: 'queued message in full fixture', path: ROOT, isTest: true },
  });
  expect(created.status(), await created.text()).toBe(201);
  project = await created.json();
});

test.afterAll(async ({ request }) => {
  if (project) await request.delete(`/api/projects/${project.id}`, { timeout: 10_000 }).catch(() => undefined);
  rmSync(ROOT, { recursive: true, force: true });
});

async function command(request: APIRequestContext, data: Record<string, unknown>) {
  const answer = await request.post('/api/workbench/command', { data });
  expect(answer.ok(), await answer.text()).toBe(true);
  return answer.json();
}

/** A working chat with a long message and its two attachments queued, and a short one after it. */
async function queue(page: Page, request: APIRequestContext): Promise<string> {
  await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
    if (route.request().method() !== 'GET') return route.continue();
    const url = new URL(route.request().url());
    url.searchParams.set('include_test', 'true');
    await route.continue({ url: url.toString() });
  });
  const { id } = await command(request, {
    type: 'session.start', projectId: project!.id, projectPath: project!.path, provider: 'claude', permissionMode: 'bypassPermissions',
  });
  await page.goto(`/project?id=${project!.id}&tab=chat&chat=${id}`);
  await page.getByTestId('chat-tab').waitFor({ timeout: 60_000 });
  await command(request, { type: 'prompt.send', sessionId: id, text: 'Please run the long command.' });
  await expect(page.getByTestId('stop-button')).toBeVisible({ timeout: 60_000 });
  // An image with something in it, drawn by the browser.
  const image = await page.evaluate(() => {
    const canvas = Object.assign(document.createElement('canvas'), { width: 800, height: 500 });
    const draw = canvas.getContext('2d')!;
    draw.fillStyle = '#24324a'; draw.fillRect(0, 0, 800, 500);
    draw.fillStyle = '#7aa2f7'; draw.fillRect(60, 60, 280, 380);
    draw.fillStyle = '#e0af68'; draw.fillRect(400, 60, 340, 170);
    return canvas.toDataURL('image/png');
  });
  const text = Buffer.from('release notes').toString('base64');
  await command(request, {
    type: 'prompt.queue', sessionId: id, text: LONG,
    images: [
      { mime: 'image/png', dataUrl: image, alt: 'settings.png' },
      { mime: 'text/plain', dataUrl: `data:text/plain;base64,${text}`, alt: 'notes.txt' },
    ],
  });
  await command(request, { type: 'prompt.queue', sessionId: id, text: 'Then run the tests.' });
  await expect(page.getByTestId('queued-message')).toHaveCount(2);
  return id;
}

for (const screen of [
  { name: 'desktop', width: 1280, height: 800, phone: false },
  { name: 'phone', width: 390, height: 844, phone: true },
]) {
  test.describe(screen.name, () => {
    test.use({ viewport: { width: screen.width, height: screen.height }, hasTouch: screen.phone, isMobile: screen.phone });

    test(`a queued message opens in full on a ${screen.name}`, async ({ page, request }) => {
      test.setTimeout(120_000);
      const id = await queue(page, request);
      const shot = (name: string) => page.screenshot({ path: `${SHOTS}/${screen.name}-${name}.png` });
      const press = (at: ReturnType<Page['locator']>) => (screen.phone ? at.tap() : at.click());
      const rows = page.getByTestId('queued-message');
      const dialog = page.getByRole('dialog', { name: 'Queued message' });
      const settled = () => dialog.evaluate((node) => Promise.all(node.getAnimations().map((animation) => animation.finished)));
      if (BEFORE) {
        await shot('before');
        await command(request, { type: 'session.stop', sessionId: id });
        return;
      }
      await shot('queue');

      await press(rows.first().getByTestId('queued-message-text'));
      await expect(dialog).toBeVisible();
      await settled();
      await shot('open');

      // Inside the window, on the bottom edge on a phone, with nothing cut off sideways.
      const box = (await dialog.boundingBox())!;
      expect(box.x).toBeGreaterThanOrEqual(0);
      expect(box.y).toBeGreaterThanOrEqual(0);
      expect(box.x + box.width).toBeLessThanOrEqual(screen.width + 0.5);
      if (screen.phone) expect(Math.round(box.y + box.height)).toBe(screen.height);
      else expect(box.y + box.height).toBeLessThan(screen.height);
      const body = dialog.getByTestId('queued-message-full');
      expect(await body.evaluate((node) => node.scrollWidth - node.clientWidth)).toBe(0);

      // The actions stay on screen while the message scrolls to its end.
      await body.evaluate((node) => { node.scrollTop = node.scrollHeight; });
      await expect(dialog.getByText('The last line of the message.')).toBeInViewport();
      for (const name of ['Delete', 'Edit', 'Send now']) {
        await expect(dialog.getByRole('button', { name, exact: true })).toBeInViewport({ ratio: 1 });
      }
      await shot('scrolled');

      // An attachment opens over the dialog, and closing it comes back here.
      await press(dialog.getByTestId('message-image-open'));
      await expect(page.getByTestId('image-viewer')).toBeVisible();
      await shot('image');
      await page.keyboard.press('Escape');
      await expect(page.getByTestId('image-viewer')).toHaveCount(0);
      await expect(dialog).toBeVisible();
      await page.keyboard.press('Escape');
      await expect(dialog).toHaveCount(0);

      if (!screen.phone) {
        // From the keyboard, with focus back on the row afterwards.
        const open = rows.nth(1).getByRole('button', { name: 'Show full message' });
        await open.focus();
        await page.keyboard.press('Enter');
        await expect(dialog).toBeVisible();
        await settled();
        await shot('short');
        await page.keyboard.press('Escape');
        await expect(open).toBeFocused();
      }

      // The row's own actions still act without opening it.
      await press(rows.nth(1).getByTestId('queued-message-drop'));
      await expect(rows).toHaveCount(1);
      await expect(dialog).toHaveCount(0);

      await press(rows.first().getByTestId('queued-message-text'));
      await press(dialog.getByRole('button', { name: 'Edit', exact: true }));
      await expect(dialog).toHaveCount(0);
      await expect(rows).toHaveCount(0);
      await expect(page.getByRole('textbox', { name: 'Message' })).toBeFocused();
      await expect(page.getByTestId('composer-image-badge')).toHaveCount(2);
      await command(request, { type: 'session.stop', sessionId: id });
    });
  });
}
