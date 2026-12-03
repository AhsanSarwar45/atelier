import { mkdirSync, rmSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type APIRequestContext } from '@playwright/test';

/**
 * Project settings > Topics: the project's ledger topics with their entry and
 * chat counts. Two task-sized topics, as agents made them in Corsetta, are
 * fixed manually: one is renamed to its area, the other merged into it, and
 * the merged ledger is read there; an entry's chat link leaves for that chat;
 * a topic is deleted.
 *
 * Run: scripts/workbench-e2e.sh tests/e2e/topics-settings.spec.ts
 */

const ROOT = join(__dirname, '..', '.workbench-run-topics-settings');
const SHOTS = 'tests/results/topics-settings';

test.describe.configure({ timeout: 240_000 });

async function command(request: APIRequestContext, data: Record<string, unknown>) {
  const answer = await request.post('/api/workbench/command', { data });
  expect(answer.ok(), await answer.text()).toBe(true);
  return (await answer.json()) as { id: string };
}

async function ledger(request: APIRequestContext, data: Record<string, unknown>) {
  const answer = await request.post('/api/workbench/ledger', { data });
  expect(answer.ok(), await answer.text()).toBe(true);
  return answer.json();
}

const tried = (approach: string) => ({ type: 'tried', approach, expected: 'faster', actual: 'faster', verdict: 'kept', evidence: 'bench', explanation: 'fewer cache misses' });

test.beforeEach(async ({ page }) => {
  mkdirSync(SHOTS, { recursive: true });
  await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
    if (route.request().method() !== 'GET') return route.continue();
    const url = new URL(route.request().url());
    url.searchParams.set('include_test', 'true');
    await route.continue({ url: url.toString() });
  });
});

test('topics are listed, renamed, merged, read and deleted in project settings', async ({ page, request }) => {
  rmSync(ROOT, { recursive: true, force: true });
  mkdirSync(ROOT, { recursive: true });
  const made = await request.post('/api/projects', { data: { name: 'topics-settings', path: ROOT, isTest: true } });
  expect(made.status(), await made.text()).toBe(201);
  const project = (await made.json()) as { id: string };
  try {
    const bvh = (await command(request, { type: 'session.start', provider: 'claude', projectId: project.id, projectPath: ROOT, title: 'BVH work' })).id;
    const denoise = (await command(request, { type: 'session.start', provider: 'claude', projectId: project.id, projectPath: ROOT, title: 'Denoiser work' })).id;
    for (const [chat, slug, name, approach] of [
      [bvh, 'path-tracer-scale', 'Path tracer scale', 'Flatten the BVH into one array'],
      [denoise, 'denoiser-trial', 'Denoiser trial', 'Run the denoiser at half resolution'],
    ]) {
      await ledger(request, { action: 'topic.create', session: chat, slug, name });
      await ledger(request, { action: 'attach', session: chat, topic: slug });
      await ledger(request, { action: 'add', session: chat, topic: slug, entry: tried(approach) });
    }
    await ledger(request, { action: 'add', session: bvh, topic: 'path-tracer-scale', entry: tried('Sort rays by direction') });

    // 1. The list: each topic with its counts.
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`/project?id=${project.id}&tab=chat&settings=topics`);
    const scale = page.getByTestId('topic-row-path-tracer-scale');
    await expect(scale).toContainText('2 entries · 1 chat', { timeout: 60_000 });
    await expect(page.getByTestId('topic-row-denoiser-trial')).toContainText('1 entry · 1 chat');
    await page.screenshot({ path: `${SHOTS}/list-desktop.png` });

    // 2. Rename the task-sized topic to its area.
    await scale.click();
    await expect(page.getByRole('region', { name: 'Ledger' }).getByText('Flatten the BVH into one array')).toBeVisible();
    await page.getByRole('textbox', { name: 'Name', exact: true }).fill('Path tracer');
    await page.getByRole('textbox', { name: 'ID', exact: true }).fill('path-tracer');
    await page.getByRole('textbox', { name: 'Description' }).fill('Rendering: BVH, sampling, denoising');
    await page.getByRole('button', { name: 'Save' }).click();
    await expect(page).toHaveURL(/pitem=path-tracer(&|$)/);
    await expect(page.getByRole('heading', { name: 'Path tracer' })).toBeVisible();

    // 3. Merge the other one into it, from its own page.
    await page.getByTestId('back-to-list').click();
    await page.getByTestId('topic-row-denoiser-trial').click();
    await page.getByRole('button', { name: 'More actions' }).click();
    await page.getByRole('menuitem', { name: 'Merge into…' }).click();
    await page.getByRole('combobox', { name: 'Merge into' }).click();
    await page.getByRole('option', { name: 'Path tracer' }).click();
    await page.screenshot({ path: `${SHOTS}/merge-desktop.png` });
    await page.getByRole('button', { name: 'Merge into Path tracer' }).click();

    // 4. The merged topic: three entries, both chats, the moved one last.
    await expect(page).toHaveURL(/pitem=path-tracer(&|$)/);
    const entries = page.getByRole('region', { name: 'Ledger' }).getByTestId('ledger-entry');
    await expect(entries).toHaveCount(3);
    await expect(page.getByText('3 entries · 2 chats')).toBeVisible();
    await expect(entries.filter({ hasText: 'Run the denoiser at half resolution' })).toContainText('#3');
    await page.screenshot({ path: `${SHOTS}/topic-desktop.png` });
    await page.setViewportSize({ width: 390, height: 844 });
    await page.screenshot({ path: `${SHOTS}/topic-phone.png` });
    await page.setViewportSize({ width: 1440, height: 900 });
    const listed = await ledger(request, { action: 'topic.list', project: project.id });
    expect(listed.topics.map((t: { slug: string }) => t.slug)).toEqual(['path-tracer']);
    const view = await ledger(request, { action: 'view', session: denoise });
    expect(view.topics.map((t: { slug: string }) => t.slug)).toEqual(['path-tracer']);

    // 5. An entry's chat link leaves the settings for that chat.
    await entries.filter({ hasText: 'Run the denoiser' }).getByRole('link', { name: 'Denoiser work' }).click();
    await expect(page).toHaveURL(new RegExp(`chat=${denoise}`));
    await expect(page).not.toHaveURL(/settings=/);

    // 6. Delete it.
    await page.goto(`/project?id=${project.id}&tab=chat&settings=topics&pitem=path-tracer`);
    await page.getByRole('button', { name: 'More actions' }).click();
    await page.getByRole('menuitem', { name: 'Delete' }).click();
    await page.getByRole('alertdialog').getByRole('button', { name: 'Delete' }).click();
    await expect(page.getByText(/No topics yet/)).toBeVisible();
    await page.screenshot({ path: `${SHOTS}/empty-desktop.png` });
  } finally {
    await request.delete(`/api/projects/${project.id}`);
    rmSync(ROOT, { recursive: true, force: true });
  }
});
