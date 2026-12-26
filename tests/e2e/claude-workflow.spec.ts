import { mkdirSync, mkdtempSync, realpathSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

/**
 * A real Claude workflow (the `Workflow` tool, used in ultracode) from start
 * to finish: its card, its agents under their phases, an agent's transcript,
 * the same after a reload, and Stop workflow.
 *
 * It needs an adapter bundle built from this worktree:
 *   node scripts/build-acp-adapters.mjs <target> <folder>
 *
 * Run: BEADS_E2E_LIVE_PROVIDERS=1 BEADS_E2E_ACP_ADAPTERS=<folder> scripts/workbench-e2e.sh tests/e2e/claude-workflow.spec.ts
 */

const SHOTS = process.env.WORKFLOW_SHOTS ?? 'tests/results/claude-workflow';
const DESKTOP = { width: 1440, height: 900 };
const PHONE = { width: 390, height: 844 };

test.skip(process.env.BEADS_E2E_LIVE_PROVIDERS !== '1', 'needs a live provider to start a real workflow');

const script = (seconds: number): string => `export const meta = {
  name: 'two-echoes',
  description: 'Review the render pass',
  phases: [{ title: 'Find' }, { title: 'Verify' }],
}
phase('Find')
const found = await agent('Run exactly one Bash command in the foreground: sleep ${seconds}; echo alpha. Then reply with only its output.', { label: 'find callers', phase: 'Find', model: 'haiku' })
phase('Verify')
const checked = await agent('Run exactly one Bash command in the foreground: sleep ${seconds}; echo bravo. Then reply with only its output.', { label: 'verify callers', phase: 'Verify', model: 'haiku' })
return { found, checked }`;

async function command(request: APIRequestContext, data: Record<string, unknown>): Promise<{ id?: string }> {
  const sent = await request.post('/api/workbench/command', { data });
  expect(sent.ok(), await sent.text()).toBe(true);
  return (await sent.json()) as { id?: string };
}

async function runWorkflow(request: APIRequestContext, sessionId: string, seconds: number, also = ''): Promise<void> {
  await command(request, {
    type: 'prompt.send',
    sessionId,
    text: `Use a workflow. Call the Workflow tool once with exactly this script, and change nothing in it:\n\n${script(seconds)}\n\n${also}Then reply with only the word STARTED, and do not wait for it.`,
  });
}

/** A screenshot once the pane has finished opening. */
async function shot(page: Page, name: string): Promise<void> {
  await page.waitForTimeout(500);
  await page.screenshot({ path: `${SHOTS}/${name}.png` });
}

/** Opens the Subagents column where a narrow screen keeps it closed. */
async function openDetails(page: Page): Promise<void> {
  const show = page.getByRole('button', { name: 'Show chat details' });
  const panel = page.getByTestId('subagent-panel');
  await expect(async () => {
    if (await show.isVisible()) await show.click();
    // A closed column is off the screen, not hidden.
    await expect(panel).toBeInViewport({ timeout: 2_000 });
    // A narrow screen closes the column soon after it loads.
    await page.waitForTimeout(500);
    await expect(panel).toBeInViewport({ timeout: 100 });
  }).toPass({ timeout: 180_000 });
}

test('a real workflow shows its phases and agents, live, finished and stopped', async ({ page, request }) => {
  test.setTimeout(600_000);
  mkdirSync(SHOTS, { recursive: true });
  const folder = realpathSync(mkdtempSync(join(tmpdir(), 'atelier-workflow-')));
  const made = await request.post('/api/projects', { data: { name: 'Workflow', path: folder, isTest: true } });
  expect(made.status(), await made.text()).toBe(201);
  const project = (await made.json()) as { id: string };
  let sessionId: string | undefined;
  try {
    await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
      if (route.request().method() !== 'GET') return route.continue();
      const url = new URL(route.request().url());
      url.searchParams.set('include_test', 'true');
      await route.continue({ url: url.toString() });
    });
    await page.setViewportSize(DESKTOP);
    sessionId = (await command(request, {
      type: 'session.start', provider: 'claude', projectId: project.id, projectPath: folder, permissionMode: 'bypassPermissions',
    })).id;
    await runWorkflow(request, sessionId!, 25, 'Also run the Bash command "sleep 45; echo charlie" with run_in_background: true. ');

    await page.goto(`/project?id=${project.id}&tab=chat&chat=${sessionId}`);
    await openDetails(page);
    const card = page.locator('[data-testid="subagent-row"][data-kind="run"]').first();
    await expect(card).toBeVisible({ timeout: 180_000 });

    // Live: the first agent is done and the second is at work.
    await expect(card).toContainText('1/2 agents', { timeout: 120_000 });
    await expect(card.getByTestId('subagent-kind')).toHaveText(/^workflow$/i);
    await expect(card.getByTestId('subagent-spend')).not.toHaveText('0');
    await expect(card.getByRole('button', { name: 'Run in background' })).toHaveCount(0);
    // A background command is reported as it always was.
    await expect(page.locator('[data-testid="subagent-row"][data-kind="command"]')).toHaveCount(1);
    await shot(page, 'card-desktop');

    await card.getByTestId('subagent-open').click();
    const pane = page.getByTestId('agent-view');
    await expect(pane.getByRole('list', { name: 'Find' })).toContainText(/done/i);
    await expect(pane.getByRole('list', { name: 'Verify' })).toContainText('verify callers');
    await expect(pane.getByTestId('agent-view-relay')).toHaveCount(0);
    await shot(page, 'pane-desktop');

    // The keyboard opens an agent, and comes back to the same card.
    const open = pane.getByRole('button', { name: 'Open verify callers' });
    await open.focus();
    await page.keyboard.press('Enter');
    await expect(pane.getByTestId('agent-view-said')).toContainText('bravo', { timeout: 30_000 });
    // Its rows go on arriving while it is open.
    await expect(pane.getByTestId('agent-view-state')).toHaveText('done', { timeout: 120_000 });
    await expect(pane.getByTestId('agent-view-said').getByText('bravo', { exact: true }).last()).toBeVisible({ timeout: 15_000 });
    await shot(page, 'transcript-desktop');
    await page.keyboard.press('Tab');
    await expect(pane.getByRole('button', { name: 'Back to workflow' })).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(open).toBeFocused();
    await expect(pane.getByTestId('agent-view-state')).toHaveText('done', { timeout: 60_000 });

    // The same after a reload, on a phone.
    await page.setViewportSize(PHONE);
    await page.reload();
    await openDetails(page);
    const show = page.getByTestId('toggle-stopped-agents');
    if (!(await card.isVisible())) await show.click();
    await expect(card).toContainText('2/2 agents');
    await expect(card).toContainText('Done');
    await card.scrollIntoViewIfNeeded();
    await shot(page, 'card-phone');
    await card.getByTestId('subagent-open').click();
    await expect(pane.getByRole('listitem')).toHaveCount(2);
    await shot(page, 'pane-phone');
    expect(await pane.evaluate((box) => box.scrollWidth - box.clientWidth), 'nothing runs past the pane').toBeLessThanOrEqual(0);
    await pane.getByRole('button', { name: 'Open find callers' }).click();
    await expect(pane.getByTestId('agent-view-said')).toContainText('alpha');
    await shot(page, 'transcript-phone');
    await page.keyboard.press('Escape');
    await expect(pane).toHaveCount(0);

    // Stop workflow ends the run and the agent it was on.
    await page.setViewportSize(DESKTOP);
    await openDetails(page);
    await runWorkflow(request, sessionId!, 90);
    const running = page.getByTestId('subagent-running').locator('[data-testid="subagent-row"][data-kind="run"]');
    await expect(running).toContainText('0/1 agent', { timeout: 180_000 });
    const id = await running.getAttribute('data-agent');
    await running.getByRole('button', { name: 'Stop workflow' }).click();
    const stopped = page.locator(`[data-testid="subagent-row"][data-agent="${id}"]`);
    await expect(running).toHaveCount(0, { timeout: 60_000 });
    if (!(await stopped.isVisible())) await page.getByTestId('toggle-stopped-agents').click();
    await expect(stopped).toHaveAttribute('data-state', 'stopped');
    await stopped.getByTestId('subagent-open').click();
    await expect(pane.getByRole('listitem').first()).toContainText('Stopped');
    await shot(page, 'stopped-desktop');
  } finally {
    if (sessionId) await request.post('/api/workbench/command', { data: { type: 'session.close', sessionId } });
    await request.delete(`/api/projects/${project.id}`);
    rmSync(folder, { recursive: true, force: true });
  }
});
