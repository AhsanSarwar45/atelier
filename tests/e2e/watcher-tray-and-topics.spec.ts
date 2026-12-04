/**
 * The watcher tray and topic chips (docs/designs/watchers-and-topics.md §5, §9).
 *
 * - A guard's note waits in the chat's tray card, above the composer. Dismiss
 *   opens a reason box; the note leaves the tray and is kept as dismissed,
 *   with its reason.
 * - A new chat is attached to a topic before its first turn. The header shows
 *   the topic as a chip, and a click opens that topic's ledger.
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
const SHOTS = 'tests/results/watcher-tray-and-topics';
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

test('a waiting note shows in the tray and is dismissed with a reason', async ({ page, request }) => {
  test.setTimeout(180_000);
  mkdirSync(SHOTS, { recursive: true });
  const chat = await newChat(request);
  tool(chat, 'watcher', ['add', 'verification']);

  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(`/project?id=${project!.id}&tab=chat&chat=${chat}`);
  await page.getByTestId('chat-tab').waitFor({ timeout: 120_000 });
  await command(request, { type: 'prompt.send', sessionId: chat, text: 'Please say you read this. scene:verify-same-build Patch applied; walk-pass lines: 0.' });

  const tray = page.getByRole('region', { name: 'Watcher notes' });
  await expect(tray).toBeVisible({ timeout: 60_000 });
  const note = tray.getByRole('listitem', { name: 'Verification guard' });
  await expect(note).toContainText(NOTE);
  await page.screenshot({ path: `${SHOTS}/1-tray-with-a-note.png` });

  await note.getByRole('button', { name: 'Dismiss' }).click();
  await note.getByRole('textbox', { name: 'Reason' }).fill('The patch did apply; that line is from the build before.');
  await page.screenshot({ path: `${SHOTS}/2-reason-box.png` });
  await note.getByRole('button', { name: 'Dismiss note' }).click();
  await expect(tray).toBeHidden({ timeout: 10_000 });

  const kept = (await allNotes(request, chat)).find((n) => n.text.includes(NOTE));
  expect(kept?.outcome).toBe('dismissed');
  expect(kept?.reason).toContain('The patch did apply');
  await page.screenshot({ path: `${SHOTS}/3-tray-empty.png` });
  await command(request, { type: 'session.stop', sessionId: chat }).catch(() => undefined);
});

test('a new chat gets a topic before its first turn and shows it as a chip', async ({ page, request }) => {
  test.setTimeout(180_000);
  mkdirSync(SHOTS, { recursive: true });
  const seed = await newChat(request);
  tool(seed, 'ledger', ['topic', 'create', 'tiles', '--name', 'Tile lookup speed', '--summary', 'How fast a tile is found']);
  const chat = await newChat(request);

  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(`/project?id=${project!.id}&tab=chat&chat=${chat}`);
  await page.getByTestId('chat-tab').waitFor({ timeout: 120_000 });
  await command(request, { type: 'prompt.send', sessionId: chat, text: 'Please say you read this. scene:pick-tiles Make the tile lookup faster.' });

  const chip = page.getByRole('button', { name: 'Open the Tile lookup speed ledger' });
  await expect(chip).toBeVisible({ timeout: 60_000 });
  await page.screenshot({ path: `${SHOTS}/4-topic-chip.png` });
  await chip.click();
  await expect(page.getByRole('heading', { name: 'Tile lookup speed' })).toBeVisible({ timeout: 10_000 });
  await expect(page.getByTestId('rail-tab-ledger')).toHaveAttribute('data-state', 'active');
  // The tab strip's indicator slides; the frame waits for it to stop.
  await page.waitForTimeout(500);
  await page.screenshot({ path: `${SHOTS}/5-topic-ledger.png` });
  await page.getByRole('button', { name: 'All topics' }).click();
  await expect(page.getByRole('heading', { name: 'Tile lookup speed' })).toBeHidden();
  await command(request, { type: 'session.stop', sessionId: chat }).catch(() => undefined);
  await command(request, { type: 'session.stop', sessionId: seed }).catch(() => undefined);
});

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
