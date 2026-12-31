import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { expect, type Page, test } from '@playwright/test';

/**
 * Project settings while a change is not saved: the header with its Save
 * button, and the error when saving fails. The project's settings are first
 * saved in its repository, as older versions could.
 *
 * Run: scripts/workbench-e2e.sh tests/e2e/project-settings-header.spec.ts
 */

const results = 'tests/results/project-settings-header';
const NAME = 'A project with a rather long name for the header of a phone';

let repo = '';
let id = '';

// One worker, so the project and its settings are the one the file made.
test.describe.configure({ mode: 'default' });

test.beforeAll(async ({ playwright, baseURL }) => {
  mkdirSync(results, { recursive: true });
  repo = mkdtempSync(join(tmpdir(), 'project-settings-header-'));
  const git = (...args: string[]) => execFileSync('git', ['-C', repo, '-c', 'user.name=Test', '-c', 'user.email=test@example.test', '-c', 'commit.gpgsign=false', ...args]);
  git('init', '-q', '-b', 'main');
  mkdirSync(join(repo, '.atelier'));
  writeFileSync(join(repo, '.atelier/project.toml'), `schema_version = 1\n\n[project]\ndisplay_name = "${NAME}"\nsummary = "Shared"\n`);
  git('add', '-A');
  git('commit', '-q', '-m', 'project');
  const request = await playwright.request.newContext({ baseURL });
  const made = await request.post('/api/projects', { data: { name: NAME, path: repo } });
  id = ((await made.json()) as { id: string }).id;
  await request.dispose();
});

test.afterAll(async ({ playwright, baseURL }) => {
  const request = await playwright.request.newContext({ baseURL });
  if (id) await request.delete(`/api/projects/${id}`).catch(() => {});
  await request.dispose();
  rmSync(repo, { recursive: true, force: true });
});

/** General with an unsaved change, on an install where Sift is enabled. */
async function changed(page: Page) {
  await page.route('**/api/settings/sift/enabled', (route) => route.fulfill({ json: { enabled: true, error: null } }));
  await page.goto(`/project?id=${id}&settings=project`);
  await page.getByLabel('Project summary').fill('Changed');
  await expect(page.getByTestId('project-settings-save')).toBeVisible();
  await page.waitForLoadState('networkidle');
}

for (const [size, use] of Object.entries({
  phone: { viewport: { width: 360, height: 780 }, hasTouch: true, isMobile: true },
  desktop: { viewport: { width: 1440, height: 900 } },
})) {
  test.describe(size, () => {
    test.use(use);

    test(`${size}: Save ends the header and Sift is not in it`, async ({ page }) => {
      await changed(page);
      await page.screenshot({ path: join(results, `${size}.png`) });
      const bar = (await page.getByTestId('settings-bar').boundingBox())!;
      const save = (await page.getByTestId('project-settings-save').boundingBox())!;
      const title = (await page.getByRole('heading', { level: 1 }).boundingBox())!;
      expect.soft(bar.x + bar.width - (save.x + save.width), 'space right of Save').toBeLessThanOrEqual(16);
      expect.soft(save.height, 'height of Save').toBeLessThanOrEqual(32);
      expect.soft(title.x + title.width, 'the title ends before Save').toBeLessThanOrEqual(save.x);
      await expect.soft(page.getByTestId('settings-bar').getByRole('link', { name: 'Sift' })).toHaveCount(0);
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
    });

    test(`${size}: an error with a long path stays inside its toast`, async ({ page }) => {
      const path = `/home/someone/.local/share/atelier/projects/${'c4778211d700f6be'.repeat(4)}/project.toml`;
      await page.route(`**/api/projects/${id}/settings`, (route) =>
        route.request().method() === 'PATCH' ? route.fulfill({ status: 400, json: { error: `${path} could not be written` } }) : route.fallback());
      await changed(page);
      await page.getByTestId('project-settings-save').click();
      const message = page.getByTestId('toast-message');
      await expect(message).toContainText('could not be written');
      await page.getByTestId('toast').evaluate((el) => Promise.all(el.getAnimations().map((one) => one.finished)));
      await page.screenshot({ path: join(results, `${size}-error.png`) });
      await expect.soft(message).not.toContainText('API error');
      expect(await message.evaluate((el) => el.scrollWidth - el.clientWidth), 'text cut off at the right').toBeLessThanOrEqual(0);
    });
  });
}

test('Save works with the keyboard and leaves the repository as it was', async ({ page, request }) => {
  await changed(page);
  await expect(page.getByText('Settings location')).toHaveCount(0);
  await page.getByRole('button', { name: 'Save', exact: true }).focus();
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('project-settings-save')).toBeHidden();
  const saved = await (await request.get(`/api/projects/${id}/settings`)).json();
  expect(saved.manifest.project.summary).toBe('Changed');
  expect(saved.path.startsWith(repo)).toBe(false);
  expect(execFileSync('git', ['-C', repo, 'status', '--porcelain', '--untracked-files=all']).toString()).toBe('');
});
