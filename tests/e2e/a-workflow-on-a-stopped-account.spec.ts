import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, writeFileSync } from 'node:fs';
import { createServer, type Server } from 'node:http';
import { join } from 'node:path';

import { expect, test } from '@playwright/test';

/**
 * A workflow run whose chat is on an account stopped at its usage stop level
 * (docs/designs/stop-at-usage-limit.md) treats it as out of usage: the run
 * says it is paused, the stage's prompt waits in the chat's queue once however
 * often the runner ticks, and nothing reaches the agent. Once the usage falls
 * back under the level, the next tick sends that prompt and the run goes on.
 *
 * The server reads the account's usage from a stand-in for the Claude account
 * API; the scripted ACP agent answers the stage.
 *
 * Run: BEADS_E2E_ACP_ADAPTERS=$PWD/tests/fixtures/acp-adapters \
 *      ATELIER_CLAUDE_API_URL=http://127.0.0.1:<free port> \
 *      scripts/workbench-e2e.sh tests/e2e/a-workflow-on-a-stopped-account.spec.ts
 */

const SHOTS = join(process.cwd(), 'tests', 'results', 'a-workflow-on-a-stopped-account');
const API = process.env.ATELIER_CLAUDE_API_URL;

test.skip(!API, 'Needs ATELIER_CLAUDE_API_URL pointing at a free local port');
test.skip(!process.env.BEADS_E2E_ACP_ADAPTERS?.includes('tests/fixtures/acp-adapters'), 'needs the scripted ACP agent');

/** The Claude account API, answering every usage read with `percent.now`. */
function standIn(percent: { now: number }): Promise<Server> {
  const at = (hours: number) => new Date(Date.now() + hours * 3_600_000).toISOString();
  const server = createServer((request, response) => {
    if (!request.url?.startsWith('/api/oauth/usage')) {
      response.writeHead(404).end();
      return;
    }
    response.writeHead(200, { 'content-type': 'application/json' }).end(
      JSON.stringify({
        five_hour: { utilization: percent.now, resets_at: at(2) },
        seven_day: { utilization: 40, resets_at: at(70) },
      }),
    );
  });
  return new Promise((resolve) => server.listen(Number(new URL(API!).port), '127.0.0.1', () => resolve(server)));
}

type Run = { id: string; status: string; stage: string; note: string | null; sessionId: string | null; attempts: Record<string, number> };

