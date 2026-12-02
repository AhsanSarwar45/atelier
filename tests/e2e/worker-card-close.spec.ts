import { mkdirSync, mkdtempSync, realpathSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { expect, test, type APIRequestContext } from '@playwright/test';

/**
 * A worker is a chat like any other: its card closes it as the chat list
 * does, and only a closed (asleep) worker goes behind the fold. A stopped
 * worker still holds its process, so it stays with the loaded ones.
 *
 * Run: scripts/workbench-e2e.sh tests/e2e/worker-card-close.spec.ts
 */

const SHOTS = 'tests/results/worker-card-close';

async function command(request: APIRequestContext, data: Record<string, unknown>): Promise<Record<string, unknown>> {
  const response = await request.post('/api/workbench/command', { data });
  expect(response.ok(), await response.text()).toBe(true);
  return (await response.json()) as Record<string, unknown>;
}

test('a worker card closes its chat, and the closed worker goes under Show 1 asleep', async ({ page, request }) => {
  test.setTimeout(180_000);
  mkdirSync(SHOTS, { recursive: true });
  const folder = realpathSync(mkdtempSync(join(tmpdir(), 'atelier-worker-close-')));
  const made = await request.post('/api/projects', { data: { name: 'Worker close', path: folder, isTest: true } });
  expect(made.status(), await made.text()).toBe(201);
  const project = (await made.json()) as { id: string };
  const started: string[] = [];
  try {
    await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
      if (route.request().method() !== 'GET') return route.continue();
      const url = new URL(route.request().url());
      url.searchParams.set('include_test', 'true');
      await route.continue({ url: url.toString() });
    });
    const orchestrator = await command(request, {
      type: 'session.start', provider: 'claude', projectId: project.id, projectPath: folder,
      title: 'Plan the login work', workers: { provider: 'claude', profileId: 'system' },
    });
    started.push(orchestrator.id as string);
    const worker = await command(request, {
      type: 'session.start', provider: 'claude', projectId: project.id, projectPath: folder,
      title: 'Login form', parentSessionId: orchestrator.id,
    });
    started.push(worker.id as string);

    await page.goto(`/project?id=${project.id}&tab=chat&chat=${orchestrator.id}`);
    const show = page.getByRole('button', { name: 'Show chat details' });
    const section = page.getByRole('region', { name: 'Workers' });
    await expect(async () => {
      if (!(await section.isVisible()) && (await show.isVisible())) await show.click();
      await expect(section).toBeVisible({ timeout: 2_000 });
    }).toPass({ timeout: 60_000 });

    const card = section.getByRole('listitem', { name: 'Login form' });
    const close = card.getByRole('button', { name: 'Close chat' });
    await expect(close).toBeVisible({ timeout: 60_000 });
    await expect(section.getByTestId('toggle-stopped-agents')).toHaveCount(0);
    await section.screenshot({ path: `${SHOTS}/loaded.png` });

    await close.click();
    await page.getByTestId('close-chat-confirm').click();

    const toggle = section.getByTestId('toggle-stopped-agents');
    await expect(toggle).toHaveText('Show 1 asleep', { timeout: 30_000 });
    await toggle.click();
    await expect(card.getByText('Asleep')).toBeVisible();
    await expect(card.getByRole('button', { name: 'Close chat' })).toHaveCount(0);
    await section.screenshot({ path: `${SHOTS}/closed.png` });
  } finally {
    for (const sessionId of started) await request.post('/api/workbench/command', { data: { type: 'session.close', sessionId } });
    await request.delete(`/api/projects/${project.id}`);
    rmSync(folder, { recursive: true, force: true });
  }
});
