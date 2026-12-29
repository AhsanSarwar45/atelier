/**
 * Everything that needs the user is pinned above the composer by its
 * importance alone, and answered from its pin (task #115).
 *
 * A merge permission request was never pinned, because each kind of request
 * was added to the bar by hand. Here a scripted agent asks for a tool
 * permission and asks a question, and the real `atelier task` commands ask for
 * a merge, a task approval and a proposal, on a real app and database.
 *
 * Run: BEADS_E2E_ACP_ADAPTERS="$PWD/tests/fixtures/acp-adapters" scripts/workbench-e2e.sh tests/e2e/pins-by-importance.spec.ts
 */
import { execFileSync } from 'node:child_process';
import { mkdirSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { gunzipSync } from 'node:zlib';

import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

const ROOT = join(__dirname, '..', '.workbench-run-pins');
const SHOTS = process.env.PINS_SHOTS ?? 'tests/results/pins-by-importance';
const ATELIER = process.env.ATELIER_BINARY ?? join(process.cwd(), 'server/target/debug/atelier');
const DESKTOP = { width: 1280, height: 900 };
const PHONE = { width: 390, height: 844 };

let project: { id: string } | null = null;
let main = '';
let work = '';

const git = (cwd: string, ...args: string[]) =>
  execFileSync('git', ['-c', 'commit.gpgsign=false', '-c', 'core.hooksPath=/dev/null', '-c', 'user.name=t', '-c', 'user.email=t@t', ...args], { cwd }).toString().trim();

test.describe.configure({ mode: 'serial', timeout: 180_000 });

test.beforeAll(async ({ request }) => {
  mkdirSync(SHOTS, { recursive: true });
  rmSync(ROOT, { recursive: true, force: true });
  mkdirSync(join(ROOT, 'shop'), { recursive: true });
  main = realpathSync(join(ROOT, 'shop'));
  work = join(main, 'worktrees', 'export');
  git(main, 'init', '-q', '-b', 'main');
  writeFileSync(join(main, 'README.md'), 'shop\n');
  writeFileSync(join(main, '.gitignore'), 'worktrees/\n');
  git(main, 'add', '.');
  git(main, 'commit', '-q', '-m', 'init');
  git(main, 'worktree', 'add', '-q', '-b', 'export', work);
  const made = await request.post('/api/projects', { data: { name: 'Pins', path: main, isTest: true } });
  expect(made.status(), await made.text()).toBe(201);
  project = await made.json();
  // The agent creates its own tasks here, and they are done once merged.
  await setting(request, { setting: 'approval', enabled: false });
  await setting(request, { setting: 'merge', enabled: true });
  await setting(request, { setting: 'mergeBranch', branch: 'main' });
});

test.afterAll(async ({ request }) => {
  if (project) await request.delete(`/api/projects/${project.id}`);
  rmSync(ROOT, { recursive: true, force: true });
});

/** One of the project's own task settings. */
async function setting(request: APIRequestContext, data: Record<string, unknown>) {
  const set = await request.put(`/api/workbench/tasks-switch?project=${project!.id}`, { data: { scope: 'project', ...data } });
  expect(set.ok(), await set.text()).toBe(true);
}

async function command(request: APIRequestContext, data: Record<string, unknown>) {
  const answer = await request.post('/api/workbench/command', { data });
  expect(answer.ok(), await answer.text()).toBe(true);
  return (await answer.json()) as { id: string };
}

async function startChat(request: APIRequestContext, title: string, cwd = main): Promise<string> {
  const { id } = await command(request, { type: 'session.start', projectId: project!.id, projectPath: cwd, provider: 'claude', permissionMode: 'default' });
  await command(request, { type: 'session.rename', sessionId: id, title });
  return id;
}

/** `atelier task …`, as the chat's agent runs it. */
function task(chat: string, args: string[], payload?: unknown): string {
  return execFileSync(ATELIER, ['task', ...args], {
    cwd: work,
    input: payload === undefined ? '' : JSON.stringify(payload),
    encoding: 'utf8',
    stdio: 'pipe',
    env: { ...process.env, ATELIER_PORT: process.env.BEADS_WEB_PORT, ATELIER_CHAT_SESSION_ID: chat },
  });
}

/** A feature whose one check passes once `file` exists, as `task create` and `propose` take it. */
async function feature(request: APIRequestContext, chat: string, title: string, file: string) {
  const listing = (await (await request.get(`/api/workbench/task-types?session=${chat}`)).json()) as { types: { name: string; items: { id: string; text: string }[] }[] };
  return {
    type: 'feature', title, why: 'An end-to-end test of the pins',
    decisions: Object.fromEntries(listing.types.map((kind) => [kind.name, `${kind.name} fits or not`])),
    plan: {
      outcome: `${file} exists`,
      criteria: [{ id: 'file', text: `${file} exists`, checks: [{
        name: 'file', kind: 'test', command: `test -f ${file} && echo there || { echo 'file missing'; exit 1; }`,
        given: 'the worktree', when: 'the work is committed', then: `${file} exists`, red: 'file missing', files: [],
      }] }],
      requirements: listing.types.find((kind) => kind.name === 'feature')!.items.map(({ id, text }) => ({ id, text, declined: 'not needed in this test' })),
    },
  };
}

/** A finished task whose `done` asks to merge into a checkout with local changes. */
async function askToMerge(request: APIRequestContext, chat: string, title: string, file: string): Promise<number> {
  const number = Number(/#(\d+)/.exec(task(chat, ['create'], await feature(request, chat, title, file)))![1]);
  task(chat, ['start', String(number)]);
  writeFileSync(join(work, file), 'done\n');
  git(work, 'add', file);
  git(work, 'commit', '-q', '-m', title);
  task(chat, ['check', String(number), 'file']);
  writeFileSync(join(main, 'notes.txt'), 'untracked draft\n');
  // Refused until the user allows the merge.
  expect(() => task(chat, ['done', String(number)], { summary: 'Written', commits: [git(work, 'rev-parse', 'HEAD')], result: {} })).toThrow();
  return number;
}

async function openChat(page: Page, chat: string, size = DESKTOP) {
  await page.setViewportSize(size);
  await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
    if (route.request().method() !== 'GET') return route.continue();
    const url = new URL(route.request().url());
    url.searchParams.set('include_test', 'true');
    await route.continue({ url: url.toString() });
  });
  // This computer's own provider CLIs may be out of date, and that notice covers a phone's composer.
  await page.route(/\/api\/providers\/updates/, (route) => route.fulfill({ json: [] }));
  await page.goto(`/project?id=${project!.id}&tab=chat&chat=${chat}`);
  await page.getByTestId('chat-tab').waitFor({ timeout: 60_000 });
}

