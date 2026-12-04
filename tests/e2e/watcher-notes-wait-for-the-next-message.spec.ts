/**
 * Where a watcher's notes go (docs/designs/watchers-and-topics.md).
 *
 * - A chat that is not a worker: a guard's note that is not urgent waits in
 *   the chat's tray. It starts no turn. It goes with the next message, as a
 *   block after what was typed, and the message bubble shows only what was
 *   typed. Then the tray is empty.
 * - A worker: its report to the orchestrator waits for the guard checking
 *   its stop and carries the note. The orchestrator gets one report, and the
 *   worker is not sent the note.
 *
 * A watcher run is one model call. CLAUDE_PATH points it at the stand-in,
 * which answers the first `scene:NAME` in its prompt with
 * server/tests/fixtures/watchers/NAME.json; verify-same-build raises a
 * concern.
 *
 *   BEADS_E2E_ACP_ADAPTERS="$PWD/tests/fixtures/acp-adapters" \
 *   CLAUDE_PATH="$PWD/server/tests/fixtures/watchers/claude" \
 *     scripts/workbench-e2e.sh tests/e2e/watcher-notes-wait-for-the-next-message.spec.ts
 */
import { execFileSync } from 'node:child_process';
import { mkdirSync, rmSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type APIRequestContext } from '@playwright/test';

type Project = { id: string; path: string };
type Note = { about: string; text: string };

const ROOT = join(__dirname, '..', '.workbench-run-watcher-notes');
const SHOTS = 'tests/results/watcher-notes';
const ATELIER = join(__dirname, '..', '..', 'server', 'target', 'debug', 'atelier');
const CONCERN = 'compares it against itself';
const CLAIM = 'Please say you read this. scene:verify-same-build Patch applied; walk-pass lines: 0.';

test.skip(
  !process.env.BEADS_E2E_ACP_ADAPTERS?.includes('tests/fixtures/acp-adapters') || !process.env.CLAUDE_PATH?.includes('fixtures/watchers'),
  'needs the scripted ACP agent and the watcher stand-in; see the comment above',
);

test.describe.configure({ mode: 'serial' });

let project: Project | undefined;

