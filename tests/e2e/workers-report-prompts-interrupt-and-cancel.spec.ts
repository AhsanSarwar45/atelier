/**
 * An orchestrator's workers, end to end, through the real `atelier tool
 * worker` command (task #74).
 *
 * - A worker that stops to ask permission is reported to its orchestrator,
 *   with what it asks.
 * - A second worker starts while the first is still busy in the same folder.
 * - An urgent message to a busy worker interrupts it, and the cut-short turn is not
 *   reported as finished: only the turn that answers the message is.
 * - A message queued with --queue can be taken back with `worker cancel`.
 *
 *   BEADS_E2E_ACP_ADAPTERS="$PWD/tests/fixtures/acp-adapters" \
 *     scripts/workbench-e2e.sh tests/e2e/workers-report-prompts-interrupt-and-cancel.spec.ts
 */
import { execFileSync } from 'node:child_process';
import { mkdirSync, rmSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

type Project = { id: string; path: string };

const ROOT = join(__dirname, '..', '.workbench-run-workers');
const SHOTS = 'tests/results/workers-report-prompts-interrupt-and-cancel';
const ATELIER = join(__dirname, '..', '..', 'server', 'target', 'debug', 'atelier');

test.skip(
  !process.env.BEADS_E2E_ACP_ADAPTERS?.includes('tests/fixtures/acp-adapters'),
  'needs the scripted ACP agent; see the comment above',
);

test.describe.configure({ mode: 'serial' });

let project: Project | undefined;
let orchestratorId = '';

test.afterEach(async ({ page }, info) => {
  if (info.status === info.expectedStatus) return;
  mkdirSync(SHOTS, { recursive: true });
  await page.screenshot({ path: `${SHOTS}/failure.png`, fullPage: true }).catch(() => undefined);
  if (!orchestratorId) return;
  const lines = [worker(orchestratorId, ['list'])];
  for (const row of lines[0].split('\n').filter(Boolean)) {
    lines.push(`--- ${row}`, execFileSync(ATELIER, ['tool', 'chat', 'read', row.split(/\s+/)[0]], { encoding: 'utf8', env: { ...process.env, ATELIER_PORT: process.env.BEADS_WEB_PORT } }));
  }
  lines.push('--- orchestrator', execFileSync(ATELIER, ['tool', 'chat', 'read', orchestratorId], { encoding: 'utf8', env: { ...process.env, ATELIER_PORT: process.env.BEADS_WEB_PORT } }));
  require('node:fs').writeFileSync(`${SHOTS}/failure.txt`, lines.join('\n'));
});

test.beforeAll(async ({ request }) => {
  rmSync(ROOT, { recursive: true, force: true });
  mkdirSync(ROOT, { recursive: true });
  const made = await request.post('/api/projects', {
    data: { name: 'workers fixture', path: ROOT, isTest: true },
  });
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

/** `atelier tool worker ARGS` run as orchestrator chat `chat`; its output. */
function worker(chat: string, args: string[], input = ''): string {
  return execFileSync(ATELIER, ['tool', 'worker', ...args], {
    input,
    encoding: 'utf8',
    env: { ...process.env, ATELIER_PORT: process.env.BEADS_WEB_PORT, ATELIER_CHAT_SESSION_ID: chat },
  });
}

async function command(request: APIRequestContext, data: Record<string, unknown>) {
  const answer = await request.post('/api/workbench/command', { data });
  expect(answer.ok(), await answer.text()).toBe(true);
  return answer.json();
}

/** Chat `id` as text, the way `atelier tool chat read` gives it. */
function transcript(id: string): string {
  return execFileSync(ATELIER, ['tool', 'chat', 'read', id], {
    encoding: 'utf8',
    env: { ...process.env, ATELIER_PORT: process.env.BEADS_WEB_PORT },
  });
}

/** Worker `id`'s state, as `worker list` gives it to orchestrator `chat`. */
function state(chat: string, id: string): string {
  const line = worker(chat, ['list']).split('\n').find((row) => row.startsWith(id));
  return line?.split(/\s+/)[1] ?? 'unknown';
}

/** The orchestrator's sent messages that are worker reports starting with `line`. */
function reports(page: Page, line: string) {
  return page.getByTestId('automated-message').filter({ hasText: line });
}

test('workers report prompts, run side by side, are interrupted cleanly, and queued messages can be taken back', async ({ page, request }) => {
  test.setTimeout(300_000);
  mkdirSync(SHOTS, { recursive: true });

  const { id: orchestrator } = (await command(request, {
    type: 'session.start',
    projectId: project!.id,
    projectPath: project!.path,
    provider: 'claude',
  })) as { id: string };
  orchestratorId = orchestrator;
  await command(request, { type: 'session.workers', sessionId: orchestrator, workers: { provider: 'claude' } });

  await page.setViewportSize({ width: 1200, height: 900 });
  await page.goto(`/project?id=${project!.id}&tab=chat&chat=${orchestrator}`);
  await page.getByTestId('chat-tab').waitFor({ timeout: 120_000 });

  // 1. A worker that stops to ask permission is reported, with what it asks.
  const started = worker(orchestrator, ['start', '--title', 'cleanup'], 'Please ask permission before you delete the build.');
  const cleanup = /Started worker (\S+)\./.exec(started)?.[1];
  expect(cleanup, started).toBeTruthy();
  const waiting = reports(page, 'Worker "cleanup" is waiting for an answer');
  await expect(waiting).toHaveCount(1, { timeout: 60_000 });
  await waiting.getByTestId('automated-message-toggle').click();
  await expect(waiting.getByTestId('automated-message-full')).toContainText('rm -rf build');
  await page.screenshot({ path: `${SHOTS}/1-waiting-report.png`, fullPage: true });

  // 2. A second worker starts while the first is still waiting in the folder.
  const second = worker(orchestrator, ['start', '--title', 'tests'], 'Please run the long command.');
  const tests = /Started worker (\S+)\./.exec(second)?.[1];
  expect(tests, second).toBeTruthy();
  await expect.poll(() => state(orchestrator, cleanup!), { timeout: 10_000 }).toBe('waiting_permission');
  await expect.poll(() => state(orchestrator, tests!), { timeout: 60_000 }).toBe('running_tool');

  // 3. An urgent send interrupts the busy worker; only the answering turn is reported.
  const sent = worker(orchestrator, ['send', '--urgent', tests!], 'Stop the tests and say you read this.');
  expect(sent).toContain('Interrupted.');
  const testsFinished = reports(page, 'Worker "tests" finished');
  await expect(testsFinished).toHaveCount(1, { timeout: 30_000 });
  // The same for a worker waiting on its permission prompt.
  const redirected = worker(orchestrator, ['send', '--urgent', cleanup!], 'Skip the delete and say you read this.');
  expect(redirected).toContain('Interrupted.');
  const cleanupFinished = reports(page, 'Worker "cleanup" finished');
  await expect(cleanupFinished).toHaveCount(1, { timeout: 30_000 });
  // No late report for either cut-short turn.
  await page.waitForTimeout(5_000);
  await expect(testsFinished).toHaveCount(1);
  await expect(cleanupFinished).toHaveCount(1);
  const told = transcript(orchestrator);
  expect(told.match(/Worker "tests" finished/g)).toHaveLength(1);
  expect(told.match(/Worker "cleanup" finished/g)).toHaveLength(1);
  await testsFinished.getByTestId('automated-message-toggle').click();
  await expect(testsFinished.getByTestId('automated-message-full')).toContainText('Stop the tests');
  await page.screenshot({ path: `${SHOTS}/2-one-finished-report-each.png`, fullPage: true });

  // 4. A queued message waits and can be taken back.
  worker(orchestrator, ['send', tests!], 'Please run the long command.');
  await expect.poll(() => state(orchestrator, tests!), { timeout: 60_000 }).toBe('running_tool');
  const queued = worker(orchestrator, ['send', tests!, '--queue'], 'Say you read this after the tests.');
  expect(queued).toContain('Queued.');
  const messageId = /Message ID: (\S+)/.exec(queued)?.[1];
  expect(messageId, queued).toBeTruthy();
  await page.goto(`/project?id=${project!.id}&tab=chat&chat=${tests}`);
  await page.getByTestId('chat-tab').waitFor({ timeout: 60_000 });
  await expect(page.getByTestId('queued-message')).toHaveCount(1, { timeout: 15_000 });
  await page.screenshot({ path: `${SHOTS}/3-queued-on-the-worker.png`, fullPage: true });
  expect(worker(orchestrator, ['cancel', tests!, messageId!])).toContain('Cancelled 1 queued message(s).');
  await expect(page.getByTestId('queued-message')).toHaveCount(0, { timeout: 15_000 });
  expect(await state(orchestrator, tests!)).toBe('running_tool');
  await page.screenshot({ path: `${SHOTS}/4-queued-message-taken-back.png`, fullPage: true });
  worker(orchestrator, ['stop', tests!]);
});