const pin = (page: Page, kind: string) => page.locator(`[data-testid="waiting-line"][data-kind="${kind}"]`);
const row = (page: Page, chat: string) => page.locator(`[data-testid="restore-row"][data-row-key*="${chat}"]`);

/** Waits for the animations to finish, so a screenshot shows the screen at rest. */
const settled = (page: Page) => page.waitForFunction(() => document.getAnimations().every((one) => one.playState !== 'running' || one.effect?.getComputedTiming().iterations === Infinity));

/** What in the pins runs past the bar or the window. */
const pastTheEdge = (page: Page) => page.getByTestId('waiting-bar').evaluate((bar) => {
  const edge = Math.min(window.innerWidth, bar.getBoundingClientRect().right) + 1;
  return [...bar.querySelectorAll('*')].filter((el) => el.getBoundingClientRect().right > edge).map((el) => el.outerHTML.slice(0, 120));
});

/** Whether every pin starts its words at one place, and its answers at one place, or ends them at one when they are beside the words. */
const layout = (page: Page) => page.evaluate(() => {
  const pins = [...document.querySelectorAll('[data-testid="waiting-line"]')].map((pin) => {
    const words = pin.querySelector('[data-testid="waiting-line-says"]')!.getBoundingClientRect();
    const answers = [...pin.querySelectorAll('[data-testid="pin-actions"] button')].map((button) => button.getBoundingClientRect());
    return { words: Math.round(words.left), first: Math.round(answers[0].left), last: Math.round(answers[answers.length - 1].right) };
  });
  const same = (side: 'words' | 'first' | 'last') => new Set(pins.map((pin) => pin[side])).size === 1;
  if (!same('words')) return 'the words do not line up';
  if (pins.every((pin) => pin.first === pin.words)) return 'answers under the words';
  return same('last') ? 'answers on the right' : 'the answers do not line up';
});

