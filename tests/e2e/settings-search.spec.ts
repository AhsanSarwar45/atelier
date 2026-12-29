/**
 * Finding a setting: the search over every settings page, the links between
 * related pages, old addresses, and the question before unsaved text is lost.
 */
import { execFileSync } from 'node:child_process';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { expect, test, type Page } from '@playwright/test';

import { appPages, projectPages, settingsHref, type SettingsPageDef } from '../../src/components/settings/settings-map';

interface Schema {
  pages: { id: string; label: string; groups: { settings: { label: string; scopes?: string[] }[] }[] }[];
  writes: Record<string, unknown[]>;
}

const body = (page: Page) => page.getByTestId('settings-body');
const field = (page: Page) => page.getByTestId('settings-search');

/** The labels no visible text on the open page has. */
const missing = (page: Page, labels: string[]) =>
  body(page).evaluate((root, wanted) => {
    const seen = new Set<string>();
    const texts = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    while (texts.nextNode()) {
      const { textContent, parentElement } = texts.currentNode;
      if (parentElement?.getClientRects().length && !parentElement.closest('[role="tablist"], select, button')) seen.add(textContent!.trim());
    }
    return wanted.filter((label) => !seen.has(label));
  }, labels);

/** The menu page of each provider that has settings, with the settings its schema lists. */
async function providerPages(page: Page, scope: 'account' | 'project'): Promise<SettingsPageDef[]> {
  await page.goto('/settings');
  const rows = page.locator('[data-testid^="settings-section-"]');
  const own = new Set(appPages().map((p) => p.id));
  await expect.poll(() => rows.count()).toBeGreaterThan(own.size + 1);
  const ids = (await rows.evaluateAll((all) => all.map((row) => row.getAttribute('data-testid')!.replace('settings-section-', '')))).filter((id) => !own.has(id));
  return Promise.all(ids.map(async (id) => {
    const schema = (await (await page.request.get(`/api/providers/${id}/settings-schema`)).json()) as Schema;
    const tabs = schema.pages
      .map(({ id: tab, label, groups }) => ({ id: tab, label, settings: groups.flatMap((g) => g.settings).filter((s) => !s.scopes || s.scopes.includes(scope)) }))
      .filter((tab) => tab.settings.length);
    return { id, label: id, group: 'Providers', tabs: schema.writes[scope].length ? tabs : [] };
  }));
}

/** Opens every page and tab with settings and gives each setting that is not on it. */
async function lost(page: Page, scope: 'app' | 'project', pages: SettingsPageDef[], project: string | null) {
  const out: string[] = [];
  for (const def of pages) {
    for (const { id, settings = [] } of [{ id: undefined, settings: def.settings }, ...(def.tabs ?? [])]) {
      // Sift's other settings are drawn once it is enabled: tests/e2e/sift/switch.spec.ts.
      const labels = settings.map((s) => s.label).filter((label) => def.id !== 'sift' || label === 'Enable Sift');
      if (!labels.length) continue;
      await page.goto(settingsHref(scope, { page: def.id, tab: id }, project));
      await expect.poll(() => missing(page, labels), { timeout: 8000 }).toEqual([]).catch(async () => {
        out.push(`${def.id}/${id ?? ''}: ${(await missing(page, labels)).join(', ')}`);
      });
    }
  }
  return out;
}

let folder: string;
let project: string;
test.beforeAll(async ({ request }) => {
  folder = mkdtempSync(join(tmpdir(), 'atelier-settings-search-'));
  execFileSync('git', ['init', '-q', '-b', 'main', folder]);
  project = ((await (await request.post('/api/projects', { data: { name: 'Settings search', path: folder } })).json()) as { id: string }).id;
});
test.afterAll(async ({ request }) => {
  await request.delete(`/api/projects/${project}`);
  rmSync(folder, { recursive: true, force: true });
});

test('every app setting the search lists is on the page it opens', async ({ page }) => {
  test.setTimeout(120_000);
  expect(await lost(page, 'app', appPages(await providerPages(page, 'account')), null)).toEqual([]);
});

test('every project setting the search lists is on the page it opens', async ({ page }) => {
  test.setTimeout(120_000);
  expect(await lost(page, 'project', projectPages(await providerPages(page, 'project')), project)).toEqual([]);
});

