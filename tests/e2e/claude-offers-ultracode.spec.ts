/**
 * A Claude chat on a model that can run Ultracode offers it as an effort.
 *
 * Claude Code keeps Ultracode as a session switch beside the effort level, so
 * the adapter's Effort option, built from the model's levels, never listed it
 * (task #73). Live, because whether a model can run it, and whether it is on,
 * are what the real CLI says.
 *
 *   BEADS_E2E_LIVE_PROVIDERS=1 BEADS_E2E_ACP_ADAPTERS=<patched bundle> \
 *     scripts/workbench-e2e.sh tests/e2e/claude-offers-ultracode.spec.ts
 *
 * Against a bundle without the patch, ULTRACODE_BEFORE=1 records the menu
 * without the row, for the before screenshot.
 */
import { mkdirSync, rmSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test, type APIRequestContext, type Page } from '@playwright/test';

type Project = { id: string; path: string };

const ROOT = join(__dirname, '..', '.workbench-run-ultracode');
const SHOTS = 'tests/results';
const TURN_MS = 900_000;
const SETTLE_MS = 240_000;
const BEFORE = Boolean(process.env.ULTRACODE_BEFORE);
/** Ultracode on puts a reminder in the model's context; the answer reads it back. */
const ASKED = 'Answer with one word and use no tools. If a system reminder in your context says ultracode is on for this session, answer ULTRACODE-ON; otherwise answer ULTRACODE-OFF.';

function effortButton(page: Page) {
  return page.getByTestId('desktop-composer-settings').getByTestId('effort-picker');
}

async function openEfforts(page: Page): Promise<void> {
  await expect(page.getByTestId('effort-picker-menu')).toHaveCount(0);
  await effortButton(page).click();
  await expect(page.getByTestId('effort-picker-menu')).toBeVisible();
}

async function pick(page: Page, value: string): Promise<void> {
  await openEfforts(page);
  await page.locator(`[data-testid="effort-picker-option"][data-value="${value}"]`).click();
  await expect(page.getByTestId('effort-picker-menu')).toHaveCount(0);
}

async function ask(page: Page, request: APIRequestContext, sessionId: string, answers: number): Promise<string> {
  await request.post('/api/workbench/command', { data: { type: 'prompt.send', sessionId, text: ASKED } });
  await expect(page.getByTestId('assistant-message')).toHaveCount(answers, { timeout: SETTLE_MS });
  await expect.poll(
    async () => (await page.getByTestId('assistant-message').last().textContent()) ?? '',
    { timeout: SETTLE_MS },
  ).toMatch(/ULTRACODE-(ON|OFF)/);
  return (await page.getByTestId('assistant-message').last().textContent()) ?? '';
}

test.describe('a Claude chat offers Ultracode', () => {
  test.describe.configure({ mode: 'serial', timeout: TURN_MS });

  test.skip(process.env.BEADS_E2E_LIVE_PROVIDERS !== '1', 'needs a live provider: only the CLI says whether a model can run Ultracode');

  test.beforeAll(() => {
    rmSync(ROOT, { recursive: true, force: true });
    mkdirSync(ROOT, { recursive: true });
    mkdirSync(SHOTS, { recursive: true });
  });

  test('lists Ultracode for Opus, turns it on and off, and keeps it across a wake', async ({ page, request }) => {
    let project: Project | undefined;
    try {
      const path = join(ROOT, 'ultracode');
      mkdirSync(path, { recursive: true });
      const made = await request.post('/api/projects', { data: { name: 'ultracode', path, isTest: true } });
      expect(made.status(), await made.text()).toBe(201);
      project = (await made.json()) as Project;

      const started = await request.post('/api/workbench/command', {
        data: { type: 'session.start', projectId: project.id, projectPath: project.path, provider: 'claude', model: 'opus', permissionMode: 'bypassPermissions' },
      });
      expect(started.ok(), await started.text()).toBe(true);
      const sessionId = ((await started.json()) as { id: string }).id;

      await page.setViewportSize({ width: 1800, height: 1000 });
      await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
        if (route.request().method() !== 'GET') return route.continue();
        const url = new URL(route.request().url());
        url.searchParams.set('include_test', 'true');
        await route.continue({ url: url.toString() });
      });
      await page.goto(`/project?id=${project.id}&tab=chat&chat=${sessionId}`);
      await page.getByTestId('chat-tab').waitFor({ timeout: SETTLE_MS });

      // The menu arrives once the session has started; wait for its levels.
      await expect(async () => {
        if (await page.getByTestId('effort-picker-menu').count()) await page.keyboard.press('Escape');
        await openEfforts(page);
        await expect(page.locator('[data-testid="effort-picker-option"][data-value="xhigh"]')).toBeVisible({ timeout: 2_000 });
      }).toPass({ timeout: SETTLE_MS });
      const ultracode = page.locator('[data-testid="effort-picker-option"][data-value="ultracode"]');
      await page.getByTestId('effort-picker-menu').screenshot({ path: `${SHOTS}/ultracode-menu-${BEFORE ? 'before' : 'after'}.png` });
      if (BEFORE) {
        await expect(ultracode).toHaveCount(0);
        return;
      }
      await expect(ultracode).toContainText('Ultracode');
      await expect(page.getByTestId('effort-picker-default-ultracode')).toBeDisabled();
      await page.keyboard.press('Escape');

      await pick(page, 'ultracode');
      await expect(effortButton(page)).toHaveAttribute('data-current', 'ultracode', { timeout: SETTLE_MS });
      expect(await ask(page, request, sessionId, 1)).toContain('ULTRACODE-ON');
      await page.screenshot({ path: `${SHOTS}/ultracode-on.png` });

      await pick(page, 'xhigh');
      await expect(effortButton(page)).toHaveAttribute('data-current', 'xhigh', { timeout: SETTLE_MS });
      expect(await ask(page, request, sessionId, 2)).toContain('ULTRACODE-OFF');

      // Asleep with Ultracode picked, then woken by the next message.
      await pick(page, 'ultracode');
      await expect(effortButton(page)).toHaveAttribute('data-current', 'ultracode', { timeout: SETTLE_MS });
      const stopped = await request.post('/api/workbench/command', { data: { type: 'session.stop', sessionId } });
      expect(stopped.ok(), await stopped.text()).toBe(true);
      expect(await ask(page, request, sessionId, 3)).toContain('ULTRACODE-ON');
      await expect(effortButton(page)).toHaveAttribute('data-current', 'ultracode');
      await expect(effortButton(page)).toContainText('Ultracode');
      await page.screenshot({ path: `${SHOTS}/ultracode-woken.png` });
    } finally {
      if (project) await request.delete(`/api/projects/${project.id}`);
    }
  });
});