test('a tool permission is pinned, said once in the chat list, and answered from its pin', async ({ page, request }) => {
  const chat = await startChat(request, 'Clean the build');
  await openChat(page, chat);
  await command(request, { type: 'prompt.send', sessionId: chat, text: 'ask permission' });

  const waits = pin(page, 'permission');
  await expect(waits).toHaveAttribute('data-importance', 'blocking', { timeout: 30_000 });
  await expect(page.getByTestId('permission-card')).toHaveCount(1);
  // The chip that says the chat waits is there once, not twice.
  await expect(row(page, chat).locator('[data-testid="row-pill"], [data-testid="row-waiting"]')).toHaveCount(1);
  await expect(page.getByTestId('project-waiting').first()).toHaveText('1');
  await page.screenshot({ path: join(SHOTS, 'permission.png') });

  await waits.getByRole('button', { name: 'Allow', exact: true }).click();
  await expect(waits).toHaveCount(0);
  await expect(page.getByTestId('assistant-message').filter({ hasText: 'Permission answered with allow.' })).toHaveCount(1);
  await expect(page.getByTestId('project-waiting')).toHaveCount(0);
});

test('a question is pinned folded on a phone, and answered from its pin with the keyboard', async ({ page, request }) => {
  const chat = await startChat(request, 'Choose a direction');
  await openChat(page, chat, PHONE);
  await command(request, { type: 'prompt.send', sessionId: chat, text: 'Which direction?' });

  const waits = pin(page, 'question');
  await expect(waits).toHaveAttribute('data-importance', 'blocking', { timeout: 30_000 });
  await settled(page);
  await page.screenshot({ path: join(SHOTS, 'question-phone.png') });
  // Folded to the line that says the question, so the chat above stays in view.
  const fold = waits.locator('[aria-expanded]').first();
  await expect(fold).toHaveAttribute('aria-expanded', 'false');
  const bar = (await page.getByTestId('waiting-bar').boundingBox())!;
  expect(bar.height, 'the folded question takes more than a fifth of a phone screen').toBeLessThan(PHONE.height / 5);
  expect(await pastTheEdge(page)).toEqual([]);
  await fold.focus();
  await page.keyboard.press('Enter');
  await expect(fold).toHaveAttribute('aria-expanded', 'true');
  await settled(page);
  await page.screenshot({ path: join(SHOTS, 'question-phone-open.png') });
  await waits.getByRole('radio', { name: /Read it from the environment/ }).focus();
  await page.keyboard.press('Space');
  await waits.getByRole('button', { name: /^(Submit|Send|Answer)/ }).focus();
  await page.keyboard.press('Enter');
  await expect(waits).toHaveCount(0);
  await expect(page.getByTestId('assistant-message').filter({ hasText: 'answered the question with Read it from the environment' })).toHaveCount(1, { timeout: 60_000 });
});

test('a merge permission request is pinned and allowed from its pin', async ({ page, request, browser }) => {
  const chat = await startChat(request, 'Export orders', work);
  await openChat(page, chat);
  const number = await askToMerge(request, chat, 'Export orders as CSV', 'export.txt');

  const waits = pin(page, 'merge');
  await expect(waits).toContainText(`#${number} needs permission to merge`, { timeout: 30_000 });
  await expect(waits).toHaveAttribute('data-importance', 'blocking');
  await page.screenshot({ path: join(SHOTS, 'merge.png') });

  // A phone of its own: the open side panel of a desktop covers a small window.
  const phone = await browser.newPage();
  await openChat(phone, chat, PHONE);
  await expect(pin(phone, 'merge').getByRole('button', { name: 'Allow merge' })).toBeInViewport({ timeout: 30_000 });
  await settled(phone);
  expect(await pastTheEdge(phone)).toEqual([]);
  await phone.screenshot({ path: join(SHOTS, 'merge-phone.png') });
  await phone.close();

  await waits.getByRole('button', { name: 'Allow merge' }).click();
  await expect(waits).toHaveCount(0);
  // The task records that the user allowed it.
  expect(task(chat, ['show', String(number)])).toContain('merge_allowed by owner');
  // The agent is told, and the scripted one answers with a question. It waits
  // for the user after the chat closes, here and on the project, until it is
  // answered.
  const asked = pin(page, 'question');
  await expect(asked).toHaveCount(1, { timeout: 30_000 });
  await command(request, { type: 'session.close', sessionId: chat });
  await expect(page.getByTestId('stop-button')).toHaveCount(0);
  await expect(asked).toHaveCount(1);
  await expect(page.getByTestId('project-waiting').first()).toHaveText('1');
  // A question starts folded to its line; the user opens it to answer.
  await asked.locator('[aria-expanded="false"]').first().click();
  await asked.getByRole('radio', { name: /Read it from the environment/ }).click();
  await asked.getByRole('button', { name: /^(Submit|Send|Answer)/ }).click();
  await expect(page.getByTestId('waiting-bar')).toHaveCount(0, { timeout: 30_000 });
  await expect(page.getByTestId('project-waiting')).toHaveCount(0);
});

