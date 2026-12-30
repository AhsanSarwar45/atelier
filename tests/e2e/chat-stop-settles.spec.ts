import { mkdirSync, readFileSync } from 'node:fs';
import { resolve } from 'node:path';

import { expect, test } from '@playwright/test';

// Run only against the disposable stack with fixture-chat-lifecycle.py as its
// ACP adapter. This exercises real transport/storage/streams; no browser mocks.
const run = process.env.WORKBENCH_E2E_RUN;
test.skip(!run || process.env.CHAT_LIFECYCLE_FIXTURE !== '1', 'requires the isolated lifecycle fixture');
test.describe.configure({ mode: 'serial', timeout: 90_000 });

for (const provider of ['codex', 'claude']) {
  test(`${provider}: Stop settles a silent provider, survives reload, and resumes immediately`, async ({ page, request }) => {
    const projectPath = resolve(run!, `project-${provider}`);
    mkdirSync(projectPath, { recursive: true });
    const existing = await (await request.get('/api/projects')).json();
    for (const project of existing.filter((p: { path: string }) => p.path === projectPath)) {
      await request.delete(`/api/projects/${project.id}`);
    }
    const created = await request.post('/api/projects', { data: { name: `Stop regression ${provider}`, path: projectPath } });
    expect(created.ok(), await created.text()).toBe(true);
    const project = await created.json();
    const command = async (data: Record<string, unknown>) => {
      const response = await request.post('/api/workbench/command', { data });
      expect(response.ok(), await response.text()).toBe(true);
      return response.json();
    };
    const session = await command({ type: 'session.start', provider, projectId: project.id, projectPath, title: 'Skip tests during release' });
    const send = (text: string) => command({ type: 'prompt.send', sessionId: session.id, text });
    const row = page.locator(`[data-testid="restore-row"][data-row-key="${session.id}"]`);
    await send('Run the claim command, then wait.');
    await page.goto(`/project?id=${project.id}&tab=chat&chat=${session.id}`);
    await expect(page.getByTestId('chat-tab')).toBeVisible({ timeout: 30_000 });
    await expect(row).toContainText('Checking the working tree');
    const providerPid = Number(readFileSync(resolve(projectPath, 'lifecycle-pids'), 'utf8').trim().split('\n').at(-1));
    const response = page.waitForResponse(r => r.url().endsWith('/api/workbench/command') && r.request().postDataJSON()?.type === 'session.stop');
    await page.getByTestId('stop-button').press('Enter');
    expect(await (await response).json()).toMatchObject({ ok: true, detached: true });
    // This provider never answers a cancel, so its process is ended: Closed.
    await expect(row).toHaveAttribute('data-state', 'dormant', { timeout: 15_000 });
    await expect(row.getByTestId('chat-state-count')).toHaveCount(0);
    await expect(page.getByTestId('stop-button')).toHaveCount(0);
    await expect.poll(() => { try { process.kill(providerPid, 0); return false; } catch { return true; } }).toBe(true);
    await page.reload();
    await expect(row).toHaveAttribute('data-state', 'dormant', { timeout: 15_000 });
    await expect(row).not.toContainText('Checking the working tree');
    await command({ type: 'session.stop', sessionId: session.id }); // idempotent without a driver
    await send('Please complete the next turn.');
    await expect(page.getByTestId('chat-tab')).toContainText('The new turn completed.');
    await expect(row).toHaveAttribute('data-state', 'idle');
    await page.waitForTimeout(400); // a late update of the finished turn's call must not revive the turn
    await expect(row).toHaveAttribute('data-state', 'idle');
    await expect(row.getByTestId('chat-state-count')).toHaveCount(0);
    await send('Run the claim command again, then wait.');
    await expect(page.getByTestId('stop-button')).toBeVisible();
    await page.getByTestId('stop-button').press('Enter');
    await expect(row).toHaveAttribute('data-state', 'dormant', { timeout: 15_000 });
    await page.reload();
    await expect(row).toHaveAttribute('data-state', 'dormant', { timeout: 15_000 });
    if (provider === 'codex') {
      await send('native-idle without a prompt response');
      await expect(row).toHaveAttribute('data-state', 'idle');
      await expect(page.getByTestId('stop-button')).toHaveCount(0);
      await send('Run another command and remain active.');
      await page.waitForTimeout(400); // the old RPC responds during this turn
      await expect(row).toHaveAttribute('data-state', 'running_tool');
      await page.getByTestId('stop-button').press('Enter');
      await expect(row).toHaveAttribute('data-state', 'dormant', { timeout: 15_000 });
    }
    await send('crash the fixture transport');
    await expect(row).toHaveAttribute('data-state', 'dormant', { timeout: 15_000 });
    await expect(row).not.toContainText('Checking the working tree');
    await expect(page.getByTestId('stop-button')).toHaveCount(0);
    await page.reload();
    await expect(row).toHaveAttribute('data-state', 'dormant', { timeout: 15_000 });
    await request.delete(`/api/projects/${project.id}`);
  });
}
