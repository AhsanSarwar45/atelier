import { mkdirSync, readFileSync } from 'node:fs';
import { resolve } from 'node:path';

import { expect, test } from '@playwright/test';

/**
 * Stop keeps the agent's process and ends its work; Close ends the process.
 * What a chat or worker reads as is what is true now: one whose process is
 * gone is Closed, and closed workers are folded away.
 *
 * Needs the disposable stack with fixture-chat-lifecycle.py as its ACP adapter
 * (docs/chat-status.md). STOP_AND_CLOSE_SHOTS_ONLY=1 takes the pictures and
 * asserts nothing, for a build from before this rule.
 */
const run = process.env.WORKBENCH_E2E_RUN;
const shotsOnly = process.env.STOP_AND_CLOSE_SHOTS_ONLY === '1';
const SHOTS = process.env.STOP_AND_CLOSE_SHOTS ?? 'tests/results/stop-and-close';
test.skip(!run || process.env.CHAT_LIFECYCLE_FIXTURE !== '1', 'requires the isolated lifecycle fixture');

const alive = (pid: number) => {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
};

test('a stopped worker keeps its process, and one whose process is gone is folded under closed', async ({ page, request }) => {
  test.setTimeout(150_000);
  mkdirSync(SHOTS, { recursive: true });
  const folder = resolve(run!, 'project-stop-and-close');
  mkdirSync(folder, { recursive: true });
  const made = await request.post('/api/projects', { data: { name: 'Stop and close', path: folder } });
  expect(made.ok(), await made.text()).toBe(true);
  const project = (await made.json()) as { id: string };
  const command = async (data: Record<string, unknown>) => {
    const response = await request.post('/api/workbench/command', { data });
    expect(response.ok(), await response.text()).toBe(true);
    return (await response.json()) as Record<string, unknown>;
  };
  const chats: string[] = [];
  const start = async (title: string, more: Record<string, unknown>) => {
    const { id } = await command({ type: 'session.start', provider: 'claude', projectId: project.id, projectPath: folder, title, ...more });
    chats.push(id as string);
    return id as string;
  };
  try {
    const orchestrator = await start('Plan the login work', { workers: { provider: 'claude', profileId: 'system' } });
    const workers: { id: string; name: string; pid: number }[] = [];
    for (const name of ['Login form', 'Password reset', 'Session cookie', 'Sign-up page', 'Email check', 'Rate limit']) {
      const id = await start(name, { parentSessionId: orchestrator });
      await command({ type: 'prompt.send', sessionId: id, text: 'obey: run the check, then wait.' });
      const pid = Number(readFileSync(resolve(folder, 'lifecycle-pids'), 'utf8').trim().split('\n').at(-1));
      workers.push({ id, name, pid });
    }

    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`/project?id=${project.id}&tab=chat&chat=${orchestrator}`);
    const show = page.getByRole('button', { name: 'Show chat details' });
    const section = page.getByRole('region', { name: 'Workers' });
    await expect(async () => {
      if (!(await section.isVisible()) && (await show.isVisible())) await show.click();
      await expect(section).toBeVisible({ timeout: 2_000 });
    }).toPass({ timeout: 60_000 });

    const first = section.getByRole('listitem', { name: 'Login form' });
    await first.getByRole('button', { name: 'Stop worker' }).click({ timeout: 30_000 });
    await expect(first.getByText('Stopped')).toBeVisible({ timeout: 30_000 });
    if (!shotsOnly) expect(alive(workers[0].pid), 'Stop ended the process').toBe(true);

    for (const worker of workers.slice(1)) await command({ type: 'session.stop', sessionId: worker.id });
    // Their processes end by themselves, as in a crash or a restart.
    for (const worker of workers.slice(1)) if (alive(worker.pid)) process.kill(worker.pid);

    const toggle = section.getByTestId('toggle-stopped-agents');
    if (!shotsOnly) await expect(toggle).toHaveText('Show 5 closed', { timeout: 30_000 });
    else await expect(section.getByText('Stopped')).toHaveCount(6, { timeout: 30_000 });
    await page.screenshot({ path: `${SHOTS}/workers.png` });
    await section.screenshot({ path: `${SHOTS}/workers-panel.png` });
    if (shotsOnly) return;

    await toggle.click();
    await expect(section.getByText('Closed', { exact: true })).toHaveCount(5);
    await section.screenshot({ path: `${SHOTS}/workers-panel-open.png` });

    // The stopped one answers from the same process, and Close ends that.
    await command({ type: 'prompt.send', sessionId: workers[0].id, text: 'Please complete the next turn.' });
    await expect(first.getByText('Ready')).toBeVisible({ timeout: 30_000 });
    expect(alive(workers[0].pid)).toBe(true);
    await first.getByRole('button', { name: 'Close chat' }).click();
    await page.getByTestId('close-chat-confirm').click();
    await expect(toggle).toHaveText('Hide 6 closed', { timeout: 30_000 });
    await expect.poll(() => alive(workers[0].pid)).toBe(false);

    // A reload reads the same: no status is remembered.
    await page.reload();
    await expect(section.getByTestId('toggle-stopped-agents')).toHaveText('Show 6 closed', { timeout: 60_000 });
  } finally {
    for (const sessionId of chats) await request.post('/api/workbench/command', { data: { type: 'session.close', sessionId } });
    await request.delete(`/api/projects/${project.id}`);
  }
});
