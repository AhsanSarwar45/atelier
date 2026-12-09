/**
 * Edit on a queued message puts the whole message back in the message input,
 * attachments included.
 *
 * Edit used to put back only the words. The message left the queue, so its
 * images and files were gone for good.
 *
 *   BEADS_E2E_ACP_ADAPTERS="$PWD/tests/fixtures/acp-adapters" \
 *     scripts/workbench-e2e.sh tests/e2e/a-queued-message-keeps-its-attachments-when-edited.spec.ts
 */
import { mkdirSync, rmSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test } from '@playwright/test';

type Project = { id: string; path: string };

const ROOT = join(__dirname, '..', '.workbench-run-queued-edit-attachments');
const SHOTS = 'tests/results/a-queued-message-keeps-its-attachments-when-edited';
// A 1x1 PNG.
const PNG = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==',
  'base64',
);

test.skip(
  !process.env.BEADS_E2E_ACP_ADAPTERS?.includes('tests/fixtures/acp-adapters'),
  'needs the scripted ACP agent; see the comment above',
);

let project: Project | undefined;

test.beforeAll(async ({ request }) => {
  rmSync(ROOT, { recursive: true, force: true });
  mkdirSync(ROOT, { recursive: true });
  const made = await request.post('/api/projects', {
    data: { name: 'queued edit attachments fixture', path: ROOT, isTest: true },
  });
  expect(made.status(), await made.text()).toBe(201);
  project = (await made.json()) as Project;
});

test.afterAll(async ({ request }) => {
  if (project) await request.delete(`/api/projects/${project.id}`, { timeout: 10_000 }).catch(() => undefined);
  rmSync(ROOT, { recursive: true, force: true });
});

test('a queued message comes back to be edited with its attachment', async ({ page, request }) => {
  test.setTimeout(180_000);
  mkdirSync(SHOTS, { recursive: true });
  await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
    if (route.request().method() !== 'GET') return route.continue();
    const url = new URL(route.request().url());
    url.searchParams.set('include_test', 'true');
    await route.continue({ url: url.toString() });
  });

  const started = await request.post('/api/workbench/command', {
    data: { type: 'session.start', projectId: project!.id, projectPath: project!.path, provider: 'claude', permissionMode: 'bypassPermissions' },
  });
  expect(started.ok(), await started.text()).toBe(true);
  const sessionId = ((await started.json()) as { id: string }).id;

  await page.setViewportSize({ width: 1100, height: 760 });
  await page.goto(`/project?id=${project!.id}&tab=chat&chat=${sessionId}`);
  await page.getByTestId('chat-tab').waitFor({ timeout: 120_000 });
  const sent = await request.post('/api/workbench/command', {
    data: { type: 'prompt.send', sessionId, text: 'Please run the long command.' },
  });
  expect(sent.ok(), await sent.text()).toBe(true);
  await expect(page.getByTestId('stop-button')).toBeVisible({ timeout: 60_000 });

  const composer = page.getByTestId('composer');
  await composer.fill('Look at this please');
  await page.getByTestId('image-input').setInputFiles({ name: 'shot.png', mimeType: 'image/png', buffer: PNG });
  await expect(page.getByTestId('composer-image-badge')).toHaveCount(1);
  await composer.press('Enter');

  const waiting = page.getByTestId('queued-message');
  await expect(waiting).toHaveCount(1);
  await expect(waiting).toContainText('1 attachment');
  await expect(page.getByTestId('composer-image-badge')).toHaveCount(0);

  await waiting.getByTestId('queued-message-edit').click();
  await expect(waiting).toHaveCount(0);
  await expect(composer).toContainText('Look at');
  await page.waitForTimeout(500);
  await page.screenshot({ path: `${SHOTS}/after-edit.png` });
  await expect(page.getByTestId('composer-image-badge')).toHaveCount(1);

  // Queued again, it carries the attachment again.
  await composer.press('Enter');
  await expect(waiting).toHaveCount(1);
  await expect(waiting).toContainText('1 attachment');
});
