/**
 * Live: real Claude chats move between worktrees.
 *
 * - An agent runs `atelier chat move --new BRANCH`; when its turn ends the app
 *   makes the worktree, moves the chat and tells the agent, which then works there.
 * - An agent runs `atelier chat move NAME` to an existing worktree.
 * - Create task with Work in: New worktree moves the chat and its uncommitted
 *   check file, and the agent's task work lands in the new worktree.
 * - A message starting with @task, sent with the chip set to a worktree,
 *   moves the chat before the agent reads it.
 * - Create task into a worktree that changed the check file itself is refused.
 *
 * Run: BEADS_E2E_LIVE_PROVIDERS=1 PATH="$PWD/server/target/debug:$PATH" scripts/workbench-e2e.sh tests/e2e/a-chat-works-where-its-task-starts.spec.ts
 * (this build's `atelier` first on PATH, so the agents run the command under test).
 */
import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

const ROOT = join(__dirname, '..', '.workbench-run-work-in-live');
const SHOTS = 'tests/results/task-work-in';
const TURN_MS = 240_000;
const CHECK = "test -f done.txt || { echo 'DONE_MISSING'; exit 1; }\n";

let project: { id: string; path: string } | null = null;
let folder = '';
const git = (cwd: string, ...args: string[]) => execFileSync('git', args, { cwd }).toString().trim();

