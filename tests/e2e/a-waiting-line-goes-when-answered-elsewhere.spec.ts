/**
 * A line above the composer goes once what it waited for is answered
 * elsewhere, even when the window was away when it was answered (task #107).
 *
 * "#64 is ready for review" stayed above the composer after #64 was approved
 * from another place, and its Approve then said the task was done. The window
 * heard of task changes only through frames on a lossy feed, so a window that
 * was offline, or behind, kept its old copy.
 *
 * Here a real agent-side proposal waits in the bar. It is answered over the API
 * once while the window listens, and once while the window is offline: in both
 * cases the line must go, the second as soon as the window is back.
 *
 * Run: scripts/workbench-e2e.sh tests/e2e/a-waiting-line-goes-when-answered-elsewhere.spec.ts
 */
import { execFileSync } from 'node:child_process';
import { mkdirSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

const ROOT = join(__dirname, '..', '.workbench-run-waiting-line');
const SHOTS = 'tests/results/a-waiting-line-goes-when-answered-elsewhere';
const WAIT = 60_000;

let project: { id: string; path: string } | null = null;
let folder = '';
let chat = '';
const git = (cwd: string, ...args: string[]) => execFileSync('git', ['-c', 'commit.gpgsign=false', ...args], { cwd }).toString().trim();

test.describe('a waiting line', () => {
  test.describe.configure({ mode: 'serial', timeout: 300_000 });

  test.beforeAll(async ({ request }) => {
    rmSync(ROOT, { recursive: true, force: true });
    folder = join(ROOT, 'shop');
    mkdirSync(folder, { recursive: true });
    folder = realpathSync(folder);
    git(folder, 'init', '-q', '-b', 'main');
    writeFileSync(join(folder, 'README.md'), 'shop\n');
    git(folder, 'add', '.');
    git(folder, '-c', 'user.name=t', '-c', 'user.email=t@t', 'commit', '-q', '-m', 'init');
    const made = await request.post('/api/projects', { data: { name: 'Waiting line', path: folder, isTest: true } });
    expect(made.status(), await made.text()).toBe(201);
    project = await made.json();
    const started = await request.post('/api/workbench/command', {
      data: { type: 'session.start', projectId: project!.id, projectPath: folder, provider: 'claude', permissionMode: 'default' },
    });
    expect(started.ok(), await started.text()).toBe(true);
    chat = ((await started.json()) as { id: string }).id;
  });

  test.afterAll(async ({ request }) => {
    if (project) await request.delete(`/api/projects/${project.id}`);
    rmSync(ROOT, { recursive: true, force: true });
  });

  /** A proposal from the chat, as `atelier task propose` sends it. */
  async function propose(request: APIRequestContext, title: string): Promise<number> {
    const listing = (await (await request.get(`/api/workbench/task-types?session=${chat}`)).json()) as { types: { name: string; items: { id: string; text: string }[] }[] };
    const decisions = Object.fromEntries(listing.types.map((kind) => [kind.name, `${kind.name} fits or not`]));
    const feature = listing.types.find((kind) => kind.name === 'feature')!;
    const payload = {
      type: 'feature', title, why: 'An end to end test of the waiting bar', decisions,
      plan: {
        outcome: 'done.txt exists',
        criteria: [{ id: 'done', text: 'done.txt exists', checks: [{ name: 'done', command: 'test -f done.txt', kind: 'test', given: 'the folder', when: 'the check runs', then: 'done.txt is there', red: '.*', files: [] }] }],
        requirements: feature.items.map((item) => ({ id: item.id, text: item.text, declined: 'not needed in this test' })),
      },
    };
    const answer = await request.post('/api/workbench/task', { data: { action: 'propose', actor: 'agent', session: chat, payload } });
    expect(answer.ok(), await answer.text()).toBe(true);
    return ((await answer.json()) as { proposal: { id: number } }).proposal.id;
  }

  /** The owner answers from somewhere else: another window, the CLI, a phone. */
  async function cancelElsewhere(request: APIRequestContext, id: number) {
    const answer = await request.post('/api/workbench/task', {
      data: { action: 'answer_proposal', actor: 'owner', project: project!.id, number: id, payload: { choice: 'cancel' } },
    });
    expect(answer.ok(), await answer.text()).toBe(true);
  }

  async function openChat(page: Page) {
    await page.setViewportSize({ width: 1280, height: 900 });
    await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
      if (route.request().method() !== 'GET') return route.continue();
      const url = new URL(route.request().url());
      url.searchParams.set('include_test', 'true');
      await route.continue({ url: url.toString() });
    });
    await page.goto(`/project?id=${project!.id}&tab=chat&chat=${chat}`);
    await page.getByTestId('chat-tab').waitFor({ timeout: 120_000 });
  }

  const line = (page: Page, title: string) => page.getByTestId('waiting-line').filter({ hasText: title });

  test('goes when answered elsewhere while the window listens', async ({ page, request }) => {
    mkdirSync(SHOTS, { recursive: true });
    const id = await propose(request, 'Answered while listening');
    await openChat(page);
    await expect(line(page, 'Answered while listening')).toBeVisible({ timeout: WAIT });
    await page.screenshot({ path: `${SHOTS}/listening-before.png` });
    await cancelElsewhere(request, id);
    await expect(line(page, 'Answered while listening'), 'the line stayed after its proposal was answered').toHaveCount(0, { timeout: WAIT });
    await page.screenshot({ path: `${SHOTS}/listening-after.png` });
  });

  test('goes when answered while the window was offline, once it is back', async ({ page, context, request }) => {
    const id = await propose(request, 'Answered while away');
    await openChat(page);
    await expect(line(page, 'Answered while away')).toBeVisible({ timeout: WAIT });
    await context.setOffline(true);
    await page.waitForTimeout(1_500);
    await cancelElsewhere(request, id);
    await page.waitForTimeout(2_000);
    // Offline, the window cannot have heard: the line is still there.
    await expect(line(page, 'Answered while away')).toBeVisible();
    await page.screenshot({ path: `${SHOTS}/away-before.png` });
    await context.setOffline(false);
    await expect(line(page, 'Answered while away'), 'the line stayed after the window came back').toHaveCount(0, { timeout: WAIT });
    await page.screenshot({ path: `${SHOTS}/away-after.png` });
  });
});