test('a workflow run on a stopped account waits with one queued prompt, then goes on', async ({ page, request }) => {
  test.setTimeout(360_000);
  mkdirSync(SHOTS, { recursive: true });
  expect(new URL(process.env.BEADS_E2E_URL!).port).not.toBe('3008');
  const percent = { now: 92 };
  const api = await standIn(percent);
  const run = process.env.WORKBENCH_E2E_RUN!;
  mkdirSync(join(run, 'projects'), { recursive: true });
  const path = mkdtempSync(join(run, 'projects', 'stopped-flow-'));
  execFileSync('git', ['init', '-q', '-b', 'main', path]);
  writeFileSync(join(path, 'README.md'), '# Stopped flow\n');
  execFileSync('git', ['-C', path, 'add', 'README.md']);
  execFileSync('git', ['-C', path, '-c', 'user.email=t@example.com', '-c', 'user.name=T', '-c', 'commit.gpgsign=false', 'commit', '-q', '-m', 'first']);
  const listed = await request.post('/api/projects', { data: { name: 'Stopped flow', path, isTest: true } });
  expect(listed.status(), await listed.text()).toBe(201);
  const project = (await listed.json()) as { id: string };
  expect((await request.get(`/api/projects/${project.id}/settings`)).ok()).toBeTruthy();
  const made = await request.post('/api/workbench/command', { data: { type: 'profile.create', provider: 'claude', name: 'Overage' } });
  expect(made.ok(), await made.text()).toBeTruthy();
  const { profile } = (await made.json()) as { profile: { id: string } };
  const key = `claude/${profile.id}`;
  const errors: string[] = [];
  page.on('pageerror', (error) => errors.push(error.message));
  const runs = async () =>
    ((await (await request.get(`/api/workbench/workflow-runs?projectPath=${encodeURIComponent(path)}`)).json()) as { runs: Run[] }).runs;
  const tick = async () => {
    const ticked = await request.post('/api/workbench/workflow-runs', { data: { action: 'tick', projectId: project.id, projectPath: path } });
    expect(ticked.ok(), await ticked.text()).toBeTruthy();
  };
  try {
    const home = join(process.env.ATELIER_DATA_DIR!, 'profiles', 'claude', profile.id);
    mkdirSync(home, { recursive: true });
    writeFileSync(
      join(home, '.credentials.json'),
      JSON.stringify({ claudeAiOauth: { accessToken: 'stand-in', expiresAt: Date.now() + 86_400_000, subscriptionType: 'max' } }),
    );
    const saved = await request.put('/api/settings/limits', { data: { autoResume: false, stopAt: { [key]: 90 } } });
    expect(saved.ok(), await saved.text()).toBeTruthy();
    await expect
      .poll(async () => ((await (await request.get('/api/settings/limits')).json()) as { stopped: string[] }).stopped, {
        timeout: 90_000,
        message: 'the server never stopped the account at 92% against a level of 90%',
      })
      .toContain(key);

    const url = `/api/settings/workflows?path=${encodeURIComponent(path)}`;
    const current = await (await request.get(url)).json();
    const flow = {
      id: 'ticket-flow', name: 'Ticket flow', enabled: true,
      trigger: { kind: 'manual' },
      agent: { provider: 'claude', profile_id: profile.id },
      setup: { branch: '{{item.branchName}}', base: 'main' },
      stages: [{ id: 'implement', name: 'Implement', kind: 'agent', prompt: 'say you read this {{item.identifier}}, then report the outcome done',
        routes: [], max_attempts: 1, auto: { plan: false, done: false, questions: false } }],
    };
    const seeded = await request.put(url, { data: { workflows: [flow], revision: current.revision } });
    expect(seeded.ok(), await seeded.text()).toBeTruthy();
    const started = await request.post('/api/workbench/workflow-runs', {
      data: { action: 'start', projectId: project.id, projectPath: path, workflow: 'ticket-flow',
        items: [{ identifier: 'KEY-9', title: 'Fix login', branchName: 'feature/key-9-fix-login' }] },
    });
    expect(started.ok(), await started.text()).toBeTruthy();

    // Paused for the account, its prompt waiting once, however often it ticks.
    await expect.poll(async () => (await runs())[0]?.note, { timeout: 30_000 }).toBe('Paused: usage at 90%');
    for (let i = 0; i < 4; i++) await tick();
    const paused = (await runs())[0];
    expect(paused.status).toBe('running');
    expect(paused.attempts.implement ?? 0, 'waiting for the account counted as an attempt').toBe(0);
    expect(paused.sessionId).toBeTruthy();

    await page.setViewportSize({ width: 1280, height: 800 });
    await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
      const next = new URL(route.request().url());
      next.searchParams.set('include_test', 'true');
      await route.continue({ url: next.toString() });
    });
    await page.goto(`/project?id=${project.id}&settings=workflows`, { waitUntil: 'networkidle' });
    await page.getByRole('button', { name: /Ticket flow/ }).first().click();
    const row = page.getByTestId('workflow-runs').getByTestId('workflow-run').filter({ hasText: 'KEY-9' });
    await expect(row).toContainText('Paused');
    await expect(row).toContainText('Usage at 90%');
    await page.getByTestId('workflow-runs').screenshot({ path: join(SHOTS, 'runs-paused.png'), animations: 'disabled' });

    await row.getByRole('link', { name: 'Open chat' }).click();
    await expect(page.getByTestId('usage-stopped')).toBeVisible({ timeout: 30_000 });
    // The stage prompt waits in the chat's queue once, however often it ticked.
    const waiting = page.getByTestId('queued-message');
    await expect(waiting).toHaveCount(1);
    await expect(waiting).toContainText('Implement');
    await expect(waiting).toContainText(/Queued \(chat stopped\)/i);
    await expect(page.getByTestId('assistant-message')).toHaveCount(0);
    await page.screenshot({ path: join(SHOTS, 'chat-paused.png'), animations: 'disabled' });

    // The usage falls back under the level: the next tick sends the prompt once.
    percent.now = 50;
    await expect
      .poll(async () => ((await (await request.get('/api/settings/limits')).json()) as { stopped: string[] }).stopped, { timeout: 150_000 })
      .not.toContain(key);
    await tick();
    await expect.poll(async () => (await runs())[0]?.status, { timeout: 60_000 }).toBe('done');
    const finished = (await runs())[0];
    expect(finished.attempts.implement, 'the stage did not run exactly once').toBe(1);
    await expect(page.getByTestId('queued-message'), 'a copy of the prompt stayed waiting').toHaveCount(0, { timeout: 30_000 });
    await expect(page.getByTestId('usage-stopped')).toHaveCount(0, { timeout: 30_000 });
    await expect(page.getByText(/read: say you read this KEY-9/)).toHaveCount(1, { timeout: 30_000 });
    await page.screenshot({ path: join(SHOTS, 'chat-after.png'), animations: 'disabled' });
    expect(errors).toEqual([]);
  } finally {
    await request.put('/api/settings/limits', { data: { autoResume: false, stopAt: {} } });
    await request.post('/api/workbench/command', { data: { type: 'profile.delete', provider: 'claude', profileId: profile.id } });
    await request.delete(`/api/projects/${project.id}`);
    await new Promise((resolve) => api.close(resolve));
  }
});