test('Ctrl+K, words, arrows and Enter open a setting on another page', async ({ page }) => {
  await page.goto('/settings?section=general');
  await expect(page.getByTestId('settings-nav')).toBeVisible();
  await page.keyboard.press('Control+k');
  await expect(field(page)).toBeFocused();
  await page.keyboard.type('chat memory');
  const results = page.getByTestId('settings-result');
  await expect(results.first()).toContainText('Chat memory limit');
  await expect(results.first()).toContainText('Storage › Memory limit');
  await expect(results.first().locator('svg').first()).toBeVisible();
  await page.keyboard.press('ArrowDown');
  await page.keyboard.press('ArrowUp');
  await page.keyboard.press('Enter');
  await expect(page).toHaveURL(/section=storage&tab=memory&find=Chat\+memory\+limit/);
  await expect(field(page)).toHaveValue('');
  await expect(body(page).locator(':focus')).toContainText('Chat memory limit');

  await page.keyboard.press('Control+k');
  await page.keyboard.type('zebra crossing');
  await expect(page.getByTestId('settings-results')).toContainText('No results');
  await page.keyboard.press('Escape');
  await expect(field(page)).toHaveValue('');
  await expect(body(page)).toContainText('Chat memory limit');
});

test('a search result low on a long page is scrolled into view', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 600 });
  await page.goto('/settings');
  await field(page).fill('project tags');
  await page.getByTestId('settings-result').first().click();
  await expect(body(page).getByRole('heading', { name: 'Project tags' })).toBeInViewport();
});

test('the search works on a phone', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto('/settings');
  await field(page).fill('commit');
  await page.getByTestId('settings-result').filter({ hasText: 'Commit messages' }).click();
  await expect(page.getByRole('heading', { name: 'Commit messages' })).toBeInViewport();
  await page.getByTestId('settings-sections').click();
  await expect(page.getByTestId('settings-section-general')).toBeVisible();
});

test('unsaved text is kept until the user discards it', async ({ page }) => {
  await page.goto(`/project?id=${project}&settings=list`);
  await page.getByTestId('settings-section-project').click();
  const summary = page.getByLabel('Summary');
  await summary.fill('Unsaved text');
  const dialog = page.getByTestId('discard-changes');

  // The menu.
  await page.getByTestId('settings-section-topics').click();
  await dialog.getByRole('button', { name: 'Cancel' }).click();
  await expect(summary).toHaveValue('Unsaved text');
  // A search result.
  await field(page).fill('workflows');
  await page.getByTestId('settings-result').first().click();
  await dialog.getByRole('button', { name: 'Cancel' }).click();
  await field(page).fill('');
  await expect(summary).toHaveValue('Unsaved text');
  // The browser's Back button.
  await page.evaluate(() => history.back());
  await expect(dialog).toBeVisible();
  await dialog.getByRole('button', { name: 'Cancel' }).click();
  await expect(summary).toHaveValue('Unsaved text');

  await page.getByTestId('settings-section-topics').click();
  await dialog.getByRole('button', { name: 'Discard' }).click();
  await expect(page).toHaveURL(/settings=topics/);
  await page.getByTestId('settings-section-project').click();
  await expect(page.getByLabel('Summary')).toHaveValue('');
});

test('related links go to the app’s page and back to the project’s', async ({ page }) => {
  await page.goto(`/project?id=${project}&settings=watchers`);
  const related = page.getByTestId('related-settings');
  await related.getByRole('link', { name: 'All projects' }).click();
  await expect(page).toHaveURL(new RegExp(`/settings\\?project=${project}&section=watchers`));
  for (const link of await related.getByRole('link').all()) await expect(link.locator('svg')).toBeVisible();
  await related.getByRole('link', { name: 'This project' }).click();
  await expect(page).toHaveURL(/settings=watchers/);
});

test('an old address opens the page its settings moved to', async ({ page }) => {
  await page.goto('/settings?section=remote');
  await expect(page).toHaveURL(/section=access&tab=remote/);
  await page.goto('/settings?section=tags');
  await expect(body(page).getByRole('heading', { name: 'Project tags' })).toBeInViewport();
  await page.goto('/settings?section=nothing-here');
  await expect(body(page)).toContainText('Page not found');
});