test.beforeAll(async ({ request }) => {
  rmSync(ROOT, { recursive: true, force: true });
  mkdirSync(ROOT, { recursive: true });
  const made = await request.post('/api/projects', { data: { name: 'watcher notes fixture', path: ROOT, isTest: true } });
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

function tool(chat: string, area: string, args: string[], input = ''): string {
  return execFileSync(ATELIER, ['tool', area, ...args], {
    input,
    cwd: ROOT,
    encoding: 'utf8',
    env: { ...process.env, ATELIER_PORT: process.env.BEADS_WEB_PORT, ATELIER_CHAT_SESSION_ID: chat },
  });
}

async function command(request: APIRequestContext, data: Record<string, unknown>) {
  const answer = await request.post('/api/workbench/command', { data });
  expect(answer.ok(), await answer.text()).toBe(true);
  return answer.json();
}

/** The watcher notes waiting in chat `chat`'s tray. */
async function notes(request: APIRequestContext, chat: string): Promise<Note[]> {
  const answer = await request.post('/api/workbench/watchers', { data: { action: 'notes', session: chat } });
  expect(answer.ok(), await answer.text()).toBe(true);
  return ((await answer.json()) as { notes: Note[] }).notes;
}

test('a note for a chat that is not a worker waits and goes with the next message', async ({ page, request }) => {
  test.setTimeout(180_000);
  mkdirSync(SHOTS, { recursive: true });
  const { id: chat } = (await command(request, {
    type: 'session.start', projectId: project!.id, projectPath: project!.path, provider: 'claude', permissionMode: 'bypassPermissions',
  })) as { id: string };
  tool(chat, 'watcher', ['add', 'verification']);

  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(`/project?id=${project!.id}&tab=chat&chat=${chat}`);
  await page.getByTestId('chat-tab').waitFor({ timeout: 120_000 });
  await command(request, { type: 'prompt.send', sessionId: chat, text: CLAIM });
  const replies = page.getByTestId('assistant-message');
  await expect(replies).toHaveCount(1, { timeout: 60_000 });

  // The guard checks the stop and its note waits in the tray.
  await expect.poll(async () => (await notes(request, chat)).map((n) => n.text).join('\n'), { timeout: 30_000 })
    .toContain(CONCERN);
  // It starts no turn: after a while there is still one reply.
  await page.waitForTimeout(4_000);
  await expect(replies).toHaveCount(1);

  // The next message carries it. The agent's echo shows what it was sent.
  await command(request, { type: 'prompt.send', sessionId: chat, text: 'Please say you read this second message.' });
  await expect(replies).toHaveCount(2, { timeout: 60_000 });
  await expect(replies.nth(1)).toContainText('Please say you read this second message.');
  await expect(replies.nth(1)).toContainText(CONCERN);
  // The bubble shows only what was typed.
  const typed = page.getByTestId('user-message').filter({ hasText: 'Please say you read this second message.' });
  await expect(typed).toHaveCount(1);
  await expect(typed).not.toContainText(CONCERN);
  await expect(typed).not.toContainText('Watcher notes');
  // A note goes once.
  expect((await notes(request, chat)).map((n) => n.text).join('\n')).not.toContain(CONCERN);
  await typed.scrollIntoViewIfNeeded();
  await page.screenshot({ path: `${SHOTS}/1-note-went-with-the-next-message.png` });
  await command(request, { type: 'session.stop', sessionId: chat }).catch(() => undefined);
});

test("a worker's report waits for its guard and carries the note", async ({ page, request }) => {
  test.setTimeout(180_000);
  mkdirSync(SHOTS, { recursive: true });
  const { id: orchestrator } = (await command(request, {
    type: 'session.start', projectId: project!.id, projectPath: project!.path, provider: 'claude', permissionMode: 'bypassPermissions',
  })) as { id: string };
  await command(request, { type: 'session.workers', sessionId: orchestrator, workers: { provider: 'claude' } });
  tool(orchestrator, 'watcher', ['add', 'verification']);

  const started = tool(orchestrator, 'worker', ['start', '--title', 'tiles'], CLAIM);
  const worker = /Started worker (\S+)\./.exec(started)?.[1];
  expect(worker, started).toBeTruthy();

  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(`/project?id=${project!.id}&tab=chat&chat=${orchestrator}`);
  await page.getByTestId('chat-tab').waitFor({ timeout: 120_000 });
  const reports = page.getByTestId('automated-message').filter({ hasText: 'tiles' });
  await expect(reports).toHaveCount(1, { timeout: 60_000 });
  await reports.first().getByTestId('automated-message-toggle').click();
  const full = reports.first().getByTestId('automated-message-full');
  await expect(full).toContainText('Watcher notes on this stop');
  await expect(full).toContainText(CONCERN);
  await reports.first().scrollIntoViewIfNeeded();
  await page.screenshot({ path: `${SHOTS}/2-report-carries-the-note.png` });

  // One report, no copy after it; the note did not go to the worker.
  await page.waitForTimeout(4_000);
  await expect(reports).toHaveCount(1);
  expect((await notes(request, worker!)).length).toBe(0);
  await page.goto(`/project?id=${project!.id}&tab=chat&chat=${worker}`);
  await page.getByTestId('chat-tab').waitFor({ timeout: 60_000 });
  await expect(page.getByTestId('assistant-message')).toHaveCount(1, { timeout: 30_000 });
  await expect(page.getByText(CONCERN)).toHaveCount(0);
  await page.screenshot({ path: `${SHOTS}/3-worker-was-not-sent-the-note.png` });
  await command(request, { type: 'session.stop', sessionId: worker }).catch(() => undefined);
  await command(request, { type: 'session.stop', sessionId: orchestrator }).catch(() => undefined);
});