test('several fold to a count, open with what stops an agent first, and fit a phone', async ({ page, request }) => {
  const chat = await startChat(request, 'Three at once', work);
  await openChat(page, chat, PHONE);
  await askToMerge(request, chat, 'Import orders with every column the warehouse sends and the ones it forgets', 'import.txt');
  // With approval off a proposal is a task at once.
  await setting(request, { setting: 'approval', enabled: true });
  task(chat, ['propose'], await feature(request, chat, 'Archive old orders', 'archive.txt'));
  await expect(page.getByTestId('waiting-line')).toHaveCount(2, { timeout: 30_000 });
  await command(request, { type: 'prompt.send', sessionId: chat, text: 'ask permission' });

  const toggle = page.getByTestId('waiting-bar-toggle');
  await expect(toggle).toHaveText('3 waiting for you', { timeout: 30_000 });
  // Folded lines are hidden rather than removed, so an answer being written stays.
  await expect(page.getByTestId('waiting-line').filter({ visible: true })).toHaveCount(0);
  await page.screenshot({ path: join(SHOTS, 'several-folded-phone.png') });
  await toggle.click();
  await expect(page.getByTestId('waiting-line').filter({ visible: true })).toHaveCount(3);
  // Nothing from the chats before this one still counts.
  await expect(page.getByTestId('project-waiting').first()).toHaveText('3');
  expect(await pastTheEdge(page)).toEqual([]);
  await expect(page.getByTestId('stop-button')).toBeInViewport();
  // Every pin has the same layout: its answers under its words here, beside them on a desktop.
  expect(await layout(page)).toBe('answers under the words');
  await page.screenshot({ path: join(SHOTS, 'several-phone.png') });
  await page.setViewportSize(DESKTOP);
  await settled(page);
  expect(await pastTheEdge(page)).toEqual([]);
  expect(await layout(page)).toBe('answers on the right');
  await page.screenshot({ path: join(SHOTS, 'several-desktop.png') });
});

test('a window left open across an update reloads itself once', async ({ page, request }) => {
  const chat = await startChat(request, 'Left open');
  let version = '';
  let drop: () => void = () => undefined;
  await page.routeWebSocket(/\/api\/live/, (ws) => {
    const server = ws.connectToServer();
    drop = () => void ws.close({ code: 1012 });
    server.onMessage((message) => {
      const frame = JSON.parse(typeof message === 'string' ? message : gunzipSync(message).toString()) as { tag: string; data: string };
      if (frame.tag !== 'server' || !version) return ws.send(message);
      ws.send(JSON.stringify({ ...frame, data: JSON.stringify({ version }) }));
    });
  });
  let loads = 0;
  page.on('load', () => { loads += 1; });
  await openChat(page, chat);
  await page.waitForTimeout(1_500);
  expect(loads).toBe(1);

  // The same version again: the connection is only made again.
  drop();
  await page.waitForTimeout(4_000);
  expect(loads, 'the window reloaded with no update').toBe(1);

  version = '99.0.0';
  drop();
  await expect.poll(() => loads, { timeout: 30_000 }).toBe(2);
  await page.getByTestId('chat-tab').waitFor({ timeout: 60_000 });
  await page.waitForTimeout(3_000);
  expect(loads, 'the window kept reloading').toBe(2);
  await page.screenshot({ path: join(SHOTS, 'reloaded.png') });
});
