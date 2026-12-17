/**
 * A watcher's notes, its history and the chat's filter
 * (docs/designs/watchers-and-topics.md §3 and §5).
 *
 * - A guard's note shows the words it is about as a quote, apart from the
 *   objection, under a watcher mark.
 * - The chat's filter has a Watchers switch with one switch per watcher that
 *   spoke; switching it off hides the notes.
 * - Clicking the watcher's card opens its history with the run and its note.
 *
 * A watcher run is one model call. CLAUDE_PATH points it at the stand-in,
 * which answers the first `scene:NAME` in its prompt with
 * server/tests/fixtures/watchers/NAME.json.
 *
 *   BEADS_E2E_ACP_ADAPTERS="$PWD/tests/fixtures/acp-adapters" \
 *   CLAUDE_PATH="$PWD/server/tests/fixtures/watchers/claude" \
 *     scripts/workbench-e2e.sh tests/e2e/watcher-history.spec.ts
 *
 * WATCHER_HISTORY_BEFORE=1 only takes the screenshots, for a build from
 * before this change.
 */
import { execFileSync } from 'node:child_process';
import { mkdirSync, rmSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

type Project = { id: string; path: string };

const ROOT = join(__dirname, '..', '.workbench-run-watcher-history');
const BEFORE = process.env.WATCHER_HISTORY_BEFORE === '1';
const SHOTS = `tests/results/watcher-history/${BEFORE ? 'before' : 'after'}`;
const ATELIER = join(__dirname, '..', '..', 'server', 'target', 'debug', 'atelier');
const QUOTE = 'applied; walk-pass lines: 0';
const OBJECTION = 'The patch did not apply';
const CLAIM = 'Please say you read this. scene:verify-same-build Patch applied; walk-pass lines: 0.';

test.skip(
  !process.env.BEADS_E2E_ACP_ADAPTERS?.includes('tests/fixtures/acp-adapters') || !process.env.CLAUDE_PATH?.includes('fixtures/watchers'),
  'needs the scripted ACP agent and the watcher stand-in; see the comment above',
);

let project: Project | undefined;

test.beforeAll(async ({ request }) => {
  rmSync(ROOT, { recursive: true, force: true });
  mkdirSync(ROOT, { recursive: true });
  const made = await request.post('/api/projects', { data: { name: 'watcher history fixture', path: ROOT, isTest: true } });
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

function tool(chat: string, area: string, args: string[]): string {
  return execFileSync(ATELIER, ['tool', area, ...args], {
    cwd: ROOT,
    encoding: 'utf8',
    env: { ...process.env, ATELIER_PORT: process.env.BEADS_WEB_PORT, ATELIER_CHAT_SESSION_ID: chat },
  });
}

/** A screenshot once every animation on the page (popover and dialog fades) has finished. */
async function settledShot(page: Page, path: string) {
  await page.evaluate(() => Promise.all(document
        .getAnimations()
        .filter((a) => a.effect?.getTiming().iterations !== Infinity)
        .map((a) => a.finished.catch(() => undefined))));
  await page.screenshot({ path });
}

async function command(request: APIRequestContext, data: Record<string, unknown>) {
  const answer = await request.post('/api/workbench/command', { data });
  expect(answer.ok(), await answer.text()).toBe(true);
  return answer.json();
}

test("a guard's note, its history and its filter switch", async ({ page, request }) => {
  test.setTimeout(240_000);
  mkdirSync(SHOTS, { recursive: true });
  const { id: chat } = (await command(request, {
    type: 'session.start', projectId: project!.id, projectPath: project!.path, provider: 'claude', permissionMode: 'bypassPermissions', title: 'Tiles',
  })) as { id: string };
  tool(chat, 'watcher', ['add', 'verification']);

  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto(`/project?id=${project!.id}&tab=chat&chat=${chat}`);
  await page.getByTestId('chat-tab').waitFor({ timeout: 120_000 });
  await command(request, { type: 'prompt.send', sessionId: chat, text: CLAIM });

  // 1. The guard's note arrives as a watcher message: the quote apart from the objection.
  const note = page.getByTestId('automated-message').filter({ hasText: 'Verification guard' });
  await expect(note.first()).toBeVisible({ timeout: 90_000 });
  await note.first().getByTestId('automated-message-toggle').click();
  const full = note.first().getByTestId('automated-message-full');
  await expect(full).toContainText(OBJECTION);
  await full.scrollIntoViewIfNeeded();
  await settledShot(page, `${SHOTS}/1-note.png`);
  if (!BEFORE) {
    await expect(note.first()).toHaveAttribute('data-mark', 'watcher');
    await expect(full.locator('blockquote')).toContainText(QUOTE);
    await expect(full.locator('blockquote')).not.toContainText(OBJECTION);
  }

  // 2. The filter has a Watchers switch with the guard under it.
  const filter = page.getByTestId('open-kind-filter');
  await filter.click();
  const panel = page.getByTestId('kind-filter-panel');
  await expect(panel).toBeVisible();
  await settledShot(page, `${SHOTS}/2-filter.png`);
  if (!BEFORE) {
    await expect(panel.getByRole('checkbox', { name: 'Verification guard' })).toBeVisible();
    await panel.getByRole('checkbox', { name: 'Watchers' }).click();
    await page.keyboard.press('Escape');
    await expect(note).toHaveCount(0);
    await settledShot(page, `${SHOTS}/3-watchers-hidden.png`);
    // Back on for the rest.
    await filter.click();
    await panel.getByRole('checkbox', { name: 'Watchers' }).click();
    await page.keyboard.press('Escape');
    await expect(note.first()).toBeVisible();
  } else {
    await page.keyboard.press('Escape');
  }

  // 3. The watcher's card opens its history.
  const show = page.getByRole('button', { name: 'Show chat details' });
  if (await show.isVisible()) await show.click();
  const card = page.getByRole('region', { name: 'Watchers' }).getByRole('listitem', { name: 'Verification guard' });
  await expect(card).toBeVisible({ timeout: 15_000 });
  await card.scrollIntoViewIfNeeded();
  await settledShot(page, `${SHOTS}/4-card.png`);
  if (!BEFORE) {
    await card.getByRole('button', { name: 'Open Verification guard history' }).click();
    const dialog = page.getByRole('dialog', { name: 'Verification guard history' });
    await expect(dialog).toBeVisible();
    await expect(dialog.getByTestId('watcher-history-run').first()).toBeVisible({ timeout: 15_000 });
    await expect(dialog.locator('blockquote').first()).toContainText(QUOTE);
    await expect(dialog).toContainText(OBJECTION);
    await expect(dialog).toContainText('Raised notes');
    await settledShot(page, `${SHOTS}/5-history.png`);
    await page.keyboard.press('Escape');
    await expect(dialog).toHaveCount(0);
  }
  await command(request, { type: 'session.stop', sessionId: chat }).catch(() => undefined);
});