test.describe('a chat works where its task starts', () => {
  test.describe.configure({ mode: 'serial', timeout: 900_000 });
  test.skip(process.env.BEADS_E2E_LIVE_PROVIDERS !== '1', 'needs a live provider: a real agent runs atelier chat move');

  test.beforeAll(async ({ request }) => {
    rmSync(ROOT, { recursive: true, force: true });
    folder = join(ROOT, 'shop');
    mkdirSync(folder, { recursive: true });
    folder = realpathSync(folder);
    git(folder, 'init', '-q', '-b', 'main');
    writeFileSync(join(folder, 'README.md'), 'shop\n');
    git(folder, 'add', '.');
    git(folder, '-c', 'user.name=t', '-c', 'user.email=t@t', 'commit', '-q', '-m', 'init');
    git(folder, 'worktree', 'add', '-q', '-b', 'fix/badge', 'worktrees/fix-badge');
    const made = await request.post('/api/projects', { data: { name: 'Shop', path: folder, isTest: true } });
    expect(made.status(), await made.text()).toBe(201);
    project = await made.json();
  });

  test.afterAll(async ({ request }) => {
    if (project) await request.delete(`/api/projects/${project.id}`);
    rmSync(ROOT, { recursive: true, force: true });
  });

  async function startChat(request: APIRequestContext): Promise<string> {
    const started = await request.post('/api/workbench/command', {
      data: { type: 'session.start', projectId: project!.id, projectPath: folder, provider: 'claude', permissionMode: 'bypassPermissions' },
    });
    expect(started.ok(), await started.text()).toBe(true);
    return ((await started.json()) as { id: string }).id;
  }

  async function cwdOf(request: APIRequestContext, id: string): Promise<string> {
    const got = await request.get(`/api/workbench/session/${id}`);
    const cwd = ((await got.json()) as { cwd: string }).cwd;
    return existsSync(cwd) ? realpathSync(cwd) : cwd;
  }

  async function send(request: APIRequestContext, sessionId: string, text: string) {
    const sent = await request.post('/api/workbench/command', { data: { type: 'prompt.send', sessionId, text } });
    expect(sent.ok(), await sent.text()).toBe(true);
  }

  async function openChat(page: Page, id: string) {
    await page.setViewportSize({ width: 1280, height: 900 });
    await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
      if (route.request().method() !== 'GET') return route.continue();
      const url = new URL(route.request().url());
      url.searchParams.set('include_test', 'true');
      await route.continue({ url: url.toString() });
    });
    await page.goto(`/project?id=${project!.id}&tab=chat&chat=${id}`);
    await page.getByTestId('chat-tab').waitFor({ timeout: 120_000 });
  }

  /** The chat's folder chip, naming worktree `name`. */
  const chipNames = (page: Page, name: string) => page.getByRole('button', { name: `Worktrees (this chat: ${name})` });

  /** A real agent proposal from chat `id`, as `atelier task propose` sends it. */
  async function propose(request: APIRequestContext, id: string, title: string): Promise<number> {
    const listing = (await (await request.get(`/api/workbench/task-types?session=${id}`)).json()) as { types: { name: string; items: { id: string; text: string }[] }[] };
    const decisions = Object.fromEntries(listing.types.map((kind) => [kind.name, `${kind.name} fits or not`]));
    const feature = listing.types.find((kind) => kind.name === 'feature')!;
    const payload = {
      type: 'feature', title, why: 'An end to end test of Work in', decisions,
      plan: {
        outcome: 'done.txt exists',
        criteria: [{ id: 'done', text: 'done.txt exists', checks: [{ name: 'done', command: 'sh check.sh', kind: 'test', given: 'the folder', when: 'the check runs', then: 'done.txt is there', red: 'DONE_MISSING', files: ['check.sh'] }] }],
        requirements: feature.items.map((item) => ({ id: item.id, text: item.text, declined: 'not needed in this test' })),
      },
    };
    const answer = await request.post('/api/workbench/task', { data: { action: 'propose', actor: 'agent', session: id, payload } });
    expect(answer.ok(), await answer.text()).toBe(true);
    return ((await answer.json()) as { proposal: { id: number } }).proposal.id;
  }

  test('an agent moves its own chat into a new worktree and works there', async ({ page, request }) => {
    const id = await startChat(request);
    await openChat(page, id);
    await send(request, id,
      'This is a test of moving chats. Run exactly one Bash command: atelier chat move --new e2e/self-move\n'
      + 'Then end your reply at once with the single word MOVING.\n'
      + 'When Atelier later tells you this chat moved, run pwd and reply with exactly HERE followed by its output.');
    await expect.poll(() => cwdOf(request, id), { timeout: TURN_MS }).not.toBe(folder);
    const moved = await cwdOf(request, id);
    expect(git(moved, 'rev-parse', '--abbrev-ref', 'HEAD')).toBe('e2e/self-move');
    await expect(page.getByText(/^Moved to /).first()).toBeVisible({ timeout: TURN_MS });
    await expect(page.getByTestId('assistant-message').filter({ hasText: `HERE ${moved}` })).toBeVisible({ timeout: TURN_MS });
    await expect(chipNames(page, 'e2e-self-move'), 'FOLDER_CHIP still names the old folder').toBeVisible({ timeout: 30_000 });
    await page.screenshot({ path: `${SHOTS}/live-agent-move-new.png` });
  });

  test('an agent moves its own chat into an existing worktree by name', async ({ page, request }) => {
    const id = await startChat(request);
    await openChat(page, id);
    await send(request, id,
      'This is a test of moving chats. Run exactly one Bash command: atelier chat move fix-badge\n'
      + 'Then end your reply at once with the single word MOVING.\n'
      + 'When Atelier later tells you this chat moved, run pwd and reply with exactly HERE followed by its output.');
    const badge = realpathSync(join(folder, 'worktrees/fix-badge'));
    await expect.poll(() => cwdOf(request, id), { timeout: TURN_MS }).toBe(badge);
    await expect(page.getByTestId('assistant-message').filter({ hasText: `HERE ${badge}` })).toBeVisible({ timeout: TURN_MS });
    await expect(chipNames(page, 'fix-badge'), 'FOLDER_CHIP still names the old folder').toBeVisible({ timeout: 30_000 });
    await page.screenshot({ path: `${SHOTS}/live-agent-move-existing.png` });
  });

  test('Create task in a new worktree moves the chat and its check file, and the work lands there', async ({ page, request }) => {
    const id = await startChat(request);
    await send(request, id, 'Reply with exactly READY and nothing else.');
    await openChat(page, id);
    await expect(page.getByTestId('assistant-message').filter({ hasText: 'READY' })).toBeVisible({ timeout: TURN_MS });
    writeFileSync(join(folder, 'check.sh'), CHECK);
    const proposal = await propose(request, id, 'Write done');
    // Posted the way `atelier task propose` posts it, so it shows in the waiting bar.
    const card = page.getByTestId('waiting-bar');
    await expect(card.getByRole('button', { name: 'Where to work' })).toBeVisible({ timeout: 60_000 });
    await card.getByRole('button', { name: 'Where to work' }).click();
    await expect(page.getByRole('menuitemradio', { name: /New worktree/ })).toHaveAttribute('aria-checked', 'true');
    await page.screenshot({ path: `${SHOTS}/live-proposal.png` });
    await page.keyboard.press('Escape');
    await expect(page.getByRole('menu')).toHaveCount(0);
    await card.getByRole('button', { name: 'Create task' }).click();
    await expect.poll(() => cwdOf(request, id), { timeout: 60_000 }).not.toBe(folder);
    const moved = await cwdOf(request, id);
    const branch = git(moved, 'rev-parse', '--abbrev-ref', 'HEAD');
    expect(branch).toMatch(/^task\/\d+-write-done$/);
    expect(readFileSync(join(moved, 'check.sh'), 'utf8')).toBe(CHECK);
    expect(proposal).toBeGreaterThan(0);
    // The agent is told to do the task; its work is in the worktree, not the project folder.
    await expect.poll(() => existsSync(join(moved, 'done.txt')), { timeout: 600_000, intervals: [5_000] }).toBe(true);
    expect(existsSync(join(folder, 'done.txt'))).toBe(false);
    await expect(chipNames(page, moved.split('/').pop()!), 'FOLDER_CHIP still names the old folder').toBeVisible({ timeout: 30_000 });
    await page.screenshot({ path: `${SHOTS}/live-task-created.png` });
    rmSync(join(folder, 'check.sh'), { force: true });
  });

  test('@task with the chip set to a worktree moves the chat before the agent reads it', async ({ page, request }) => {
    const id = await startChat(request);
    await send(request, id, 'Reply with exactly READY and nothing else.');
    await openChat(page, id);
    await expect(page.getByTestId('assistant-message').filter({ hasText: 'READY' })).toBeVisible({ timeout: TURN_MS });
    const composer = page.getByRole('textbox').last();
    await composer.fill('@task This is only a test: do not create or propose a task. Run pwd and reply with exactly HERE followed by its output.');
    const chip = page.getByRole('button', { name: /^Where to work: / });
    await expect(chip).toBeVisible();
    await chip.click();
    await page.getByRole('menuitemradio', { name: /fix-badge/ }).click();
    await expect(chip).toContainText('fix-badge');
    await page.screenshot({ path: `${SHOTS}/live-composer.png` });
    await composer.press('Enter');
    const badge = realpathSync(join(folder, 'worktrees/fix-badge'));
    await expect.poll(() => cwdOf(request, id), { timeout: 60_000 }).toBe(badge);
    await expect(page.getByTestId('assistant-message').filter({ hasText: `HERE ${badge}` })).toBeVisible({ timeout: TURN_MS });
    await expect(chipNames(page, 'fix-badge'), 'FOLDER_CHIP still names the old folder').toBeVisible({ timeout: 30_000 });
    await page.screenshot({ path: `${SHOTS}/live-composer-sent.png` });
  });

  test('Create task into a worktree with its own change to the check file is refused', async ({ page, request }) => {
    const id = await startChat(request);
    await send(request, id, 'Reply with exactly READY and nothing else.');
    await openChat(page, id);
    await expect(page.getByTestId('assistant-message').filter({ hasText: 'READY' })).toBeVisible({ timeout: TURN_MS });
    git(folder, 'worktree', 'add', '-q', '-b', 'side', 'worktrees/side');
    const side = realpathSync(join(folder, 'worktrees/side'));
    writeFileSync(join(side, 'check.sh'), 'mine\n');
    writeFileSync(join(folder, 'check.sh'), CHECK);
    await propose(request, id, 'Clash');
    const card = page.getByTestId('waiting-bar');
    await expect(card.getByRole('button', { name: 'Where to work' })).toBeVisible({ timeout: 60_000 });
    await card.getByRole('button', { name: 'Where to work' }).click();
    await page.getByRole('menuitemradio', { name: /side/ }).click();
    await card.getByRole('button', { name: 'Create task' }).click();
    await expect(page.getByText(/side has its own uncommitted changes to check\.sh/).first()).toBeVisible({ timeout: 30_000 });
    expect(readFileSync(join(side, 'check.sh'), 'utf8')).toBe('mine\n');
    expect(await cwdOf(request, id)).toBe(folder);
    await expect(card.getByRole('button', { name: 'Create task' })).toBeVisible();
    await expect(page.getByRole('menu')).toHaveCount(0);
    await page.screenshot({ path: `${SHOTS}/live-refused.png` });
    rmSync(join(folder, 'check.sh'), { force: true });
  });
});
