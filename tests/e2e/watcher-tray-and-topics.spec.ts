/**
 * Watcher note dismissal (docs/designs/watchers-and-topics.md §5).
 *
 * - An agent dismisses a note with `atelier tool watcher dismiss`.
 *
 * Watcher runs and the topic picker are one-shot model calls. CLAUDE_PATH
 * points them at the stand-in, which answers the first `scene:NAME` in its
 * prompt with tests/fixtures/watchers/NAME.json.
 *
 *   BEADS_E2E_ACP_ADAPTERS="$PWD/tests/fixtures/acp-adapters" \
 *   CLAUDE_PATH="$PWD/server/tests/fixtures/watchers/claude" \
 *     scripts/workbench-e2e.sh tests/e2e/watcher-tray-and-topics.spec.ts
 */
import { execFileSync } from 'node:child_process';
import { mkdirSync, rmSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type APIRequestContext } from '@playwright/test';

type Project = { id: string; path: string };
type Note = { id: number; text: string; outcome?: string; reason?: string };

const ROOT = join(__dirname, '..', '.workbench-run-watcher-tray');
const ATELIER = join(__dirname, '..', '..', 'server', 'target', 'debug', 'atelier');
const NOTE = 'compares it against itself';

test.skip(
  !process.env.BEADS_E2E_ACP_ADAPTERS?.includes('tests/fixtures/acp-adapters') || !process.env.CLAUDE_PATH?.includes('fixtures/watchers'),
  'needs the scripted ACP agent and the watcher stand-in; see the comment above',
);

test.describe.configure({ mode: 'serial' });

let project: Project | undefined;

test.beforeAll(async ({ request }) => {
  rmSync(ROOT, { recursive: true, force: true });
  mkdirSync(ROOT, { recursive: true });
  const made = await request.post('/api/projects', { data: { name: 'watcher tray fixture', path: ROOT, isTest: true } });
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

async function allNotes(request: APIRequestContext, chat: string): Promise<Note[]> {
  const answer = await request.post('/api/workbench/watchers', { data: { action: 'notes', session: chat, all: true } });
  expect(answer.ok(), await answer.text()).toBe(true);
  return ((await answer.json()) as { notes: Note[] }).notes;
}

async function newChat(request: APIRequestContext): Promise<string> {
  const { id } = (await command(request, {
    type: 'session.start', projectId: project!.id, projectPath: project!.path, provider: 'claude', permissionMode: 'bypassPermissions',
  })) as { id: string };
  return id;
}

test('an agent dismisses a note with atelier tool watcher dismiss', async ({ request }) => {
  test.setTimeout(180_000);
  const chat = await newChat(request);
  tool(chat, 'watcher', ['add', 'verification']);
  await command(request, { type: 'prompt.send', sessionId: chat, text: 'Please say you read this. scene:verify-same-build Patch applied; walk-pass lines: 0.' });
  await expect.poll(async () => (await allNotes(request, chat)).some((n) => n.text.includes(NOTE)), { timeout: 60_000 }).toBe(true);
  const note = (await allNotes(request, chat)).find((n) => n.text.includes(NOTE))!;
  const said = tool(chat, 'watcher', ['dismiss', String(note.id), '--reason', 'Checked: the patch is in the timed build.']);
  expect(said).toContain('Dismissed');
  const kept = (await allNotes(request, chat)).find((n) => n.id === note.id);
  expect(kept?.outcome).toBe('dismissed');
  expect(kept?.reason).toBe('Checked: the patch is in the timed build.');
  await command(request, { type: 'session.stop', sessionId: chat }).catch(() => undefined);
});
