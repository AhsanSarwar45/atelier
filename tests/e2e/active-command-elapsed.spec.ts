/**
 * Active command elapsed time (such as Compacting) shows real elapsed time
 * (`now - startedAt`) and never resets to 0s when switching to another chat
 * and back, or when reloading the page.
 *
 *   BEADS_E2E_ACP_ADAPTERS="$PWD/tests/fixtures/acp-adapters" \
 *     BEADS_E2E_ACP_FOLD_MS=20000 \
 *     scripts/workbench-e2e.sh tests/e2e/active-command-elapsed.spec.ts
 */
import { mkdirSync, rmSync } from 'node:fs';
import { join } from 'node:path';

import { expect, test } from '@playwright/test';

type Project = { id: string; path: string };

const ROOT = join(__dirname, '..', '.workbench-run-active-elapsed');
const SHOTS = 'tests/results';

test('compacting elapsed time does not reset on chat switch or page reload', async ({ page, request }) => {
  test.setTimeout(180_000);
  test.skip(
    !process.env.BEADS_E2E_ACP_ADAPTERS?.includes('tests/fixtures/acp-adapters'),
    'needs the scripted ACP agent; see the comment above',
  );
  rmSync(ROOT, { recursive: true, force: true });
  mkdirSync(ROOT, { recursive: true });

  await page.route(/\/api\/projects(\?[^/]*)?$/, async (route) => {
    if (route.request().method() !== 'GET') return route.continue();
    const url = new URL(route.request().url());
    url.searchParams.set('include_test', 'true');
    await route.continue({ url: url.toString() });
  });

  let project: Project | undefined;
  try {
    const made = await request.post('/api/projects', {
      data: { name: 'active-elapsed fixture', path: ROOT, isTest: true },
    });
    expect(made.status(), await made.text()).toBe(201);
    project = (await made.json()) as Project;

    // Start two chats in the test project: one that will compact, one idle chat to switch to.
    const startChat = async () => {
      const started = await request.post('/api/workbench/command', {
        data: {
          type: 'session.start',
          projectId: project!.id,
          projectPath: project!.path,
          provider: 'codex',
          permissionMode: 'bypassPermissions',
        },
      });
      expect(started.ok(), await started.text()).toBe(true);
      return ((await started.json()) as { id: string }).id;
    };

    const compactChatId = await startChat();
    const idleChatId = await startChat();

    await page.setViewportSize({ width: 1100, height: 720 });
    await page.goto(`/project?id=${project.id}&tab=chat&chat=${compactChatId}`);
    await page.getByTestId('chat-tab').waitFor({ timeout: 120_000 });

    const sent = await request.post('/api/workbench/command', {
      data: { type: 'prompt.send', sessionId: compactChatId, text: 'fold this up' },
    });
    expect(sent.ok(), await sent.text()).toBe(true);

    // Wait for compaction to start and tick to at least 4 seconds.
    const line = page.getByTestId('working-line');
    await expect(line).toContainText('Compacting', { timeout: 30_000 });
    await expect.poll(
      async () => Number(await line.getAttribute('data-seconds')),
      { timeout: 15_000 },
    ).toBeGreaterThanOrEqual(4);

    const beforeSwitch = Number(await line.getAttribute('data-seconds'));
    await page.screenshot({ path: `${SHOTS}/active-elapsed-before-switch.png` });

    // Switch to the idle chat via the sidebar row, wait 2 seconds, then switch back.
    const idleRow = page.locator(`[data-testid="restore-row"][data-row-key="${idleChatId}"]`);
    await expect(idleRow).toBeVisible({ timeout: 15_000 });
    await idleRow.click();
    await expect(page.getByTestId('chat-tab')).toHaveAttribute('data-session-id', idleChatId, { timeout: 15_000 });
    await expect(page.getByTestId('working-line')).toHaveCount(0);

    // Verify the compacting chat row in the sidebar ALSO keeps counting while we are on the other chat.
    const compactRow = page.locator(`[data-testid="restore-row"][data-row-key="${compactChatId}"]`);
    await expect(compactRow).toContainText('Compacting', { timeout: 10_000 });
    await page.waitForTimeout(2_000);

    // Switch back to the compacting chat.
    await compactRow.click();
    await expect(page.getByTestId('chat-tab')).toHaveAttribute('data-session-id', compactChatId, { timeout: 15_000 });
    await expect(line).toContainText('Compacting', { timeout: 15_000 });

    const afterSwitch = Number(await line.getAttribute('data-seconds'));
    expect(
      afterSwitch,
      `elapsed time reset on switch: was ${beforeSwitch}s before switch, ${afterSwitch}s after`,
    ).toBeGreaterThanOrEqual(beforeSwitch + 1);
    await page.screenshot({ path: `${SHOTS}/active-elapsed-after-switch.png` });

    // Reload the page completely — elapsed time must still come from the server's real start time.
    await page.reload();
    await page.getByTestId('chat-tab').waitFor({ timeout: 30_000 });
    await expect(line).toContainText('Compacting', { timeout: 15_000 });
    const afterReload = Number(await line.getAttribute('data-seconds'));
    expect(
      afterReload,
      `elapsed time reset on reload: was ${afterSwitch}s before reload, ${afterReload}s after`,
    ).toBeGreaterThanOrEqual(afterSwitch);
    await page.screenshot({ path: `${SHOTS}/active-elapsed-after-reload.png` });
  } finally {
    if (project) await request.delete(`/api/projects/${project.id}`);
    rmSync(ROOT, { recursive: true, force: true });
  }
});
