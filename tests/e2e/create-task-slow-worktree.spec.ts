/**
 * Create task in a new worktree, in a project whose checkout takes longer than
 * the screen waits for an answer (a large repository): the answer comes back
 * at once with no "Couldn't answer" error, the proposal becomes a task, and
 * the chat moves into the new worktree once the checkout ends.
 *
 * Run: scripts/workbench-e2e.sh tests/e2e/create-task-slow-worktree.spec.ts
 */
import { execFileSync } from 'node:child_process';
import { chmodSync, existsSync, mkdirSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type APIRequestContext } from '@playwright/test';

const ROOT = join(__dirname, '..', '.workbench-run-slow-worktree');
const SHOTS = 'tests/results/create-task-slow-worktree';
/** Longer than the 10 s the screen waits for an answer. */
const CHECKOUT_S = 15;

let project: { id: string } | null = null;
let folder = '';
const git = (cwd: string, ...args: string[]) => execFileSync('git', args, { cwd }).toString().trim();

test.describe.configure({ mode: 'serial', timeout: 180_000 });

test.beforeAll(async ({ request }) => {
  mkdirSync(SHOTS, { recursive: true });
  rmSync(ROOT, { recursive: true, force: true });
  folder = join(ROOT, 'shop');
  mkdirSync(folder, { recursive: true });
  folder = realpathSync(folder);
  git(folder, 'init', '-q', '-b', 'main');
  writeFileSync(join(folder, 'README.md'), 'shop\n');
  git(folder, 'add', '.');
  git(folder, '-c', 'user.name=t', '-c', 'user.email=t@t', 'commit', '-q', '-m', 'init');
  // Every checkout, a new worktree's included, takes CHECKOUT_S seconds and
  // prints progress the way git does on a large repository.
  const hook = join(folder, '.git/hooks/post-checkout');
  writeFileSync(hook, `#!/bin/sh\nfor i in $(seq ${CHECKOUT_S}); do echo "Updating files: $i" >&2; sleep 1; done\n`);
  chmodSync(hook, 0o755);
  const made = await request.post('/api/projects', { data: { name: 'Shop', path: folder, isTest: true } });
  expect(made.status(), await made.text()).toBe(201);
  project = await made.json();
});

test.afterAll(async ({ request }) => {
  if (project) await request.delete(`/api/projects/${project.id}`);
  rmSync(ROOT, { recursive: true, force: true });
});

async function cwdOf(request: APIRequestContext, id: string): Promise<string> {
  const got = await request.get(`/api/workbench/session/${id}`);
  const cwd = ((await got.json()) as { cwd: string }).cwd;
  return existsSync(cwd) ? realpathSync(cwd) : cwd;
}

/** A proposal from chat `id`, posted the way `atelier task propose` posts it. */
async function propose(request: APIRequestContext, id: string): Promise<number> {
  const listing = (await (await request.get(`/api/workbench/task-types?session=${id}`)).json()) as { types: { name: string; items: { id: string; text: string }[] }[] };
  const decisions = Object.fromEntries(listing.types.map((kind) => [kind.name, `${kind.name} fits or not`]));
  const feature = listing.types.find((kind) => kind.name === 'feature')!;
  const payload = {
    type: 'feature', title: 'Write done', why: 'An end to end test of a slow worktree', decisions,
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

test('Create task in a new worktree answers at once when the checkout is slow, and the chat still moves', async ({ page, request }) => {
  const started = await request.post('/api/workbench/command', {
    data: { type: 'session.start', projectId: project!.id, projectPath: folder, provider: 'claude', permissionMode: 'default' },
  });
  expect(started.ok(), await started.text()).toBe(true);
  const id = ((await started.json()) as { id: string }).id;
  writeFileSync(join(folder, 'check.sh'), "test -f done.txt || { echo 'DONE_MISSING'; exit 1; }\n");
  await propose(request, id);

  await page.setViewportSize({ width: 1280, height: 900 });
  await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
    if (route.request().method() !== 'GET') return route.continue();
    const url = new URL(route.request().url());
    url.searchParams.set('include_test', 'true');
    await route.continue({ url: url.toString() });
  });
  await page.goto(`/project?id=${project!.id}&tab=chat&chat=${id}`);
  const bar = page.getByTestId('waiting-bar');
  await expect(bar.getByRole('button', { name: 'Create task' })).toBeVisible({ timeout: 60_000 });
  await expect(bar.getByTestId('work-in-line').or(bar.getByRole('button', { name: 'Where to work' })).first()).toBeVisible();
  await page.screenshot({ path: `${SHOTS}/before.png` });

  const clicked = Date.now();
  await bar.getByRole('button', { name: 'Create task' }).click();
  // The answer is back before the checkout could have ended: the Create task
  // button leaves the bar and no error is drawn.
  await expect(bar.getByRole('button', { name: 'Create task' }), 'SLOW_WORKTREE the proposal still waits').toHaveCount(0, { timeout: 8_000 });
  expect(Date.now() - clicked, 'SLOW_WORKTREE the answer waited for the checkout').toBeLessThan(CHECKOUT_S * 1000);
  await expect(page.getByText(/Couldn't answer/), 'SLOW_WORKTREE the screen shows an error').toHaveCount(0);
  await page.screenshot({ path: `${SHOTS}/answered.png` });

  // The checkout ends after the screen would have stopped waiting; the chat
  // still moves into the new worktree on the task's branch.
  await expect.poll(() => cwdOf(request, id), { timeout: 90_000 }).not.toBe(folder);
  const moved = await cwdOf(request, id);
  expect(git(moved, 'rev-parse', '--abbrev-ref', 'HEAD')).toMatch(/^task\/\d+-write-done$/);
  expect(existsSync(join(moved, 'check.sh')), 'SLOW_WORKTREE the check file did not go with the chat').toBe(true);
  await expect(page.getByText(/Couldn't answer/)).toHaveCount(0);
  await page.screenshot({ path: `${SHOTS}/moved.png` });
});
