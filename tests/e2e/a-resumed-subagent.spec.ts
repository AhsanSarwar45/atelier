/**
 * A subagent the main agent restarts with `SendMessage` is visible again.
 *
 * Before: its first run finished, the main agent messaged it, and all the
 * chat showed was "Messaged ad9933d27173998ba"; its second run never reached
 * the screen (2026-12-04). The scripted adapter plays the patched claude-acp:
 * the subagent is announced again marked `atelier.dev/resumed`.
 *
 *   BEADS_E2E_ACP_ADAPTERS="$PWD/tests/fixtures/acp-adapters" \
 *     scripts/workbench-e2e.sh tests/e2e/a-resumed-subagent.spec.ts
 */
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test } from '@playwright/test';

type Project = { id: string; path: string };

const ROOT = join(__dirname, '..', '.workbench-run-resumed-subagent');
const SHOTS = 'tests/results/a-resumed-subagent';
const AGENT = 'ad9933d27173998ba';

test.skip(
  !process.env.BEADS_E2E_ACP_ADAPTERS?.includes('tests/fixtures/acp-adapters'),
  'needs the scripted ACP agent; see the comment above',
);

let project: Project | undefined;

test.beforeAll(async ({ request }) => {
  rmSync(ROOT, { recursive: true, force: true });
  mkdirSync(ROOT, { recursive: true });
  const made = await request.post('/api/projects', { data: { name: 'resumed subagent', path: ROOT, isTest: true } });
  expect(made.status(), await made.text()).toBe(201);
  project = (await made.json()) as Project;
});

test.afterAll(async ({ request }) => {
  if (project) await request.delete(`/api/projects/${project.id}`, { timeout: 10_000 }).catch(() => undefined);
  rmSync(ROOT, { recursive: true, force: true });
});

test.beforeEach(async ({ page }) => {
  await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
    if (route.request().method() !== 'GET') return route.continue();
    const url = new URL(route.request().url());
    url.searchParams.set('include_test', 'true');
    await route.continue({ url: url.toString() });
  });
});

test('a subagent restarted with SendMessage runs again in its own row and is named on the message row', async ({ page, request }) => {
  test.setTimeout(180_000);
  mkdirSync(SHOTS, { recursive: true });
  const command = async (data: Record<string, unknown>) => {
    const answer = await request.post('/api/workbench/command', { data });
    expect(answer.ok(), await answer.text()).toBe(true);
    return answer.json();
  };
  const { id } = (await command({ type: 'session.start', projectId: project!.id, projectPath: project!.path, provider: 'claude' })) as { id: string };
  await command({ type: 'prompt.send', sessionId: id, text: 'Please resume the subagent.' });

  await page.setViewportSize({ width: 1400, height: 900 });
  await page.goto(`/project?id=${project!.id}&tab=chat&chat=${id}`);
  await page.getByTestId('chat-tab').waitFor({ timeout: 120_000 });

  // The message row names the subagent, not its id.
  const messaged = page.getByTestId('chat-tab').getByText(/Messaged/).first();
  await expect(messaged).toContainText('Audit login', { timeout: 60_000 });
  await expect(messaged).not.toContainText(AGENT);

  // Its row runs again and shows what it said this time.
  const row = page.locator(`[data-testid="subagent-row"][data-agent="${AGENT}"]`);
  await expect(row).toHaveAttribute('data-state', 'running', { timeout: 60_000 });
  await expect(page.locator(`[data-testid="subagent-row"][data-agent="${AGENT}"]`)).toHaveCount(1);
  await row.getByTestId('subagent-open').click();
  await expect(page.getByTestId('agent-view-said')).toContainText('Logout is fine too.');
  await expect(page.getByTestId('agent-view-state')).toContainText(/running|working/i);
  await page.waitForTimeout(600); // the pane's slide-in, for the screenshot only
  await page.screenshot({ path: `${SHOTS}/running-again.png` });

  writeFileSync(join(ROOT, 'finish-resumed'), '');
  await expect(page.getByTestId('chat-tab')).toContainText('The subagent checked logout.', { timeout: 60_000 });

  // After a reload the second run is still there, and the row is finished.
  await page.reload();
  await page.getByTestId('chat-tab').waitFor({ timeout: 120_000 });
  // A reopened chat has not loaded its finished subagents, and the message
  // row still names the subagent: the server stored its name on the call.
  const reopened = page.getByTestId('chat-tab').getByText(/Messaged/).first();
  await expect(reopened).toContainText('Audit login', { timeout: 60_000 });
  await expect(reopened).not.toContainText(AGENT);
  const finished = page.getByTestId('toggle-stopped-agents');
  if (await finished.isVisible()) await finished.click();
  await expect(row).toHaveAttribute('data-state', 'done', { timeout: 60_000 });
  await row.getByTestId('subagent-open').click();
  await expect(page.getByTestId('agent-view-said')).toContainText('Logout is fine too.');
  await page.waitForTimeout(600);
  await page.screenshot({ path: `${SHOTS}/finished-after-reload.png` });
});
