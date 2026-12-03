import { execFileSync } from 'node:child_process';
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type APIRequestContext } from '@playwright/test';

import { aChatSomebodyElseIsIn } from './fixture-external';
import { openGitView } from './open-git-view';

/**
 * The diff opens on a checkout with thousands of untracked files.
 *
 * A checkout whose `.gitignore` misses its build output can have tens of
 * thousands of untracked files. The diff ran git once for each, spent the
 * folder's launch budget, and showed "Atelier is starting git too often"
 * instead of the diff. It now lists every file, shows a bounded amount of
 * them, and loads a file it left out when the reader asks.
 *
 * Run: scripts/workbench-e2e.sh tests/e2e/the-diff-opens-on-thousands-of-untracked-files.spec.ts
 * With DIFF_E2E_BEFORE=1 it only records how the view looks, for a build
 * without the fix.
 */

const SHOTS = 'tests/results';
const WAY_IN_MS = 120_000;
const FIXTURE = join(__dirname, '..', '.diff-at-scale-run');
const REPO = join(FIXTURE, 'repo');
const BEFORE = process.env.DIFF_E2E_BEFORE === '1';

function git(cwd: string, ...args: string[]): string {
  return execFileSync('git', args, { cwd, encoding: 'utf8' }).trim();
}

function seedRepository(): void {
  rmSync(FIXTURE, { recursive: true, force: true });
  mkdirSync(join(FIXTURE, 'no-hooks'), { recursive: true });
  mkdirSync(join(REPO, '.atelier'), { recursive: true });
  git(REPO, 'init', '-b', 'main');
  git(REPO, 'config', '--local', 'user.name', 'Diff At Scale Fixture');
  git(REPO, 'config', '--local', 'user.email', 'diff-at-scale@example.invalid');
  git(REPO, 'config', '--local', 'commit.gpgsign', 'false');
  git(REPO, 'config', '--local', 'core.hooksPath', join(FIXTURE, 'no-hooks'));
  writeFileSync(
    join(REPO, '.atelier', 'project.toml'),
    ['schema_version = 1', '', '[project]', 'display_name = "diff-at-scale"', '', '[git]', 'completed_work_branch = "main"', ''].join('\n'),
  );
  writeFileSync(join(REPO, '.gitignore'), ['.worktrees/', ''].join('\n'));
  writeFileSync(join(REPO, 'app.ts'), 'export const answer = 41;\n');
  git(REPO, 'add', '-A');
  git(REPO, 'commit', '-m', 'start');
  writeFileSync(join(REPO, 'app.ts'), 'export const answer = 42;\n');
  // A large generated file, first by path so it is near the top of the diff.
  const line = 'a line of generated output\n';
  writeFileSync(join(REPO, 'aa-generated.log'), line.repeat(Math.ceil((3 * 1024 * 1024) / line.length)));
  // Build output nobody told git to ignore.
  const out = join(REPO, 'target-audit');
  mkdirSync(out, { recursive: true });
  for (let n = 0; n < 3_000; n++) writeFileSync(join(out, `${String(n).padStart(4, '0')}.json`), `{"n": ${n}}\n`);
}

async function fixtureProject(request: APIRequestContext): Promise<{ id: string; path: string }> {
  const listed = (await (await request.get('/api/projects?include_test=true')).json()) as { id: string; path: string }[];
  const had = listed.find((p) => p.path === REPO);
  if (had) return had;
  const made = await request.post('/api/projects', { data: { name: 'diff-at-scale', path: REPO, isTest: true } });
  expect(made.status(), `could not make a project: ${await made.text()}`).toBe(201);
  return (await made.json()) as { id: string; path: string };
}

test.describe('the diff on a checkout with thousands of untracked files', () => {
  test.describe.configure({ timeout: 300_000 });

  test.beforeAll(() => {
    mkdirSync(SHOTS, { recursive: true });
    seedRepository();
  });

  test.afterAll(() => {
    rmSync(FIXTURE, { recursive: true, force: true });
  });

  {
    test('opens, and loads a file it left out, at desktop and phone widths', async ({ page, request }) => {
      await page.setViewportSize({ width: 1440, height: 900 });
      // At phone width the rail lies over the diff, so it is shut first.
      const phone = async () => {
        await page.setViewportSize({ width: 390, height: 844 });
        const rail = page.getByTestId('chat-right-rail');
        if ((await rail.getAttribute('data-open')) === 'true') await page.getByTestId('chat-right-rail-toggle').click();
        await page.waitForTimeout(800);
      };
      await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
        if (route.request().method() !== 'GET') return route.continue();
        const url = new URL(route.request().url());
        url.searchParams.set('include_test', 'true');
        await route.continue({ url: url.toString() });
      });

      const project = await fixtureProject(request);
      const chat = aChatSomebodyElseIsIn(REPO, 'Show me what changed');
      const tag = BEFORE ? 'before' : 'after';

      try {
        const listed = page.waitForResponse((r) => r.url().includes('/api/workbench/restore') && r.ok(), {
          timeout: WAY_IN_MS,
        });
        await page.goto(`/project?id=${project.id}&tab=chat`);
        await listed;
        const row = page.locator(`[data-testid="restore-row"][data-external-id="${chat.id}"]`);
        await row.waitFor({ timeout: WAY_IN_MS });
        await row.getByTestId('row-name').click();
        await page.getByTestId('chat-tab').waitFor({ timeout: WAY_IN_MS });

        await openGitView(page);
        await expect(page.getByTestId('git-view')).toBeVisible({ timeout: 60_000 });
        await page.getByTestId('git-diff-toggle').click();
        const view = page.getByTestId('git-diff-view');
        await expect(view).toBeVisible({ timeout: 60_000 });
        const section = (path: string) => page.locator(`[data-testid="git-diff-file"][data-path="${path}"]`);

        if (BEFORE) {
          await expect(page.getByTestId('git-diff-error').or(section('app.ts'))).toBeVisible({ timeout: 60_000 });
          await page.waitForTimeout(1_000);
          await page.screenshot({ path: `${SHOTS}/diff-at-scale-${tag}-desktop.png` });
          await phone();
          await page.screenshot({ path: `${SHOTS}/diff-at-scale-${tag}-phone.png` });
          return;
        }

        await expect(section('app.ts')).toBeVisible({ timeout: 60_000 });
        await expect(page.getByTestId('git-diff-error')).toHaveCount(0);
        const big = section('aa-generated.log');
        await expect(big.getByTestId('git-diff-omitted')).toHaveText('Not shown: 3.0 MB');
        await page.screenshot({ path: `${SHOTS}/diff-at-scale-${tag}-desktop.png` });

        await big.getByTestId('git-diff-load').click();
        await expect(big.getByTestId('git-diff-omitted')).toHaveCount(0, { timeout: 30_000 });
        await expect(big).toContainText('a line of generated output');
        await expect(page.getByTestId('git-diff-error')).toHaveCount(0);
        await page.screenshot({ path: `${SHOTS}/diff-at-scale-loaded-desktop.png` });

        // Still the diff, and still loaded, after the view reads itself again.
        await page.waitForTimeout(6_000);
        await expect(big.getByTestId('git-diff-omitted')).toHaveCount(0);
        await expect(page.getByTestId('git-diff-error')).toHaveCount(0);

        await phone();
        await expect(big).toBeVisible();
        await page.screenshot({ path: `${SHOTS}/diff-at-scale-${tag}-phone.png` });
      } finally {
        chat.forget();
        await request.delete(`/api/projects/${project.id}`);
      }
    });
  }
});
