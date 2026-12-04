import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { expect, test, type APIRequestContext } from '@playwright/test';


/**
 * A worktree's size is measured only when its Measure button is pressed. The
 * row then shows the size, and at phone and desktop widths every Measure
 * button and size stays inside the list.
 *
 * Run: scripts/workbench-e2e.sh tests/e2e/a-worktree-is-measured-on-request.spec.ts
 */
const RUN = process.env.WORKBENCH_E2E_RUN ?? join(__dirname, '..', '.e2e-run-worktree-measure');
const SHOTS = join(RUN, 'shots');
const WAIT = 60_000;


function git(at: string, ...args: string[]): string {
  return execFileSync('git', args, { cwd: at, stdio: 'pipe' }).toString();
}

async function command(request: APIRequestContext, data: Record<string, unknown>): Promise<unknown> {
  const response = await request.post('/api/workbench/command', { data });
  const text = await response.text();
  expect(response.status(), text).toBe(200);
  return JSON.parse(text);
}


for (const [label, width, height] of [['desktop', 1400, 900], ['phone', 390, 844]] as const) {
  test(`${label}: a worktree is measured when its button is pressed and the row fits`, async ({ page, request }) => {
    test.setTimeout(180_000);
    await page.setViewportSize({ width: 1400, height: 900 });
    const base = realpathSync(mkdtempSync(join(tmpdir(), 'atelier-wtm-')));
    const main = join(base, 'main');
    mkdirSync(main);
    git(main, 'init', '-q', '-b', 'main', '.');
    git(main, 'config', 'user.name', 'Atelier Tester');
    git(main, 'config', 'user.email', 'tester@atelier.test');
    git(main, 'config', 'commit.gpgsign', 'false');
    mkdirSync(join(main, '.atelier'));
    writeFileSync(join(main, '.atelier', 'project.toml'),
      `schema_version = 1\n\n[project]\ndisplay_name = "worktree-measure-${label}"\nsummary = ""\n`);
    writeFileSync(join(main, 'README.md'), 'hello\n');
    git(main, 'add', '.');
    git(main, 'commit', '-qm', 'seed');
    const long = 'a-rather-long-worktree-name-for-measuring';
    git(main, 'worktree', 'add', '-q', '-b', long, `../${long}`);
    writeFileSync(join(base, long, 'data.bin'), Buffer.alloc(3 * 1024 * 1024));

    await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
      if (route.request().method() !== 'GET') return route.continue();
      const url = new URL(route.request().url());
      url.searchParams.set('include_test', 'true');
      await route.continue({ url: url.toString() });
    });
    const made = await request.post('/api/projects', { data: { name: `worktree-measure-${label}`, path: main, isTest: true } });
    expect(made.status(), await made.text()).toBe(201);
    const project = (await made.json()) as { id: string; path: string };
    const sessionId = `worktree-measure-${label}`;

    try {
      mkdirSync(SHOTS, { recursive: true });
      await command(request, {
        type: 'session.open', sessionId, externalId: `${sessionId}-provider`, provider: 'codex',
        projectId: project.id, projectPath: project.path, cwd: main, title: 'Measure chat',
        lastActiveAt: new Date().toISOString(),
      });
      await page.goto(`/project?id=${project.id}&tab=chat`);
      const chatRow = page.locator(`[data-testid="restore-row"][data-row-key="${sessionId}"]`);
      await chatRow.waitFor({ timeout: WAIT });
      await chatRow.getByTestId('row-name').click();
      await expect(page.getByTestId('chat-tab')).toHaveAttribute('data-session-id', sessionId, { timeout: WAIT });
      await page.setViewportSize({ width, height });
      if (label === 'phone') {
        const rail = page.getByTestId('chat-right-rail');
        if (await rail.getAttribute('data-open') === 'true') await page.getByTestId('chat-right-rail-toggle').click({ force: true });
        await page.getByTestId('chat-status-line').getByRole('button', { name: 'Show all chips' }).click();
      }
      await page.getByTestId('chat-folder-chip').click();
      const popup = page.getByTestId('worktree-popup');
      await expect(popup).toBeVisible({ timeout: WAIT });
      const row = popup.locator(`[data-testid="worktree-row"][data-name="${long}"]`);
      if (process.env.MEASURE_E2E_BEFORE) {
        // The list as it was, for the before picture only.
        await expect(row).toBeVisible({ timeout: WAIT });
        await expect(popup).toHaveCSS('opacity', '1');
        await page.screenshot({ path: join(SHOTS, `measure-${label}-before.png`) });
        return;
      }
      const button = row.getByRole('button', { name: `Measure ${long}` });
      await expect(button).toBeVisible({ timeout: WAIT });
      await expect(row).not.toContainText(/\d (KB|MB|GB)/);
      await page.screenshot({ path: join(SHOTS, `measure-${label}-before.png`) });

      await button.click();
      await expect(row).toContainText('3 MB', { timeout: WAIT });
      await expect(popup).toHaveCSS('opacity', '1');
      const box = (await popup.boundingBox())!;
      expect(box.x, 'the list starts off screen').toBeGreaterThanOrEqual(0);
      expect(box.x + box.width, 'the list overflows the screen').toBeLessThanOrEqual(width);
      for (const control of await popup.getByRole('button', { name: /^Measure / }).all()) {
        const at = (await control.boundingBox())!;
        expect(at.x + at.width, 'a Measure button is cut off').toBeLessThanOrEqual(box.x + box.width);
      }
      await page.screenshot({ path: join(SHOTS, `measure-${label}-after.png`) });
    } finally {
      await request.delete(`/api/projects/${project.id}`);
      rmSync(base, { recursive: true, force: true, maxRetries: 20, retryDelay: 250 });
    }
  });
}
